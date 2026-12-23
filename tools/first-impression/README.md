# First impression timings

`run.py` times what a new owner meets first on a real, modest server: a first scan, the first posters, Home and a
library, a title and search, starting a play with the disk asleep and awake, a Live TV channel change and the guide,
and the web app's first load. Each is run several times; the results file gives the first run, the median and the
worst, and the JSON beside it every sample with the conditions it was taken in, so a later version can be compared
with `run.py compare`.

It runs from a computer on the server's network, against Bosh's HTTP API, with Python 3.9 or later and nothing else
installed. Over SSH, as a user without root, it reads facts about the server: processor, cores, memory, system, Bosh's
package version, load, and the disks' reads and writes. SSH is optional; without it those are left out and cold plays
can't wait for the disks to sleep.

## What it changes on the server

Nothing, unless asked:

| Flag | Writes |
|---|---|
| `--scan-test-library` | Adds a library named `First impression test …` of `test_library.folder`, times its scan, and removes it, once per run. Needs the administrator's sign-in. |
| `--play-as-bench-user` | Plays titles as the bench user (a few seconds each, from the start, then stopped): they're in its history and in Activity. |
| `--watch-live-as-bench-user` | Watches Live TV channels as the bench user: they're its recently watched channels. |

The rest only reads, as the bench user. The bench user must be a member: the script refuses an administrator, so plays
never touch the owner's history and the bench user can't change settings.

Before adding the test library the script checks that its folder isn't, doesn't hold and isn't inside a folder of any
library already there, and that no test library from an earlier run is left. An interrupted run's test library is
removed with `run.py cleanup`, which removes only libraries with that name whose one folder is the test folder.

## Setting up

1. **A bench user.** In Settings → People, make a member (not an administrator), for example `bench`, and sign in as
   it once in the web client to set its password. It must see the libraries to be timed.
2. **A test folder** on the server for `--scan-test-library`: a copy of 10–20 movies in a folder no library uses,
   for example `/volume1/bench/first-impression`, each as it would arrive (a file, or a folder per movie). Bosh must
   be able to read it.
3. **SSH**, optional: the bench SSH key, for a user that can log in without a password. `ssh.disks` names the media
   disks as `/proc/diskstats` does (`sata1`, `sata2` on DSM 7; `sda`, `sdb` elsewhere): `cat /proc/diskstats` on
   the server lists them.
