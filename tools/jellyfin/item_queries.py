"""Run python3 tools/jellyfin/item_queries.py from the root for populated B2 controls.

Use the same prerequisites as compare.py. Keep the NFO and show out of its bare movie library.
"""

import os
import shutil
import sys
from pathlib import Path
from tempfile import TemporaryDirectory
from urllib.parse import urlencode

from servers import MOVIES, FixtureError, build, library, movies, scan_idle, server, wait

NFO = """<movie><title>Audit Alpha</title><year>2025</year><plot>Plot</plot><genre>Drama</genre>
<tag>Sample</tag><mpaa>PG</mpaa><uniqueid type="imdb">tt1234567</uniqueid>
<uniqueid type="tmdb">12345</uniqueid><actor><name>Sample Actor</name></actor><lockdata>true</lockdata></movie>"""


def check(condition, label):
    if not condition:
        raise FixtureError(label)


def populated(c):
    for path in ("/Items", f"/Users/{c.user}/Items"):
        def finds(option, expected):
            page = c.setup("GET", f"{path}?{MOVIES}&{option}")
            check([item["Id"] for item in page["Items"]] == expected, option)
            check(page["TotalRecordCount"] == len(expected), option + " total")

        for key in ("HasOverview", "HasImdbId", "HasTmdbId", "HasOfficialRating", "IsLocked"):
            finds(key + "=true", [c.alpha])
            finds(key + "=false", [c.beta])
        finds("MinWidth=192", [c.beta])
        finds("MinHeight=128", [c.beta])
        finds("LocationTypes=FileSystem", [c.alpha, c.beta])
        finds("LocationTypes=Virtual", [])
        finds("LocationTypes=FileSystem,Virtual", [])
        finds("Person=Sample%20Actor", [c.alpha])
        finds("Person=Sample", [])
        finds("Person=sample%20actor", [])
        finds("Tags=Sample", [c.alpha])
        finds("Tags=sample", [c.alpha])
        finds("Tags=Sam", [])
        finds("Tags=Missing", [])
        page = c.setup("GET", f"{path}?{MOVIES}&Fields=Tags,People")
        alpha, beta = page["Items"]
        check(alpha["Tags"] == ["Sample"] and beta["Tags"] == [], "movie tags")
        check([p["Name"] for p in alpha["People"]] == ["Sample Actor"] and not beta["People"], "movie people")

    for parent in ("", "?ParentId=" + c.view):
        legacy = c.setup("GET", "/Items/Filters" + parent)
        current = c.setup("GET", "/Items/Filters2" + parent)
        tags = ["Sample"]
        check(legacy["Years"] == ([2025, 2026] if parent else []), "years")
        check(legacy["OfficialRatings"] == (["PG"] if parent else []), "ratings")
        check(legacy["Genres"] == (["Drama"] if parent else []), "genres")
        check(legacy["Tags"] == (tags if parent else []), "tags")
        check([genre["Name"] for genre in current["Genres"]] == ["Drama"], "Filters2 genres")
        check(current["Tags"] == tags, "Filters2 tags")


def scan_episodes(c, folder):
    if c.bosh:
        c.setup("POST", "/api/v1/libraries", {"name": "Shows", "kind": "shows", "locations": [{"root": str(folder)}]})
    else:
        wait("movies scan", lambda: scan_idle(c))
        query = urlencode({"name": "Shows", "collectionType": "tvshows", "paths": folder, "refreshLibrary": "false"})
        types = [{"Type": kind, "MetadataFetchers": [], "ImageFetchers": []} for kind in ("Series", "Season", "Episode")]
        options = {"EnableRealtimeMonitor": False, "EnableChapterImageExtraction": False, "TypeOptions": types}
        c.setup("POST", "/Library/VirtualFolders?" + query, {"LibraryOptions": options})
        wait("shows scan", lambda: scan_idle(c))
        c.setup("POST", "/Library/Refresh")

    def scanned():
        items = c.setup("GET", "/Items?Recursive=true&IncludeItemTypes=Episode")["Items"]
        return items if len(items) == 2 and (c.bosh or scan_idle(c)) else None

    def probed(item):
        detail = c.setup("GET", "/Items/" + item["Id"])
        return detail.get("RunTimeTicks") and len(detail.get("MediaStreams", [])) == 2

    # Discovery and video probing can each take a separate scan interval.
    first, second = wait("two episodes", scanned)
    check(first["SeriesId"] == second["SeriesId"], "one series")
    wait("episode tracks", lambda: probed(first) and probed(second))

    return first, second


def episodes(c, folder):
    first, second = scan_episodes(c, folder)

    def types(option):
        page = c.setup("GET", "/Items?Recursive=true&IncludeItemTypes=Series,Season,Episode&" + option)
        return sorted(row["Type"] for row in page["Items"])

    check(types("MinWidth=160") == ["Episode", "Episode"], "video dimensions")
    check("First" in (first["Name"], second["Name"]), "episode NFO title")
    check(types("HasOfficialRating=true") == ["Episode", "Season", "Series"], "episode rating")
    check(types("HasOfficialRating=false") == ["Episode"], "unrated episodes")
    for item in (first, second):
        rating = c.setup("GET", "/Items/" + item["Id"]).get("OfficialRating")
        check(rating == ("PG" if item["Name"] == "First" else None), "episode detail rating")
    path = "/Shows/" + first["SeriesId"] + "/Episodes"
    rows = c.setup("GET", path)["Items"]
    check(len(rows) == 2 and all("UserData" in row for row in rows), "episode user data")
    page = c.setup("GET", path + "?EnableUserData=false&EnableImages=false&EnableTotalRecordCount=false&Limit=1")
    check(page["TotalRecordCount"] == 2 and len(page["Items"]) == 1, "episode count")
    check(not {"UserData", "ImageTags", "BackdropImageTags"}.intersection(page["Items"][0]), "episode fields")
    return next(item for item in (first, second) if item["Name"] == "First")


def make_show(root, films):
    season = root / "Shows" / "Audit Show" / "Season 01"
    season.mkdir(parents=True)
    for n, movie in enumerate(sorted(films.glob("*.mp4")), 1):
        shutil.copy2(movie, season / f"Audit Show S01E0{n}.mp4")
    return season


def fixtures(root):
    films = root / "Movies"
    movies(films)
    nfo = films / "Audit Alpha (2025).nfo"
    nfo.write_text(NFO)
    os.utime(nfo, (1700000000,) * 2)
    season = make_show(root, films)
    episode = season / "Audit Show S01E01.nfo"
    episode.write_text(
        "<episodedetails><title>First</title><season>1</season><episode>1</episode><mpaa>PG</mpaa></episodedetails>"
    )
    # A fast scan can reach Shows before a newly written sidecar has settled.
    os.utime(episode, (1700000000,) * 2)
    return films


def main():
    build()
    with TemporaryDirectory() as tmp:
        root = Path(tmp).resolve()
        films = fixtures(root)
        for name in ("Bosh", "Jellyfin"):
            with server(root / name, name == "Bosh") as client:
                client.login()
                library(client, films)
                populated(client)
                episodes(client, root / "Shows")
                print(f"PASS {name} populated filters and episode pages")


if __name__ == "__main__":
    try:
        main()
    except FixtureError as error:
        sys.exit(f"FIXTURE {error}")
    except Exception as error:
        sys.exit(f"INCOMPLETE populated item queries ({type(error).__name__})")
