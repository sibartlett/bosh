import assert from "node:assert/strict";

// Take both ends in the page. The old channel can keep presenting while its replacement opens.
function arm({ seek, live, resume, beforeSeek }) {
  const sample = (window.sample = {});
  addEventListener(
    seek ? "pointerup" : "click",
    () => {
      const start = performance.now();
      if (seek) {
        // The counter stops on the first release. A later seek has no fresh count.
        if (!window.released) sample.before = window.lastPresented;
        window.released = true;
      }
      const ms = (t) => Math.round((t - start) * 10) / 10;
      document.addEventListener(
        seek ? "seeking" : "loadstart",
        function listen(event) {
          const video = event.target;
          if (!(video instanceof HTMLVideoElement)) return;
          document.removeEventListener(event.type, listen, true);
          const load_ms = ms(performance.now());
          function mark() {
            const canvas = document.createElement("canvas");
            const ctx = canvas.getContext("2d");
            ctx.drawImage(video, 0, 0, video.videoWidth, video.videoHeight, 0, 0, 32, 18);
            const rgb = [...ctx.getImageData(2, 2, 1, 1).data].slice(0, 3);
            return ["red", "green", "blue"][rgb.findIndex((c) => c > 200)] ?? "unknown";
          }
          if (seek || resume) {
            video.addEventListener(
              "seeked",
              () => {
                sample.seeked_ms = ms(performance.now());
                sample.landed_ms = Math.round(video.currentTime * 1000);
                // A picture submitted during the seek may be revealed before another callback.
                if (sample.hidden) sample.revealed = mark();
              },
              { once: true },
            );
          }
          if (seek) sample.requested_ms = Math.round(video.currentTime * 1000);
          if (live)
            video.addEventListener(
              "playing",
              () => {
                sample.playing_ms = ms(performance.now());
                const ranges = video.buffered;
                sample.buffer_ms = Math.round((ranges.end(0) - Math.max(ranges.start(0), video.currentTime)) * 1000);
              },
              { once: true },
            );
          video.requestVideoFrameCallback(function frame(_, info) {
            const callback = performance.now();
            if (beforeSeek) {
              // Keep the count until the press so a gap across a seek is visible too.
              const count = (_, frame) => {
                window.lastPresented = frame.presentedFrames;
                if (!window.released) video.requestVideoFrameCallback(count);
              };
              count(_, info);
            }
            const picture = {
              frame_ms: ms(info.expectedDisplayTime),
              presented: info.presentedFrames,
              callback_ms: ms(callback),
              media_ms: Math.round(info.mediaTime * 1000),
              color: mark(),
              visible: video.checkVisibility({ opacityProperty: true, visibilityProperty: true }),
            };
            if (resume && !picture.visible) {
              (sample.hidden ??= []).push(picture);
              video.requestVideoFrameCallback(frame);
              return;
            }
            const decision = performance
              .getEntriesByType("resource")
              .find((r) => r.startTime >= start && /\/(play|watch)$/.test(r.name));
            Object.assign(sample, {
              ...picture,
              load_ms,
              ...(decision ? { request_ms: ms(decision.startTime), answer_ms: ms(decision.responseEnd) } : {}),
            });
          });
        },
        true,
      );
    },
    { capture: true, once: true },
  );
}

export async function measure(page, events, button, { action, name, method, expected, target, color, position }) {
  const seek = action === "seek";
  const live = action === "live";
  const answers = [];
  const streams = new Set();
  const errors = [];
  const response = (r) => {
    const path = new URL(r.url()).pathname;
    if (path.includes("/streams/")) streams.add(path);
    if (r.status() >= 400) errors.push(r.status());
    if (/\/(play|watch)$/.test(r.url())) answers.push(r);
  };
  const error = () => errors.push("page");
  const failed = (request) => {
    // Range requests and segments in flight can be canceled on a seek or a channel change.
    const reason = request.failure()?.errorText;
    if (reason !== "net::ERR_ABORTED") {
      // Only the browser's error code. Its full message can contain a stream URL.
      const code = reason?.match(/^(?:net::)?[A-Z_0-9]+$/)?.[0] ?? "network";
      errors.push(request.resourceType() + " " + code);
    }
  };
  page.on("requestfailed", failed);
  page.on("response", response);
  page.on("pageerror", error);
  const resume = action === "resume" && method === "direct";
  await page.evaluate(arm, { seek, live, resume, beforeSeek: action === "beforeSeek" });
  await button.click({ position });
  let sample;
  try {
    const ready = await page.waitForFunction(
      ({ live, seek }) => {
        const result = window.sample;
        return "frame_ms" in result && (!live || "playing_ms" in result) && (!seek || "seeked_ms" in result) && result;
      },
      { live, seek: seek || resume },
    );
    sample = await ready.jsonValue();
  } catch {
    throw Error(`${name} failed while waiting for the frame or live playback (${errors.join(", ")})`);
  }
  page.off("requestfailed", failed);
  page.off("response", response);
  page.off("pageerror", error);
  assert.equal(answers.length, seek ? 0 : 1);

  const answer = seek ? null : await answers[0].json();
  if (!seek) {
    assert.ok(streams.has(live ? answer.stream : answer.url), "Did not read the chosen stream");
    assert.equal(answer.method ?? answer.delivery, method);
    if (live) {
      assert.ok(!streams.has(answer.hls), "Unexpected live fallback");
      assert.equal(answer.state.channel.id, expected.id);
      assert.equal(answer.state.channel.name, expected.name);
    } else {
      assert.equal(answer.copy, expected.copies[0].id);
      assert.equal(answer.start_ms, target);
    }
    assert.ok(sample.answer_ms >= 0);
  }
  assert.ok(sample.visible && sample.frame_ms >= 0);
  if (sample.color !== color || !(Math.abs(sample.media_ms - target) < 250)) errors.push("wrong frame");
  if (seek || resume) assert.ok(Math.abs(sample.landed_ms - target) < 250);
  if (sample.revealed && sample.revealed !== color) errors.push("wrong picture at seek completion");
  if (live) assert.ok(sample.buffer_ms >= 2000);
  console.error(name, JSON.stringify(sample), errors);
  // Count bad resumes across all trials. Keep other callers' fail-fast checks.
  if (resume && errors.length) process.exitCode = 1;
  else assert.deepEqual(errors, []);
  const event = { name, method, media: live ? expected.name : expected.title, target_ms: target, errors, ...sample };
  events.push(event);
  return { event, answer };
}

