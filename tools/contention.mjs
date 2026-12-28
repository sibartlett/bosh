// Browse, play and scan on a fresh loopback server. See bench-results/README.md.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { availableParallelism, machine, tmpdir, type } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { DatabaseSync } from "node:sqlite";
import { setTimeout as delay } from "node:timers/promises";
import { chromium } from "../site/node_modules/playwright-core/index.mjs";
import { addMovies, movieLibrary, until, watchErrors, withServer } from "./benchmark-server.mjs";
import { measure } from "./playback/trial.mjs";

const trace = process.argv.includes("--writers");
const sustained = process.argv.includes("--sustained") ? await import("./sustained.mjs") : null;
if (sustained && trace) throw Error("Run the sustained workload without writer probes");
const files = sustained ? 15600 : 7800;
const perLetter = 100;
const letters = "ABCDEFGHIJKLMNOPQRSTUVWXYZ";
const duration = sustained ? 24000 : 14400;
const browseEvery = 120;
const sampleEvery = sustained ? 1000 : 300;
const players = 4;
const playEvery = 525;
const starts = 24;
const name = (i) => "Film" + String(i).padStart(5, "0");

function media(folder) {
  const clips = join(folder, "clips");
  const scan = join(folder, "scan");
  mkdirSync(clips);
  mkdirSync(scan);
  const direct = join(sustained ? folder : clips, "Direct.mp4");
  execFileSync("ffmpeg", [
    "-v",
    "error",
    "-nostdin",
    "-f",
    "lavfi",
    "-i",
    "testsrc2=size=320x180:rate=24",
    "-f",
    "lavfi",
    "-i",
    "anullsrc=r=48000:cl=stereo",
    "-c:a",
    "aac",
    "-c:v",
    "libx264",
    "-t",
    "3",
    "-vf",
    "drawbox=x=0:y=0:w=64:h=64:t=fill:c=red",
    "-movflags",
    "+faststart",
    direct,
  ]);
  // A numbered MP4 free box gives each file a different fingerprint.
  const data = Buffer.concat([readFileSync(direct), Buffer.from("0000000c6672656500000000", "hex")]);
  for (let i = 0; i < files; i++) {
    const path = join(scan, name(i) + ".mp4");
    data.writeUInt32BE(i, data.length - 4);
    writeFileSync(path, data);
  }
  if (sustained) sustained.movies(clips);
  // Settle the files before timing the request that starts the scan.
  return { clips, scan: movieLibrary("Scan", scan) };
}

const library = "00000000-0000-0000-0000-000000000000";
function seed(db) {
  db.exec(`PRAGMA busy_timeout=5000;
    BEGIN IMMEDIATE;
    INSERT INTO libraries(id,name,kind,position,language,country,created,seq)
      VALUES(zeroblob(16),'Browse','movies',1,'en','US',0,0);
    WITH RECURSIVE numbers(n) AS (VALUES(0) UNION ALL SELECT n+1 FROM numbers WHERE n+1<${perLetter * 26}),
      films AS (SELECT unhex(printf('%032x',n+1)) id,char(65+n/${perLetter})||printf('%05d',n) title FROM numbers)
    INSERT INTO works(id,kind,root_id,language,title,sort_title,origin,seq)
      SELECT id,'movie',id,'en',title,title,'provider',0 FROM films;
    INSERT INTO library_works(library_id,work_id,root_id,kind,copies,reachable)
      SELECT zeroblob(16),id,id,kind,1,1 FROM works WHERE origin='provider';
    INSERT INTO copies(id,work_id,added,origin,seq)
      SELECT id,id,0,'scanned',0 FROM works WHERE origin='provider';

    INSERT INTO locations(id,library_id,connection_id,root,position,walked_at,scanned_at)
      SELECT zeroblob(16),zeroblob(16),connection_id,root||'/unused',0,walked_at,scanned_at FROM locations;
    INSERT INTO files(id,location_id,path,size,modified,change_seq,added,fingerprint,probe_version)
      SELECT id,zeroblob(16),title||'.mp4',100000,1700000000,0,0,id,1 FROM works WHERE origin='provider';
    INSERT INTO copy_parts(copy_id,position,file_id)
      SELECT id,0,id FROM works WHERE origin='provider';
    -- As in Db::gather_statistics, make existing connections reload the new statistics.
    ANALYZE;
    CREATE VIEW statistics_gathered AS SELECT 1;
    DROP VIEW statistics_gathered;
    COMMIT;`);
}

