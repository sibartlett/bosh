"""Disposable local fixtures for the compatibility comparison."""

import base64
import fcntl
import json
import os
import re
import secrets
import shutil
import signal
import socket
import subprocess
import time
from contextlib import closing, contextmanager
from http.client import HTTPConnection, HTTPException
from pathlib import Path
from tempfile import TemporaryDirectory
from urllib.parse import urlencode

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
PIN = "83d0d0e7f76e23e2e085c8ff67d28b772d35967d"
SOURCE = Path.home() / ".cache/bosh-comparison/upstream"
DLL = SOURCE / "Jellyfin.Server/bin/Release/net10.0/jellyfin.dll"
LOCAL = "127.0.0.1"
MOVIES = "Recursive=true&IncludeItemTypes=Movie"
MISSING = "f" * 32


class FixtureError(Exception):
    """Only fixed labels and HTTP statuses belong in a report."""


def run(*args, cwd=ROOT):
    # The metadata provider reads its project key at compile time.
    env = os.environ.copy()
    env.pop("BOSH_TMDB_KEY", None)
    return subprocess.check_output(args, cwd=cwd, env=env, stderr=subprocess.DEVNULL, text=True)


def build_reference():
    if not SOURCE.exists():
        run("git", "clone", "--depth", "1", "--branch", "v12.4", "https://github.com/jellyfin/jellyfin.git", SOURCE)
    if run("git", "rev-parse", "HEAD", cwd=SOURCE).strip() != PIN or run("git", "status", "--porcelain", cwd=SOURCE):
        raise FixtureError("Jellyfin checkout differs from v12.4")
    run(
        "dotnet",
        "build",
        "Jellyfin.Server",
        "-c",
        "Release",
        "-p:RunAnalyzers=false",
        "-p:NuGetAudit=false",
        "-p:TreatWarningsAsErrors=false",
        cwd=SOURCE,
    )