export async function trial({ context, works, channels, api }, events, directOnly) {
  const page = await context.newPage();
  page.setDefaultTimeout(12000);

  for (const title of directOnly ? ["Direct", "Return"] : ["Direct", "Remux", "Transcode", "Continue"]) {
    const work = works[title];
    const target = title === "Return" ? 68_000 : title === "Continue" ? 72_000 : 0;
    const resume = target > 0;
    if (resume) {
      await seedResume(api, work, target);
    }
    await page.goto("/works/" + work.id);
    const button = page.getByRole("button", { name: resume ? "Resume" : "Play", exact: true });
    const method = directOnly ? "direct" : resume ? "remux" : title.toLowerCase();
    const { event, answer } = await measure(page, events, button, {
      action: resume ? "resume" : "beforeSeek",
      name: resume ? "resume" : method,
      method,
      expected: work,
      target,
      color: resume ? "blue" : "red",
    });
    await page.waitForFunction(
      (stopAfter) => {
        const video = document.querySelector("video");
        return !video.paused && (stopAfter === null || (!video.seeking && video.currentTime >= stopAfter));
      },
      directOnly && resume ? (target + 250) / 1000 : null,
    );
    if (!resume) {
      await measure(page, events, page.locator(".p-bar"), {
        action: "seek",
        name: "seek-" + method,
        method,
        expected: work,
        target: 45_000,
        color: "green",
      });
    } else if (directOnly) {
      await stopMovie(page, answer.session, { api, work, event });
    }
  }
  if (directOnly) return page.close();
  await page.goto("/live");
  await measure(page, events, page.getByRole("link", { name: "Watch 1 Red" }), {
    action: "live",
    name: "tune",
    method: "ts",
    expected: channels[0],
    target: 0,
    color: "red",
  });
  await page.mouse.move(200, 200);
  await measure(page, events, page.getByRole("button", { name: "Channel up: 2 Blue" }), {
    action: "live",
    name: "change",
    method: "ts",
    expected: channels[1],
    target: 0,
    color: "blue",
  });
  await page.mouse.move(300, 300);
  const [stopped] = await Promise.all([
    page.waitForResponse((r) => r.request().method() === "DELETE" && r.url().endsWith("on_purpose=true")),
    page.getByRole("button", { name: "Stop watching Blue" }).click(),
  ]);
  assert.equal(stopped.status(), 204);
  await page.close();
}

export async function seedResume(api, work, target) {
  const { session } = await api("play", {
    device: crypto.randomUUID(),
    work: work.id,
    profile: {
      containers: ["mp4"],
      video: [{ codec: "h264" }],
      audio_decode: ["aac"],
      audio_channels: 2,
      hls: { segments: ["ts", "fmp4"], variants: true },
    },
  });
  await api("playback/" + session + "/report", { state: "stopped", position_ms: target });
  assert.equal((await api("works/" + work.id)).resume.position_ms, target);
}

export async function stopMovie(
  page,
  session,
  resume,
  button = page.getByRole("button", { name: "Stop and close the player", exact: true }),
) {
  if (resume)
    await page.evaluate(() => {
      addEventListener(
        "click",
        () => {
          window.atStop = Math.round(document.querySelector("video").currentTime * 1000);
        },
        { capture: true, once: true },
      );
    });
  // An earlier progress report may still be in flight. Watch for a new request
  // for this session. Chromium can omit a keepalive request's body.
  const [stop] = await Promise.all([
    page.waitForRequest((request) => {
      if (request.method() !== "POST" || new URL(request.url()).pathname !== `/api/v1/playback/${session}/report`)
        return false;
      const body = request.postDataJSON();
      return body === null || body.state === "stopped";
    }),
    button.click(),
  ]);
  assert.ok((await stop.response())?.ok());
  if (!resume) return;
  const { api, work, event } = resume;
  const at_stop_ms = await page.evaluate(() => window.atStop);
  const reported = stop.postDataJSON();
  const saved = (await api("works/" + work.id)).resume.position_ms;
  if (reported) assert.equal(saved, reported.position_ms);
  assert.ok(Math.abs(saved - at_stop_ms) < 250);
  assert.ok(saved >= event.target_ms && saved < event.target_ms + 2000);
  Object.assign(event, { at_stop_ms, reported_ms: reported?.position_ms, saved_ms: saved });
}
