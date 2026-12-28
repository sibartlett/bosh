import assert from "node:assert/strict";
import test from "node:test";
import { checkWorkers, monitor } from "./sustained.mjs";

const base = `
  10 1 1:02.34 1000 bosh
  11 10 0:00.05 200 bosh-transcoder
  12 11 0:00.45 400 ffprobe
  13 1 0:44.00 700 ffmpeg`;

test("count only the managed encoder children and retain observed CPU after exit", () => {
  let listing = base;
  const sample = monitor(10, () => listing);
  assert.equal(sample().workers, 0);
  listing += "\n  20 11 0:00.98 300 ffmpeg\n  21 11 0:01.20 320 ffmpeg";
  assert.deepEqual(sample(), {
    cpu_ms: 62340,
    rss_KiB: 1000,
    transcoder_cpu_ms: 50,
    transcoder_KiB: 200,
    ffmpeg_cpu_ms: 2180,
    ffmpeg_KiB: 620,
    workers: 2,
    ffmpeg_steps_ms: [980, 1200],
  });
  listing = base + "\n  21 11 0:02.30 330 ffmpeg";
  const next = sample();
  assert.deepEqual(next.ffmpeg_steps_ms, [1100]);
  assert.equal(next.ffmpeg_cpu_ms, 3280);
  assert.equal(next.ffmpeg_KiB, 330);
  listing = base;
  assert.equal(sample().ffmpeg_cpu_ms, 3280);
  assert.equal(sample().ffmpeg_KiB, 0);
});

test("reject missing or replaced processes and unreadable clocks", () => {
  let listing = base;
  const sample = monitor(10, () => listing);
  sample();
  listing = base.replace("11 10", "15 10");
  assert.throws(sample, /restarted/);
  listing = base.replace("11 10", "11 3");
  assert.throws(sample, /Missing/);
  listing = base.replace("1:02.34", "?");
  assert.throws(sample, /CPU time/);
});

test("both workers must use CPU through the last sample, even with a full playback buffer", () => {
  const samples = Array.from({ length: 25 }, (_, i) => ({ at: i * 1000, ffmpeg_steps_ms: i < 4 ? [] : [80, 90] }));
  checkWorkers(samples);
  samples.at(-1).ffmpeg_steps_ms = [80, 0];
  assert.throws(() => checkWorkers(samples), /two active FFmpeg workers at 24000 ms/);
  samples.at(-1).ffmpeg_steps_ms = [80];
  assert.throws(() => checkWorkers(samples), /two active FFmpeg workers/);
});
