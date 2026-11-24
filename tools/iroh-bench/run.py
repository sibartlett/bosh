#!/usr/bin/env python3
"""Runs iroh-bench across the test machines from this computer.

Machines are listed in hosts.json beside this file (not committed; see
hosts.example.json). A host may name a `sidecar` process, such as
`tailscaled` for a path over a tailnet, whose CPU is recorded with each
result as well (over the whole fetch, so best read for bulk runs). A host
with `"bind": true` serves and fetches on its `bench_ip` only: iroh moves
to the fastest of the addresses it's bound to, so a run over one path (a
tailnet) needs both ends held to it. Each needs the bench SSH key and a user that can run
programs in its home folder; nothing here needs root.

    run.py deploy [host...]          copy the right binary to each host
    run.py suite SERVER CLIENT       the standard set, both transports
    run.py one SERVER CLIENT -- ARGS a single fetch, ARGS as for `iroh-bench fetch`

Results are appended to bench-results/raw/<date>.jsonl at the repository root,
one JSON object per line, each with the server, client and their temperatures
where the machine reports them.
"""

import argparse
import datetime
import json
import os
import shlex
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
KEY = os.path.expanduser("~/.ssh/newserver_bench_ed25519")
BIN = {
    "x86_64": ROOT / "target/x86_64-unknown-linux-musl/release/iroh-bench",
    "aarch64": ROOT / "target/aarch64-unknown-linux-musl/release/iroh-bench",
}
SSH_OPTS = ["-i", KEY, "-o", "IdentitiesOnly=yes", "-o", "BatchMode=yes", "-o", "ConnectTimeout=10"]


def hosts():
    hs = json.loads((HERE / "hosts.json").read_text())
    for name, h in hs.items():
        if h.get("bind") and "bench_ip" not in h:
            raise SystemExit(f"hosts.json: {name} has \"bind\" but no bench_ip to bind to")
    return hs


def ssh(h, cmd, check=True, capture=True, stderr=False):
    port = ["-p", str(h["port"])] if "port" in h else []
    r = subprocess.run(["ssh", *SSH_OPTS, *port, h["ssh"], cmd], capture_output=capture, text=True)
    if check and r.returncode != 0:
        raise SystemExit(f"{h['ssh']}: `{cmd}` failed:\n{r.stderr}")
    return (r.stdout, r.stderr) if stderr else r.stdout


def deploy(names):
    hs = hosts()
    for name in names or hs:
        h = hs[name]
        port = ["-P", str(h["port"])] if "port" in h else []
        subprocess.run(["scp", "-O", *SSH_OPTS, *port, str(BIN[h["arch"]]), f"{h['ssh']}:iroh-bench.new"], check=True)
        ssh(h, "mv iroh-bench.new iroh-bench && chmod +x iroh-bench && ./iroh-bench --help >/dev/null")
        print(f"deployed to {name}")


def temperature(h):
    if not h.get("pi"):
        return None
    out = ssh(h, "vcgencmd measure_temp; vcgencmd get_throttled", check=False)
    return out.strip().replace("\n", " ")


def start_server(h, serve_args):
    if h.get("bind") and "--bind" not in serve_args:
        serve_args = f"--bind {h['bench_ip']} {serve_args}"
    ssh(h, "pkill -f '[.]/iroh-bench serve' || true", check=False)
    cmd = f"nohup ./iroh-bench serve {serve_args} > serve.json 2> serve.err < /dev/null & echo started"
    ssh(h, "rm -f serve.json")
    ssh(h, cmd)
    for _ in range(50):
        out = ssh(h, "cat serve.json 2>/dev/null", check=False).strip()
        if out:
            return json.loads(out.splitlines()[0])
        time.sleep(0.3)
    raise SystemExit(f"server on {h['ssh']} did not start:\n" + ssh(h, "cat serve.err", check=False))


def stop_server(h):
    ssh(h, "pkill -f '[.]/iroh-bench serve' || true", check=False)


# CPU time of a process beside the measurement, such as tailscaled, which
# encrypts a tailnet's packets: clock ticks (user + system) per process of
# that name, by pid. /proc is readable without root, and the Synology has
# neither pgrep nor getconf; Linux reports these ticks at 100 a second
# (USER_HZ) whatever the kernel's own rate. A name is matched as /proc
# shows it, cut to 15 characters.
TICKS_PER_SEC = 100


