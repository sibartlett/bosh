// First scans, unchanged rescans and probing. See bench-results/README.md.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { availableParallelism, machine, tmpdir, type } from "node:os";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { setTimeout as delay } from "node:timers/promises";
import { parseArgs } from "node:util";
import { chromium } from "../site/node_modules/playwright-core/index.mjs";
import { until, usage, withServer } from "./benchmark-server.mjs";
import { generate, manifest, verify, verifyProbes } from "./scan-fixture.mjs";

const {
  values: { smoke, memory, probe },
} = parseArgs({ options: { smoke: { type: "boolean" }, memory: { type: "boolean" }, probe: { type: "boolean" } } });
assert.ok(!(memory && probe), "Choose either --memory or --probe");
const runs = smoke ? 1 : 5;
const revision = execFileSync("git", ["rev-parse", "HEAD"], { encoding: "utf8" }).trim();
const cases = {};

function record(name, metrics) {
  console.error(name, JSON.stringify(metrics));
  const samples = (cases[name] ??= {});
  for (const [key, value] of Object.entries(metrics)) (samples[key] ??= []).push(value);
}

async function waitForScans(db) {
  const active = db.prepare("SELECT 1 FROM jobs WHERE kind='scan.location'");
  await until(() => !active.get(), 4500);
}

function databaseMiB(db) {
  return db
    .prepare("SELECT round(page_count * page_size / 1048576.0, 1) size FROM pragma_page_count, pragma_page_size")
    .get().size;
}

async function scan({ api, pid }, db, folder, { entries, movies, shows }, libraries) {
  const complete = db.prepare(`SELECT b.kind, l.scanned_at, l.walked_at FROM locations l
    JOIN libraries b ON b.id=l.library_id`);
  await waitForScans(db);
  const previous = new Map();
  for (const row of complete.all()) {
    assert.equal(row.walked_at, row.scanned_at);
    previous.set(row.kind, row.scanned_at);
  }
  assert.equal(previous.size, libraries ? 2 : 0);
  const before = usage(pid);
  let peak = before.rss_KiB;
  let sampled = 0;
  let firstPage;
  const start = performance.now();
  const elapsed = () => performance.now() - start;
  // Request movies first so the time to a full page doesn't depend on
  // which library happens to claim the disk first.
  if (libraries) {
    for (const { id } of libraries) await api(`libraries/${id}/scan`, null, "POST");
  } else {
    libraries = [];
    for (const kind of ["movies", "shows"]) {
      libraries.push(await api("libraries", { name: kind, kind, locations: [{ root: join(folder, kind) }] }));
    }
  }

  const finished = {};
  // Each successful walk writes its start timestamp at the end. An idle queue
  // alone can't distinguish a completed rescan from an old or failed one.
  for (;;) {
    if (elapsed() > 900000) throw Error("Scan did not finish in 15 minutes");
    for (const row of complete.all()) {
      if (row.scanned_at > (previous.get(row.kind) ?? 0)) finished[row.kind] ??= Math.round(elapsed());
    }
    if (!previous.size && firstPage === undefined) {
      const page = await api(`libraries/${libraries[0].id}/works?limit=50`);
      if (page.items.length === 50) firstPage = Math.round(elapsed());
    }
    if (finished.movies !== undefined && finished.shows !== undefined) break;
    if (elapsed() - sampled >= 500) {
      peak = Math.max(peak, usage(pid).rss_KiB);
      sampled = elapsed();
    }
    await delay(50);
  }
  const ms = elapsed();
  const after = usage(pid);
  if (!previous.size) assert.ok(firstPage !== undefined, "No full movie page after the scan");

  const metrics = {
    ...(firstPage !== undefined && { first_50_ms: firstPage }),
    movies_ms: finished.movies,
    shows_ms: finished.shows,
    wall_ms: Math.round(ms),
    files_per_s: Math.round((entries.size * 1000) / ms),
    cpu_ms: after.cpu_ms - before.cpu_ms,
    peak_MiB: Math.round(Math.max(peak, after.rss_KiB) / 1024),
    db_MiB: databaseMiB(db),
  };
  const totals = await Promise.all(libraries.map(async ({ id }) => (await api(`libraries/${id}/works?limit=1`)).total));
  assert.deepEqual(totals, [movies, shows]);
  verify(db, entries);
  return { libraries, metrics };
}