const stops = [...("#" + letters)].map((value) => ({ value, count: value === "#" ? 0 : perLetter }));
async function browse(api, index, now) {
  const from = letters[index % 26];
  const at = now();
  const result = await api(`libraries/${library}/works?limit=60&include_stops=true&from=${from}`);
  const ms = Math.round((now() - at) * 10) / 10;
  const start = (index % 26) * perLetter;
  assert.equal(result.start, start);
  assert.equal(result.total, 26 * perLetter);
  assert.deepEqual(result.stops, stops);
  assert.equal(result.items.length, 60);
  for (const [i, item] of result.items.entries()) {
    assert.equal(item.id.replaceAll("-", ""), (start + i + 1).toString(16).padStart(32, "0"));
    assert.equal(item.title, from + String(start + i).padStart(5, "0"));
  }
  return { at, from, ms };
}

function usage(pid) {
  const [clock, rss] = execFileSync("ps", ["-p", String(pid), "-o", "time=,rss="], { encoding: "utf8" })
    .trim()
    .split(/\s+/);
  const seconds = clock.split(":").reduce((total, part) => total * 60 + Number(part), 0);
  assert.ok(seconds >= 0 && Number(rss) > 0);
  return { cpu_ms: Math.round(seconds * 1000), rss_KiB: Number(rss) };
}

function percentiles(values) {
  values.sort((a, b) => a - b);
  return (p) => values[Math.ceil((values.length * p) / 100) - 1];
}

async function player(context, origin, work, errors) {
  const client = await browser.newContext({
    baseURL: origin,
    locale: "en-US",
    serviceWorkers: "block",
    storageState: await context.storageState(),
  });
  const page = await client.newPage();
  page.setDefaultTimeout(10000);
  watchErrors(page, errors);
  await page.addInitScript(() => {
    window.stalls = 0;
    document.addEventListener(
      "waiting",
      (e) => {
        if (e.target instanceof HTMLVideoElement && window.sample?.frame_ms != null) window.stalls++;
      },
      true,
    );
  });
  const open = async () => {
    await page.goto("/works/" + work.id);
    await page.getByRole("button", { name: "Play", exact: true }).waitFor();
  };
  await open();
  return { page, open, client };
}

// Only the temporary benchmark build emits these two lines, once per commit.
// Attach after fixture setup, before starting the timed work.
function writers(stderr) {
  const writes = { regroup: [], describe_device: [] };
  createInterface({ input: stderr }).on("line", (line) => {
    const match = /^writer (regroup|describe_device) (\d+) (\d+) (\d+) (\d+)$/.exec(line);
    if (!match) return;
    const [groups, requested_us, acquired_us, committed_us] = match.slice(2).map(Number);
    writes[match[1]].push({ groups, requested_us, acquired_us, committed_us });
  });
  return writes;
}

