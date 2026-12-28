// Long plays for contention.mjs. Keep process IDs, accounts and stream addresses out of the samples.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { watchErrors } from "./benchmark-server.mjs";
import { measure, stopMovie } from "./playback/trial.mjs";

export function movies(clips) {
  // Longer than the transcoder's 120-second initial burst plus the whole observation.
  const direct = join(clips, "Direct.mp4");
  const ffmpeg = (...args) => execFileSync("ffmpeg", ["-nostdin", "-v", "error", ...args]);
  ffmpeg(
    "-f",
    "lavfi",
    "-i",
    "testsrc2=size=960x540:rate=24",
    "-f",
    "lavfi",
    "-i",
    "anullsrc=r=48000:cl=stereo",
    "-c:a",
    "aac",
    "-c:v",
    "libx264",
    "-preset",
    "ultrafast",
    "-g",
    "24",
    "-b:v",
    "2400k",
    "-vf",
    "drawbox=x=0:y=0:w=128:h=128:t=fill:c=red",
    "-t",
    "180",
    "-movflags",
    "+faststart",
    direct,
  );
  ffmpeg("-i", direct, "-c:a", "copy", "-c:v", "mpeg2video", "-b:v", "2400k", "-g", "24", join(clips, "Transcode.mkv"));
}

function observe() {
  const progress = { frames: [], stalls_ms: [] };
  let started, waiting, last;
  let clicked;
  addEventListener(
    "click",
    () => {
      clicked = performance.now();
    },
    { once: true, capture: true },
  );
  document.addEventListener(
    "playing",
    ({ target: video }) => {
      if (!(video instanceof HTMLVideoElement)) return;
      if (waiting !== undefined) {
        progress.stalls_ms.push(Math.round(performance.now() - waiting));
        waiting = undefined;
      }
      if (started !== undefined) return;
      started = performance.now();
      progress.playing_ms = Math.round(started - clicked);
      video.requestVideoFrameCallback(function frame(now, info) {
        const at = Math.round(now - started);
        if (info.mediaTime >= 0.25) progress.moving_ms ??= Math.round(now - clicked);
        progress.max_gap_ms = Math.max(progress.max_gap_ms ?? 0, at - (last ?? 0));
        last = at;
        if (at >= 1000 * progress.frames.length) {
          progress.frames.push({ at, media_ms: Math.round(info.mediaTime * 1000), presented: info.presentedFrames });
        }
        video.requestVideoFrameCallback(frame);
      });
    },
    true,
  );
  document.addEventListener(
    "waiting",
    ({ target }) => {
      if (target instanceof HTMLVideoElement && started !== undefined) waiting ??= performance.now();
    },
    true,
  );
  window.finish = () => {
    const video = document.querySelector("video");
    if (waiting !== undefined || video.paused || video.error || video.readyState < 3) throw Error("Playback stopped");
    return {
      ...progress,
      position_ms: Math.round(video.currentTime * 1000),
      size: [video.videoWidth, video.videoHeight],
    };
  };
}

export async function prepare(browser, api, origin, works) {
  // Otherwise the scan queues thousands of probes just as the idle measurement begins.
  await api("jobs/kinds/playback.probe/pause", null, "POST");
  const viewers = [];
  const profiles = new Set();
  for (const title of ["Transcode", "Transcode", "Direct"]) {
    const client = await browser.newContext({ baseURL: origin, locale: "en-US", serviceWorkers: "block" });
    const worker = viewers.length;
    const name = "Member" + worker;
    const { code } = await api("invitations", { role: "member", home: true, note: name });
    const response = await client.request.post("/api/v1/auth/invitations/accept", {
      headers: { "X-Requested-With": "web" },
      data: { code, name, password: crypto.randomUUID() },
    });
    assert.ok(response.ok(), "Could not join");
    const { profile } = await response.json();
    profiles.add(profile.id);
    viewers.push(await viewer(client, worker, profile.id, works[title]));
  }
  assert.equal(profiles.size, viewers.length);
  return viewers;
}

