// The folder layout and expected inventory for the local scan benchmark.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, utimesSync } from "node:fs";
import { dirname, join } from "node:path";
import { clipWriter } from "./benchmark-server.mjs";

export function manifest(count) {
  assert.ok(count > 0 && count % 50 === 0);
  const movies = count / 5;
  const shows = count / 50;
  const entries = new Map();
  for (let i = 0; i < movies; i++) {
    const title = "Film" + String(i).padStart(5, "0");
    const movie = title + " (2020)";
    entries.set(`movies/${movie}/${movie}.mp4`, [title, null, null]);
  }
  for (let i = 0; i < shows; i++) {
    const show = "Series" + String(i).padStart(5, "0");
    for (let season = 1; season <= 2; season++) {
      for (let episode = 1; episode <= 20; episode++) {
        const number = "S0" + season + "E" + String(episode).padStart(2, "0");
        entries.set(`shows/${show} (2020)/Season 0${season}/${show} - ${number}.mp4`, [show, season, episode]);
      }
    }
  }
  return { entries, movies, shows };
}

export function generate(folder, entries) {
  const clip = join(folder, "source.mp4");
  execFileSync("ffmpeg", [
    "-nostdin",
    "-v",
    "error",
    "-f",
    "lavfi",
    "-i",
    "testsrc2=size=320x180:rate=24",
    "-f",
    "lavfi",
    "-i",
    "anullsrc=r=48000:cl=stereo",
    "-c:v",
    "libx264",
    "-threads",
    "1",
    "-c:a",
    "aac",
    "-t",
    "3",
    "-movflags",
    "+faststart",
    clip,
  ]);
  const write = clipWriter(clip);
  let previous, bytes;
  for (const path of entries.keys()) {
    const file = join(folder, path);
    const parent = dirname(file);
    if (parent !== previous) mkdirSync(parent, { recursive: true });
    previous = parent;
    bytes = write(file);
    utimesSync(file, 1700000000, 1700000000);
  }
  return bytes;
}

export function verify(db, entries) {
  // A rescan keeps the old inventory for folders it could not read.
  const incomplete = db.prepare(
    "SELECT 1 FROM locations WHERE reachable=0 OR holding=1 OR json_array_length(unreadable) IS NOT 0",
  );
  assert.equal(incomplete.get(), undefined, "Offline, held or unreadable folders");
  assert.equal(db.prepare("SELECT count(*) n FROM files").get().n, entries.size);
  assert.equal(db.prepare("SELECT count(DISTINCT fingerprint) n FROM files").get().n, entries.size);
  assert.equal(db.prepare("PRAGMA foreign_key_check").get(), undefined);
  const remaining = new Map(entries);
  const rows = db.prepare(`
    SELECT b.kind || '/' || f.path path, root.title, root.year, parent."index" season, w."index" episode
    FROM files f JOIN locations l ON l.id=f.location_id JOIN libraries b ON b.id=l.library_id
    JOIN copy_parts p ON p.file_id=f.id JOIN copies c ON c.id=p.copy_id JOIN works w ON w.id=c.work_id
    JOIN works root ON root.id=w.root_id LEFT JOIN works parent ON parent.id=w.parent_id
    JOIN library_works lw ON lw.work_id=w.id AND lw.library_id=b.id
    WHERE lw.copies=1 AND lw.reachable=1
      AND ((b.kind='movies' AND w.kind='movie' AND w.id=root.id)
        OR (b.kind='shows' AND w.kind='episode' AND parent.kind='season' AND parent.parent_id=root.id AND root.kind='show'))`);
  for (const { path, title, year, season, episode } of rows.iterate()) {
    assert.equal(year, 2020, path);
    assert.deepEqual([title, season, episode], remaining.get(path), path);
    remaining.delete(path);
  }
  assert.equal(remaining.size, 0, `Missing or unreachable copy: ${remaining.keys().next().value}`);
}

// A failed probe also gets a version. Check the streams and the duration
// copied to the playable copy after the timer stops.
export function verifyProbes(db, count) {
  const valid = db.prepare(`SELECT count(*) n FROM files f
    WHERE f.probe_version IS NOT NULL AND f.probe_error IS NULL AND json_valid(f.probe)
    AND f.video_codec='h264' AND f.width=320 AND f.height=180 AND f.duration BETWEEN 2950 AND 3050
    AND EXISTS (SELECT 1 FROM file_tracks t WHERE t.file_id=f.id AND t.kind='audio' AND t.codec='aac' AND t.channels=2)
    AND EXISTS (SELECT 1 FROM copy_parts p JOIN copies c ON c.id=p.copy_id WHERE p.file_id=f.id AND c.duration=f.duration)`);
  assert.equal(valid.get().n, count, "Incomplete or incorrect probes");
  assert.equal(db.prepare("SELECT count(*) n FROM file_tracks").get().n, count);
}
