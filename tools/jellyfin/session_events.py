"""Connected synthetic players. Keep session ids, tokens, URLs and raw frames out of the report."""

import json
import os
import secrets
import subprocess
import time
from contextlib import contextmanager
from pathlib import Path
from queue import Empty, Queue
from tempfile import TemporaryDirectory
from threading import Thread
from urllib.parse import urlencode

from delivery import record
from probe import safe
from servers import HERE, MISSING, MOVIES, Client, FixtureError, library, member, movies, restrict, server
from watch_history import new_play


class Player:
    def __init__(self, proc, client):
        self.proc = proc
        self.frames = Queue()
        self.pending = []
        self.sessions = 0
        self.changes = 0
        self.send(port=client.port, authorization=client.authorization())
        Thread(target=self.read, daemon=True).start()
        self.hello = self.take("ForceKeepAlive")["Data"] == 60

    def read(self):
        for line in self.proc.stdout:
            self.frames.put(line)
        self.frames.put(None)

    def send(self, **fields):
        self.proc.stdin.write(json.dumps(fields) + "\n")
        self.proc.stdin.flush()

    def take(self, kind, accept=lambda frame: True):
        # The first Sessions frame can beat the keep-alive confirming the subscription.
        for index, frame in enumerate(self.pending):
            if frame["MessageType"] == kind and accept(frame):
                return self.pending.pop(index)
        deadline = time.monotonic() + 6
        while time.monotonic() < deadline:
            try:
                line = self.frames.get(timeout=max(0, deadline - time.monotonic()))
            except Empty:
                break
            if line is None:
                raise FixtureError("socket helper stopped")
            frame = json.loads(line)
            if frame.get("MessageType") == "Sessions":
                self.sessions += 1
            if frame.get("MessageType") == "UserDataChanged":
                self.changes += 1
            if frame.get("MessageType") == kind and accept(frame):
                return frame
            if "closed" in frame:
                if kind == "close":
                    return frame
                raise FixtureError("socket closed before " + kind)
            self.pending.append(frame)
        raise FixtureError("waiting for " + kind)

    def commands(self, alpha):
        return [m for f in self.drain() if (m := command(f, alpha))]

    def drain(self):
        self.send(MessageType="KeepAlive")
        self.take("KeepAlive")
        frames, self.pending = self.pending, []
        return frames


@contextmanager
def connected(client):
    with subprocess.Popen(
        ["bun", HERE / "player.mjs"],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
        text=True,
        env={"PATH": os.environ["PATH"], "NO_PROXY": "127.0.0.1"},
    ) as proc:
        try:
            yield Player(proc, client)
        finally:
            proc.stdin.close()
            try:
                proc.wait(timeout=2)
            except subprocess.TimeoutExpired:
                proc.kill()


def sign_in(owner, device):
    client = Client(owner.port, owner.bosh, owner.name)
    client.password = owner.password
    client.device = device
    client.auth = client.login()
    return client


def listing(rows, clients):
    """Only fixture labels may stand for a session. Check the account as well as the device."""
    found = []
    for row in rows:
        label = next((k for k, c in clients.items() if c.device == row["DeviceId"]), "unknown")
        if label in clients:
            c = clients[label]
            if row["UserId"] != c.user or row["Id"] != c.auth.data["SessionInfo"]["Id"]:
                raise FixtureError("wrong session identity")
        found.append(label)
    return sorted(found)


def command(frame, alpha):
    kind = frame["MessageType"]
    data = frame.get("Data") or {}
    if kind == "Play":
        return {
            "playNow": data.get("PlayCommand") == "PlayNow",
            "alpha": data.get("ItemIds") == [alpha],
            "start": data.get("StartPositionTicks") == 90000000,
        }
    if kind == "Playstate":
        name = data.get("Command")
        result = {"playstate": name if name in ("Pause", "Unpause", "Seek", "Stop") else "unknown"}
        if name == "Seek":
            result["seek"] = data.get("SeekPositionTicks") == 40000000
        return result
    if kind == "GeneralCommand":
        name = data.get("Name")
        expected = {
            "DisplayMessage": {"Header": "Audit", "Text": "Hello", "TimeoutMs": "4000"},
            "DisplayContent": {"ItemId": alpha, "ItemName": "Audit Alpha", "ItemType": "Movie"},
            "GoHome": {},
            "SetVolume": {"Volume": "35"},
        }
        if name == "DisplayContent":
            args = data.get("Arguments")
            if args == {"ItemId": alpha, "ItemName": "Stale", "ItemType": "Series"}:
                return {"general": name, "arguments": "supplied"}
            if args == expected[name] | {"ItemId": MISSING}:
                return {"general": name, "arguments": "missing"}
        if name in expected:
            return {"general": name, "arguments": data.get("Arguments") == expected[name]}
        return {"general": "unknown"}
    if kind not in ("Sessions", "UserDataChanged", "LibraryChanged"):
        return {"unexpected": True}


