"""Select client-visible fields and replace generated values with fixture identities."""

import json
import re
import subprocess
from datetime import UTC, datetime

from inventory import inventory
from servers import MISSING

ROUTES = inventory()


class Probe:
    def __init__(self, owner):
        self.owner = owner
        self.results = {}
        self.entries = {}
        self.folders = {}
        self.live_ids = {}
        self.current = ""

    def __call__(self, n, reason, label="", query="", *, actor=None, body=None, response=None, headers=None, **values):
        method, template = ROUTES[n]
        self.current = key = f"b{n}" + ("." + label if label else "")
        if key in self.results:
            raise ValueError("duplicate case")
        c = self.owner
        params = {
            "user": c.user,
            "id": c.alpha,
            "kind": "Primary",
            "index": 0,
            "name": "Unknown",
            "key": MISSING,
            "width": 320,
            "file": "0.ts",
            "ticks": 0,
            "source": c.source,
        }
        path = template.format(**(params | values))
        if query:
            path += "?" + query
        if response is None:
            response = (actor or c).request(method, path, body, headers)
        observed = self.observe(n, response)
        if response.status >= 400 and reason in ("B3", "B4", "B5", "D3"):
            observed.update(problem(response))
        self.results[key] = (self.area, f"{method} {template}", reason, observed)
        return response.data

    def identity(self, value):
        for attr in (
            "user", "other", "viewer", "alpha", "beta", "view", "shorts", "collection", "playlist", "source", "empty", "public",
        ):
            if value and value == getattr(self.owner, attr, None):
                return attr
        return self.folders.get(value, "unmapped")

    def remember_folder(self, value):
        self.folders.setdefault(value, "folder-" + str(len(self.folders) + 1))

    def item(self, obj, *, ancestor=False):
        fields = pick(obj, "Name Type CollectionType ProductionYear RunTimeTicks CanDelete CanDownload")
        # The playlist duration is recalculated in the background after a rename.
        if obj.get("Type") == "Playlist":
            fields.pop("RunTimeTicks", None)
        if "Id" in obj:
            if obj.get("CollectionType") in ("playlists", "boxsets"):
                self.remember_folder(obj["Id"])
            fields["Id"] = self.identity(obj["Id"])
        if ancestor or self.area == "navigation":
            fields.update(pick(obj, "IsFolder LocationType"))
            if "ParentId" in obj:
                fields["ParentId"] = self.identity(obj["ParentId"])
        if "PlaylistItemId" in obj:
            entry = obj["PlaylistItemId"]
            fields["entry"] = self.entries.setdefault(entry, len(self.entries) + 1) if entry else None
            if self.area in ("lists", "access"):
                fields["entryIsWork"] = bool(entry and entry == obj.get("Id"))
        if "UserData" in obj:
            fields["UserData"] = self.state(obj["UserData"])
        if "ImageTags" in obj:
            fields["ImageTags"] = len(obj["ImageTags"])
        if "Path" in obj:
            fields["Path"] = path_kind(obj["Path"])
        if "MediaSources" in obj:
            fields["sourcePaths"] = [path_kind(s.get("Path")) for s in obj["MediaSources"]]
        return fields

    def state(self, obj):
        if obj is None:
            return None
        fields = pick(obj, "Played PlayCount PlaybackPositionTicks PlayedPercentage IsFavorite Rating Likes")
        if "ItemId" in obj:
            fields["ItemId"] = self.identity(obj["ItemId"])
        if "LastPlayedDate" in obj:
            fields["LastPlayedDate"] = played_date(obj["LastPlayedDate"], generated=self.area == "playback")
        return fields

    def user(self, obj):
        config = obj.get("Configuration", {})
        fields = {
            "Id": self.identity(obj.get("Id")),
            **pick(obj, "Name HasPassword"),
            **pick(obj.get("Policy", {}), "IsAdministrator EnableContentDeletion"),
            **pick(config, "EnableNextEpisodeAutoPlay PlayDefaultAudioTrack"),
        }
        if self.area == "account":
            fields.update(pick(config, "AudioLanguagePreference SubtitleLanguagePreference SubtitleMode"))
            if "OrderedViews" in config:
                fields["OrderedViews"] = [self.identity(value) for value in config["OrderedViews"]]
        if "MyMediaExcludes" in config:
            fields["MyMediaExcludes"] = [self.identity(value) for value in config["MyMediaExcludes"]]
        return fields

    def page(self, obj):
        fields = pick(obj, "TotalRecordCount StartIndex")
        if "Items" in obj:
            fields["Items"] = [self.item(row) for row in obj["Items"]]
        return fields

    def observe(self, n, response):
        r = response
        headers = r.headers
        result = {"status": r.status}
        if r.status == 405:
            result["allow"] = safe(headers.get("Allow"))
        if r.status >= 400 or r.status == 204:
            return result
        if n == 136:
            result.update(upgrade=safe(headers.get("Upgrade")), accept=bool(headers.get("Sec-WebSocket-Accept")))
            return result
        result["type"] = safe(r.mime)
        if n in (43, 44, 45, 46, 161, 162):
            result.update(picture(r))
        elif n in (86, 88, 89, 94, 95):
            result.update(bytes=len(r.body), length=int(headers.get("Content-Length", -1)))
            if n != 86:
                result.update(
                    ranges=safe(headers.get("Accept-Ranges")),
                    range=headers.get("Content-Range") == f"bytes 0-15/{self.owner.size}",
                    mp4=r.body[4:8] == b"ftyp",
                )
        elif n in (140, 141):
            result["ping"] = r.mime == "application/json" and r.body == b'"Jellyfin Server"'
            result["utf8"] = headers.get("Content-Type") == f"{r.mime}; charset=utf-8"
        elif n in (144, 145):
            result["bytes"] = len(r.body)
            result["utf8"] = headers.get("Content-Type") == f"{r.mime}; charset=utf-8"
        elif n == 137:
            result["playlist"] = r.body.startswith(b"#EXTM3U")
        else:
            result["body"] = self.payload(n, r.data)
        return result

    def payload(self, n, obj):
        if obj is None or isinstance(obj, bool):
            return obj
        if n == 169:
            times = [datetime.fromisoformat(obj[key]) for key in ("RequestReceptionTime", "ResponseTransmissionTime")]
            return {"utc": times[0] <= times[1] and all(t.tzinfo == UTC for t in times)}
        if n in (0, 1):
            if n == 1 and "Genres" in obj:
                obj = obj | {"Genres": [genre["Name"] for genre in obj["Genres"]]}
            fields = pick(obj, "Years Genres Tags OfficialRatings")
            for key in ("AudioLanguages", "SubtitleLanguages"):
                if key in obj:
                    fields[key] = [pick(track, "Name Value") for track in obj[key]]
            return fields
        if n in (*range(8, 20), 165, 166, 167, 168):
            return self.state(obj)
        if n in (28, 30):
            return self.item(obj)
        if n == 39 and not isinstance(obj, list):
            return {
                k: self.page(obj[k]) | {"owner": "empty" if obj[k].get("OwnerId") == "0" * 32
                                        else self.identity(obj[k].get("OwnerId"))}
                for k in ("ThemeVideosResult", "ThemeSongsResult", "SoundtrackSongsResult")
                if k in obj
            }
        if n == 42:
            # Parents can occur later in the same chain.
            for folder in obj:
                if folder.get("Type") in ("AggregateFolder", "UserRootFolder"):
                    self.remember_folder(folder["Id"])
            return [self.item(folder, ancestor=True) for folder in obj]
        if n in (51, 55):
            return {"created": bool(re.fullmatch(r"[a-fA-F0-9]{32}", obj.get("Id", "")))}
        if n == 56:
            return {**pick(obj, "OpenAccess Shares"), "ItemIds": [self.identity(i) for i in obj["ItemIds"]]}
        if n == 63:
            return {**pick(obj, "CanEdit"), "UserId": self.identity(obj.get("UserId"))}
        if n == 66:
            return {**pick(obj, "IsEnabled"), "services": len(obj["Services"])}
        if n == 67:
            return {"window": iso(obj["StartDate"]) and iso(obj["EndDate"]) and obj["StartDate"] < obj["EndDate"]}
        if n in (68, 69, 70, 71, 72, 73, 102, 105, 108, 110, 113, 117):
            def entry(item):
                fields = pick(item, "Name Type IsMovie IsSeries IsRepeat Status PrePaddingSeconds PostPaddingSeconds "
                                    "KeepUpTo RecordAnyChannel RecordNewOnly CanDelete")
                for key in ("Id", "ChannelId", "ProgramId", "SeriesTimerId"):
                    if key in item:
                        fields[key] = self.live_ids.get(item[key], "unmapped") if item[key] else None
                return fields

            if "Items" not in obj:
                return entry(obj)
            return {**pick(obj, "TotalRecordCount StartIndex"), "Items": [entry(item) for item in obj["Items"]]}
        if n == 74:
            source = obj["MediaSource"]
            return {**pick(source, "RequiresOpening RequiresClosing"), "live": bool(source.get("LiveStreamId"))}
        if n in (84, 85):
            return [
                {
                    "Id": self.identity(s["Id"]),
                    "Path": path_kind(s.get("Path")),
                    **pick(s, "Container RunTimeTicks SupportsDirectPlay SupportsDirectStream SupportsTranscoding"),
                    "streams": [pick(track, "Index Type Codec Width Height Channels") for track in s["MediaStreams"]],
                }
                for s in obj["MediaSources"]
            ]
        if n in (97, 98, 99):
            return {
                **pick(obj, "Authenticated"),
                "code": bool(re.fullmatch(r"\d{6}", obj.get("Code", ""))),
                "secret": bool(obj.get("Secret")),
            }
        if n == 104:
            fields = pick(obj, "RecordAnyTime RecordAnyChannel RecordNewOnly SkipEpisodesInLibrary KeepUpTo "
                               "PrePaddingSeconds PostPaddingSeconds Priority KeepUntil DayPattern")
            fields["days"] = obj.get("Days") == [
                "Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"
            ]
            if "ProgramId" in obj:
                fields["program"] = self.live_ids.get(obj["ProgramId"], "unmapped")
                fields["channel"] = self.live_ids.get(obj.get("ChannelId"), "unmapped")
                fields["name"] = safe(obj.get("Name"))
            else:
                fields["generic"] = (
                    obj.get("ChannelId") == "0" * 32
                    and obj.get("StartDate") == obj.get("EndDate") == "0001-01-01T00:00:00.0000000Z"
                    and not any(key in obj for key in ("Name", "ChannelName", "Overview"))
                )
            return fields
        if n == 119:
            return [
                {"UserId": self.identity(i["UserId"]), **pick(i["Capabilities"], "SupportsMediaControl")} for i in obj
            ]
        if n in (138, 139):
            fields = pick(obj, "Version StartupWizardCompleted HasPendingRestart IsShuttingDown "
                               "SupportsLibraryMonitor CanSelfRestart CanLaunchWebBrowser HasUpdateAvailable")
            fields.update(
                product=obj.get("ProductName") == "Jellyfin Server",
                named=bool(obj.get("ServerName")),
                serverId=bool(re.fullmatch(r"[a-fA-F0-9]{32}", obj.get("Id", ""))),
                address="LocalAddress" in obj,
                paths=any(key.endswith("Path") for key in obj),
                os=bool(obj.get("OperatingSystem")),
            )
            if n == 139:
                receivers = obj.get("CastReceiverApplications", [])
                fields.update(
                    socketPort=obj.get("WebSocketPortNumber") == self.owner.port,
                    receivers=len(receivers),
                    stable={"Id": "F007D354", "Name": "Stable"} in receivers,
                )
            return fields
        if n == 142:
            return pick(obj, "IsLocal IsInNetwork")
        if n == 143:
            return pick(obj, "CustomCss LoginDisclaimer SplashscreenEnabled")
        if n in (146, 147, 148, 150):
            if not isinstance(obj, list):
                raise ValueError("expected list")
            fields = {"count": len(obj)}
            if n == 147:
                fields["synthetic"] = any(row.get("name") == "Audit" for row in obj)
            if n == 150:
                codes = {row.get("TwoLetterISOLanguageName"): row for row in obj}
                fields.update(
                    twoLetter=sum(len(code) == 2 for code in codes if code),
                    french=pick(codes.get("fr", {}), "ThreeLetterISOLanguageName ThreeLetterISOLanguageNames"),
                    abkhazian=codes.get("ab", {}).get("ThreeLetterISOLanguageName") == "abk",
                )
            return fields
        if n == 149:
            return {"fields": len(obj), **pick(obj, "EnableFallbackFont")}
        if n in (152, 154):
            return self.user(obj)
        if n == 153:
            return [self.user(user) for user in obj]
        if n == 156:
            prefs = pick(obj["CustomPrefs"], "audit homesection0")
            if obj["CustomPrefs"].get("audit") == "x" * 4097:
                prefs["audit"] = "4097 bytes"
            return {
                **pick(obj, "Id Client SortBy SortOrder"),
                "prefs": prefs,
                "count": len(obj["CustomPrefs"]),
            }
        if n in (101, 158):
            return {"token": bool(obj["AccessToken"]), "user": self.user(obj["User"])}
        if isinstance(obj, list):
            return [self.item(i) for i in obj]
        return self.page(obj)


