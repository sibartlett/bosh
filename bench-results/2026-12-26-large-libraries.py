"""Compare the catalog reads in 2464bd4f7 and this checkout. Run from the repository root."""

import json
import sqlite3
import subprocess
from functools import cache
from pathlib import Path
from random import Random
from statistics import median
from time import process_time

db = sqlite3.connect(":memory:")
for migration in sorted(Path("crates/db/migrations").glob("*.sql")):
    db.executescript(migration.read_text())

rng = Random(4)
library, other, profile = (rng.randbytes(16) for _ in range(3))
for position, key in enumerate([library, other]):
    db.execute("""INSERT INTO libraries(id, name, kind, position, language, country, created, seq)
                  VALUES (?, ?, 'shows', ?, 'en', 'US', 0, 0)""", (key, str(position), position))


def add(n, kind, number, parent=None, show=None):
    work = rng.randbytes(16)
    root = show or work
    age = 18 if n % 5 == 0 else 10
    date = "2024-01-01" if kind == "episode" else None
    db.execute("""INSERT INTO works(id,kind,parent_id,root_id,language,title,sort_title,"index",origin,seq,min_age,date)
                  VALUES (?,?,?,?,'en',?,?,?,'provider',0,?,?)""",
               (work, kind, parent, root, str(number), str(number), number, age, date))
    for key in ([library, other] if n % 3 == 0 else [library]):
        reachable = key == other or n % 7 != 0
        db.execute("""INSERT INTO library_works(library_id,work_id,parent_id,root_id,kind,copies,reachable)
                      VALUES (?,?,?,?,?,1,?)""", (key, work, parent, root, kind, reachable))
        if kind == "episode":
            db.execute("INSERT INTO copies(id,work_id,added,origin,seq) VALUES (?,?,0,'scanned',0)",
                       (rng.randbytes(16), work))
    if kind == "episode" and number % 6 == 0:
        db.execute("INSERT INTO work_tags(work_id,kind,value) VALUES (?,'label','Hidden')", (work,))
    if kind == "episode" and number % 4 == 0:
        db.execute("INSERT INTO work_states(profile_id,work_id,watched,seq) VALUES (?,?,1,0)", (profile, work))
    return work


long_show = 499
shows = []
for n in range(1, 501):
    show = add(n, "show", n)
    shows.append(show)
    seasons, episodes = (50, 20) if n == long_show else (4, 12)
    for s in range(1, seasons + 1):
        season = add(n, "season", s, show, show)
        for e in range(1, episodes + 1):
            add(n, "episode", e, season, show)
db.commit()


@cache
def queries_for(file, function):
    path = f"crates/catalog/src/{file}.rs"
    base = subprocess.check_output(["git", "show", "2464bd4f7:" + path], text=True)
    # The first raw string in each method is its SQLx query.
    return [source.split(f"fn {function}(", 1)[1].split('r#"', 1)[1].split('"#', 1)[0]
            for source in (base, Path(path).read_text())]


def compare(file, function, args):
    queries = queries_for(file, function)
    expected = db.execute(queries[0], args).fetchall()
    actual = db.execute(queries[1], args).fetchall()
    if actual != expected:
        raise AssertionError(function)
    samples = [[], []]
    for run in range(7):
        for i in (run % 2, 1 - run % 2):
            start = process_time()
            rows = db.execute(queries[i], args).fetchall()
            samples[i].append((process_time() - start) * 1000)
            if rows != expected:
                raise AssertionError(function)
    print(function, len(expected), *[round(median(t), 3) for t in samples], flush=True)


today = "2026-11-18"
allowed = [library.hex()]
limits = [dict(age=13, hidden=["Hidden"], shown=[], only=0, unrated=0, libraries=allowed)]
print("SQLite", sqlite3.sqlite_version, "query / rows / before CPU ms / after CPU ms")
for stats in (False, True):
    if stats:
        db.executescript("PRAGMA analysis_limit=1000; PRAGMA optimize=0x10002;")
    for libs, rules in [(None, None), (json.dumps(allowed), json.dumps(limits))]:
        print("Statistics", stats, "restricted", bool(rules))
        compare("filtered", "library_keys", (library, libs, rules, 1, None, None, None, today, None, "[]"))
        if rules:
            visible = [s.hex() for i, s in enumerate(shows, 1) if i % 5]
            for size in (1, 60):
                compare("browse", "shows_as_seen", (json.dumps(visible[:size]), libs, rules, "[]"))
        for key in (shows[0], shows[long_show - 1]):
            compare("show_pages", "show_seasons", (key, libs, profile, today, rules, "[]"))