def sidecar_ticks(h, name):
    cmd = (f"for p in /proc/[0-9]*; do [ \"$(cat $p/comm 2>/dev/null)\" = {shlex.quote(name[:15])} ] "
           "&& echo ${p#/proc/} $(cut -d' ' -f14,15 $p/stat 2>/dev/null); done; true")
    port = ["-p", str(h["port"])] if "port" in h else []
    r = subprocess.run(["ssh", *SSH_OPTS, *port, h["ssh"], cmd], capture_output=True, text=True)
    if r.returncode != 0:
        print(f"  couldn't sample {name} on {h['ssh']}: its CPU isn't recorded", file=sys.stderr)
        return {}
    ticks = {}
    for line in r.stdout.splitlines():
        parts = line.split()
        if len(parts) == 3 and all(x.isdigit() for x in parts):
            ticks[parts[0]] = int(parts[1]) + int(parts[2])
    if not ticks:
        print(f"  no {name} running on {h['ssh']}: its CPU isn't recorded", file=sys.stderr)
    return ticks


def sidecar_share(before, after, secs):
    """CPU share over `secs` of the processes running at both samples; None
    if none was (a restart in between)."""
    both = before.keys() & after.keys()
    if not both:
        return None
    return round(sum(after[p] - before[p] for p in both) / TICKS_PER_SEC / secs * 100, 1)


def results_file():
    d = ROOT / "bench-results/raw"
    d.mkdir(parents=True, exist_ok=True)
    return d / f"{datetime.date.today()}.jsonl"


def fetch(server_name, client_name, info, fetch_args, label, extra=()):
    hs = hosts()
    s, c = hs[server_name], hs[client_name]
    ip = s.get("bench_ip", s["ip"])
    transport = fetch_args[fetch_args.index("--transport") + 1]
    target = []
    if transport == "iroh":
        target = ["--id", info["id"]]
        if info.get("relay"):
            target += ["--remote-relay", info["relay"]]
        if "--relay-only" not in fetch_args and "--relay-only" not in extra:
            target += ["--addr", f"{ip}:7700"]
    else:
        target = ["--addr", f"{ip}:7701"]
    if c.get("bind") and "--bind" not in fetch_args and "--bind" not in extra:
        target += ["--bind", c["bench_ip"]]
    args = fetch_args[:]
    mode_at = next(i for i, a in enumerate(args) if a in ("bulk", "ramp", "setup"))
    args[mode_at:mode_at] = target + ["--label", label, *extra]
    before = {"server": temperature(s), "client": temperature(c)}
    sidecar = s.get("sidecar")
    ticks = {k: sidecar_ticks(h, h["sidecar"]) for k, h in (("server", s), ("client", c)) if h.get("sidecar")}
    started = time.monotonic()
    out, err = ssh(c, "./iroh-bench fetch " + " ".join(shlex.quote(a) for a in args), check=False, stderr=True)
    wall = time.monotonic() - started
    sidecar_pct = {}
    for k, t0 in ticks.items():
        h = s if k == "server" else c
        # Over the whole fetch, SSH and setup included, so a little low.
        share = sidecar_share(t0, sidecar_ticks(h, h["sidecar"]), wall)
        if share is not None:
            sidecar_pct[k] = share
    after = {"server": temperature(s), "client": temperature(c)}
    lines = []
    with results_file().open("a") as f:
        for line in out.splitlines():
            if not line.startswith("{"):
                continue
            rec = json.loads(line)
            rec.update(server=server_name, client=client_name, temp_before=before, temp_after=after,
                       at=datetime.datetime.now().isoformat(timespec="seconds"))
            # One figure for the whole fetch, so only on the records that
            # stand for all of it, not on each step of a ramp.
            if sidecar_pct and rec["kind"] in ("bulk", "ramp_result"):
                rec.update(sidecar=sidecar or c.get("sidecar"), sidecar_cpu_pct_whole_fetch=sidecar_pct,
                           fetch_secs=round(wall, 1))
            f.write(json.dumps(rec) + "\n")
            lines.append(rec)
            show(rec)
    if not lines:
        print(f"  no results for {' '.join(args)}; client said:\n{out}{err}", file=sys.stderr)
    return lines


