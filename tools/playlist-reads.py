"""Measure playlist listing with the release API integration test binary."""

import json
import math
import os
import sqlite3
import sys
import tempfile
from pathlib import Path
from statistics import median


def run(binary, folder, step, who=1, runs=0):
    env = dict(os.environ, BOSH_PLAYLIST_DIR=folder, BOSH_PLAYLIST_RUNS=str(runs), BOSH_PLAYLIST_WHO=str(who))
    args = [binary, "--ignored", "--exact", "bench::playlist_reads::" + step, "--nocapture"]
    with tempfile.TemporaryFile(mode="w+") as output:
        pid = os.posix_spawn(binary, args, env, file_actions=[(os.POSIX_SPAWN_DUP2, output.fileno(), 1)])
        _, status, usage = os.wait4(pid, 0)
        output.seek(0)
        log = output.read()
    if status or "1 passed" not in log:
        raise SystemExit(f"{step} failed\n{log}")
    if step == "seed":
        return
    data = json.loads(log.split("result=")[1].splitlines()[0])
    if runs:
        times = sorted(data["us"])
        data.update(
            median_ms=median(times) / 1000,
            p95_ms=times[math.ceil(0.95 * runs) - 1] / 1000,
            cpu_ms=round(1000 * (usage.ru_utime + usage.ru_stime) / (runs + 1), 3),
            peak_mib=round(usage.ru_maxrss / (1024**2 if sys.platform == "darwin" else 1024), 2),
        )
    return data


def main(binary):
    cases = [
        ("one-manual", "title = 'List 1'", 1),
        ("one-smart", "title = 'List 19'", 1),
        ("manual", "rule IS NULL", 270),
        ("smart", "rule IS NOT NULL", 30),
        ("mixed", "1", 300),
    ]
    with tempfile.TemporaryDirectory() as folder:
        run(binary, folder, "seed")
        for name, condition, lists in cases:
            for who, profile in [(1, "Sam"), (2, "Kim")]:
                # The same playlist IDs and entries under each set of limits.
                # Another profile owns the lists outside this case.
                db = sqlite3.connect(Path(folder) / "bosh.db")
                with db:
                    db.execute(f"""UPDATE playlists SET profile_id = (SELECT id FROM profiles
                                   WHERE name = CASE WHEN {condition} THEN ? ELSE 'Alex' END)""", (profile,))
                db.close()
                traced = run(binary, folder, "measure", who)
                timed = run(binary, folder, "measure", who, 100 if lists == 1 else 25)
                if traced["queries"] == 0 or traced["sha256"] != timed["sha256"] or timed["lists"] != lists:
                    raise SystemExit(f"Inconsistent results for {name} {profile}")
                timed.update(case=name, restricted=who == 2, queries=traced["queries"])
                print(json.dumps(timed), flush=True)


if __name__ == "__main__":
    if sys.platform not in ("darwin", "linux") or len(sys.argv) != 2:
        raise SystemExit("Run on macOS or Linux with the path to the API test executable.")
    main(sys.argv[1])
