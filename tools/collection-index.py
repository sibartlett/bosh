"""Measure #483's covering index on a copy of the collection benchmark's database."""

import json
from pathlib import Path
import shutil
import sqlite3
import sys
import tempfile
from time import perf_counter_ns


def measure(db, sql, params=()):
    start = perf_counter_ns()
    rows = db.execute(sql, params).fetchall()
    db.commit()
    return (perf_counter_ns() - start) // 1000, rows


def run(db):
    db.execute("PRAGMA journal_mode=WAL")
    db.execute("PRAGMA synchronous=NORMAL")
    library = db.execute("SELECT hex(id) FROM libraries WHERE name='Films'").fetchone()[0]
    # Use the compiled rule's SQL, including the checks on shared files.
    queries = (json.loads(p.read_text())["query"] for p in Path(".sqlx").glob("query-*.json"))
    (sql,) = (q for q in queries if "f.width >= 3200" in q)
    forced = sql.replace("JOIN files f ON f.id", "JOIN files f INDEXED BY resolution ON f.id", 1)
    assert forced != sql
    limits = json.dumps([dict(age=12, unrated=0, only=0, shown=[], hidden=[], libraries=None)])
    answers = {}
    results = {"sqlite": sqlite3.sqlite_version}
    for mode in ["baseline", "new", "analyzed", "forced"]:
        if mode == "new":
            pages = db.execute("PRAGMA page_count").fetchone()[0]
            results["build_us"], _ = measure(db, """CREATE INDEX resolution
                ON files(id, location_id, width, height, dynamic_range)""")
            results["bytes"] = (db.execute("PRAGMA page_count").fetchone()[0] - pages) * db.execute(
                "PRAGMA page_size").fetchone()[0]
        if mode == "analyzed":
            db.execute("ANALYZE resolution")
        query = forced if mode == "forced" else sql
        case = results[mode] = {}
        for viewer, rules in [("all", None), ("limited", limits)]:
            params = ("movie", '["4k"]', json.dumps([library]), rules)
            plan = db.execute("EXPLAIN QUERY PLAN " + query, params).fetchall()
            case[viewer] = {"files": [row[3] for row in plan if "SEARCH f " in row[3]], "us": []}
            for _ in range(6):
                us, rows = measure(db, query, params)
                found = sorted(rows)
                assert found == answers.setdefault(viewer, found)
                case[viewer]["us"].append(us)
            case[viewer]["works"] = len(rows)
        if mode in ("baseline", "analyzed"):
            # Two passes restore the original width. Each commits like a batch of probes.
            case["write_us"] = [
                measure(db, "UPDATE files SET width=5760-width WHERE rowid BETWEEN 1 AND 1000")[0]
                for _ in range(6)
            ]
    return results


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory:
        path = shutil.copyfile(sys.argv[1], Path(directory) / "index.db")
        db = sqlite3.connect(path)
        try:
            print(json.dumps(run(db), indent=2))
        finally:
            db.close()
