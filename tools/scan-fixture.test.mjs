import assert from "node:assert/strict";
import { DatabaseSync } from "node:sqlite";
import test from "node:test";
import { manifest, verify, verifyProbes } from "./scan-fixture.mjs";

test("mixed manifest includes the last movie and episode at each size", () => {
  for (const count of [250, 500, 10000, 50000]) {
    const { entries, movies, shows } = manifest(count);
    assert.deepEqual([movies, shows], [count / 5, count / 50]);
    assert.equal(entries.size, count);
    const movie = "Film" + String(count / 5 - 1).padStart(5, "0");
    const show = "Series" + String(count / 50 - 1).padStart(5, "0");
    assert.deepEqual(entries.get(`movies/${movie} (2020)/${movie} (2020).mp4`), [movie, null, null]);
    assert.deepEqual(entries.get(`shows/${show} (2020)/Season 02/${show} - S02E20.mp4`), [show, 2, 20]);
  }
});

test("equal file counts cannot hide a misplaced episode, duplicate or missing copy", () => {
  const db = new DatabaseSync(":memory:");
  try {
    db.exec(`
      CREATE TABLE libraries AS SELECT 1 id, 'shows' kind;
      CREATE TABLE locations AS SELECT 2 id, 1 library_id, 1 reachable, 0 holding, '[]' unreadable;
      CREATE TABLE files AS SELECT 3 id, 2 location_id, 'a.mp4' path, 'a' fingerprint;
      CREATE TABLE copy_parts AS SELECT 3 file_id, 4 copy_id;
      CREATE TABLE copies AS SELECT 4 id, 5 work_id;
      CREATE TABLE works(id, root_id, parent_id, kind, title, year, "index");
      INSERT INTO works VALUES (5,7,6,'episode','Pilot',2020,1), (6,7,7,'season','One',2020,1),
                               (7,7,NULL,'show','Example',2020,NULL);
      CREATE TABLE library_works AS SELECT 5 work_id, 1 library_id, 1 copies, 1 reachable;
    `);
    const entries = new Map([["shows/a.mp4", ["Example", 1, 1]]]);
    verify(db, entries);
    db.exec(`UPDATE locations SET unreadable='["Season 01"]'`);
    assert.throws(() => verify(db, entries), /unreadable folders/);
    db.exec("UPDATE locations SET unreadable='[]'");
    assert.throws(() => verify(db, new Map([["shows/a.mp4", ["Example", 2, 1]]])), /a.mp4/);
    db.exec("INSERT INTO copy_parts VALUES(3,4)");
    assert.throws(() => verify(db, entries), /a.mp4/);
    db.exec("UPDATE library_works SET reachable=0");
    assert.throws(() => verify(db, entries), /Missing or unreachable/);
  } finally {
    db.close();
  }
});

test("a probe version alone cannot stand in for playable stream details", () => {
  const db = new DatabaseSync(":memory:");
  try {
    db.exec(`
      CREATE TABLE files AS SELECT 1 id, 4 probe_version, NULL probe_error, '{}' probe,
        'h264' video_codec, 320 width, 180 height, 3000 duration;
      CREATE TABLE file_tracks AS SELECT 1 file_id, 'audio' kind, 'aac' codec, 2 channels;
      CREATE TABLE copy_parts AS SELECT 1 file_id, 2 copy_id;
      CREATE TABLE copies AS SELECT 2 id, 3000 duration;`);
    verifyProbes(db, 1);
    for (const statement of [
      "UPDATE files SET probe_error='rejected', probe=NULL",
      "UPDATE files SET width=0",
      "UPDATE copies SET duration=NULL",
      "UPDATE file_tracks SET channels=1",
      "DELETE FROM file_tracks",
      "INSERT INTO file_tracks SELECT * FROM file_tracks",
    ]) {
      db.exec("SAVEPOINT bad");
      db.exec(statement);
      assert.throws(() => verifyProbes(db, 1), assert.AssertionError, statement);
      db.exec("ROLLBACK TO bad; RELEASE bad");
    }
  } finally {
    db.close();
  }
});
