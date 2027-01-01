"""Run the catalog benchmark or compare two runs. See bench-results/README.md."""

import argparse
import json
import os
import platform
import re
import subprocess
import sys
import tempfile
from math import ceil
from pathlib import Path
from statistics import median


def build():
    command = ["cargo", "test", "--locked", "--release", "-p", "catalog", "--test", "it",
               "--no-run", "--message-format=json-render-diagnostics"]
    output = subprocess.check_output(command, text=True, env=dict(os.environ, SQLX_OFFLINE="true"))
    return next(event["executable"] for event in map(json.loads, output.splitlines())
                if event.get("executable") and event["target"]["name"] == "it")


def step(binary, folder, titles, name):
    env = dict(os.environ, BOSH_BENCH_DIR=folder, BOSH_BENCH_TITLES=str(titles), BOSH_BENCH_STEP=name)
    args = [binary, "--ignored", "--exact", "library_bench::measure", "--nocapture"]
    with tempfile.TemporaryFile(mode="w+") as output:
        pid = os.posix_spawn(binary, args, env, file_actions=[(os.POSIX_SPAWN_DUP2, output.fileno(), 1)])
        # On macOS wait4 isolates this child from the compiler and fixture writer.
        # On Linux ru_maxrss can include the parent's memory from before exec.
        _, status, usage = os.wait4(pid, 0)
        output.seek(0)
        log = output.read()
    if status:
        raise SystemExit(f"{titles} {name} failed (status {os.waitstatus_to_exitcode(status)})\n{log}")
    if name in ("seed", "keep"):
        return
    # With one test thread, libtest prefixes the line with the test name.
    _, marker, data = log.partition("samples=")
    if not marker:
        raise SystemExit(f"No samples for {titles} {name}\n{log}")
    samples = json.loads(data.split("\n", 1)[0])
    if sys.platform == "linux":
        peak_line = re.search(r"^VmHWM:[ \t]+([0-9]+) kB$", log, re.MULTILINE)
        if not peak_line:
            raise SystemExit(f"No valid VmHWM from /proc/self/status for {titles} {name}")
        peak = int(peak_line[1]) / 1024
    else:
        peak = usage.ru_maxrss / 1024 ** 2
    metrics = {"peak_MiB": [round(peak, 2)]}
    for call in samples[0]:
        # Refresh times each change and upkeep pass once, the reads six times.
        calls = [sample[call] for sample in samples if call in sample]
        if len(calls) != len(samples) and not (name == "refresh" and len(calls) == 1):
            raise SystemExit(f"Missing samples for {titles} {name} {call}")
        for clock in ("cpu", "wall"):
            metrics[f"{call}_{clock}_ms"] = [entry[clock + "_us"] / 1000 for entry in calls]
    return metrics


def first_load(binary, folder, titles, profile):
    # Each reader opens new connections and starts with no cached order.
    # Its first next/back/jump are already warm, after the first page.
    metrics = {}
    for _ in range(20):
        for name, values in step(binary, folder, titles, profile).items():
            if len(values) == 1:
                metrics.setdefault(name, []).append(values[0])
            else:
                if name.startswith(("pair_", "first_")):
                    metrics.setdefault("cold_" + name, []).append(values[0])
                    values = values[1:]
                metrics.setdefault("warm_" + name, []).extend(values)
    return metrics