async function trial({ context, api, pid, origin, stderr }, db, { clips, scan }, mode, round) {
  assert.equal((await api("server")).commit, revision.slice(0, 9), "Rebuild the server at HEAD");
  const lib = await addMovies(api, "Clips", clips);
  const works = await until(async () => {
    const { items } = await api("libraries/" + lib.id + "/works");
    if (items.length !== (sustained ? 2 : 1)) return;
    const full = await Promise.all(items.map((item) => api("works/" + item.id)));
    if (full.every((work) => work.duration_ms)) return Object.fromEntries(full.map((work) => [work.title, work]));
  });
  const work = works.Direct;
  const viewers = sustained ? await sustained.prepare(browser, api, origin, works) : [];
  seed(db);
  const errors = [];
  const clients = [];
  const play = mode === "playback" || mode === "combined";
  if (play && !sustained) {
    for (let i = 0; i < players; i++) clients.push(await player(context, origin, work, errors));
  }
  await browse(api, 0, () => 0);
  const scanning = mode === "scan" || mode === "combined";
  const reads = [];
  const plays = [];
  const samples = [];
  const progress = db.prepare(`SELECT COUNT(*) n FROM files f JOIN locations l ON f.location_id=l.id
    JOIN libraries b ON b.id=l.library_id WHERE b.name='Scan'`);
  const writes = trace ? writers(stderr) : undefined;
  const start = performance.now();
  const now = () => Math.round((performance.now() - start) * 10) / 10;
  const resources = sustained ? sustained.monitor(pid) : () => usage(pid);
  const sample = () => ({ at: now(), ...resources(), files: progress.get().n });
  async function schedule(first, every, end, run, time = (t) => t) {
    for (let i = first; i < end; i += every) {
      const t = time(i);
      await delay(Math.max(0, t - now()));
      await run(t, i);
    }
  }
  samples.push(sample());
  const tasks = [];
  if (scanning) tasks.push(api("libraries", scan));
  if (mode === "browse" || mode === "combined") {
    for (const offset of [0, 13]) {
      tasks.push(
        schedule(0, browseEvery, duration, async (t) => {
          reads.push({
            t,
            offset: sustained ? offset : undefined,
            ...(await browse(api, offset + t / browseEvery, now)),
          });
        }),
      );
    }
  }
  const playing = play ? viewers : [];
  for (const viewer of playing) tasks.push(viewer.play(now, plays));
  // Vary the phase of Play against scan commits, identically for both builds.
  const playAt = (i) => i * playEvery + ((i * i * 37 + i * 17 + round * 83) % 251);
  for (const [worker, { page, open }] of clients.entries()) {
    const frames = [];
    async function playOnce(t, i) {
      const at = now();
      await measure(page, frames, page.getByRole("button", { name: "Play", exact: true }), {
        action: "play",
        name: "direct",
        method: "direct",
        expected: work,
        target: 0,
        color: "red",
      });
      await delay(120);
      const { stalls, position } = await page.evaluate(() => ({
        stalls: window.stalls,
        position: document.querySelector("video").currentTime,
      }));
      assert.ok(position > 0);
      plays.push({ ...frames.pop(), worker, t, at, stalls, end: now() });
      if (i + players < starts) await open();
      else await page.goto("about:blank");
    }
    tasks.push(schedule(worker, players, starts, playOnce, playAt));
  }
  tasks.push(schedule(sampleEvery, sampleEvery, duration + 1, () => samples.push(sample())));
  await Promise.all(tasks);
  const last = samples.at(-1);
  if (playing.length) await Promise.all(playing.map((v) => v.stop(db)));
  for (const { client } of [...clients, ...viewers]) await client.close();
  for (const viewer of viewers) assert.deepEqual(viewer.errors, []);
  assert.deepEqual(errors, []);
  assert.ok(
    reads.every((r) => r.at + r.ms <= last.at) && plays.every((p) => p.end <= last.at),
    "Work ran past the sample window",
  );
  const metrics = summarize(last, samples, errors, reads, plays);
  const drain = sustained && scanning ? [] : undefined;
  if (scanning) {
    await checkScan(db, progress, samples, metrics, now, pid, drain, sample);
    assert.deepEqual(db.prepare("PRAGMA foreign_key_check").all(), []);
  }
  const tail = sustained ? await sustained.after(sample, samples, metrics, plays) : undefined;
  if (writes) {
    assert.equal(writes.describe_device.length, plays.length);
    assert.equal(
      writes.regroup.reduce((n, w) => n + w.groups, 0),
      scanning ? files : 0,
    );
    for (const [kind, rows] of Object.entries(writes)) {
      if (!rows.length) continue;
      metrics[kind + "_wait_p95_ms"] = percentiles(rows.map((w) => (w.acquired_us - w.requested_us) / 1000))(95);
      metrics[kind + "_hold_p95_ms"] = percentiles(rows.map((w) => (w.committed_us - w.acquired_us) / 1000))(95);
    }
  }
  console.error(mode, metrics);
  return { mode, metrics, samples, reads, plays, writes, drain, tail };
}