def show(r):
    k = r["kind"]
    tag = f"{r['transport']:4} {r.get('path','')}"
    if r.get("connections", 1) > 1:
        tag += f" x{r['connections']} ({r.get('direct_connections', '?')} direct)"
    if r.get("cipher_used"):
        tag += f" {r['cipher_used']}"
    if k == "bulk":
        side = r.get("sidecar_cpu_pct_whole_fetch", {})
        extra = f"  +{r['sidecar']} server {side['server']:.0f}%" if "server" in side else ""
        print(f"  bulk  {tag:20} {r['streams']} streams  {r['mbps']:7.0f} Mbps  server {r['server_cpu_pct']:5.0f}%  client {r['client_cpu_pct']:5.0f}%{extra}")
    elif k == "ramp":
        ok = "ok   " if r["ok"] else "STALL"
        print(f"  ramp  {tag:20} {r['rate_mbps']:.0f} Mbps x {r['players']:2}  {ok}  {r['mbps']:7.0f} Mbps  server {r['server_cpu_pct']:5.0f}%")
    elif k == "ramp_result":
        print(f"  => {r['transport']} carries {r['most_players']} players at {r['rate_mbps']:.0f} Mbps")
    elif k == "setup":
        d = r.get("direct_after_ms")
        print(f"  setup {tag:20} first byte {r['first_byte_ms']:7.1f} ms" + (f"  direct after {d:.0f} ms" if d else ""))


SUITE = [
    ["--transport", "iroh", "setup", "--count", "5"],
    ["--transport", "tls", "setup", "--count", "5"],
    ["--transport", "tls", "bulk", "--streams", "1", "--secs", "10"],
    ["--transport", "iroh", "bulk", "--streams", "1", "--secs", "10"],
    ["--transport", "tls", "bulk", "--streams", "4", "--secs", "10"],
    ["--transport", "iroh", "bulk", "--streams", "4", "--secs", "10"],
    ["--transport", "tls", "ramp", "--rate-mbps", "80", "--steps", "1,2,3,4,6,8,10", "--step-secs", "30"],
    ["--transport", "iroh", "ramp", "--rate-mbps", "80", "--steps", "1,2,3,4,6,8,10", "--step-secs", "30"],
    ["--transport", "tls", "ramp", "--rate-mbps", "20", "--steps", "1,2,4,8,12,16,24,32,40", "--step-secs", "30"],
    ["--transport", "iroh", "ramp", "--rate-mbps", "20", "--steps", "1,2,4,8,12,16,24,32,40", "--step-secs", "30"],
]


def main():
    p = argparse.ArgumentParser()
    sub = p.add_subparsers(dest="cmd", required=True)
    d = sub.add_parser("deploy")
    d.add_argument("hosts", nargs="*")
    for name in ("suite", "one"):
        q = sub.add_parser(name)
        q.add_argument("server")
        q.add_argument("client")
        q.add_argument("--serve-args", default="", help="extra arguments for `serve`")
        q.add_argument("--label", default="")
        q.add_argument("--fetch-args", default="", help="extra arguments for every `fetch`")
    # The fetch arguments after `--` are split off by hand: argparse's own
    # handling of `--` and REMAINDER differs between Python versions.
    argv = sys.argv[1:]
    cut = argv.index("--") if "--" in argv else len(argv)
    a = p.parse_args(argv[:cut])
    a.rest = argv[cut + 1:]
    if a.cmd == "one" and "--transport" not in a.rest:
        p.error("one: give the fetch arguments after --, starting with --transport")
    if a.cmd == "deploy":
        return deploy(a.hosts)
    hs = hosts()
    s = hs[a.server]
    label = a.label or f"{a.server}<-{a.client}"
    info = start_server(s, a.serve_args)
    print(f"server {a.server}: id {info['id'][:10]}…, {info['cpus']} cpus, iroh at {info['iroh_addrs']}")
    try:
        runs = SUITE if a.cmd == "suite" else [a.rest]
        for args in runs:
            fetch(a.server, a.client, info, args, label, shlex.split(a.fetch_args))
    finally:
        stop_server(s)


if __name__ == "__main__":
    main()
