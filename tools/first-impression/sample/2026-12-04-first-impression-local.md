# First impression: local, 2026-12-04

> **Local run.** Taken on a development computer against a Bosh it ran itself, to test the script:
> not a measurement of real hardware.

- **Bosh**: 0.0.0, commit `ffc28de6`
- **Script**: commit `f75f4b7a`
- **Runs**: 3 of each; cold API requests after 10 s idle
- **Server**: not read (no SSH)
- **Transcoder**: FFmpeg 9.0.2, hardware: h264_videotoolbox, hevc_videotoolbox, up to 4 conversions at once

Times are from the request going out to the moment named; *first* is the first run's.

## First scan of the test library

| Measurement | Runs | First | Median | Worst | Conditions |
|---|---|---|---|---|---|
| `scan.titles` | 3 | 278 ms | 278 ms | 279 ms | library added → its first title listed |
| `scan.read` | 3 | 273 ms | 273 ms | 274 ms | → every file read (probed) |
| `scan.posters` | 3 | 279 ms | 279 ms | 281 ms | → the first poster loaded |
| `scan.identified` | 0 | – | – | – | → every file identified (matched or waiting for a match) |
| `scan.artwork` | 0 | – | – | – | → every file's artwork fetched |

## First posters

| Measurement | Runs | First | Median | Worst | Conditions |
|---|---|---|---|---|---|
| `posters.home` | 3 | 14 ms | 14 ms | 14 ms | Home asked → its hero's backdrop and first 20 posters loaded (6 at a time) |
| `posters.library` | 3 | 11 ms | 11 ms | 11 ms | library page asked → its first 20 posters loaded (6 at a time) |

## Home and library pages

| Measurement | Runs | First | Median | Worst | Conditions |
|---|---|---|---|---|---|
| `pages.home.cold` | 3 | 9 ms | 9 ms | 65 ms | `/api/v1/home`, the first request after 10 s idle |
| `pages.home.warm` | 3 | 8 ms | 8 ms | 19 ms | `/api/v1/home`, asked again at once |
| `pages.library_home.cold` | 3 | 20 ms | 125 ms | 150 ms | `/api/v1/libraries/{id}/home`, after 10 s idle |
| `pages.library_home.warm` | 3 | 19 ms | 26 ms | 57 ms | the library's home, asked again at once |
| `pages.browse` | 3 | 5 ms | 5 ms | 6 ms | a library page of 100: its biggest genre, not started, by title |
| `pages.details` | 3 | 4 ms | 4 ms | 4 ms | `/api/v1/works/{id}`: a title's details, a different title each run |
| `pages.search` | 3 | 4 ms | 4 ms | 4 ms | `/api/v1/search`: a word from a title, as typed in full |

## Play start

| Measurement | Runs | First | Median | Worst | Conditions |
|---|---|---|---|---|---|
| `play.direct.cold.decision` | 3 | 4 ms | 4 ms | 4 ms | Play asked → the decision; a title not played in this run |
| `play.direct.cold.first_bytes` | 3 | 6 ms | 6 ms | 6 ms | → the file's first bytes |
| `play.direct.cold.first_mib` | 3 | 7 ms | 7 ms | 7 ms | → its first MiB (what a browser buffers before the first frame) |
| `play.direct.warm.decision` | 3 | 4 ms | 4 ms | 4 ms | the same title again at once → the decision |
| `play.direct.warm.first_bytes` | 3 | 5 ms | 5 ms | 5 ms | → the file's first bytes |
| `play.direct.warm.first_mib` | 3 | 5 ms | 5 ms | 6 ms | → its first MiB |
| `play.convert.cold.decision` | 3 | 6 ms | 6 ms | 7 ms | Play asked, converted → the decision; a title not played in this run |
| `play.convert.cold.first_segment` | 3 | 1.61 s | 1.53 s | 1.61 s | → the first media segment in (init too, for fMP4) |
| `play.convert.warm.decision` | 3 | 6 ms | 6 ms | 7 ms | the same title again at once → the decision |
| `play.convert.warm.first_segment` | 3 | 1.53 s | 1.52 s | 1.53 s | → the first media segment in |