4. **The config**: copy `config.example.json` to `config.json` beside it (it's ignored by git) and fill it in, or set
   the environment variables below. Keep passwords in the environment rather than the file where you can.

| Setting | Environment | What it is |
|---|---|---|
| `server` | `BOSH_FI_SERVER` | Bosh's address, `http://…:2674` or `https://…` |
| `verify_tls` | | `false` to accept a certificate the computer doesn't trust (a self-signed one) |
| `bench_user.name`, `.password` | `BOSH_FI_BENCH_NAME`, `BOSH_FI_BENCH_PASSWORD` | The bench user |
| `admin.name`, `.password` | `BOSH_FI_ADMIN_NAME`, `BOSH_FI_ADMIN_PASSWORD` | An administrator, only for `--scan-test-library` and `cleanup`. The script signs in as the web client does, with a name and password, so an administrator with two-step sign-in can't be used: make another for the run |
| `ssh.target`, `.key`, `.port` | `BOSH_FI_SSH`, `BOSH_FI_SSH_KEY` | `user@host` for SSH, the key's path, and the port if not 22 |
| `ssh.disks` | | The media disks, for the disks' activity and `--wait-for-disk-sleep` |
| `test_library.folder`, `.kind` | `BOSH_FI_TEST_FOLDER` | The test folder, as the server sees it; its kind, `movies` (the default), `shows` or `videos` |
| `disk_sleep.idle_seconds`, `.max_wait_seconds` | | How long the disks must be idle before a cold play (longer than DSM's hibernation time; default 1260), and the longest wait (default 2400) |
| `label` | | Names the results file: `synology` gives `<date>-first-impression-synology.md` |
| `runs`, `idle_seconds` | | Runs of each measurement (default 5), and seconds idle before a cold API request (default 120) |
| `library` | | The library timed, by name or id; the first movie, show or video library otherwise |
| `search` | | What to search for; a word from a title otherwise |

`--config` (or `BOSH_FI_CONFIG`) reads another file.

## Running it

```sh
# Reads only: Home, the library, a title, search, the guide, the web app
tools/first-impression/run.py run

# Everything, cold plays waiting for the disks to sleep (with 5 runs and DSM's 20-minute hibernation, 4 hours or more: every cold play waits)
tools/first-impression/run.py run \
  --scan-test-library --play-as-bench-user --watch-live-as-bench-user --wait-for-disk-sleep

# Before and after a change
tools/first-impression/run.py compare bench-results/<before>.json bench-results/<after>.json
```

`--only scan,posters,pages,play,live,web` runs some of it, `--note` adds a line to the results' notes (`--note
"before ST1"`), and `--runs` and `--idle` override the config. The results name the commit the server says it was
built from; `--commit` gives it for a build that doesn't say. Results go to `bench-results/` at the repository root
(`--out` for another folder); a second run on a day adds `-2` to the name. Stopped early (^C, an error), a run still
writes what it measured.

## What each measurement is

Times run from the request going out to the moment named.

- **First scan** (`scan.*`): from adding the test library to its first title listed, every file read, the first
  poster loaded, every file identified (matched, or waiting for a match), and every file's artwork fetched, watched
  four times a second. Run 1 is the real first scan; later runs find the metadata provider's answers and the pictures
  in the server's caches. A server with no metadata provider never identifies: the run stops waiting once nothing has
  changed for `--scan-stall` seconds.
- **First posters** (`posters.*`): Home's answer, its hero's backdrop and its first 20 posters, or the library's
  first page and its first 20 posters, six at a time as a browser fetches them.
- **Home and the library's home** (`pages.*.cold`, `.warm`): the first request after `idle_seconds` with nothing
  asked, then the same again at once.
- **A library page** (`pages.browse`): 100 titles, filtered by its biggest genre and not started. The server sorts
  by title only, so that's the sort. **A title** (`pages.details`) and **search** (`pages.search`).
- **Play start** (`play.direct.*`, `play.convert.*`): from asking to play to the decision; for direct play, to the
  file's first byte and its first MiB (a browser reads the start of the file before its first frame); for a
  conversion, to the first media segment (and the init, for fMP4). A conversion is asked as a phone away from home
  would: 4 Mbps for a copy over 720 lines, 2 Mbps over 480, a smaller picture below that; a play the server doesn't
  convert isn't counted. Each `cold` play is of a title this run hasn't read; `warm` is the same title again at once.
  Which titles play as they are is asked before any is timed, on a device of its own (the container isn't shown to
  a member), so a direct play's cold decision follows an earlier one for the same title; its file isn't read by it.
- **Live TV** (`live.*`): the guide for 100 channels and the next 3 hours; a channel asked to its first stream bytes
  (MPEG-TS) or first segment (HLS), each after the one before.
- **The web app's first load** (`web.cold`, `web.cached`): `index.html`, the scripts, styles and icons it names,
  then Home's API requests in the order the web client can make them, then the hero's backdrop and first 20 posters; and the same again
  with a browser's cache (hashed files from it, the rest checked with their ETag). It's a model, not a browser:
  scripts the page loads later, fonts and the event stream aren't counted, and `HOME_API_STEPS` in the script is kept
  by hand.

## Cold disks without root

Dropping the page cache or spinning a disk down needs root, so a cold play is made two ways:

- **Always**: the title is one this run hasn't played, chosen at random from the library (`--seed` picks another
  set). Its file may still be in the server's memory from before the run.
- **With `--wait-for-disk-sleep`** (SSH and `ssh.disks` set): before each cold play, the script waits until the media
  disks have neither read nor written for `disk_sleep.idle_seconds`, read from `/proc/diskstats` over one SSH
  connection kept open (a new login can touch the disks). With DSM's hibernation set shorter than that, the disks are
  asleep. Each sample records `disks_idle_s`, how long they were idle; Bosh's own writes (its database, logs) can keep
  disks that hold its data awake, in which case the wait ends at `max_wait_seconds` and the sample says so.

Each results file says which was achieved: look at `disks_idle_s` in the JSON, and at the first-byte times, as a
disk spinning up takes seconds.

## The sample

[sample/](sample/) holds a run on a development computer against a Bosh it ran itself, to show what a results file
looks like. It's labeled local and measures no real hardware: real runs go in `bench-results/`.