def deliveries(sockets, alpha):
    # A 204 can mean no action at all. Read through a keep-alive on every connection.
    # Stay below Bosh's five messages per second after the initial burst.
    time.sleep(0.21)
    return {name: messages for name, sock in sockets.items() if (messages := sock.commands(alpha))}


def controls(p, owner, other, target, sockets, view):
    def action(n, label, *, actor=owner, query="", body=None, command_name="", session=target):
        p(n, "D2", "x-" + label, query, actor=actor, id=session, command=command_name, user=other.user, body=body)
        p.results[p.current][-1]["delivery"] = deliveries(sockets, owner.alpha)

    action(122, "play", query=f"playCommand=PlayNow&itemIds={owner.alpha}&startPositionTicks=90000000")
    action(123, "pause", command_name="Pause")
    action(123, "seek", command_name="Seek", query="seekPositionTicks=40000000")
    action(123, "resume", command_name="Unpause")
    action(124, "volume", body={"Name": "SetVolume", "Arguments": {"Volume": "35"}})
    action(126, "message", body={"Header": "Audit", "Text": "Hello", "TimeoutMs": 4000})
    action(123, "other-account", actor=other, command_name="Stop")
    action(126, "other-account", actor=other, body={"Text": "Hello"})

    for field in view:
        action(127, "without-" + field, query=urlencode({k: v for k, v in view.items() if k != field}))
    action(127, "blank", query=urlencode(view | {"itemName": " "}))
    action(127, "invalid", query=urlencode(view | {"itemType": "Invalid"}))
    action(127, "missing-session", session=MISSING, query=urlencode(view))
    action(127, "other-account", actor=other, query=urlencode(view))

    action(128, "system", command_name="GoHome")
    action(129, "add")
    action(130, "remove")


def session_events(p, bosh):
    # A password change revokes the other sign-ins, so give these players their own server.
    with TemporaryDirectory() as tmp:
        root = Path(tmp).resolve()
        movies(root / "Movies")
        with server(root / "server", bosh) as owner:
            owner.auth = owner.login()
            library(owner, root / "Movies")
            players(p, owner)