async function viewer(client, worker, profile, work) {
  const page = await client.newPage();
  page.setDefaultTimeout(12000);
  const errors = [];
  let starts = 0;
  watchErrors(page, errors);
  page.on("response", (r) => {
    if (r.url().endsWith("/api/v1/play")) starts++;
  });
  await page.addInitScript(observe);
  await page.goto("/works/" + work.id);
  const button = page.getByRole("button", { name: "Play", exact: true });
  await button.waitFor();
  let session, event;
  const method = work.title.toLowerCase();
  return {
    client,
    errors,
    async play(now, plays) {
      const t = 1100 + worker * 350;
      await delay(Math.max(0, t - now()));
      const at = now();
      const result = await measure(page, plays, button, {
        name: method,
        method,
        action: "play",
        expected: work,
        target: 0,
        color: "red",
      });
      session = result.answer.session;
      event = result.event;
      assert.equal(result.answer.quality.playing, "original");
      Object.assign(event, { t, at, worker, end: now(), output: result.answer.output });
    },
    async stop(db) {
      Object.assign(event, await page.evaluate(() => window.finish()));
      event.stalls = event.stalls_ms.length;
      assert.deepEqual(event.size, method === "direct" ? [960, 540] : [854, 480]);
      assert.ok(event.moving_ms > 0 && event.position_ms >= 20000);
      assert.ok(event.frames.length >= 20);
      let previous = -1;
      for (const frame of event.frames) {
        assert.ok(frame.media_ms > previous);
        previous = frame.media_ms;
      }
      assert.ok(Math.abs(previous - event.position_ms) < 1250);
      await page.mouse.move(300, 300);
      await stopMovie(page, session);
      assert.equal(starts, 1);

      const rows = db
        .prepare(
          `SELECT position FROM history WHERE profile_id=unhex(?) AND work_id=unhex(?)
        AND method=? AND ended IS NOT NULL`,
        )
        .all(profile.replaceAll("-", ""), work.id.replaceAll("-", ""), method);
      assert.equal(rows.length, 1);
      event.saved_ms = rows[0].position;
      assert.ok(Math.abs(event.saved_ms - event.position_ms) < 500);
    },
  };
}

// ps can miss short-lived workers. Keep their last observed CPU when they exit.
function processList() {
  return execFileSync("ps", ["-Ao", "pid=,ppid=,time=,rss=,ucomm="], { encoding: "utf8" });
}

export function monitor(pid, read = processList) {
  const cpu = new Map();
  let transcoder;
  return () => {
    const rows = read()
      .trim()
      .split("\n")
      .map((line) => line.trim().split(/\s+/));
    const server = rows.find((r) => +r[0] === pid);
    const engine = rows.find((r) => +r[1] === pid && r[4] === "bosh-transcoder");
    assert.ok(server && engine, "Missing server or managed transcoder");
    transcoder ??= engine[0];
    assert.equal(engine[0], transcoder, "Transcoder restarted");
    const workers = rows.filter((r) => r[1] === engine[0] && r[4] === "ffmpeg");
    const time = (row) => {
      const ms = Math.round(row[2].split(":").reduce((n, part) => n * 60 + Number(part), 0) * 1000);
      assert.ok(ms >= 0, "Unexpected ps CPU time");
      return ms;
    };
    const advances = workers.map((worker) => {
      const ms = time(worker);
      const delta = ms - (cpu.get(worker[0]) ?? 0);
      cpu.set(worker[0], ms);
      return delta;
    });
    assert.ok(+server[3] > 0 && +engine[3] > 0 && workers.every((r) => +r[3] >= 0));

    return {
      cpu_ms: time(server),
      rss_KiB: +server[3],
      transcoder_cpu_ms: time(engine),
      transcoder_KiB: +engine[3],
      ffmpeg_cpu_ms: [...cpu.values()].reduce((a, b) => a + b, 0),
      ffmpeg_KiB: workers.reduce((n, r) => n + Number(r[3]), 0),
      workers: workers.length,
      ffmpeg_steps_ms: advances,
    };
  };
}

// Buffered playback can keep advancing after one of the two encoders goes idle.
export function checkWorkers(samples) {
  assert.equal(samples.length, 25);
  for (const { at, ffmpeg_steps_ms: steps } of samples.slice(4)) {
    assert.ok(steps.length === 2 && steps.every((ms) => ms > 0), `Expected two active FFmpeg workers at ${at} ms`);
  }
}

export async function after(sample, samples, metrics, plays) {
  const last = samples.at(-1);
  if (plays.length) {
    assert.equal(plays.length, 3);
    checkWorkers(samples);
  }
  for (const process of ["transcoder", "ffmpeg"]) {
    const key = process + "_cpu_ms";
    metrics[key] = last[key] - samples[0][key];
    metrics[process + "_peak_MiB"] = Math.max(...samples.map((s) => s[process + "_KiB"])) / 1024;
  }
  const tail = [sample()];
  for (let i = 0; i < 5; i++) {
    await delay(2000);
    tail.push(sample());
  }
  assert.equal(tail.at(-1).workers, 0);
  return tail;
}
