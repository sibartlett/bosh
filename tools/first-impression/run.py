#!/usr/bin/env python3
"""Times what shapes a new owner's first impression of Bosh on a real server.

Runs from a computer on the same network as the server, against Bosh's HTTP
API, with Python's standard library alone. It may also reach the server over
SSH, as a user without root, to read facts about it: its processor, memory,
load, disks and Bosh's package version. Settings come from config.json beside
this file (not committed; see config.example.json) or the environment; the
README beside this file lists them.

    run.py run [options]           measure, and write a dated results file
    run.py compare OLD.json NEW    compare two results files, measurement by measurement
    run.py cleanup                 remove test libraries an interrupted run left

Nothing is written to the server unless asked for, by these flags:

    --scan-test-library            adds a library of the folder named in the
                                   config, times its first scan, and removes
                                   it (an administrator's sign-in)
    --play-as-bench-user           plays titles as the bench user, who must be
                                   a member (never an administrator), so
                                   nobody else's watch history changes
    --watch-live-as-bench-user     watches Live TV channels as the bench user

Without them it only reads: Home, a library's home, a library page, a
title, search, the guide and the web client's files.

Results go to bench-results/<date>-first-impression-<label>.md and .json at
the repository root (or --out): the JSON holds every sample with the
conditions it was taken in, and is what `compare` reads.
"""

import argparse
import datetime
import http.client
import json
import os
import posixpath
import random
import re
import ssl
import statistics
import subprocess
import sys
import threading
import time
import uuid
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from urllib.parse import urlencode, urljoin, urlsplit

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
TEST_LIBRARY_PREFIX = "First impression test"
MIB = 1024 * 1024

# What a desktop browser plays, as the web client's profile.ts would say
# for Chrome: enough for a typical H.264 MP4 to play as it is.
BROWSER_PROFILE = {
    "containers": ["mp4", "m4v", "webm"],
    "video": [
        {"codec": "h264", "max_width": 3840, "max_height": 2160},
        {"codec": "hevc", "max_width": 3840, "max_height": 2160},
        {"codec": "vp9", "max_width": 3840, "max_height": 2160},
        {"codec": "av1", "max_width": 3840, "max_height": 2160},
    ],
    "hdr": [],
    "audio_decode": ["aac", "mp3", "opus", "flac", "vorbis"],
    "audio_passthrough": [],
    "audio_channels": 2,
    "subtitles": ["webvtt"],
    "audio_track_switching": False,
    "hls": {"segments": ["fmp4", "ts"], "variants": True},
    "seamless_switch": False,
    "part_lists": True,
    "screen": {"width": 1920, "height": 1080},
}
DIRECT_AUDIO = {"aac", "mp3", "opus", "flac", "vorbis"}

# The requests the web client makes to show Home to someone signed in, in
# the order it can make them (web/src/App.tsx, signin/session.ts,
# shell/Shell.tsx, home.tsx). Kept by hand: check it when those change.
HOME_API_STEPS = [
    ["/api/v1/auth/setup"],
    ["/api/v1/me"],
    ["/api/v1/server", "/api/v1/libraries", "/api/v1/home", "/api/v1/live/groups"],
]
BROWSER_CONNECTIONS = 6  # what a browser opens to one server over HTTP/1.1
KEEP_ALIVE_S = 4  # longest a connection is kept idle before it is opened afresh (adds a TCP handshake)


# ---------------------------------------------------------------- config


def load_config(path):
    cfg = {}
    if path.exists():
        cfg = json.loads(path.read_text())
    env = os.environ.get

    def put(section, key, value):
        if value:
            cfg.setdefault(section, {})[key] = value

    if env("BOSH_FI_SERVER"):
        cfg["server"] = env("BOSH_FI_SERVER")
    put("bench_user", "name", env("BOSH_FI_BENCH_NAME"))
    put("bench_user", "password", env("BOSH_FI_BENCH_PASSWORD"))
    put("admin", "name", env("BOSH_FI_ADMIN_NAME"))
    put("admin", "password", env("BOSH_FI_ADMIN_PASSWORD"))
    put("ssh", "target", env("BOSH_FI_SSH"))
    put("ssh", "key", env("BOSH_FI_SSH_KEY"))
    put("test_library", "folder", env("BOSH_FI_TEST_FOLDER"))
    if not cfg.get("server"):
        raise SystemExit(f"No server: set it in {path} or BOSH_FI_SERVER (see README.md)")
    return cfg


# ---------------------------------------------------------------- HTTP


class Answer:
    def __init__(self, status, headers, body, first_byte_ms, total_ms):
        self.status = status
        self.headers = headers
        self.body = body
        self.first_byte_ms = first_byte_ms  # the body's first byte, or the headers' for none
        self.total_ms = total_ms

    def json(self):
        return json.loads(self.body) if self.body else None

    def ok(self):
        return 200 <= self.status < 300


class Failed(Exception):
    pass


class Http:
    """One signed-in client: keeps its connections open between requests,
    one per thread, as a browser does."""

    def __init__(self, base, verify_tls=True, timeout=120):
        u = urlsplit(base)
        if u.scheme not in ("http", "https"):
            raise SystemExit(f"server must be http:// or https://, not {base!r}")
        self.scheme = u.scheme
        self.netloc = u.netloc
        self.host = u.hostname
        self.port = u.port or (443 if u.scheme == "https" else 80)
        self.prefix = u.path.rstrip("/")
        self.timeout = timeout
        self.context = None
        if u.scheme == "https":
            self.context = ssl.create_default_context()
            if not verify_tls:
                self.context.check_hostname = False
                self.context.verify_mode = ssl.CERT_NONE
        self.cookie = None
        self.local = threading.local()

    def _conn(self):
        c = getattr(self.local, "conn", None)
        # A connection idle a while may have been closed by the server or a
        # proxy in front of it; a change can't be sent again on a new one
        # (it may have been made), so start afresh, as a browser does after
        # a while away.
        if c is not None and time.monotonic() - getattr(self.local, "used", 0) > KEEP_ALIVE_S:
            self._drop()
            c = None
        if c is None:
            if self.scheme == "https":
                c = http.client.HTTPSConnection(self.host, self.port, timeout=self.timeout, context=self.context)
            else:
                c = http.client.HTTPConnection(self.host, self.port, timeout=self.timeout)
            self.local.conn = c
        self.local.used = time.monotonic()
        return c

    def _drop(self):
        c = getattr(self.local, "conn", None)
        if c is not None:
            c.close()
        self.local.conn = None

    def path_of(self, url):
        """A path on this server, from a path or an address the server gave."""
        if url.startswith(("http://", "https://")):
            u = urlsplit(url)
            if u.netloc != self.netloc:
                raise Failed("the server named another host for a stream")
            return u.path + (f"?{u.query}" if u.query else "")
        if not url.startswith("/"):
            url = "/" + url
        return url if url.startswith(self.prefix + "/") else self.prefix + url

    def request(self, method, url, body=None, headers=None, max_bytes=None, auth=True):
        """Sends a request; reads the whole answer, or its first `max_bytes`
        (then the connection is closed, as the stream may go on)."""
        path = self.path_of(url)
        h = {"Accept-Encoding": "identity"}
        if auth and self.cookie:
            h["Cookie"] = self.cookie
        if method not in ("GET", "HEAD"):
            h["X-Requested-With"] = "web"
        data = None
        if body is not None:
            data = json.dumps(body).encode()
            h["Content-Type"] = "application/json"
        h.update(headers or {})
        for attempt in (0, 1):
            conn = self._conn()
            started = time.perf_counter()
            try:
                conn.request(method, path, body=data, headers=h)
                r = conn.getresponse()
            except (http.client.RemoteDisconnected, BrokenPipeError, ConnectionResetError):
                # A kept connection the server closed while idle: a reading
                # request once more on a new one, timed afresh. A change isn't
                # sent twice, as the server may have made it.
                self._drop()
                if attempt or method not in ("GET", "HEAD"):
                    raise Failed(f"{method} {url.split('?')[0]}: the server closed the connection") from None
                continue
            except (OSError, http.client.HTTPException) as e:
                self._drop()
                raise Failed(f"{method} {url.split('?')[0]}: {e.__class__.__name__}") from e
            except BaseException:
                self._drop()  # ^C mid-request: the next request needs a clean connection
                raise
            try:
                # The headers can come before the file is read: time the
                # body's first byte, which can't.
                payload = r.read(1) if max_bytes != 0 else b""
                first = (time.perf_counter() - started) * 1000
                if payload:
                    payload += r.read() if max_bytes is None else r.read(max_bytes - 1)
                total = (time.perf_counter() - started) * 1000
            except (OSError, http.client.HTTPException) as e:
                # A connection left mid-answer can't take another request.
                self._drop()
                raise Failed(f"{method} {url.split('?')[0]}: {e.__class__.__name__} reading the answer") from e
            except BaseException:
                self._drop()
                raise
            if max_bytes is not None or r.getheader("connection", "").lower() == "close":
                self._drop()
            heads = {k.lower(): v for k, v in r.getheaders()}
            return Answer(r.status, heads, payload, first, total)
        raise Failed("unreachable")

    def get(self, url, **kw):
        return self.request("GET", url, **kw)

    def api(self, method, url, body=None, want=(200, 201, 202, 204)):
        a = self.request(method, url, body=body)
        if a.status not in want:
            raise Failed(f"{method} {url}: {a.status} {a.body[:300]!r}")
        return a

    def sign_in(self, creds, what):
        # A session, as the web client has: the routes timed take no token.
        if not creds.get("name") or not creds.get("password"):
            raise SystemExit(f"{what}: give a name and password (see README.md)")
        a = self.request(
            "POST", "/api/v1/auth/sign-in", body={"name": creds["name"], "password": creds["password"]}, auth=False
        )
        if a.status != 200:
            raise SystemExit(f"{what}: signing in failed ({a.status}); check the name and password")
        cookie = a.headers.get("set-cookie", "")
        m = re.search(r"bosh_session=([^;]+)", cookie)
        if not m:
            raise SystemExit(f"{what}: the server didn't give a session cookie")
        self.cookie = f"bosh_session={m.group(1)}"
        return a.json()

    def sign_out(self):
        if self.cookie:
            try:
                self.request("POST", "/api/v1/auth/sign-out")
            except (OSError, Failed):
                pass
            self.cookie = None