Cold plays were of titles this run hadn't read; the disks weren't waited for, so a file may have been in the server's memory and the disks awake.

## Live TV

| Measurement | Runs | First | Median | Worst | Conditions |
|---|---|---|---|---|---|
| `live.guide` | 3 | 2 ms | 2 ms | 2 ms | the guide: 100 channels, the next 3 hours |
| `live.tune` | 3 | 1.21 s | 1.20 s | 1.21 s | a channel asked → its first stream bytes (MPEG-TS) or first segment (HLS) |

## The web app's first load

| Measurement | Runs | First | Median | Worst | Conditions |
|---|---|---|---|---|---|
| `web.cold` | 3 | 27 ms | 27 ms | 28 ms | page, scripts and styles, Home's API requests, hero and first 20 posters; nothing cached |
| `web.cached` | 3 | 12 ms | 13 ms | 14 ms | the same with the browser's cache: hashed files from it, the rest checked again |

| | Requests | Downloaded | Of it, the app's files |
|---|---|---|---|
| cold | 30 | 1.07 MiB | 1.03 MiB |
| cached | 11 | 9.4 KiB | 0.0 KiB |

The app's files, cold:

| File | Size | Cached as |
|---|---|---|
| `/assets/index-j8Mg6kaD.js` | 532.4 KiB | public, max-age=31536000, immutable |
| `/assets/format-DhiqHHhp.js` | 302.8 KiB | public, max-age=31536000, immutable |
| `/assets/index-BcjYyWZG.css` | 182.6 KiB | public, max-age=31536000, immutable |
| `/assets/theme-B4aIGeAf.js` | 15.1 KiB | public, max-age=31536000, immutable |
| `/assets/theme-DOxYD1YJ.css` | 6.4 KiB | public, max-age=31536000, immutable |
| `/brand/apple-touch-icon.png` | 4.4 KiB | no-cache |
| `/theme.js` | 1.6 KiB | no-cache |
| `/assets/format-DdOEdsgK.css` | 1.5 KiB | public, max-age=31536000, immutable |
| `/` | 1.1 KiB | no-cache |
| `/manifest.webmanifest` | 0.8 KiB | no-cache |
| `/assets/rolldown-runtime-WkwZ5CU-.js` | 0.6 KiB | public, max-age=31536000, immutable |
| `/brand/icon.svg` | 0.4 KiB | no-cache |

Modeled from `index.html` and the requests the web client's Home makes (HOME_API_STEPS in the script), not a browser: scripts loaded later by the page, fonts and the event stream aren't counted. Sizes are as sent: the server doesn't compress.

## Notes

- Local run on an Apple-silicon Mac: a debug build of Bosh serving 12 generated 20–31 s H.264 clips (and 6 in the test folder) from an SSD, with posters and NFOs beside them.
- A build without a TMDB key: nothing is identified online, so scan.identified and scan.artwork never come; posters are the local ones.
- Live TV: an M3U provider of three 2-minute test streams served on this computer, with no guide data.
- Scan run 1: nothing changed for 20 s; stopped waiting.
- Scan run 1: `scan.identified` didn't happen.
- Scan run 1: `scan.artwork` didn't happen.
- Scan run 2: nothing changed for 20 s; stopped waiting.
- Scan run 2: `scan.identified` didn't happen.
- Scan run 2: `scan.artwork` didn't happen.
- Scan run 3: nothing changed for 20 s; stopped waiting.
- Scan run 3: `scan.identified` didn't happen.
- Scan run 3: `scan.artwork` didn't happen.
- Test library: 6 files, 6 titles, kind `movies`. Run 1 is the true first scan; later runs find the provider's answers and pictures in the server's caches.
