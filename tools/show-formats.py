"""Compare the show query with and without precomputed audio on the details fixture."""

import json
from pathlib import Path
import sqlite3
import subprocess
import sys
from time import process_time_ns


def query(source):
    return source.split("pub async fn show_formats(", 1)[1].split('r#"', 1)[1].split('"#', 1)[0]


def run(db):
    source = Path("crates/catalog/src/played.rs")
    before = query(subprocess.check_output(["git", "show", f"7afc6ea38:{source.as_posix()}"], text=True))
    after = query(source.read_text())
    # Materialize exactly the old projection for each file, including its other tracks' original marks.
    seen, rest = before.split("), audio AS (")
    audio, result = rest.split(")\n               SELECT f.width")
    project = audio.split("seen.added")[0] + "f.id FROM files f, " + audio.split("f.id = seen.id,")[1]
    stored = seen + """), audio AS (
        SELECT a.stream, a.file_marks, seen.added FROM seen JOIN summary a ON a.file_id = seen.id
        ) SELECT f.width""" + result
    show, count = db.execute("""SELECT root_id, count(*) FROM works WHERE kind='episode'
        GROUP BY root_id ORDER BY count(*) DESC LIMIT 1""").fetchone()
    assert count == 1000
    limits = json.dumps([dict(age=12, unrated=0, only=0, shown=[], hidden=[], libraries=None)])
    results = {"sqlite": sqlite3.sqlite_version}
    pages = db.execute("PRAGMA page_count").fetchone()[0]
    start = process_time_ns()
    db.execute("CREATE TABLE summary(stream TEXT, file_marks INTEGER, file_id BLOB)")
    db.execute("INSERT INTO summary " + project)
    db.execute("CREATE INDEX by_file ON summary(file_id)")
    results["build_us"] = (process_time_ns() - start) // 1000
    results["bytes"] = (db.execute("PRAGMA page_count").fetchone()[0] - pages) * db.execute(
        "PRAGMA page_size").fetchone()[0]
    results["files"], results["probe_bytes"] = db.execute(
        "SELECT count(*), sum(length(probe)) FROM files WHERE probe IS NOT NULL").fetchone()
    for case in ["repeated", "unique"]:
        queries = {"before": before, "after": after}
        if case == "repeated":
            queries["stored"] = stored
        else:
            # Defeat grouping by giving each audio stream a file-specific title.
            db.execute("UPDATE files SET probe=json_set(probe, " + ", ".join(
                f"'$.streams[{i}].title', path" for i in range(1, 5)) + ") WHERE probe IS NOT NULL")
        for viewer, rules in [("all", None), ("limited", limits)]:
            params = (show, None, rules)
            samples = results[f"{case}_{viewer}_us"] = {k: [] for k in queries}
            expected = db.execute(before, params).fetchall()
            for i in range(10):
                for name in (reversed(queries) if i % 2 else queries):
                    start = process_time_ns()
                    rows = db.execute(queries[name], params).fetchall()
                    elapsed = (process_time_ns() - start) // 1000
                    assert rows == expected
                    if i:
                        samples[name].append(elapsed)
    return results


if __name__ == "__main__":
    with sqlite3.connect(":memory:") as db:
        with sqlite3.connect(Path(sys.argv[1]).resolve().as_uri() + "?mode=ro", uri=True) as source:
            source.backup(db)
        print(json.dumps(run(db), indent=2))