# ---------------------------------------------------------------- SSH


class Ssh:
    """Reads facts from the server over SSH, as a user without root. Every
    command is read-only, and a failure only leaves a fact out."""

    def __init__(self, cfg):
        self.cfg = cfg or {}
        self.target = self.cfg.get("target")
        self.disks = self.cfg.get("disks") or []

    def enabled(self):
        return bool(self.target)

    def options(self):
        # One connection kept open for the run: a new login can touch the
        # disks (on a Synology the system is on every disk), which would wake
        # them while waiting for them to sleep.
        opts = ["-o", "BatchMode=yes", "-o", "ConnectTimeout=10"]
        opts += ["-o", "ControlMaster=auto", "-o", "ControlPath=~/.ssh/bosh-fi-%C", "-o", "ControlPersist=15m"]
        if self.cfg.get("key"):
            opts = ["-i", os.path.expanduser(self.cfg["key"]), "-o", "IdentitiesOnly=yes", *opts]
        if self.cfg.get("port"):
            opts += ["-p", str(self.cfg["port"])]
        return opts

    def run(self, cmd, timeout=30):
        if not self.target:
            return None
        try:
            r = subprocess.run(
                ["ssh", *self.options(), self.target, cmd], capture_output=True, text=True, timeout=timeout, check=False
            )
        except (OSError, subprocess.TimeoutExpired):
            return None
        return r.stdout if r.returncode == 0 else None

    def close(self):
        if self.target:
            # Ends the kept connection: the same options name the same socket.
            subprocess.run(["ssh", *self.options(), "-O", "exit", self.target], capture_output=True, check=False)

    def facts(self):
        if not self.target:
            return {}
        script = "; ".join(
            [
                "echo '== cpu'; grep -m1 'model name' /proc/cpuinfo",
                "echo '== cores'; nproc 2>/dev/null || grep -c ^processor /proc/cpuinfo",
                "echo '== mem'; grep MemTotal /proc/meminfo",
                "echo '== kernel'; uname -sr",
                "echo '== dsm'; grep -E '^(productversion|buildnumber)=' /etc.defaults/VERSION 2>/dev/null",
                "echo '== os'; grep -E '^PRETTY_NAME=' /etc/os-release 2>/dev/null",
                "echo '== package'; grep -E '^version=' /var/packages/bosh/INFO 2>/dev/null",
                "echo '== gpu'; ls /dev/dri 2>/dev/null",
                "true",  # a fact missing (no /dev/dri) mustn't fail the rest
            ]
        )
        out = self.run(script)
        if out is None:
            return {"ssh": "failed"}
        parts = {}
        key = None
        for line in out.splitlines():
            if line.startswith("== "):
                key = line[3:]
                parts[key] = []
            elif key:
                parts[key].append(line.strip())
        val = lambda k: " ".join(parts.get(k, [])).strip() or None  # noqa: E731
        mem = re.search(r"(\d+)\s*kB", val("mem") or "")
        dsm = dict(re.findall(r'(\w+)="([^"]*)"', val("dsm") or ""))
        system = f"DSM {dsm['productversion']}-{dsm.get('buildnumber', '?')}" if dsm.get("productversion") else None
        facts = {
            "cpu": (val("cpu") or "").split(":", 1)[-1].strip() or None,
            "cores": val("cores"),
            "memory": f"{int(mem.group(1)) / 1024 / 1024:.1f} GiB" if mem else None,
            "kernel": val("kernel"),
            "system": system or (val("os") or "").replace("PRETTY_NAME=", "").strip('"') or None,
            "bosh_package": (val("package") or "").replace("version=", "").strip('"') or None,
            "render_devices": val("gpu"),
        }
        return {k: v for k, v in facts.items() if v}

    def load(self):
        out = self.run("cat /proc/loadavg")
        return out.split()[:3] if out else None

    def disk_counters(self):
        """Reads and writes so far on the media disks, from /proc/diskstats."""
        if not self.disks:
            return None
        out = self.run("cat /proc/diskstats")
        if out is None:
            return None
        total = 0
        seen = False
        for line in out.splitlines():
            f = line.split()
            if len(f) >= 11 and f[2] in self.disks:
                total += int(f[3]) + int(f[7])
                seen = True
        return total if seen else None

    def wait_for_disks_idle(self, idle_s, max_wait_s, log):
        """Waits until the media disks have neither read nor written for
        `idle_s` seconds (long enough for them to sleep, if they're set to),
        or `max_wait_s` has passed. Returns how long they were idle."""
        first = self.disk_counters()
        if first is None:
            return None
        log(f"  waiting for the disks to be idle {idle_s} s (at most {max_wait_s} s)")
        started = time.monotonic()
        last_change = started
        last = first
        while True:
            now = time.monotonic()
            if now - last_change >= idle_s or now - started >= max_wait_s:
                return round(now - last_change)
            time.sleep(min(30, max(1, idle_s / 10)))
            c = self.disk_counters()
            if c is None:
                return None
            if c != last:
                last = c
                last_change = time.monotonic()


# ---------------------------------------------------------------- results