def players(p, owner):
    screen = sign_in(owner, "screen")
    second = sign_in(owner, "second")
    other = member(owner)
    clients = {"remote": owner, "screen": screen, "second": second, "member": other}
    target = screen.auth.data["SessionInfo"]["Id"]
    caps = {
        "SupportsMediaControl": True,
        "PlayableMediaTypes": ["Video"],
        "SupportedCommands": ["DisplayMessage", "SetVolume", "DisplayContent"],
    }
    basic = "SupportsMediaControl=true&PlayableMediaTypes=Video&SupportedCommands=DisplayMessage"
    p(120, "U1", "x-second", basic, actor=second)
    other.setup("POST", "/Sessions/Capabilities?" + basic)

    view = {"itemId": owner.alpha, "itemName": "Audit Alpha", "itemType": "Movie"}

    def browse(label, actor, player, **changes):
        session = player.auth.data["SessionInfo"]["Id"]
        path = f"/Sessions/{session}/Viewing?" + urlencode(view | changes)
        response = actor.request("POST", path)
        p(127, "D2", "x-" + label, response=response)
        p.results[p.current][-1].update(
            delivery=deliveries(sockets, owner.alpha),
            metadata=any(value.encode() in response.body for value in (owner.alpha, "Audit Alpha", "Stale")),
        )

    def sessions(label, caller=owner, query=""):
        p.current = "b119.x-" + label
        r = caller.request("GET", "/Sessions" + query)
        record(p, 119, label, r, sessions=listing(r.data, clients))
        return r.data

    with connected(second) as peer, connected(other) as outsider:
        with connected(screen) as selected:
            sockets = {"screen": selected, "second": peer, "member": outsider}
            for sock in sockets.values():
                sock.send(MessageType="SessionsStart", Data="0,1000")
                sock.send(MessageType="KeepAlive")
                sock.take("KeepAlive")
            # Jellyfin sends on a change. Bosh can also send an initial list before this write.
            p(121, "U1", "x-screen", actor=screen, body=caps)
            feeds = {}
            for name, sock in sockets.items():
                def ready(frame):
                    return name == "member" or any(
                        r["Id"] == target and r["SupportsMediaControl"] for r in frame["Data"]
                    )

                feeds[name] = listing(sock.take("Sessions", ready)["Data"], clients)
                sock.send(MessageType="SessionsStop")
                sock.drain()
                sock.sessions = 0
            p.results[p.current][-1].update(subscriptions=feeds, keepAlive=all(s.hello for s in sockets.values()))
            rows = sessions("connected")
            for name, c in (("screen", screen), ("second", second)):
                row = next(r for r in rows if r["DeviceId"] == c.device)
                p.results[p.current][-1][name] = {
                    "control": safe(row["SupportsMediaControl"]),
                    "remote": safe(row["SupportsRemoteControl"]),
                    "video": row["PlayableMediaTypes"] == ["Video"],
                    "volume": "SetVolume" in row["SupportedCommands"],
                    "messages": "DisplayMessage" in row["SupportedCommands"],
                    "browse": "DisplayContent" in row["SupportedCommands"],
                }
            sessions("member", other)
            sessions("controllable", query="?ControllableByUserId=" + owner.user)
            sessions("device", query="?DeviceId=" + screen.device)
            p.current = "favorite"
            favorite = owner.request("POST", "/UserFavoriteItems/" + owner.alpha)
            heard = {}
            for name, sock in sockets.items():
                frames = [] if name == "member" else [sock.take("UserDataChanged")]
                frames.extend(sock.drain())
                for frame in frames:
                    if frame["MessageType"] == "UserDataChanged":
                        data = frame["Data"]
                        heard[name] = data["UserId"] == owner.user and any(
                            v.get("ItemId") == owner.alpha and v.get("IsFavorite") is True for v in data["UserDataList"]
                        )
            record(p, 8, "event", favorite, favorite=heard)
            play = new_play(screen, owner.alpha)
            body = {"PlaySessionId": play, "ItemId": owner.alpha, "PositionTicks": 40000000, "IsPaused": True}
            p(79, "U1", "x-screen", actor=screen, body=body)
            for label, query in (
                ("blank", "playSessionId=%20"),
                ("body", ""),
                ("stale", "playSessionId=" + MISSING),
                ("current", "playSessionId=" + play),
            ):
                p(82, "B6", "x-" + label, query, actor=screen, body=body if label == "body" else None)
            row = next(r for r in sessions("paused") if r["Id"] == target)
            p.results[p.current][-1].update(
                alpha=row["NowPlayingItem"]["Id"] == owner.alpha,
                paused=safe(row["PlayState"]["IsPaused"]),
                position=row["PlayState"]["PositionTicks"] == 40000000,
            )
            browse("complete", owner, screen)
            browse("stale-metadata", owner, screen, itemName="Stale", itemType="Series")
            browse("missing-item", owner, screen, itemId=MISSING)
            browse("unsupported", owner, second)
            screen.setup("POST", "/Sessions/Capabilities?" + basic)
            browse("withdrawn", owner, screen)
            screen.setup("POST", "/Sessions/Capabilities/Full", caps | {"SupportsMediaControl": False})
            browse("no-control", owner, screen)
            screen.setup("POST", "/Sessions/Capabilities/Full", caps)
            controls(p, owner, other, target, sockets, view)
            p(81, "U1", "x-screen", actor=screen, body=body)
            for sock in sockets.values():
                sock.drain()
            p.results[p.current][-1].update(
                stillSubscribed=[name for name, sock in sockets.items() if sock.sessions],
                memberUpdates=outsider.changes,
            )

        with connected(screen) as selected:
            sessions("reconnected", query="?DeviceId=" + screen.device)
            if owner.bosh:
                # The reconnect clears stale SyncPlay membership before any remote command.
                reset = selected.take("SyncPlayGroupUpdate")
                p.results[p.current][-1]["syncPlayReset"] = reset["Data"] == {
                    "GroupId": "0" * 32, "Type": "NotInGroup", "Data": None
                }
            p(123, "U1", "x-reconnected", actor=owner, id=target, command="Stop")
            sockets["screen"] = selected
            p.results[p.current][-1]["delivery"] = deliveries(sockets, owner.alpha)
            browse("reconnected", owner, screen)
            p(155, "U1", "x-screen", actor=screen)
            ended(p, screen, selected, "logout")
            sessions("logout")
        del sockets["screen"]
        browse("logged-out", owner, screen)
        other.setup("POST", "/Sessions/Capabilities/Full", caps)
        second.setup("POST", "/Sessions/Capabilities/Full", caps)
        remote = sign_in(other, "member-remote")
        browse("member-visible", remote, other)
        restrict(owner, other)
        if not owner.bosh:
            outsider.take("UserUpdated")
        for client in (other, remote):
            if client.setup("GET", "/Items?" + MOVIES)["Items"]:
                raise FixtureError("member library still visible")
        for label, actor, player in (
            ("hidden-both", remote, other),
            ("hidden-player", owner, other),
            ("hidden-remote", other, second),
        ):
            browse(label, actor, player)
        remote.setup("POST", "/Sessions/Logout")
        p(159, "U1", "x-revoke", actor=owner, body={"CurrentPw": owner.password, "NewPw": secrets.token_urlsafe(24)})
        ended(p, second, peer, "revoked")
        del sockets["second"]
        browse("revoked-player", owner, second)
        browse("revoked-remote", second, other)
        sessions("revoked")


def ended(p, client, sock, label):
    p.results[p.current][-1]["close"] = sock.take("close")["closed"]
    p(152, "U1", "x-" + label, actor=client)
    p(136, "U1", "x-" + label, actor=client)