def build():
    for tool in ("git", "dotnet", "ffmpeg", "ffprobe", "cargo", "bun"):
        if not shutil.which(tool):
            raise FixtureError(f"missing {tool}")
    # Concurrent worktrees share the pinned build, never a data directory.
    SOURCE.parent.mkdir(parents=True, exist_ok=True)
    with (SOURCE.parent / "build.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        build_reference()
    run("cargo", "build", "--locked", "-p", "bosh", "-p", "transcoder", "--target-dir", "target")


FILMS = (
    ("Alpha", 2025, "black:s=160x120:r=1", 600),
    ("Beta", 2026, "blue:s=192x128:r=2", 610),
)


def movies(folder):
    folder.mkdir()
    for title, year, color, seconds in FILMS:
        path = folder / f"Audit {title} ({year}).mp4"
        run(
            "ffmpeg",
            "-nostdin",
            "-f",
            "lavfi",
            "-i",
            "color=" + color,
            "-f",
            "lavfi",
            "-i",
            "anullsrc",
            "-t",
            str(seconds),
            "-c:v",
            "libx264",
            "-c:a",
            "aac",
            path,
        )
        # Backdate completed files past the scanner’s settling period.
        os.utime(path, (1700000000 + seconds,) * 2)


class Response:
    def __init__(self, response, *, head=False):
        self.status = response.status
        self.headers = response.headers
        self.body = response.read() if self.status != 101 else b""
        self.mime = self.headers.get("Content-Type", "").partition(";")[0]
        # A 200 JSON null (the missing timer) is distinct from a missing response body.
        self.data = (
            json.loads(self.body)
            if self.mime == "application/json" and (self.body or self.status == 200 and not head)
            else None
        )


class Client:
    def __init__(self, port, bosh, name="Auditor"):
        self.port = port
        self.bosh = bosh
        self.name = name
        self.password = secrets.token_urlsafe(24)
        self.cookie = ""
        self.token = ""
        self.device = "audit-" + name

    def authorization(self):
        app = f'MediaBrowser Client="Audit", Device="Test", DeviceId="{self.device}", Version="1"'
        return app + (f', Token="{self.token}"' if self.token else "")

    def request(self, method, path, body=None, headers=None):
        # Never follow a Location, send a browser cookie to the app API or honor proxy settings.
        web = path.startswith("/api/v1/")
        if web:
            auth = {"X-Requested-With": "web", "Cookie": self.cookie}
        else:
            auth = {"Authorization": self.authorization()}
        if body is not None and not isinstance(body, bytes):
            auth["Content-Type"] = "application/json"
            body = json.dumps(body).encode()
        if path == "/socket":
            path += "?" + urlencode({"api_key": self.token, "deviceId": self.device})
            auth.update(
                {
                    "Connection": "Upgrade",
                    "Upgrade": "websocket",
                    "Sec-WebSocket-Version": "13",
                    "Sec-WebSocket-Key": base64.b64encode(os.urandom(16)).decode(),
                }
            )
        with closing(HTTPConnection(LOCAL, self.port, timeout=30)) as conn:
            conn.request(method, path, body, auth | (headers or {}))
            answer = Response(conn.getresponse(), head=method == "HEAD")
        if web and "Set-Cookie" in answer.headers:
            self.cookie = answer.headers["Set-Cookie"].split(";")[0]
        return answer

    def setup(self, method, path, body=None):
        answer = self.request(method, path, body)
        if not 200 <= answer.status < 300:
            raise FixtureError(f"{self.name} setup {method} HTTP {answer.status}")
        return answer.data

    def approve_pairing(self, code, profile):
        request = self.setup("POST", "/api/v1/quick-connect/lookup", {"code": code})
        self.setup("POST", "/api/v1/quick-connect/approve", {"code": code, "profile": profile, "request": request["id"]})

    def login(self):
        self.token = ""
        response = self.request("POST", "/users/authenticatebyname", {"Username": self.name, "Pw": self.password})
        if response.status != 200:
            raise FixtureError(f"{self.name} login HTTP {response.status}")
        self.token = response.data["AccessToken"]
        user = response.data["User"]["Id"]
        if getattr(self, "user", user) != user:
            raise ValueError("login changed user")
        self.user = user
        return response


def wait(label, check):
    deadline = time.monotonic() + 90
    while time.monotonic() < deadline:
        try:
            value = check()
            if value:
                return value
        except (OSError, HTTPException):
            pass
        time.sleep(0.3)
    raise FixtureError("timeout waiting for " + label)


@contextmanager
def server(folder, bosh, *, restart=None, proxy=False, prepare=None):
    with socket.socket() as sock:
        sock.bind((LOCAL, 0))
        port = sock.getsockname()[1]
    folder.mkdir(exist_ok=restart is not None)
    if prepare:
        prepare(folder)
    if bosh:
        args = [
            ROOT / "target/debug/bosh",
            "--data-dir",
            folder,
            "--listen",
            f"{LOCAL}:{port}",
            "--discovery-port",
            "0",
        ]
        if proxy:
            args.extend(["--trusted-proxies", LOCAL])
    else:
        config = folder / "config"
        config.mkdir(exist_ok=restart is not None)
        # Only the loopback listener can supply a synthetic remote address.
        proxies = f"<KnownProxies><string>{LOCAL}</string></KnownProxies>" if proxy else ""
        (config / "network.xml").write_text(f"""<NetworkConfiguration>
<InternalHttpPort>{port}</InternalHttpPort><PublicHttpPort>{port}</PublicHttpPort>
<LocalNetworkAddresses><string>{LOCAL}</string></LocalNetworkAddresses>
<EnableIPv6>false</EnableIPv6>{proxies}
<EnableRemoteAccess>{str(proxy).lower()}</EnableRemoteAccess>
<AutoDiscovery>false</AutoDiscovery></NetworkConfiguration>""")
        args = [
            "dotnet",
            DLL,
            "--nowebclient",
            "--datadir",
            folder,
            "--configdir",
            config,
            "--cachedir",
            folder / "cache",
            "--logdir",
            folder / "log",
            "--ffmpeg",
            shutil.which("ffmpeg"),
        ]
    # Do not inherit owner credentials, provider keys or server options.
    env = {
        "HOME": str(folder),
        "PATH": os.environ["PATH"],
        "TMPDIR": str(folder),
        "LANG": "en_US.UTF-8",
        "TZ": "UTC",
        "NO_PROXY": LOCAL,
        "HTTPS_PROXY": "http://127.0.0.1:1",
    }
    log = folder / "output"
    with log.open("wb") as output:
        proc = subprocess.Popen(args, cwd=folder, env=env, stdout=output, stderr=output, start_new_session=True)
    client = Client(port, bosh)
    try:

        def ready():
            if proc.poll() is not None:
                raise FixtureError("server exited at startup")
            response = client.request("GET", "/System/Info/Public")
            return response.status == 200 and response.data and response.data.get("Version") == "12.4.0"

        wait("Bosh 12.4" if bosh else "Jellyfin 12.4", ready)
        if restart is not None:
            client.password = restart.password
            client.user = restart.user
        elif bosh:
            code = wait("setup code", lambda: re.search(r"/setup\?code=([A-Z0-9-]+)", log.read_text()))
            me = client.setup(
                "POST", "/api/v1/auth/setup", {"name": client.name, "password": client.password, "code": code[1]}
            )
            client.profile = me["profile"]["id"]
            client.setup(
                "PUT",
                "/api/v1/server/setup",
                {"at": "playback", "changed": [], "done": [], "skipped": [], "finished": True},
            )
        else:
            client.setup("GET", "/Startup/User")
            client.setup("POST", "/Startup/User", {"Name": client.name, "Password": client.password})
            client.setup("POST", "/Startup/Complete")
        yield client
    finally:
        if proc.poll() is None:
            proc.terminate()
            try:
                proc.wait(timeout=12)
            except subprocess.TimeoutExpired:
                os.killpg(proc.pid, signal.SIGKILL)
                proc.wait()


def scan_idle(client):
    tasks = client.setup("GET", "/ScheduledTasks")
    return any(task["Key"] == "RefreshLibrary" and task["State"] == "Idle" for task in tasks)


def library(client, folder):
    if client.bosh:
        client.library = client.setup(
            "POST", "/api/v1/libraries", {"name": "Movies", "kind": "movies", "locations": [{"root": str(folder)}]}
        )["id"]
    else:
        wait("initial library scan", lambda: scan_idle(client))
        query = urlencode({"name": "Movies", "collectionType": "movies", "paths": folder, "refreshLibrary": "false"})
        client.setup(
            "POST",
            "/Library/VirtualFolders?" + query,
            {
                "LibraryOptions": {
                    "EnableRealtimeMonitor": False,
                    "EnableChapterImageExtraction": False,
                    "TypeOptions": [{"Type": "Movie", "MetadataFetchers": [], "ImageFetchers": []}],
                }
            },
        )
        wait("Jellyfin library scan", lambda: scan_idle(client))
        client.setup("POST", "/Library/Refresh")

    def scanned():
        items = client.setup("GET", "/Items?" + MOVIES)["Items"]
        if len(items) != 2:
            return None
        for item in items:
            detail = client.setup("GET", "/Items/" + item["Id"])
            if not detail.get("RunTimeTicks") or len(detail.get("MediaStreams", [])) != 2:
                return None
        return items

    items = wait("two probed movies", scanned)
    client.view = client.setup("GET", "/UserViews")["Items"][0]["Id"]
    if not client.bosh:
        client.library = client.view
    for title, year, _, seconds in FILMS:
        item = next(i for i in items if i["Name"] == "Audit " + title)
        movie = item["Id"]
        setattr(client, title.lower(), movie)
        info = client.setup("GET", f"/Items/{movie}/PlaybackInfo?UserId={client.user}")
        (source,) = info["MediaSources"]
        if source["RunTimeTicks"] != seconds * 10_000_000 or [
            (s["Type"], s["Codec"]) for s in source["MediaStreams"]
        ] != [("Video", "h264"), ("Audio", "aac")]:
            raise FixtureError(title + " duration or tracks")
        if title == "Alpha":
            client.source = source["Id"]
            client.size = (folder / f"Audit {title} ({year}).mp4").stat().st_size


@contextmanager
def pair():
    with TemporaryDirectory() as tmp:
        root = Path(tmp).resolve()
        folder = root / "Movies"
        movies(folder)
        with server(root / "bosh", True) as bosh, server(root / "jellyfin", False) as upstream:
            for client in (bosh, upstream):
                client.auth = client.login()
                library(client, folder)
            yield bosh, upstream


def member(owner):
    other = Client(owner.port, owner.bosh, "Member")
    if owner.bosh:
        initial = secrets.token_urlsafe(24)
        account = owner.setup("POST", "/api/v1/accounts", {"name": other.name, "password": initial})
        other.profile = account["profiles"][0]["id"]
        other.setup("POST", "/api/v1/auth/sign-in", {"name": other.name, "password": initial})
        other.setup("POST", "/api/v1/account/password", {"current": initial, "new": other.password})
    else:
        owner.setup("POST", "/Users/New", {"Name": other.name, "Password": other.password})
    other.auth = other.login()
    return other


def restrict(owner, other, libraries=()):
    if owner.bosh:
        owner.setup("PUT", f"/api/v1/profiles/{other.profile}/limits", {"libraries": list(libraries)})
    else:
        policy = owner.setup("GET", f"/Users/{other.user}")["Policy"]
        policy.update(EnableAllFolders=False, EnabledFolders=list(libraries))
        owner.setup("POST", f"/Users/{other.user}/Policy", policy)


@contextmanager
def packages(client):
    """Give Jellyfin a real, nonempty catalog without depending on a public repository."""
    if client.bosh:
        yield
        return
    from http.server import BaseHTTPRequestHandler, HTTPServer
    from threading import Thread

    class Catalog(BaseHTTPRequestHandler):
        def do_GET(self):
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.end_headers()
            self.wfile.write(b'[{"name":"Audit","versions":[{"version":"1.0.0.0","targetAbi":"12.4.0"}]}]')

        def log_message(self, *args):
            pass

    with HTTPServer((LOCAL, 0), Catalog) as http:
        thread = Thread(target=http.serve_forever, kwargs={"poll_interval": 0.05}, daemon=True)
        thread.start()
        try:
            url = f"http://{LOCAL}:{http.server_port}/manifest.json"
            client.setup("POST", "/Repositories", [{"Name": "Audit", "Url": url, "Enabled": True}])
            yield
        finally:
            http.shutdown()
            thread.join()