class Results:
    def __init__(self, meta):
        self.meta = meta
        self.measurements = {}
        self.notes = []
        self.skipped = {}
        self.scrub = []  # addresses and names never written to the results

    def add(self, key, value_ms, **conditions):
        m = self.measurements.setdefault(key, {"samples": []})
        m["samples"].append({"ms": None if value_ms is None else round(value_ms, 1), **conditions})

    def describe(self, key, text):
        self.measurements.setdefault(key, {"samples": []})["about"] = text

    def skip(self, section, why):
        self.skipped[section] = why

    def note(self, text):
        for secret, instead in self.scrub:
            text = re.sub(rf"(?<![\w.-]){re.escape(secret)}(?![\w.-])", instead, text)
        self.notes.append(text)

    def summary(self, key):
        samples = self.measurements[key]["samples"]
        s = [x["ms"] for x in samples if x.get("ms") is not None]
        if not s:
            return None
        # The first run's, even where it missed: run 1 is the only cold one
        # of a scan.
        first = samples[0]["ms"]
        return {"runs": len(s), "first": first, "median": round(statistics.median(s), 1), "worst": max(s)}

    def to_json(self):
        out = dict(self.meta)
        out["measurements"] = {}
        for k, m in self.measurements.items():
            out["measurements"][k] = {**m, "summary": self.summary(k)}
        out["skipped"] = self.skipped
        out["notes"] = self.notes
        return out


def fmt_ms(v):
    if v is None:
        return "–"
    if v >= 10_000:
        return f"{v / 1000:.1f} s"
    if v >= 1000:
        return f"{v / 1000:.2f} s"
    return f"{v:.0f} ms"


def fmt_bytes(n):
    if n is None:
        return "–"
    if n >= MIB:
        return f"{n / MIB:.2f} MiB"
    return f"{n / 1024:.1f} KiB"


SECTIONS = [
    ("scan", "First scan of the test library"),
    ("posters", "First posters"),
    ("pages", "Home and library pages"),
    ("play", "Play start"),
    ("live", "Live TV"),
    ("web", "The web app's first load"),
]


def write_markdown(data, path):
    meta = data
    lines = [f"# First impression: {meta['label']}, {meta['date']}", ""]
    if meta.get("local"):
        lines += [
            "> **Local run.** Taken on a development computer against a Bosh it ran itself, to test the script:",
            "> not a measurement of real hardware.",
            "",
        ]
    lines += [
        f"- **Bosh**: {meta['bosh'].get('version', '?')}"
        + (f", commit `{meta['bosh']['commit']}`" if meta["bosh"].get("commit") else "")
        + (f", package {meta['bosh']['package']}" if meta["bosh"].get("package") else ""),
        f"- **Script**: commit `{meta.get('script_commit') or '?'}`",
        f"- **Runs**: {meta['runs']} of each; cold API requests after {meta['idle_seconds']} s idle",
    ]
    server = meta.get("server") or {}
    facts = [f"{k.replace('_', ' ')} {v}" for k, v in server.items() if k != "transcoder"]
    lines.append("- **Server**: " + (", ".join(facts) if facts else "not read (no SSH)"))
    if server.get("transcoder"):
        lines.append(f"- **Transcoder**: {server['transcoder']}")
    lines += ["", "Times are from the request going out to the moment named; *first* is the first run's.", ""]

    by_section = {}
    for key, m in data["measurements"].items():
        by_section.setdefault(key.split(".")[0], []).append((key, m))
    for section, title in SECTIONS:
        lines += [f"## {title}", ""]
        if section in data["skipped"]:
            lines += [f"Not measured: {data['skipped'][section]}", ""]
            continue
        rows = by_section.get(section, [])
        if not rows:
            lines += ["Nothing measured.", ""]
            continue
        lines += ["| Measurement | Runs | First | Median | Worst | Conditions |", "|---|---|---|---|---|---|"]
        for key, m in rows:
            s = m["summary"]
            about = m.get("about", "")
            if s is None:
                lines.append(f"| `{key}` | 0 | – | – | – | {about} |")
                continue
            times = " | ".join(fmt_ms(s[k]) for k in ("first", "median", "worst"))
            lines.append(f"| `{key}` | {s['runs']} | {times} | {about} |")
        lines.append("")
        extra = data.get("details", {}).get(section)
        if extra:
            lines += extra + [""]
    if data["notes"]:
        lines += ["## Notes", ""] + [f"- {n}" for n in data["notes"]] + [""]
    path.write_text("\n".join(lines))


# ---------------------------------------------------------------- the run