async function probeFiles({ api, pid }, db, fixture) {
  const count = fixture.entries.size;
  // A folder watch can queue another walk during the import.
  await waitForScans(db);
  await api("jobs/kinds/scan.location/pause", null, "POST");
  await until(async () => (await api("activity/server")).transcoder.up);
  const walks = db.prepare("SELECT walked_at, scanned_at FROM locations ORDER BY id");
  const previous = walks.all();
  for (const row of previous) assert.equal(row.walked_at, row.scanned_at);
  // Count through the location and probe version index. Reading the
  // stored probes on every poll would compete with the writer.
  const pending = db.prepare(
    "SELECT count(*) n FROM files WHERE location_id IN (SELECT id FROM locations) AND probe_version IS NULL",
  );
  assert.equal(pending.get().n, count);
  const initial = databaseMiB(db);
  const before = usage(pid);
  let peak = before.rss_KiB;
  const milestones = {};
  const start = performance.now();
  await api("jobs/kinds/playback.probe/resume", null, "POST");
  let last = 0;
  let changed = start;
  let next = 0;
  for (;;) {
    const done = count - pending.get().n;
    const now = performance.now();
    const ms = now - start;
    if (done > last) changed = now;
    if (now - changed > 120_000 || ms > 7_200_000) {
      throw Error(`Probing stopped at ${done} of ${count} files. Check the transcoder and FFprobe.`);
    }
    last = done;
    if (done > 0) milestones.first_ms ??= Math.round(ms);
    if (done >= count / 2) milestones.half_ms ??= Math.round(ms);
    if (done === count) {
      const after = usage(pid);
      const metrics = {
        ...milestones,
        wall_ms: Math.round(ms),
        files_per_s: Math.round((count * 1000) / ms),
        server_cpu_ms: after.cpu_ms - before.cpu_ms,
        server_peak_MiB: Math.round(Math.max(peak, after.rss_KiB) / 1024),
        initial_db_MiB: initial,
        db_MiB: databaseMiB(db),
      };
      assert.deepEqual(walks.all(), previous, "Scan overlapped probing");
      verify(db, fixture.entries);
      verifyProbes(db, count);
      return metrics;
    }
    if (ms >= next) {
      peak = Math.max(peak, usage(pid).rss_KiB);
      console.error("Probe results", done, "of", count, "after", Math.round(ms), "ms");
      next = ms + 10000;
    }
    await delay(smoke ? 50 : 250);
  }
}

async function trial(browser, folder, fixture, rescans) {
  const dir = mkdtempSync(join(folder, "server-"));
  await withServer(
    browser,
    dir,
    async (setup) => {
      const { api } = setup;
      assert.equal((await api("server")).commit, revision.slice(0, 9), "Rebuild the release server at HEAD");
      for (const kind of ["playback.probe", "metadata.match"]) await api(`jobs/kinds/${kind}/pause`, null, "POST");
      if (probe) await api("jobs/kinds/playback.previews/pause", null, "POST");
      const db = new DatabaseSync(join(dir, "data", "bosh.db"), { readOnly: true });
      try {
        db.exec("PRAGMA busy_timeout=5000");
        const { libraries, metrics } = await scan(setup, db, folder, fixture);
        record("first-" + fixture.entries.size, metrics);
        if (probe) {
          record("probe-" + fixture.entries.size, await probeFiles(setup, db, fixture));
          return;
        }
        const rss = () => Math.round(usage(setup.pid).rss_KiB / 1024);
        const resident = memory ? [rss()] : [];
        for (let i = 0; i < rescans; i++) {
          const rescan = await scan(setup, db, folder, fixture, libraries);
          record("unchanged-" + fixture.entries.size, rescan.metrics);
          if (memory) resident.push(rss());
        }
        if (memory) {
          const idle = [];
          for (let i = 0; i < 6; i++) {
            await delay(smoke ? 100 : 10000);
            idle.push(rss());
          }
          cases.memory = { after_MiB: resident, idle_MiB: idle };
        }
      } finally {
        db.close();
      }
    },
    "target/release/bosh",
  );
  rmSync(dir, { recursive: true, force: true });
}

const browser = await chromium.launch();
try {
  const workloads = [];
  if (!memory && !probe) workloads.push({ count: smoke ? 250 : 10000, trials: runs, rescans: 0 });
  workloads.push({ count: smoke ? 500 : 50000, trials: 1, rescans: probe ? 0 : memory ? 15 : runs });
  let bytes;
  for (const { count, trials, rescans } of workloads) {
    const folder = mkdtempSync(join(tmpdir(), "bosh-scan-"));
    try {
      const fixture = manifest(count);
      const size = generate(folder, fixture.entries);
      bytes ??= size;
      assert.equal(bytes, size);
      for (let i = 0; i < trials; i++) await trial(browser, folder, fixture, rescans);
    } finally {
      rmSync(folder, { recursive: true, force: true });
    }
  }
  console.log(
    JSON.stringify(
      {
        revision,
        system: type(),
        arch: machine(),
        workload: `scan${probe ? "-probe" : memory ? "-memory" : ""}-v1-${availableParallelism()}-${bytes}`,
        cases,
      },
      null,
      2,
    ),
  );
} finally {
  await browser.close();
}