def run(workload):
    if sys.platform not in ("linux", "darwin"):
        raise SystemExit("Run on Linux or macOS for process CPU time and peak RSS.")
    revision = subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip()
    inputs = ["crates", "Cargo.*", ".cargo", "rust-toolchain.toml", ".sqlx", __file__]
    if subprocess.check_output(["git", "status", "--porcelain", "--", *inputs]):
        revision += "-dirty"
    binary = build()
    cases = {}
    for titles in (1000, 10000, 50000):
        if workload in ("filtered-v1", "writes-v1"):
            for mode in (("all", "started") if workload == "writes-v1" else ("serial", "overlap")):
                with tempfile.TemporaryDirectory() as folder:
                    case = f"{titles}/{mode}"
                    print(case, file=sys.stderr, flush=True)
                    step(binary, folder, titles, "seed")
                    step(binary, folder, titles, "keep")
                    cases[case] = step(binary, folder, titles, mode)
            continue
        with tempfile.TemporaryDirectory() as folder:
            if workload == "refresh-v2":
                print(f"{titles}/refresh", file=sys.stderr, flush=True)
                step(binary, folder, titles, "seed")
                cases[str(titles)] = step(binary, folder, titles, "refresh")
                continue
            for states, setup in (("missing", "seed"), ("populated", "keep")):
                step(binary, folder, titles, setup)
                for profile in ("unrestricted", "restricted"):
                    case = f"{titles}/{profile}/{states}"
                    print(case, file=sys.stderr, flush=True)
                    read = first_load if workload == "first-load-v1" else step
                    cases[case] = read(binary, folder, titles, profile)
    print(json.dumps({"revision": revision, "workload": workload, "system": platform.system(),
                      "arch": platform.machine(), "cases": cases}, indent=2))


def compare(before, after, combined):
    if combined:
        if (before["workload"], after["workload"]) != ("library-v1", "library-v2"):
            raise SystemExit("--combined compares library-v1 with library-v2")
        # v1 timed the two reads separately and summed each pair. Only
        # the sum has a counterpart in v2, which times a single call.
        for metrics in before["cases"].values():
            for call in ("grid", "counts"):
                for clock in ("cpu", "wall"):
                    del metrics[f"{call}_{clock}_ms"]
    elif before["workload"] != after["workload"]:
        raise SystemExit("Different workload")
    for key in ("system", "arch"):
        if before[key] != after[key]:
            raise SystemExit(f"Different {key}")
    a, b = before["cases"], after["cases"]
    if not a or a.keys() != b.keys():
        raise SystemExit("Missing or different cases")
    print(f"{before['revision']} -> {after['revision']}")
    print("case metric sample before after change")
    for case in a:
        if not a[case] or a[case].keys() != b[case].keys():
            raise SystemExit(f"Different metrics for {case}")
        for metric, old in a[case].items():
            new = b[case][metric]
            if not old or len(old) != len(new):
                raise SystemExit(f"Missing or different sample counts for {case} {metric}")
            if before["workload"] == "first-load-v1":
                rank = ceil(0.95 * len(old)) - 1
                rows = [("median", median(old), median(new)), ("p95", sorted(old)[rank], sorted(new)[rank])]
            elif before["workload"].startswith("scan-memory-v1-") and case == "memory":
                rows = [("first", old[0], new[0]), ("last", old[-1], new[-1])]
            elif before["workload"].startswith(("scan-v1-", "scan-memory-v1-")) and len(old) > 1:
                rows = [("median", median(old), median(new))]
            elif len(old) == 1:
                rows = [("single", old[0], new[0])]
            else:
                rows = [("first", old[0], new[0]), ("warm", median(old[1:]), median(new[1:]))]
            for phase, x, y in rows:
                change = f"{(y / x - 1):+.1%}" if x else "n/a"
                print(case, metric, phase, x, y, change)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    runner = commands.add_parser("run")
    runner.set_defaults(workload="library-v2")
    modes = runner.add_mutually_exclusive_group()
    modes.add_argument("--first-load", dest="workload", action="store_const", const="first-load-v1",
                       help="repeat the library workload with 20 fresh readers per case")
    modes.add_argument("--filtered", dest="workload", action="store_const", const="filtered-v1",
                       help="filtered pages, overlapping reads and unrelated writes")
    modes.add_argument("--writes", dest="workload", action="store_const", const="writes-v1",
                       help="pages across session updates and scans")
    modes.add_argument("--refresh", dest="workload", action="store_const", const="refresh-v2",
                       help="watch reads and upkeep after changes")
    diff = commands.add_parser("compare")
    diff.add_argument("--combined", action="store_true", help="compare the v1 pair with the v2 combined call")
    diff.add_argument("before", type=Path)
    diff.add_argument("after", type=Path)
    args = parser.parse_args()
    if args.command == "run":
        run(args.workload)
    else:
        compare(json.loads(args.before.read_text()), json.loads(args.after.read_text()), args.combined)