class Run:
    def __init__(self, args, cfg):
        self.args = args
        self.cfg = cfg
        self.runs = args.runs or cfg.get("runs", 5)
        self.idle = args.idle if args.idle is not None else cfg.get("idle_seconds", 120)
        self.verify = cfg.get("verify_tls", True)
        self.bench = Http(cfg["server"], self.verify)
        self.ssh = Ssh(cfg.get("ssh"))
        self.read_this_run = set()  # works whose files a play has read in this run
        self.rng = random.Random(args.seed)
        self.details = {}
        self.device = str(uuid.uuid4())
        self.decided = False  # whether the last play asked got a decision
        self.devices = {k: str(uuid.uuid4()) for k in ("direct", "convert", "probe")}

    def log(self, text):
        print(text, flush=True)

    def wanted(self, section):
        return not self.args.only or section in self.args.only

    def idle_wait(self, why):
        if self.idle:
            self.log(f"  idle {self.idle} s before {why}")
            time.sleep(self.idle)

    def conditions(self):
        c = {"at": datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds")}
        load = self.ssh.load() if self.ssh.enabled() else None
        if load:
            c["load"] = " ".join(load)
        return c

    # -- setup

    def start(self):
        me = self.bench.sign_in(self.cfg.get("bench_user") or {}, "bench user")
        if (me.get("account") or {}).get("password_change_needed"):
            raise SystemExit("The bench user must set its own password first: sign in as it once in the web client")
        role = me["profile"]["role"]
        if role != "member":
            raise SystemExit(
                f"The bench user is an {role}: make a member for it (README.md), so its plays never touch "
                "an administrator's history and it can't change settings."
            )
        server = self.bench.api("GET", "/api/v1/server").json()
        bosh = {"version": server.get("version")}
        commit, given = server.get("commit"), self.args.commit
        mismatch = None
        # A tag or a branch can't be compared with the server's hash.
        if commit and re.fullmatch(r"[0-9a-fA-F]{7,40}", given or ""):
            if not given.lower().startswith(commit) and not commit.startswith(given.lower()):
                mismatch = f"The server says it was built from {commit}, not {given}: {commit} is recorded"
                self.log(mismatch)
        commit = commit or given
        if commit:
            bosh["commit"] = commit
        facts = self.ssh.facts() if self.ssh.enabled() else {}
        if facts.get("bosh_package"):
            bosh["package"] = facts.pop("bosh_package")
        meta = {
            "kind": "first-impression",
            "schema": 1,
            "label": self.args.label or self.cfg.get("label", "server"),
            "date": datetime.date.today().isoformat(),
            "started": datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds"),
            "local": bool(self.args.local),
            "bosh": bosh,
            "script_commit": git_commit(),
            "runs": self.runs,
            "idle_seconds": self.idle,
            "server": facts,
        }
        self.results = Results(meta)
        target = (self.cfg.get("ssh") or {}).get("target") or ""
        folder = (self.cfg.get("test_library") or {}).get("folder") or ""
        names = [(self.cfg.get(k) or {}).get("name") or "" for k in ("bench_user", "admin")]
        scrub = [
            self.cfg["server"].rstrip("/"),
            self.bench.netloc,
            self.bench.host or "",
            target,
            target.split("@")[-1],
        ]
        found = {x: "<server>" for x in scrub if len(x) > 2}
        found.update({x: "<folder>" for x in [folder, posixpath.normpath(folder) if folder else ""] if x})
        found.update({x: "<name>" for x in names if x})
        self.results.scrub = sorted(found.items(), key=lambda kv: len(kv[0]), reverse=True)
        if mismatch:
            self.results.note(mismatch)
        for text in self.args.note or []:
            self.results.note(text)
        self.libraries = self.bench.api("GET", "/api/v1/libraries").json()
        if isinstance(self.libraries, dict):
            self.libraries = self.libraries.get("items", [])

    def admin_client(self):
        creds = self.cfg.get("admin") or {}
        admin = Http(self.cfg["server"], self.verify)
        me = admin.sign_in(creds, "administrator")
        if me["profile"]["role"] not in ("owner", "administrator"):
            raise SystemExit("The admin credentials aren't an administrator's: the test library can't be added")
        return admin

    def transcoder_fact(self, admin):
        try:
            a = admin.request("GET", "/api/v1/playback/settings")
            if a.ok():
                s = a.json()
                t = s.get("transcoder") or {}
                fact = f"FFmpeg {t.get('ffmpeg', '?')}, hardware: {', '.join(t.get('hardware') or []) or 'none'}"
                fact += f", up to {(s.get('video_conversions') or {}).get('value', '?')} conversions at once"
                if s.get("convert_video") is False:
                    fact += ", video conversion off"
                self.results.meta["server"]["transcoder"] = fact
        except (OSError, Failed, ValueError):
            pass

    # -- 1. first scan

    def scan(self):
        r = self.results
        if not self.args.scan_test_library:
            r.skip("scan", "asked with `--scan-test-library` (it adds and removes a library).")
            return
        folder = (self.cfg.get("test_library") or {}).get("folder")
        if not folder:
            r.skip("scan", "no `test_library.folder` in the config.")
            return
        kind = (self.cfg.get("test_library") or {}).get("kind", "movies")
        admin = self.admin_client()
        try:
            self.transcoder_fact(admin)
            self.check_folder_is_apart(admin, folder)
            r.describe("scan.titles", "library added → its first title listed")
            r.describe("scan.read", "→ every file read (probed)")
            r.describe("scan.posters", "→ the first poster loaded")
            r.describe("scan.identified", "→ every file identified (matched or waiting for a match)")
            r.describe("scan.artwork", "→ every file's artwork fetched")
            counts = []
            for i in range(self.runs):
                self.log(f"scan: run {i + 1} of {self.runs}")
                counts.append(self.one_scan(admin, folder, kind, i))
            files = {c.get("files") for c in counts}
            r.note(
                f"Test library: {', '.join(str(f) for f in sorted(x for x in files if x is not None))} files, "
                f"{counts[-1].get('works', '?')} titles, kind `{kind}`. Run 1 is the true first scan; later runs "
                "find the provider's answers and pictures in the server's caches."
            )
        finally:
            admin.sign_out()

    def check_folder_is_apart(self, admin, folder):
        """Refuses a test folder that is, holds or is inside a folder of a
        library already there: removing the test library must touch nothing
        of the owner's."""
        folder = posixpath.normpath(folder)
        listed = admin.api("GET", "/api/v1/libraries").json()
        items = listed.get("items", listed) if isinstance(listed, dict) else listed
        for lib in items:
            detail = admin.api("GET", f"/api/v1/libraries/{lib['id']}").json()
            if detail["name"].startswith(TEST_LIBRARY_PREFIX):
                raise SystemExit(
                    "A test library from an earlier run is still there: run `run.py cleanup` first, after checking it."
                )
            for loc in detail.get("locations") or []:
                root = posixpath.normpath(loc["root"])
                inside = lambda a, b: a == b or a.startswith(b.rstrip("/") + "/")  # noqa: E731
                if inside(folder, root) or inside(root, folder):
                    raise SystemExit(
                        "The test folder overlaps a folder of one of the server's libraries; "
                        "name one that no library uses (README.md)."
                    )

    def one_scan(self, admin, folder, kind, i):
        r = self.results
        cond = self.conditions()
        name = f"{TEST_LIBRARY_PREFIX} {datetime.datetime.now().strftime('%H%M%S')}"
        started = time.perf_counter()
        made = admin.api(
            "POST", "/api/v1/libraries", body={"name": name, "kind": kind, "locations": [{"root": folder}]}
        )
        lib = made.json()["id"]
        hit = {}
        status = {}
        works_total = 0
        poster_tried = set()
        last_seen, last_change = None, time.monotonic()
        try:
            deadline = time.monotonic() + self.args.scan_timeout
            while time.monotonic() < deadline:
                elapsed = lambda: (time.perf_counter() - started) * 1000  # noqa: E731
                # Each stage is stamped when the answer that showed it came.
                status = admin.api("GET", f"/api/v1/libraries/{lib}/scan").json()
                at_status = elapsed()
                works = admin.api("GET", f"/api/v1/libraries/{lib}/works?limit=20").json()
                at_works = elapsed()
                works_total = works.get("total", 0)
                if works_total and "titles" not in hit:
                    hit["titles"] = at_works
                if "posters" not in hit:
                    for w in works.get("items", []):
                        p = (w.get("poster") or {}).get("address")
                        if p and p not in poster_tried:
                            poster_tried.add(p)
                            if admin.get(p).ok():
                                hit["posters"] = elapsed()
                                break
                files = status.get("files", 0)
                listed_all = status.get("listed") and status.get("found", 0) > 0
                over = not status.get("queued") and files > 0
                if "read" not in hit and (over or (listed_all and status.get("read", 0) >= status.get("to_read", 0))):
                    hit["read"] = at_status
                # `files` counts those in copies so far: every file found must
                # be grouped before "all identified" means all of them.
                grouped = over or (listed_all and status.get("grouped", 0) >= status.get("found", 0))
                if "identified" not in hit and grouped and "read" in hit and status.get("identified", 0) >= files:
                    hit["identified"] = at_status
                if "artwork" not in hit and grouped and "read" in hit and status.get("fetched", 0) >= files:
                    hit["artwork"] = at_status
                if all(k in hit for k in ("titles", "read", "identified", "artwork")) and (
                    "posters" in hit or not self.any_poster_possible(status)
                ):
                    break
                # Nothing moving any more, the scan over: a server without a
                # metadata provider never identifies, so stop waiting.
                seen = (json.dumps(status, sort_keys=True), works_total, len(hit))
                if seen != last_seen:
                    last_seen, last_change = seen, time.monotonic()
                elif not status.get("queued") and time.monotonic() - last_change > self.args.scan_stall:
                    r.note(f"Scan run {i + 1}: nothing changed for {self.args.scan_stall} s; stopped waiting.")
                    break
                time.sleep(0.25)
            for k in ("titles", "read", "posters", "identified", "artwork"):
                if k in hit:
                    r.add(f"scan.{k}", hit[k], run=i + 1, **cond)
                else:
                    r.add(f"scan.{k}", None, run=i + 1, missed=True, **cond)
                    r.note(f"Scan run {i + 1}: `scan.{k}` didn't happen.")
        finally:
            try:
                admin.api("DELETE", f"/api/v1/libraries/{lib}", want=(204, 404))
            except Failed as e:
                r.note(f"Scan run {i + 1}: the test library couldn't be removed ({e}): run `run.py cleanup`.")
                raise
        return {"files": status.get("files"), "works": works_total}

    @staticmethod
    def any_poster_possible(status):
        # Once everything's fetched, a library whose titles have no posters
        # (none matched) won't get one: don't wait for it.
        return not (status.get("files", 0) > 0 and status.get("fetched", 0) >= status.get("files", 0))

    # -- 2. first posters

    def library_for_pages(self):
        want = self.cfg.get("library")
        for lib in self.libraries:
            if lib["name"].startswith(TEST_LIBRARY_PREFIX):
                continue
            if want and lib["name"] != want and lib["id"] != want:
                continue
            if lib.get("kind") in ("movies", "shows", "videos"):
                return lib
        return None

    def fetch_pictures(self, addresses):
        """Fetches pictures over a browser's connections at once; returns
        when the last one is in, and how many bytes they came to."""

        def one(a):
            got = self.bench.get(a)
            return got.status, len(got.body)

        with ThreadPoolExecutor(BROWSER_CONNECTIONS) as pool:
            got = list(pool.map(one, addresses))
        return [st for st, _ in got], sum(n for _, n in got)

    def posters(self):
        r = self.results
        lib = self.library_for_pages()
        r.describe("posters.home", "Home asked → its hero's backdrop and first 20 posters loaded (6 at a time)")
        r.describe("posters.library", "library page asked → its first 20 posters loaded (6 at a time)")
        for i in range(self.runs):
            self.log(f"posters: run {i + 1} of {self.runs}")
            cond = self.conditions()
            t0 = time.perf_counter()
            home = self.bench.api("GET", "/api/v1/home").json()
            addrs = home_pictures(home)
            statuses, size = self.fetch_pictures(addrs)
            failed = sum(1 for st in statuses if st != 200)
            ms = (time.perf_counter() - t0) * 1000
            r.add("posters.home", ms, run=i + 1, pictures=len(addrs), bytes=size, failed=failed, **cond)
            if lib:
                t0 = time.perf_counter()
                works = self.bench.api("GET", f"/api/v1/libraries/{lib['id']}/works?limit=100").json()
                addrs = [w["poster"]["address"] for w in works.get("items", []) if w.get("poster")][:20]
                statuses, size = self.fetch_pictures(addrs)
                r.add(
                    "posters.library",
                    (time.perf_counter() - t0) * 1000,
                    run=i + 1,
                    pictures=len(addrs),
                    bytes=size,
                    failed=sum(1 for s in statuses if s != 200),
                    **cond,
                )

    # -- 3, 4. pages

    def timed_get(self, key, url, run, **extra):
        a = self.bench.get(url)
        if not a.ok():
            raise Failed(f"GET {url}: {a.status}")
        self.results.add(key, a.total_ms, run=run, bytes=len(a.body), **extra, **self.conditions())
        return a

    def pages(self):
        r = self.results
        lib = self.library_for_pages()
        r.describe("pages.home.cold", f"`/api/v1/home`, the first request after {self.idle} s idle")
        r.describe("pages.home.warm", "`/api/v1/home`, asked again at once")
        if lib:
            r.describe("pages.library_home.cold", f"`/api/v1/libraries/{{id}}/home`, after {self.idle} s idle")
            r.describe("pages.library_home.warm", "the library's home, asked again at once")
        for i in range(self.runs):
            self.log(f"pages: Home, run {i + 1} of {self.runs}")
            self.idle_wait("Home")
            self.timed_get("pages.home.cold", "/api/v1/home", i + 1, idle_s=self.idle)
            self.timed_get("pages.home.warm", "/api/v1/home", i + 1)
            if lib:
                self.idle_wait("the library's home")
                self.timed_get(
                    "pages.library_home.cold", f"/api/v1/libraries/{lib['id']}/home", i + 1, idle_s=self.idle
                )
                self.timed_get("pages.library_home.warm", f"/api/v1/libraries/{lib['id']}/home", i + 1)
        if not lib:
            r.note("No movie, show or video library the bench user sees: library pages weren't timed.")
            return
        # A page of the library filtered: by its biggest genre and not
        # started. The server sorts by title only (`/libraries/{id}/works`
        # takes no other order), so the sort is the title's.
        genres = self.bench.api("GET", f"/api/v1/libraries/{lib['id']}/genres").json()
        items = genres.get("items", []) if isinstance(genres, dict) else []
        genre = max(items, key=lambda g: g.get("works", g.get("count", 0)))["name"] if items else None
        query = {"limit": 100, "watch": "not_started"}
        if genre:
            query["genre"] = genre
        browse = f"/api/v1/libraries/{lib['id']}/works?{urlencode(query)}"
        r.describe(
            "pages.browse",
            "a library page of 100: " + ("its biggest genre, " if genre else "") + "not started, by title",
        )
        works = self.bench.api("GET", f"/api/v1/libraries/{lib['id']}/works?limit=100").json().get("items", [])
        r.describe("pages.details", "`/api/v1/works/{id}`: a title's details, a different title each run")
        r.describe("pages.search", "`/api/v1/search`: a word from a title, as typed in full")
        picks = self.rng.sample(works, min(self.runs, len(works))) if works else []
        for i in range(self.runs):
            self.log(f"pages: browse, details, search, run {i + 1} of {self.runs}")
            self.timed_get("pages.browse", browse, i + 1)
            if picks:
                w = picks[i % len(picks)]
                self.timed_get("pages.details", f"/api/v1/works/{w['id']}", i + 1)
                q = self.cfg.get("search") or search_word(w["title"])
                self.timed_get("pages.search", f"/api/v1/search?{urlencode({'q': q})}", i + 1)

    # -- 5. play

    def play(self):
        r = self.results
        if not self.args.play_as_bench_user:
            r.skip("play", "asked with `--play-as-bench-user` (it plays titles as the bench user).")
            return
        candidates = self.play_candidates()
        if not candidates:
            r.skip("play", "no movie or video the bench user sees has a copy to play.")
            return
        direct = [w for w in candidates if is_direct_candidate(w)]
        self.log(f"play: {len(candidates)} titles to play, {len(direct)} likely to play as they are")
        cold_how = "a title not played in this run"
        disk = self.cfg.get("disk_sleep") or {}
        if self.args.wait_for_disk_sleep:
            if self.ssh.disks:
                cold_how += f", after waiting for the disks to be idle {disk.get('idle_seconds', 1260)} s"
            else:
                r.note("`--wait-for-disk-sleep` needs `ssh.disks` in the config: cold plays only used unread titles.")
        r.describe("play.direct.cold.decision", f"Play asked → the decision; {cold_how}")
        r.describe("play.direct.cold.first_bytes", "→ the file's first bytes")
        r.describe("play.direct.cold.first_mib", "→ its first MiB (what a browser buffers before the first frame)")
        r.describe("play.direct.warm.decision", "the same title again at once → the decision")
        r.describe("play.direct.warm.first_bytes", "→ the file's first bytes")
        r.describe("play.direct.warm.first_mib", "→ its first MiB")
        r.describe("play.convert.cold.decision", f"Play asked, converted → the decision; {cold_how}")
        r.describe("play.convert.cold.first_segment", "→ the first media segment in (init too, for fMP4)")
        r.describe("play.convert.warm.decision", "the same title again at once → the decision")
        r.describe("play.convert.warm.first_segment", "→ the first media segment in")
        direct = self.direct_titles(direct)
        if len(direct) < self.runs:
            r.note(f"Only {len(direct)} titles play as they are in a browser: fewer direct plays than runs.")
        convert_off = False
        # Conversions take the titles direct plays don't need first.
        reserved = {w["id"] for w in direct}
        to_convert = [w for w in candidates if w["id"] not in reserved] + direct
        for i in range(self.runs):
            for mode, pool in (("direct", direct), ("convert", to_convert)):
                if mode == "convert" and convert_off:
                    continue
                # The disks are waited for before a cold play, and again after
                # a try that may have read a file; a title the server refuses
                # is left, read now, and the next one tried.
                idle = None
                need_wait = True
                for _ in range(5):
                    work = next((w for w in pool if w["id"] not in self.read_this_run), None)
                    if work is None:
                        r.note(f"Play run {i + 1}, {mode}: no title left that this run hadn't read; skipped.")
                        break
                    self.log(f"play: {mode}, run {i + 1} of {self.runs}")
                    if need_wait and self.args.wait_for_disk_sleep and self.ssh.disks:
                        idle = self.ssh.wait_for_disks_idle(
                            disk.get("idle_seconds", 1260), disk.get("max_wait_seconds", 2400), self.log
                        )
                    self.decided = False
                    try:
                        outcome = self.one_play(work, mode, "cold", i + 1, idle)
                    except (Failed, OSError, ValueError, KeyError) as e:
                        r.note(f"Play run {i + 1}, {mode}: a title failed ({e}); another tried.")
                        outcome = "failed"
                    # Refused before a decision, nothing was read.
                    need_wait = self.decided
                    if outcome == "original_only":
                        r.note("The server converts no video (Settings → Playback): conversions weren't timed.")
                        convert_off = True
                        break
                    if outcome != "ok":
                        continue
                    try:
                        self.one_play(work, mode, "warm", i + 1, None)
                    except (Failed, OSError, ValueError, KeyError) as e:
                        r.note(f"Play run {i + 1}, {mode} warm: failed: {e}")
                    break
        self.details["play"] = [self.cold_line(disk)]

    def cold_line(self, disk):
        """Says how cold the cold plays were."""
        idle = [
            x["disks_idle_s"]
            for k, m in self.results.measurements.items()
            if k.startswith("play.") and k.endswith(".cold.decision")
            for x in m["samples"]
            if "disks_idle_s" in x
        ]
        if not idle:
            return (
                "Cold plays were of titles this run hadn't read; the disks weren't waited for, so a file may "
                "have been in the server's memory and the disks awake."
            )
        need = disk.get("idle_seconds", 1260)
        short = sum(1 for x in idle if x < need)
        line = f"Before each cold play the disks were idle {min(idle)}–{max(idle)} s (asked: {need} s)"
        return line + (f"; {short} of {len(idle)} waits ended before that, the disks kept busy." if short else ".")

    def play_candidates(self):
        out = []
        for lib in self.libraries:
            if lib.get("kind") not in ("movies", "videos") or lib["name"].startswith(TEST_LIBRARY_PREFIX):
                continue
            after = None
            while len(out) < 400:
                q = {"limit": 100, "available": "true"}
                if after:
                    q["after"] = after
                page = self.bench.api("GET", f"/api/v1/libraries/{lib['id']}/works?{urlencode(q)}").json()
                out += [w for w in page.get("items", []) if w.get("copies") and w.get("available")]
                after = page.get("next")
                if not after:
                    break
        self.rng.shuffle(out)
        # Details carry each copy's codecs, to tell what will play as it is.
        detailed = []
        for w in out[:60]:
            d = self.bench.api("GET", f"/api/v1/works/{w['id']}").json()
            if d.get("copies"):
                detailed.append(d)
        return detailed

    def direct_titles(self, likely):
        """Finds titles that play as they are, before any is timed: asks how
        each would play, on a device of its own, and stops it at once. A
        direct decision reads nothing of the file; a title that would be
        remuxed or converted starts being read, so it counts as read."""
        found = []
        for w in likely[:30]:
            if len(found) >= self.runs:
                break
            body = {"work": w["id"], "copy": w["copies"][0]["id"], "device": self.devices["probe"]}
            body.update({"profile": BROWSER_PROFILE, "start_ms": 0, "quality": "original"})
            try:
                a = self.bench.request("POST", "/api/v1/play", body=body)
                d = (a.json() if a.ok() else None) or {}
            except (Failed, ValueError) as e:
                self.results.note(f"Asking how a title would play failed ({e}); it was left out.")
                continue
            if d.get("method") == "direct":
                found.append(w)
            elif d.get("method"):
                self.read_this_run.add(w["id"])  # remuxed or converted: its file is being read
            else:
                why = "had no method" if a.ok() else f"answered {a.status}"
                self.results.note(f"Asking how a title would play {why}; it was left out of direct plays.")
            if d.get("session"):
                try:
                    self.stop_play(d["session"])
                except Failed as e:
                    self.results.note(f"Stopping a play asked only to see how it would play failed ({e}).")
        return found

    def one_play(self, work, mode, temp, run, disk_idle):
        """Times one play. Says `ok`, or why it wasn't timed: `not_direct`,
        `not_converted`, or `original_only` for a server that converts no
        video."""
        r = self.results
        copy = work["copies"][0]
        # A device each, as the server keeps the quality chosen per device;
        # the copy named, so the one described is the one played.
        body = {"work": work["id"], "copy": copy["id"], "device": self.devices[mode], "start_ms": 0}
        body["profile"] = BROWSER_PROFILE
        body.update(convert_ask(copy) if mode == "convert" else {"quality": "original"})
        # The server's load is read after: an SSH command just before could
        # wake the disks a cold play waited for.
        cond = {"at": datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds")}
        cond.update({"run": run, "title_read_before_in_run": work["id"] in self.read_this_run})
        if disk_idle is not None:
            cond["disks_idle_s"] = disk_idle
        cond["video"] = f"{copy.get('video_codec')} {copy.get('width')}x{copy.get('height')}"
        self.read_this_run.add(work["id"])
        t0 = time.perf_counter()
        decision = self.bench.api("POST", "/api/v1/play", body=body).json() or {}
        decided = (time.perf_counter() - t0) * 1000
        self.decided = True
        session = decision.get("session")
        if not session:
            raise Failed("the play answer had no session")
        method = decision.get("method")
        cond["method"] = method
        if mode == "direct" and method != "direct":
            self.stop_play(session)
            self.log(f"  the server chose {method}, not direct play: trying another title")
            return "not_direct"
        if mode == "convert" and method != "transcode":
            self.stop_play(session)
            if decision.get("original_only"):
                return "original_only"
            self.log(f"  the server chose {method}, not a conversion: trying another title")
            return "not_converted"
        out = decision.get("output") or {}
        if out.get("video") and not out["video"].get("copied"):
            v = out["video"]
            cond["output"] = f"{v.get('codec')} {v.get('width')}x{v.get('height')} {v.get('kbps')} kbps"
        key = f"play.{mode}.{temp}"
        got = [(f"{key}.decision", decided, {})]
        try:
            if method == "direct":
                url = (decision.get("parts") or [{}])[0].get("url") or decision["url"]
                # One request for the first MiB, as a browser asks for the
                # file's start before its first frame.
                sent = (time.perf_counter() - t0) * 1000
                a = self.bench.get(url, headers={"Range": f"bytes=0-{MIB - 1}"})
                if a.status not in (200, 206):
                    raise Failed(f"the file answered {a.status}")
                got.append((f"{key}.first_bytes", sent + a.first_byte_ms, {}))
                got.append((f"{key}.first_mib", sent + a.total_ms, {"bytes": len(a.body)}))
            else:
                self.first_segment(decision["url"], t0)
                got.append((f"{key}.first_segment", (time.perf_counter() - t0) * 1000, {}))
        finally:
            self.stop_play(session)
        # Reached only by a whole play: one that failed partway raised, and
        # is tried on another title.
        load = self.ssh.load() if self.ssh.enabled() else None
        if load:
            cond["load_after"] = " ".join(load)
        for k, ms, extra in got:
            r.add(k, ms, **extra, **cond)
        return "ok"

    def stop_play(self, session):
        self.bench.request("POST", f"/api/v1/playback/{session}/report", body={"position_ms": 0, "state": "stopped"})

    def first_segment(self, url, t0, timeout=90):
        """Follows an HLS stream to its first media segment: the playlist,
        a variant's playlist where it names several, the init for fMP4."""
        base = self.bench.path_of(url)
        text = self.wait_ok(base, t0, timeout).body.decode(errors="replace")
        uris = playlist_uris(text)
        if "#EXT-X-STREAM-INF" in text:
            if not uris:
                raise Failed("the playlist names no variant")
            base = urljoin(base, uris[0])
            text = self.wait_ok(base, t0, timeout).body.decode(errors="replace")
            uris = playlist_uris(text)
        m = re.search(r'#EXT-X-MAP:URI="([^"]+)"', text)
        if m:
            self.wait_ok(urljoin(base, m.group(1)), t0, timeout)
        if not uris:
            raise Failed("the playlist names no segment")
        self.wait_ok(urljoin(base, uris[0]), t0, timeout)

    def wait_ok(self, url, t0, timeout):
        while True:
            a = self.bench.get(url)
            if a.ok():
                return a
            if a.status not in (404, 409, 425, 503) or time.perf_counter() - t0 > timeout:
                raise Failed(f"{url.split('?')[0].rsplit('/', 1)[-1]} answered {a.status}")
            time.sleep(0.1)

    # -- 6. Live TV

    def live(self):
        r = self.results
        a = self.bench.get("/api/v1/live/channels?limit=100")
        if a.status in (403, 503) or not a.ok():
            r.skip("live", f"the server has no Live TV for the bench user (channels answered {a.status}).")
            return
        channels = [c for c in a.json().get("items", []) if not c.get("offline")]
        if not channels:
            r.skip("live", "the server has no Live TV provider, or no channel online.")
            return
        r.describe("live.guide", "the guide: 100 channels, the next 3 hours")
        for i in range(self.runs):
            hour = int(time.time() // 3600 * 3600 * 1000)
            q = urlencode({"limit": 100, "from": hour, "to": hour + 3 * 3_600_000})
            self.timed_get("live.guide", f"/api/v1/live/guide?{q}", i + 1)
        if not self.args.watch_live_as_bench_user:
            r.note("Channel changes are timed with `--watch-live-as-bench-user`.")
            return
        r.describe("live.tune", "a channel asked → its first stream bytes (MPEG-TS) or first segment (HLS)")
        session = None
        try:
            for i in range(self.runs):
                ch = channels[i % len(channels)]
                self.log(f"live: channel change, run {i + 1} of {self.runs}")
                cond = self.conditions()
                cond.update({"run": i + 1, "from_another_channel": session is not None})
                t0 = time.perf_counter()
                watch = self.bench.request(
                    "POST",
                    f"/api/v1/live/channels/{ch['id']}/watch",
                    body={"device": self.device, "profile": BROWSER_PROFILE},
                )
                if watch.status != 201:
                    r.note(f"Live run {i + 1}: watching answered {watch.status}; skipped.")
                    continue
                # The server ends the device's channel before as it starts
                # this one (live.md), as a player's channel change does.
                w = watch.json() or {}
                if not w.get("session") or (not w.get("stream") and not w.get("hls")):
                    raise Failed("the watch answer had no session or stream")
                session = w["session"]
                cond["delivery"] = w.get("delivery")
                if w.get("delivery") == "hls" and w.get("hls"):
                    self.first_segment(w["hls"], t0)
                else:
                    first = self.bench.get(w["stream"], max_bytes=188 * 7)
                    if not first.ok():
                        raise Failed(f"the stream answered {first.status}")
                r.add("live.tune", (time.perf_counter() - t0) * 1000, **cond)
        except (Failed, OSError) as e:
            r.note(f"Live: failed: {e}")
        finally:
            if session:
                self.bench.request("DELETE", f"/api/v1/live/sessions/{session}?on_purpose=true")

    # -- 7. the web app

    def web(self):
        r = self.results
        r.describe(
            "web.cold", "page, scripts and styles, Home's API requests, hero and first 20 posters; nothing cached"
        )
        r.describe("web.cached", "the same with the browser's cache: hashed files from it, the rest checked again")
        totals = {}
        for i in range(self.runs):
            self.log(f"web: run {i + 1} of {self.runs}")
            for state in ("cold", "cached"):
                t = self.web_load(cached=state == "cached")
                totals.setdefault(state, []).append(t)
                r.add(
                    f"web.{state}",
                    t["ms"],
                    run=i + 1,
                    requests=t["requests"],
                    bytes=t["bytes"],
                    app_bytes=t["app_bytes"],
                    **self.conditions(),
                )
        last = {k: v[-1] for k, v in totals.items()}
        rows = ["| | Requests | Downloaded | Of it, the app's files |", "|---|---|---|---|"]
        for state, t in last.items():
            rows.append(f"| {state} | {t['requests']} | {fmt_bytes(t['bytes'])} | {fmt_bytes(t['app_bytes'])} |")
        files = sorted(last["cold"]["files"], key=lambda f: -f["bytes"])
        rows += ["", "The app's files, cold:", "", "| File | Size | Cached as |", "|---|---|---|"]
        rows += [f"| `{f['name']}` | {fmt_bytes(f['bytes'])} | {f['cache']} |" for f in files]
        rows += [
            "",
            "Modeled from `index.html` and the requests the web client's Home makes (HOME_API_STEPS in the "
            "script), not a browser: scripts loaded later by the page, fonts and the event stream aren't counted. "
            "Sizes are as sent: the server doesn't compress.",
        ]
        self.details["web"] = rows

    def web_load(self, cached):
        """Loads Home as a browser would: the page, the files it names, then
        Home's API requests step by step, then its first 20 posters."""
        client = Http(self.cfg["server"], self.verify)
        client.cookie = self.bench.cookie
        cache = getattr(self, "_web_cache", {})
        count = [0]
        size = [0]
        app = [0]
        files = []
        lock = threading.Lock()

        def fetch(url, is_app=False):
            headers = {}
            entry = cache.get(url)
            if cached and entry:
                if "immutable" in entry["cache"]:
                    return entry["body"]
                if entry.get("etag"):
                    headers["If-None-Match"] = entry["etag"]
            a = client.get(url, headers=headers)
            with lock:
                count[0] += 1
                size[0] += len(a.body)
                if is_app:
                    app[0] += len(a.body)
            body = entry["body"] if a.status == 304 and entry else a.body
            if not cached and a.ok():
                cache[url] = {"etag": a.headers.get("etag"), "cache": a.headers.get("cache-control", ""), "body": body}
                if is_app:
                    files.append({"name": url, "bytes": len(a.body), "cache": a.headers.get("cache-control", "")})
            return body

        t0 = time.perf_counter()
        page = fetch("/", is_app=True).decode(errors="replace")
        assets = sorted(set(re.findall(r'(?:src|href)="(/[^"]+\.(?:js|css|mjs|woff2|svg|png|ico|webmanifest))"', page)))
        with ThreadPoolExecutor(BROWSER_CONNECTIONS) as pool:
            list(pool.map(lambda a: fetch(a, True), assets))
            home = None
            for step in HOME_API_STEPS:
                bodies = list(pool.map(fetch, step))
                for url, body in zip(step, bodies):
                    if url == "/api/v1/home":
                        home = json.loads(body) if body else None
            list(pool.map(fetch, home_pictures(home or {})))
        ms = (time.perf_counter() - t0) * 1000
        self._web_cache = cache
        return {"ms": ms, "requests": count[0], "bytes": size[0], "app_bytes": app[0], "files": files}

    # -- all

    def go(self):
        self.start()
        steps = [
            ("scan", self.scan),
            ("posters", self.posters),
            ("pages", self.pages),
            ("play", self.play),
            ("live", self.live),
            ("web", self.web),
        ]
        try:
            for name, step in steps:
                if not self.wanted(name):
                    self.results.skip(name, "left out with `--only`.")
                    continue
                try:
                    step()
                except (Failed, OSError, ValueError, KeyError, TypeError, AttributeError) as e:
                    # One part failing leaves the others to run.
                    self.results.note(f"{name}: stopped by an error: {e.__class__.__name__}: {e}")
                    self.log(f"{name}: stopped by an error: {e}")
        finally:
            # Whatever ended the run (^C too), what was measured is kept.
            try:
                self.bench.sign_out()
                self.ssh.close()
            finally:
                self.write()

    def write(self):
        data = self.results.to_json()
        data["finished"] = datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds")
        data["details"] = self.details
        out = Path(self.args.out) if self.args.out else ROOT / "bench-results"
        out.mkdir(parents=True, exist_ok=True)
        stem = f"{data['date']}-first-impression-{slug(data['label'])}"
        n = 2
        base = stem
        while (out / f"{stem}.json").exists() or (out / f"{stem}.md").exists():
            stem = f"{base}-{n}"  # a second run that day, as hand checks name theirs
            n += 1
        (out / f"{stem}.json").write_text(json.dumps(data, indent=1) + "\n")
        write_markdown(data, out / f"{stem}.md")
        self.log(f"wrote {out / stem}.md and .json")


# ---------------------------------------------------------------- helpers


def slug(text):
    return re.sub(r"[^a-z0-9]+", "-", text.lower()).strip("-") or "server"


def git_commit():
    try:
        r = subprocess.run(["git", "-C", str(ROOT), "rev-parse", "--short", "HEAD"], capture_output=True, text=True)
        changed = subprocess.run(
            ["git", "-C", str(ROOT), "status", "--porcelain", "--", str(HERE / "run.py")],
            capture_output=True,
            text=True,
        )
        sha = r.stdout.strip()
        return (sha + ("+changes" if changed.stdout.strip() else "")) or None
    except OSError:
        return None


def home_pictures(home):
    """The pictures Home shows first, as the web client asks for them: the
    first feature's backdrop (home.tsx draws the hero from it, not from a
    poster), then the rows' first 20 posters."""
    hero = []
    featured = home.get("featured") or []
    if featured:
        b = (featured[0].get("work") or {}).get("backdrop")
        if b:
            hero.append(b["address"])
    out = []
    for row in home.get("rows") or []:
        for item in row.get("items") or row.get("works") or []:
            w = item.get("work", item) if isinstance(item, dict) else {}
            p = w.get("poster") or (w.get("episode") or {}).get("still")
            if p:
                out.append(p["address"])
    seen = set()
    return hero + [a for a in out if not (a in seen or seen.add(a))][:20]


def search_word(title):
    words = sorted(re.findall(r"[^\W\d_]{4,}", title), key=len, reverse=True)
    return words[0] if words else title


def is_direct_candidate(work):
    c = work["copies"][0]
    audio = {t.get("codec") for t in c.get("audio_tracks") or []}
    return c.get("video_codec") in ("h264", "hevc", "vp9", "av1") and audio and audio <= DIRECT_AUDIO


def convert_ask(copy):
    """What to ask to have a copy's video converted, as a phone away from
    home would: a lower quality where the copy is bigger than it, or else a
    device that takes only a smaller picture."""
    h = copy.get("height") or 0
    if h > 720:
        return {"quality": "4m"}
    if h > 480:
        return {"quality": "2m"}
    profile = json.loads(json.dumps(BROWSER_PROFILE))
    profile["video"] = [{"codec": "h264", "max_width": 426, "max_height": max(144, h // 2 or 240)}]
    return {"profile": profile, "quality": "original"}


def playlist_uris(text):
    return [line.strip() for line in text.splitlines() if line.strip() and not line.startswith("#")]


# ---------------------------------------------------------------- commands


def compare(old_path, new_path):
    old = json.loads(Path(old_path).read_text())
    new = json.loads(Path(new_path).read_text())
    name = lambda r: f"{r['label']} {r['date']} ({r['bosh'].get('version')})"  # noqa: E731
    print(f"{name(old)} → {name(new)}")
    print(f"{'measurement':42} {'old median':>11} {'new median':>11} {'change':>8} {'old worst':>10} {'new worst':>10}")
    keys = list(dict.fromkeys([*old["measurements"], *new["measurements"]]))
    for k in keys:
        a = (old["measurements"].get(k) or {}).get("summary")
        b = (new["measurements"].get(k) or {}).get("summary")
        change = ""
        if a and b and a["median"]:
            change = f"{(b['median'] - a['median']) / a['median'] * 100:+.0f} %"
        get = lambda s, f: fmt_ms(s[f]) if s else "–"  # noqa: E731
        medians = f"{get(a, 'median'):>11} {get(b, 'median'):>11}"
        print(f"{k:42} {medians} {change:>8} {get(a, 'worst'):>10} {get(b, 'worst'):>10}")


def cleanup(cfg):
    """Removes test libraries an interrupted run left: only those named as
    this script names them, whose one folder is the configured test folder."""
    folder = posixpath.normpath((cfg.get("test_library") or {}).get("folder") or "")
    admin = Http(cfg["server"], cfg.get("verify_tls", True))
    admin.sign_in(cfg.get("admin") or {}, "administrator")
    try:
        listed = admin.api("GET", "/api/v1/libraries").json()
        items = listed.get("items", listed) if isinstance(listed, dict) else listed
        removed = 0
        for lib in items:
            d = admin.api("GET", f"/api/v1/libraries/{lib['id']}").json()
            roots = [posixpath.normpath(loc["root"]) for loc in d.get("locations") or []]
            if d["name"].startswith(TEST_LIBRARY_PREFIX) and folder and roots == [folder]:
                admin.api("DELETE", f"/api/v1/libraries/{lib['id']}", want=(204, 404))
                print(f"removed {d['name']}")
                removed += 1
        print(f"{removed} test librar{'y' if removed == 1 else 'ies'} removed")
    finally:
        admin.sign_out()


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--config", default=os.environ.get("BOSH_FI_CONFIG", str(HERE / "config.json")))
    sub = p.add_subparsers(dest="command", required=True)
    r = sub.add_parser("run", help="measure, and write a dated results file")
    r.add_argument("--label", help="names the results file: synology, local… (default: the config's label)")
    r.add_argument("--runs", type=int, help="runs of each measurement (default: the config's, or 5)")
    r.add_argument("--idle", type=int, help="seconds idle before a cold request (default: the config's, or 120)")
    r.add_argument("--only", type=lambda s: set(s.split(",")), help="sections: scan,posters,pages,play,live,web")
    r.add_argument("--commit", help="the commit of the Bosh measured, when its build doesn't say it")
    r.add_argument("--out", help="folder for the results (default: bench-results at the repository root)")
    r.add_argument("--seed", type=int, default=1, help="chooses the titles played and looked at")
    r.add_argument("--scan-timeout", type=int, default=1800, help="seconds a test scan may take")
    r.add_argument("--scan-stall", type=int, default=300, help="seconds a test scan may sit unchanged once over")
    r.add_argument("--note", action="append", help="a line for the results' notes: what's special about this run")
    r.add_argument("--local", action="store_true", help="label the results as a local run, not real hardware")
    r.add_argument("--scan-test-library", action="store_true", help="WRITES: adds, scans and removes a test library")
    r.add_argument("--play-as-bench-user", action="store_true", help="WRITES: plays titles as the bench user")
    r.add_argument("--watch-live-as-bench-user", action="store_true", help="WRITES: watches channels as the bench user")
    r.add_argument("--wait-for-disk-sleep", action="store_true", help="waits for idle disks before each cold play")
    c = sub.add_parser("compare", help="compare two results files")
    c.add_argument("old")
    c.add_argument("new")
    sub.add_parser("cleanup", help="remove test libraries an interrupted run left")
    args = p.parse_args()
    if args.command == "compare":
        compare(args.old, args.new)
        return
    cfg = load_config(Path(args.config))
    if args.command == "cleanup":
        cleanup(cfg)
        return
    Run(args, cfg).go()


if __name__ == "__main__":
    try:
        main()
    except KeyboardInterrupt:
        sys.exit(130)