def picture(response):
    fields = {
        "empty": not response.body,
        "etag": bool(response.headers.get("ETag")),
        "private": "private" in response.headers.get("Cache-Control", ""),
    }
    if response.body:
        streams = json.loads(subprocess.check_output(
            ["ffprobe", "-f", "image2pipe", "-count_frames",
             "-show_entries", "stream=codec_name,width,height,nb_read_frames", "-of", "json", "pipe:0"],
            input=response.body, stderr=subprocess.DEVNULL,
        ))["streams"]
        stream, = streams
        if stream.get("nb_read_frames") != "1":
            raise ValueError("expected one decoded picture")
        fields.update(width=stream["width"], height=stream["height"], jpeg=stream["codec_name"] == "mjpeg")
    return fields


def problem(response):
    """Keep binding fields and the presence of messages, never their text or request identifiers."""
    result = {"type": safe(response.mime)}
    if not isinstance(response.data, dict):
        return result | {"message": bool(response.body.strip())}
    data = response.data
    section = {400: "1", 404: "5"}.get(response.status)
    result["problem"] = {
        "status": data.get("status") == response.status,
        "title": data.get("title") == {400: "One or more validation errors occurred.", 404: "Not Found"}.get(response.status),
        "type": data.get("type") == f"https://tools.ietf.org/html/rfc9110#section-15.5.{section}",
    }
    if "errors" in data:
        result["errors"] = {
            field if field in ("limit", "startIndex", "size", "isPlayed", "itemId", "$", "$.Key", "$.ItemId", "userDataDto") else "other":
                isinstance(messages, list) and bool(messages) and all(isinstance(m, str) and m.strip() for m in messages)
            for field, messages in data["errors"].items()
        }
    return result