function summarize(last, samples, errors, reads, plays) {
  const metrics = {
    cpu_ms: last.cpu_ms - samples[0].cpu_ms,
    peak_MiB: Math.max(...samples.map((s) => s.rss_KiB)) / 1024,
    errors: errors.length,
  };
  if (reads.length) {
    const browse = percentiles(reads.map((r) => r.ms));
    for (const p of [50, 95, 99]) metrics["browse_p" + p + "_ms"] = browse(p);
  }
  if (plays.length) {
    metrics.decision_p95_ms = percentiles(plays.map((p) => p.answer_ms - p.request_ms))(95);
    metrics.frame_p95_ms = percentiles(plays.map((p) => p.frame_ms))(95);
    metrics.stalls = plays.reduce((n, p) => n + p.stalls, 0);
  }
  return metrics;
}

async function checkScan(db, progress, samples, metrics, now, pid, drain, sample) {
  const last = samples.at(-1);
  const middle = samples[samples.length >> 1].files;
  assert.ok(middle > 0 && last.files > middle, `No sustained scan progress (halfway ${middle}, end ${last.files})`);
  assert.ok(last.files < files, "Scan finished before the window ended");
  metrics.files_per_s = (last.files * 1000) / last.at;
  metrics.unfinished = files - last.files;
  const done = db.prepare(
    "SELECT scanned_at FROM locations JOIN libraries ON library_id=libraries.id WHERE name='Scan'",
  );
  await until(() => {
    if (drain && (!drain.length || now() - drain.at(-1).at >= sampleEvery)) drain.push(sample());
    return done.get().scanned_at;
  }, 600);
  metrics.complete_ms = now();
  metrics.complete_cpu_ms = usage(pid).cpu_ms - samples[0].cpu_ms;
  const inventory = db
    .prepare(
      `SELECT f.path,w.title,lw.copies,lw.reachable FROM locations l JOIN libraries b ON b.id=l.library_id
      JOIN files f ON f.location_id=l.id JOIN copy_parts p ON p.file_id=f.id JOIN copies c ON c.id=p.copy_id
      JOIN works w ON w.id=c.work_id JOIN library_works lw ON lw.work_id=w.id AND lw.library_id=b.id
      WHERE b.name='Scan' ORDER BY f.path`,
    )
    .all();
  assert.equal(inventory.length, files);
  assert.equal(
    db.prepare("SELECT COUNT(*) n FROM library_works JOIN libraries ON library_id=libraries.id WHERE name='Scan'").get()
      .n,
    files,
  );
  assert.equal(progress.get().n, files);
  for (const [i, row] of inventory.entries()) {
    assert.equal(row.path, name(i) + ".mp4");
    assert.equal(row.title, name(i));
    assert.equal(row.copies, 1);
    assert.equal(row.reachable, 1);
  }
}

const revision = execFileSync("git", ["rev-parse", "HEAD"], { encoding: "utf8" }).trim();
const browser = await chromium.launch();
const folder = mkdtempSync(join(tmpdir(), "bosh-contention-"));
try {
  const input = media(folder);
  const cases = {},
    events = [];
  for (let i = 0; i < 3; i++)
    for (const mode of ["combined", "browse", "playback", "scan"]) {
      const dir = mkdtempSync(join(folder, "trial-"));
      console.error("Starting", mode, i + 1);
      await withServer(browser, dir, async (setup) => {
        const db = new DatabaseSync(join(dir, "data", "bosh.db"));
        try {
          const event = await trial(setup, db, input, mode, i);
          events.push(event);
          const metrics = (cases[mode] ??= {});
          for (const [key, value] of Object.entries(event.metrics)) (metrics[key] ??= []).push(value);
        } finally {
          db.close();
        }
      });
      rmSync(dir, { recursive: true, force: true });
    }
  console.log(
    JSON.stringify({
      revision,
      system: type(),
      arch: machine(),
      workload: sustained
        ? `sustained-v1-${availableParallelism()}`
        : `contention-v2-${trace ? "writers-" : ""}${availableParallelism()}`,
      browser: browser.version(),
      cases,
      events,
    }),
  );
} finally {
  await browser.close();
  rmSync(folder, { recursive: true, force: true });
}