# Never include arbitrary strings or keys from a response, even on failures.
WORDS = {
    "",
    "application/json",
    "application/octet-stream",
    "text/plain",
    "text/css",
    "video/mp4",
    "video/x-matroska",
    "video/mp2t",
    "image/jpeg",
    "text/vtt",
    "application/x-subrip",
    "NoCompatibleStream",
    "mkv",
    "ts",
    "http",
    "hls",
    "Subtitle",
    "External",
    "Embed",
    "srt",
    "subrip",
    "First",
    "Second",
    "Side",
    "End",
    "Intro",
    "Outro",
    "application/vnd.apple.mpegurl",
    "application/x-mpegURL",
    "bytes",
    "websocket",
    "GET",
    "POST",
    "Audit TV",
    "Audit Series",
    "Audit Movie",
    "TvChannel",
    "Program",
    "SeriesTimer",
    "Timer",
    "New",
    "Cancelled",
    "InProgress",
    "Completed",
    "UntilDeleted",
    "Daily",
    "Audit Alpha",
    "Audit Beta",
    "Movies",
    "Playlists",
    "Pair",
    "Renamed",
    "Private",
    "Public",
    "Empty",
    "Auditor",
    "Member",
    "Viewer",
    "Drama",
    "Sample",
    "PG",
    "PlaylistsFolder",
    "Collections",
    "Movie",
    "Episode",
    "Season",
    "BoxSet",
    "Playlist",
    "CollectionFolder",
    "UserRootFolder",
    "ManualPlaylistsFolder",
    "UserView",
    "AggregateFolder",
    "FileSystem",
    "Virtual",
    "Folder",
    "movies",
    "playlists",
    "boxsets",
    "Video",
    "Audio",
    "h264",
    "aac",
    "English",
    "English (eng)",
    "Undetermined (und)",
    "und",
    "mp4",
    "mov,mp4,m4a,3gp,3g2,mj2",
    "12.4.0",
    "SortName",
    "DateCreated",
    "Ascending",
    "Descending",
    "value",
    "audit",
    "emby",
    "usersettings",
    # Jellyfin 12.4's fixed IDs for audit and usersettings.
    "a1ffb02e-984d-04e7-b805-9fa1dfd1f045",
    "3ce5b65d-e116-d731-65d1-efc4a30ec35c",
    "client",
    "home",
    "member",
    "resume",
    "eng",
    "fre",
    "fra",
    "ger",
    "spa",
    "OriginalLanguage",
    "Default",
    "Smart",
    "Always",
    "OnlyForced",
}


def safe(value):
    if isinstance(value, list):
        return [safe(i) for i in value]
    if value is None or isinstance(value, (bool, int, float)):
        return value
    return value if isinstance(value, str) and value in WORDS else "other"


def pick(obj, names):
    return {key: safe(obj[key]) for key in names.split() if key in obj}


def path_kind(value):
    if not value:
        return "empty"
    if value in ("/Audit Alpha (2025).mp4", "/Audit Beta (2026).mp4", "/Audit Show S01E01.mp4"):
        return "filename"
    return "full"


def iso(value):
    return isinstance(value, str) and bool(re.fullmatch(r"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(?:\.\d{1,7})?Z", value))


def recent(value):
    return iso(value) and abs((datetime.now(UTC) - datetime.fromisoformat(value)).total_seconds()) < 180


def played_date(date, *, generated):
    # Explicit history imports retain all seven digits.
    if generated and recent(date):
        return "now"
    return date if date is None or iso(date) else "invalid"
