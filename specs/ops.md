# Running the server

Status: **draft**. The server implements [backups](#backups), [restoring](#restoring),
[recovery commands](#the-command-line), [time zone settings](#the-servers-time-zone),
[liveness and readiness checks](#health), [Activity metrics and history](#metrics),
[logs](#logs), [places for addresses](#places-for-addresses) and
[trusted proxies and address checks](remote.md). Sections and rows
marked planned aren't built.

Meets OPS-1 to OPS-3 and GEN-1 to GEN-3 in the
[overview](overview.md#operations-ops), and the platforms and start time in
its [quality targets](overview.md#quality-targets). Starts from Pley's data
folder, backups and clean-up ([STORAGE.md in
Pley](https://github.com/pley-media-server/pley/blob/master/docs/STORAGE.md))
and its packages ([deploy/README.md in
Pley](https://github.com/pley-media-server/pley/blob/master/deploy/README.md)).

What an owner installs and looks after: the programs, where they run,
their ports and settings, the data folder, backups and restoring, moving
to another computer, upgrades, logs, health and metrics, and disk space.

Contents: [Terms](#terms) · [What runs](#what-runs) ·
[Where it runs](#where-it-runs) · [Ports](#ports) ·
[Configuration](#configuration) · [The data folder](#the-data-folder) ·
[Keys](#keys) · [Backups](#backups) · [Restoring](#restoring) ·
[Moving to another computer](#moving-to-another-computer) ·
[Upgrades](#upgrades) · [Starting and stopping](#starting-and-stopping) ·
[Logs](#logs) · [Health](#health) · [Metrics](#metrics) ·
[Disk space](#disk-space) · [Clean-up](#clean-up) ·
[The database's statistics](#the-databases-statistics) ·
[The command line](#the-command-line) · [Support bundles](#support-bundles) ·
[Telemetry](#telemetry) · [Errors](#errors) · [Limits](#limits) ·
[Security](#security) · [Testing](#testing) · [Open questions](#open-questions)

## Terms

| Term | Meaning |
|---|---|
| Data folder | The one folder that holds everything the server keeps: database, keys, pictures, generated files, backups, logs |
| Managed transcoder | The transcoder the server starts and stops itself, from the same release, beside it |
| Backup | One checked file holding the database, the pictures and subtitles people uploaded and, with a passphrase, the server's keys |
| Before-upgrade backup | The backup made before a new version changes the database's schema |
| Support bundle | A file of logs and facts about the server, with nothing secret or personal, for asking for help |

## What runs

| Program | What | Runs as |
|---|---|---|
| `bosh` | The server: API, web client, Jellyfin-compatible API, scanning, Live TV, casting, and (planned) the Plex-compatible API and iroh with its relay | The owner's service account |
| `bosh-transcoder` | FFmpeg's only caller: probes, streams, conversions, previews ([playback.md](playback.md#the-transcoder)) | Started by the server, or on its own |
| `ffmpeg`, `ffprobe` | Run by the transcoder as programs, never linked | The transcoder's account |

- **Managed by default**: the server starts the transcoder beside it,
  on a local address with a token made at each start, restarts it if it
  stops, and stops it on the way out.
- **On its own**, optionally (planned): a transcoder on another computer (one with a
  GPU) or in another container, at an address and token set under
  Settings → Playback. The server checks its version at connect
  ([Upgrades](#upgrades)).
- One release carries both programs; they're always upgraded together.

## Where it runs

The [Packages workflow](../.github/workflows/packages.yml) builds archives for Linux,
macOS and Windows, the Docker image and the Synology package, and the
[release workflow](../docs/RELEASING.md) publishes them, all but Windows'
for now ([practices.md](practices.md#releases)). The Windows
installer and Unraid template in the version 1 plan are still to come.

| Where | How | Version 1 |
|---|---|---|
| Docker (x86-64, ARM64) | One image with both programs, FFmpeg and GPU drivers for Intel, AMD and NVIDIA, and on ARM64 Rockchip's MPP and RGA | Yes |
| Linux | Release archives (glibc and a static musl build) and a hardened systemd unit | Yes |
| macOS (Apple silicon) | Release archive and a launch agent; VideoToolbox | Yes |
| Windows (x86-64, ARM64) | An installer: a service or in the notification area, with FFmpeg and a firewall rule | Yes, both |
| Synology (Intel, DSM 7) | A package, from Pley's, around the static musl build, using SynoCommunity's FFmpeg (`ffmpeg8`, or `ffmpeg7`) and its video driver for Quick Sync ([deploy/synology](../deploy/synology/README.md)); tested on a NAS before each release | Yes |
| Unraid | A template for the Docker image | Yes |
| Raspberry Pi 4 and 5 | The ARM64 Docker image or Linux archive; no hardware encoder for video, so few conversions | Secondary tier; the Pi 4's iroh speed measured in phase 0 |
| Raspberry Pi 3 | The same, for a small library played directly; 1 GB of memory and no AES instructions | Best effort, secondary tier: the least it runs on |

- Each comes from Pley's packaging, renamed, with the same layout and the
  same tests in CI where they can run.
- **Checked on devices** in two tiers ([practices.md](practices.md#devices)):
  the Synology (package and Docker) and macOS (archive and Docker) are
  critical; Linux, Windows on x86-64 and ARM64, and the Pis are secondary.
  Windows on ARM64 is also built and tested in CI on Windows ARM runners.
- FFmpeg 8 or newer; the Docker image and the Windows installer bring
  their own. The Synology package takes SynoCommunity's, and runs with
  its FFmpeg 7 too, with less (no catching up at 2×, no shader cache:
  [docs/TRANSCODER.md](../docs/TRANSCODER.md)). The transcoder reports what the FFmpeg it found can do.
- Hardware it runs well on, memory and start time: the overview's
  [quality targets](overview.md#quality-targets), measured in CI and met
  on a Synology DS920+.

## Ports

| Port | For | Default |
|---|---|---|
| TCP 2674 | The web client, the API, the Jellyfin-compatible API, streams | On |
| UDP 2674 | iroh: pairings, and the relay's address discovery when the relay is on; forwarded by the router only with [port mapping](pairing.md#port-mapping), off by default | On (planned) |
| TCP 32400 | The Plex-compatible API on Plex's own port, for tools that assume it ([plex.md](plex.md#reaching-it)) | Off (planned) |
| UDP 7359 | Answering Jellyfin apps that look for servers on the network ([jellyfin.md](jellyfin.md#discovery)) | On |
| mDNS (UDP 5353) | Finding Cast and AirPlay devices ([casting.md](casting.md#finding-devices)), and, planned, paired servers on the same network ([pairing.md](pairing.md#connections)) | On; each use turned off on its own |
| SSDP (UDP 1900, multicast) | If DLNA is taken on: searching for DLNA TVs ([casting.md](casting.md#finding-devices)), searches sent and their answers read, nothing listened for; then answering TVs' searches ([casting.md](casting.md#tvs-browsing-the-server-later)) | With casting |

- **HTTP or HTTPS** on its TCP port. Today the server speaks plain HTTP.
  The plan is to serve HTTPS directly from
  a certificate and key the owner points it at (in the configuration
  file, [Configuration](#configuration)) and pick up renewed files
  without a restart. HTTPS can already
  come from a reverse proxy or Tailscale Serve, which bring their own
  certificates ([pairing.md](pairing.md#players-and-sources)), and are
  named in `trusted_proxies` so the server sees each client's own address
  ([Configuration](#configuration)); the docs
  give Caddy, nginx, Traefik and Tailscale Serve setups, with the paths
  the relay and the event stream need (`/relay`, long-lived connections,
  no buffering). Passkeys need HTTPS at a domain name one
  way or another ([accounts.md](accounts.md#passkeys)).
- **`Strict-Transport-Security: max-age=31536000`** on every answer the
  server sends over its own HTTPS, so a browser that reached it once that
  way never goes back to plain HTTP at that name for a year. Never over
  plain HTTP (a browser ignores it there, and it would say nothing true),
  never `includeSubDomains` (the owner's other names may not have HTTPS)
  and never `preload`: it's the name's owner's to ask for. Behind a proxy
  or Tailscale Serve, the connection the server sees is the proxy's, so
  the server can't vouch for what the browser was given: the proxy sends
  its own (Caddy and Tailscale Serve answer only HTTPS at that name
  anyway). Comes with the server's own HTTPS, which isn't built. Getting certificates itself
  (ACME) comes after version 1: for an away relay's address with the
  relay ([remote.md](remote.md#the-away-relay)), and for other addresses.
  Ways of reaching it from away, with their guides and the check, are in
  [remote.md](remote.md).
- The planned relay, when on, answers at `/relay` on the same TCP port, so a
  reverse proxy needs nothing extra.
- Every port can be changed; the server listens on every address unless
  told one.
- **HTTP/1 answers** write their header names title-cased
  (`Content-Length`, `Content-Range`, not `content-length`): older
  Samsung TVs read a file's size only from those written with capitals,
  and refuse every seek in a file whose size they don't know. HTTP's
  names are otherwise read in any case, so nothing else minds. A
  request's head not sent within 30 seconds (the first, or the next on a
  connection kept open) lets the connection go.

### Connections

The server takes at most so many connections at once on its TCP port, so
one client, or many, can't use up its file handles (the systemd unit
allows 65,536) and starve everyone else:

- **From one network on the internet, 256.** A network is an IPv4
  address, or an IPv6 address's /64 (one home's, which it may rotate
  through). That is far more than a household away from home sharing one
  address uses: a browser keeps six or so, and each stream, event stream,
  remote socket and download one.
- **From the internet in all, 4,096**, leaving the home room.
- **In all, 16,384**, from anywhere: a hard bound, so a flood through a
  proxy nearby that isn't named can't use up the file handles either.
- **Nearby peers** (this computer, its own addresses, the home network, a
  tailnet, 100.64.0.0/10, link-local) count in all alone, so a home's TVs, casting
  devices and players are held by nothing from the internet. It's by the
  address alone: the home's own global IPv6 prefix isn't nearby (on a
  hosted server, strangers share the server's /64), so devices at home
  reaching the server at its global IPv6 address count as one network on
  the internet, 256 together.
- **A proxy the owner named** ([remote.md](remote.md#named-proxies))
  counts in all, not by network: its connections are its clients'. A
  connection is counted before a request is read, so it's by the
  connection's peer: behind a proxy every connection comes from the
  proxy's address, and the forwarded client can't be known yet. A named
  proxy's clients are held to the limits on each request instead (the
  sign-in limits, [accounts.md](accounts.md#security)). A proxy on the
  internet that isn't named holds everyone behind it to 256 together,
  until it's named; one nearby counts in all alone. A router's hairpin
  that shows the home's devices at its public address holds them to 256
  together.
- **Past a cap**, a new connection is closed as it comes, unanswered;
  the ones open go on. The log says so once a run for each cap (`warn`),
  naming the network for the first, and suggesting naming the proxy.
  Connections end when their streams do, or 30 seconds after a request
  if the client sends no next one, so a cap reached frees itself.
- Fixed: no setting changes them. Connections through the away relay
  ([remote.md](remote.md#the-away-relay)) come over its own stream, not
  this port, and aren't counted here.

## Configuration

Two places, each for its own kind of setting:

- **The config file** (`bosh.toml` in the data folder), flags and
  environment variables (`BOSH_…`), for what's needed before the
  database opens or what an owner sets once from outside. Choose the data
  folder with `--data-dir` or `BOSH_DATA_DIR`. The file can set the listen
  address and port, discovery port, log level and format, paths to the
  transcoder, FFmpeg and FFprobe, and the Tailscale socket. A separate
  transcode folder and the server’s own HTTPS certificate and key are
  planned. Flags win over environment variables, which win
  over the file.
- **The database**, for everything else, changed in Settings. A few
  settings are kept in the database and may also be set from outside
  (`places_file`, `trusted_proxies`, and
  [the mail server](#settings-from-the-environment)): then the outside one wins, and
  Settings shows it read-only, naming where it's set ("Set in bosh.toml,
  as trusted_proxies.", "Set by BOSH_TRUSTED_PROXIES in the server's
  environment.", "Set by --trusted-proxies where Bosh is started."), as
  Docker and Synology owners have no file to look for.
- See `bosh --help` for flags and [bosh.example.toml](../crates/bosh/bosh.example.toml) for file settings.
- **`trusted_proxies`**: the reverse proxies in front of the server, as
  addresses and networks holding proxies alone (`127.0.0.1` and `::1`
  for Caddy or nginx on the same computer, `192.168.1.2` for one on the
  network; never the home's whole network). Only from these are
  `X-Forwarded-For`, `Forwarded`, `X-Forwarded-Proto` and
  `X-Forwarded-Host` read ([remote.md](remote.md#named-proxies)). None
  by default. The owner keeps the list in Settings → Network, where a
  change holds from the next request; `trusted_proxies` in the file
  (`["127.0.0.1", "::1"]`), `BOSH_TRUSTED_PROXIES` or
  `--trusted-proxies` (separated by commas there) set it instead, and
  then Settings only shows it. An empty one sets nothing. One that holds
  every address, or a public network wider than Settings allows
  ([remote.md](remote.md#named-proxies)), stops the start.
- **`tailscale_socket`**: where `tailscaled`'s LocalAPI is, for
  Tailscale sign-in ([accounts.md](accounts.md#tailscale)).
  Found by itself on each platform (`/var/run/tailscale/tailscaled.sock`
  and the Synology and QNAP packages' on Linux, the app's or Homebrew's
  on macOS, the service's named pipe on Windows); set in the file,
  `BOSH_TAILSCALE_SOCKET` or `--tailscale-socket` when it's elsewhere.
  In Docker, mount the host's `/var/run/tailscale` folder at the same path
  (the folder: `tailscaled` makes its socket anew each time it starts) and
  run on the host's network (or Tailscale's container's), so tailnet
  connections reach Bosh with their own addresses.
- Default data folders, as Pley's: `~/.local/share/bosh` on Linux
  (`/var/lib/bosh` for the service), `~/Library/Application
  Support/bosh` on macOS, `%LOCALAPPDATA%\bosh` on Windows
  (`%ProgramData%\bosh` for the service), `/config` in Docker,
  `/var/packages/bosh/var` in the Synology package.

### Settings from the environment

A deployment (a Docker Compose file, say) can set some of what Settings
keeps, with environment variables alone: no flag, nor a line in
`bosh.toml`. So far that's
[the mail server](integrations.md#the-mail-server-from-the-environment),
[Bosh's address](remote.md#from-the-environment),
[the single sign-on provider](accounts.md#from-the-environment),
[the backups folder](#the-backups-folder-from-the-environment) and
[the owner's TMDB key](scanning.md#project-keys).

- **The environment always wins**, not only at the first start. Settings
  shows what it sets read-only, naming the variables, and the API refuses
  to change it with `409`. What Settings had saved stays in the database,
  unused, and is back at the first start without the variables.
- **Secrets** can come from a file instead, as Docker's secrets do:
  `<name>_FILE` names it. Bosh reads it at the start (4 KB at most)
  and refuses both at once. The line's end isn't part of the secret, from
  either. Secrets from the environment are kept in memory alone, never in
  the database or a backup, and never logged.
- **A mistake stops the start**, naming the variable but never what's in
  it: a value that can't be used, a file that can't be read, or only part
  of what's needed. A service that can't be reached doesn't: Settings
  shows it as offline, as it would its own. A blank variable
  counts as not set. Only the server reads these, but for the backups
  folder, which `bosh backup` and `bosh restore` read too.
- **The managed transcoder** is started without the server's own `BOSH_…`
  variables, these among them. It gets only those it reads:
  `BOSH_TRANSCODER_…` but its listen address and work folder,
  `BOSH_FFMPEG`, `BOSH_FFPROBE`, `BOSH_VAAPI_DEVICE` and `BOSH_LOG`.

## The data folder

```
<data>/
  bosh.toml        the config file, if any
  bosh.db          the database (SQLite, WAL: also -wal, -shm)
  bosh.lock        held while the server runs: one server per data folder
  identity.key          the server's Ed25519 key: its server id and iroh identity
  secret.key            encrypts the secrets kept in the database
  blobs/ab/<sha256>     pictures, stored once by hash: downloaded, uploaded, embedded
  generated/ab/<fingerprint>-<size>/
                        seek previews, chapter pictures, frame grabs, markers' audio prints
  subtitles/<file id>/  subtitles people uploaded
  conversions/          converted downloads, until their devices collect them and kept a while after, within a budget (playback.md)
  recordings/           where Live TV records, unless a library's folder is chosen
  backups/              backups, unless another folder is chosen
  places/               the downloaded country list, while places are on
  cache/                safe to delete; cleaned by age (see Clean-up)
  transcode/            the managed transcoder's work folder
  logs/                 the server's and the transcoder's logs
```

- **Paths never in the database**: pictures as `blob:<sha256>`, generated
  files by fingerprint, files by location and relative path, so the data
  folder and the media can move or be mounted elsewhere.
- **The media is only read**, except where the owner chose otherwise: a
  library folder chosen for recordings, or, if built-in downloads are taken on, an import target
  ([sources.md](sources.md#writing-files)). The server never writes next to
  media anywhere else.
- `backups/` can live elsewhere (Settings → Backups, or
  [`BOSH_BACKUP_DIR`](#the-backups-folder-from-the-environment)). A setting to move
  `transcode/` (to a fast disk or a RAM disk) is planned.

## Keys

| File | What | Without it |
|---|---|---|
| `identity.key` | The server's private key: its server id, its iroh identity ([pairing.md](pairing.md#server-identity)) | Another server: every pairing must be made again |
| `secret.key` | 256 bits that encrypt connections' secrets, [Moonfin personal keys](jellyfin.md#moonbase-settings), two-step secrets, AirPlay pairing keys, `.strm` addresses, web push keys and browsers' push subscriptions ([notifications.md](notifications.md#channels)), notifier targets, the single sign-on provider's client secret and sessions' sign-out hints ([accounts.md](accounts.md#openid-connect)), and sign media addresses ([integrations.md](integrations.md#settings-and-secrets)) | Connections' secrets, notifier targets and the single sign-on provider's client secret must be entered again, two-step sign-in set up again, AirPlay devices paired again, browsers' push turned on again; sessions sign out at the provider without a hint; `.strm` addresses are read again at the next scan. Moonfin keys stay unreadable until recovery or reset |

- Made at first start, readable only by the server's account (0600), never
  in an answer, a log, a support bundle or an export.
- In a backup only when it has a passphrase, encrypted with it
  ([Backups](#backups)).
- Kept as two files so a new server identity
  ([pairing.md](pairing.md#server-identity)) never touches the secrets, and
  losing one doesn't lose both.

## Backups

- **Daily**, at a time set in Settings → Backups (03:00 by default), in
  the [server's time zone](#the-servers-time-zone) (a time the clocks skip
  is taken as they go forward; one they repeat, the first time; the
  rotation's days and weeks are that zone's too): a job looks every hour, the
  first a minute after start, and backs up when that time has passed since
  the last good daily backup, so one missed while the server was off is
  made then. An asked-for backup never stands in for it. The database is copied with SQLite's `VACUUM INTO`
  while the server runs (one snapshot, read beside the writer, so writes go
  on), then the pictures people uploaded (owner's own artwork, collection
  artwork, profile pictures) and uploaded subtitles are added into the same
  file, then the copy is checked (`PRAGMA integrity_check`) and opened by
  the current schema. It's written as `….backup.partial` and renamed once
  checked, so a file under a backup's name is always whole, and never
  replaces another backup (each run's partial file is its own, its
  rollback journal kept in memory rather than beside it, made 0600
  before anything is copied into it, and removed if the backup fails or
  stops part-way; the run holds a lock beside it while it works, and the
  next backup removes a partial whose lock no one holds, which a crash
  left; on a share that can't lock files, a crash's partial stays for the
  owner to remove). Backups are 0600 in a 0700 folder. On Windows, a
  backup on a local disk is made with an access list of its own, taking
  nothing from the folder it's in: full control for the account that made
  it (the server's, or whoever ran `bosh backup`), the system and
  administrators (who, like root, can take any file anyway), and nothing
  for anyone else. A backup on a share takes the share's permissions,
  since its server doesn't know this computer's accounts. The data
  folder's own files keep its permissions, inherited. One backup a day is kept for
  the last 7 days that have one, then one a week for 4 weeks (both
  settable); a day's backup is its daily one, or the newest asked-for one
  on a day with none. An asked-for backup (Back up now, `bosh backup`)
  never replaces or removes the daily one: the newest is kept apart until
  the next backup, whose rotation treats it as any other of its day. The newest before-restore backup is kept apart,
  until the next restore, so a restore of the wrong backup can be undone.
  The rotation quick-checks a backup before it keeps it in place of
  another, and leaves one that fails alone. What it learns is kept by each
  file's size and time until the server stops, so only the first rotation
  after a start checks every backup; it checks before it takes the
  backups' lock, which it holds only to remove files, so a restore or Back
  up now isn't refused while a big folder on a slow share is checked. On
  Windows, a backup another backup's check has open can't be removed: the
  rotation runs again (with the lock, planned again) for a few seconds in
  the background, then leaves it to the next rotation. Back up now answers with the backup it made, or, when a newer
  one's rotation took it meanwhile, the newer one. Settings → Backups lists them
  from what each says of itself; a backup is checked whole before it's
  restored. Built so far, uploads are the owner's own artwork
  (an owner's choice with no address to fetch it from again), and
  collections' and box sets' chosen posters and backdrops uploaded,
  fetched from a link or brought from Plex; the other uploads join as
  their parts are built. Derived pictures aren't
  backed up: resized copies, generated pictures, and collections' and
  playlists' composed covers, whose key table the backup empties in its
  copy ([catalog.md](catalog.md#a-collections-cover)); each is made again
  when next asked for. The notes of which pictures nothing uses are
  emptied too, so after a restore each picture's wait
  ([Clean-up](#clean-up)) starts again.
- **Not in a backup either**: the web client's sessions and apps' tokens
  (taken out of the copy, and overwritten in it), so a restored server
  signs everyone in again. App passwords stay, as accounts' passwords
  do (only their hashes), so an app that signs in with one (Home
  Assistant) signs in again on its own. A restore notes the running server's sessions
  in the restored database as ended by it, so their sign-in pages say the
  server was restored ([accounts.md](accounts.md#sessions)). Every
  restore of a backup that says when it was made (any but a plain
  before-upgrade copy), one copied into place by hand too, notes in the
  restored database the backup it came from (when it was made, and why), so work
  that was under way as it was made (a move from Plex at its backup)
  can tell it was restored rather than stopped.
- **Before an upgrade** that changes the schema: a checked before-upgrade
  backup; if it can't be made (a full disk, say), the server doesn't start
  and says why. Kept until the next upgrade's.
- **Before moving in** from Plex ([moving-in.md](moving-in.md)): a
  checked backup, before anything is written, so the move can be undone;
  if it can't be made, the move doesn't start and says why. Each catch-up
  (moving in again) makes its own, so it can be undone on its own; Undo
  restores the latest. Each is kept a month.
- **On demand**: Settings → Backups → Back up now, or
  `bosh backup`: kept apart from the daily ones until the next backup
  (the list's `kept_as` says `until_next_backup`).
- **One file** (`bosh-YYYY-MM-DD-HHMM.backup`), a SQLite database
  itself, so restoring is copying a file (OPS-1). A copy that doesn't say
  when it was made is dated by its name, in UTC; a name whose date or
  time isn't one (the 31st of February, `2460`) leaves it undated, and
  says so in the log.
- In Settings → Backups, the owner enters the backup passphrase twice (12
  characters at least). The server derives a key with Argon2id (64 MiB,
  three passes, one lane) and encrypts `identity.key` and `secret.key`
  together with XChaCha20-Poly1305. It saves the encrypted
  bundle with its salt, derivation parameters and nonce, then discards the
  passphrase and derived key. Authenticated decryption verifies the
  passphrase on restore.
- Each backup copies the saved bundle with its database snapshot. Scheduled
  backups work after a restart without anyone signing in. Changing the
  passphrase creates a fresh bundle for future backups. Existing backups
  still open with the passphrase in use when they were made. Without a
  configured passphrase, backups omit the keys and explain what restoring
  will lose ([Keys](#keys)). The bundle keeps a fingerprint (a SHA-256) of
  the keys it seals: if the key files are replaced since, backups leave the
  keys out, Settings → Backups says the passphrase must be set again, and
  the log warns, rather than carry keys the server no longer has.
- While key backups are enabled, replacing either server key requires the
  backup passphrase to prepare a matching bundle. A key change and a
  backup never run at once (each waits for the other), so a finished
  backup always holds the bundle for its snapshot; a key change
  interrupted part-way is rolled back at the next start, before any backup
  runs. Built so far: setting the passphrase and a backup wait for each
  other; replacing a key comes with pairing.
- **Where**: `backups/` in the data folder, or another folder (a NAS
  share mounted on the server's computer): a full path to a folder that's
  there and takes a file. Bosh never makes a chosen folder, so a share
  that isn't mounted fails the backup rather than fill the computer's own
  disk. Backups already made stay where they are when it changes. A second copy elsewhere (a
  source backend: a bucket, a WebDAV folder) comes with phase 9's
  `object` backend.
- **Not in backups**, because they're made or fetched again: downloaded
  artwork, generated files, the cache, subtitles converted from the media,
  converted downloads, and browsers' push subscriptions (sent again by
  the web client; the server's push key is kept, so they still hold).
  Nor the addresses [pages on HTTPS came from](accounts.md#password-sign-in),
  which belong to the network the server is on: a server restored on
  another has none of them, and one restored in place learns them again.
  Pushes, emails, ntfy and Discord messages waiting to go are left out
  too, so a restored server doesn't send them again. What waited for a
  daily summary is kept, and shows only in Bosh
  ([notifications.md](notifications.md#grouping)).
  Uploaded subtitles are included, and so are the account's devices,
  with the names people gave them
  ([playback.md](playback.md#an-accounts-devices)): a restored server
  knows each browser and app by its name, with none of the downloads it
  held, which are asked for again.
- Recording rules and library entries are in the database. Recording media
  stays in its recording folders, including the default `<data>/recordings/`.
  Settings → Backups lists the actual folders holding recordings so the
  owner can copy them separately (with Live TV).
- A failed backup turns the server's health to unhealthy and notifies
  administrators ([notifications.md](notifications.md#for-administrators));
  two days without a good one shows under Needs attention in the bell for
  administrators ([web.md](web.md#shape)). Built so far: each backup made
  or tried is recorded (the newest 50), the failures since the last good
  one are listed with why (a code the client words, with the folder or
  path and what the system said put in as they are, `upload_unreadable`
  for an upload that couldn't be read: [api.md](api.md#languages)); a
  backup in the list that can't be read says why the same way
  (`problem_reason`: `unreadable`, `inconsistent`, `not_bosh`,
  `undescribed`, `newer`, with `said` or `version`), and so does a backup
  refused as damaged (`details.reason`); a failure is logged as an error, and
  administrators get `backups_changed` on the event stream; they're
  told of it too ([notifications.md](notifications.md)). The detailed health
  route is to take them up when it's built.

## The server's time zone

- An IANA name (`Europe/London`), set in setup's Your server step or
  Settings → Server (setup suggests the browser's when the host says UTC,
  [web.md](web.md#first-run-setup)). Until one is set, the host's: `TZ`
  (as Docker is given it), else the system's (`/etc/localtime`, Windows' own zone), else UTC;
  a `TZ` that isn't an IANA name is UTC. The time zone database is bundled
  with the server, so a name is known whatever the host has. A saved name
  it doesn't know (one a later release of the database dropped) is the
  host's too: the log says so at start (or when an upgrade fails, as its
  backup used the host's), as `bosh backup` and `bosh restore` (backing
  up first) do, and the server's settings give the name as
  `unknown_time_zone`. Settings → Server names both the unrecognized
  zone and the host zone in use, and offers to forget the unrecognized one
  and follow the host's.
- The daily backup's time ([Backups](#backups)) and birthdays' months for
  age limits ([accounts.md](accounts.md#limits)) are read in it. A change
  applies at once, without a restart. The log says the zone at start.
- Times the API gives stay UTC ([api.md](api.md#types)); the
  server's settings name the zone (`time_zone`, `time_zone_set`,
  `host_time_zone`), and Settings → Backups says it beside the daily time.

### The backups folder from the environment

`BOSH_BACKUP_DIR` sets the folder in place of the one saved, as
[every setting from the environment](#settings-from-the-environment) is,
to match a volume the deployment mounts. It's a full path; the time and
how many are kept stay in Settings.

- Every backup goes there: the daily ones, Back up now, those before an
  upgrade, a restore or a move, and `bosh backup` and `bosh restore` run
  with the same variable (`docker exec` has the container's). They read it
  only when they back up to it: not with `--to` or `--no-backup-first`.
- Like a folder chosen in Settings, Bosh never makes it: a volume that
  isn't mounted fails the backup rather than filling another disk. It
  doesn't stop the start, unless an upgrade needs a backup first. Only the
  data folder's own `backups/` is made as it's needed, so it isn't reported
  missing.
- Settings checks a folder before saving it. This one is checked at the
  start, which logs why it can't be used, and as Settings → Backups is
  read (`folder_problem`: `reason`, `reason_values` and `error`, as a
  failure's), but not while a backup or a restore runs. `folder_set_by`
  is `environment`.

## Restoring

- **From the web client**: Settings → Backups → Restore, choosing a backup
  in the list or uploading one; the server checks it, asks for the
  passphrase if it holds keys (or restores without them, keeping its own),
  makes a backup of the present state, and restarts on the restored one.
  The restart is in the same process, holding the data folder's lock.
  Its warning says how many people are watching now (their playback
  stops), never who: the profiles with a live session, each once. The
  screen follows the restore as it goes: checking the backup, unlocking
  its keys, copying it into place, backing up first, then ready as the
  server restarts (`backups_changed` events, and the list's `restoring`).
  From unlocking (or copying, when there's nothing to unlock) on, each
  says whether the restore puts the backup's keys in place or keeps the
  server's (`keys` on the event, `restoring_keys` in the list), so a
  screen that opens part-way can know without having seen the unlocking
  or seeing `ready`, which lasts only until the restart.
  One that stops part-way says so, with nothing changed (a restore ready
  before it still happens, and says `ready` again). A server that can't
  restart itself (one run another way than `bosh run`) answers
  `restarts: false`, its list says `restart_by_hand`, and the screen says
  to restart it to finish.
- **On a new server's first start**, with the setup code from its log, as
  setting up: upload the backup, check it, give its passphrase (or go on
  without the keys, and new ones are made), and it restarts on it.
- **How it's put in place**: the backup is copied into `restore.pending/`
  in the data folder with its uploads beside it (each blob checked against
  its hash, each path checked to stay inside its folder), its own tables
  and every session taken out, and the unlocked keys written beside it;
  nothing the running server uses is touched. The present state is backed
  up after the copy, so that backup's rotation can't remove the one being
  restored. The folder is then renamed `restore.ready/`, a restore ready
  before it put aside first (`restore.ready.before/`) and removed only
  once the new one is in place, so a rename that fails leaves the earlier
  one standing (a start that finds both keeps the newer, and the earlier
  is removed, or moved into `restore.dropped/` to remove later, never taken
  up); from there the
  restore is certain, and the next start moves the database (dropping the
  old `-wal` and `-shm`), the uploads (into `blobs/` and `subtitles/`) and
  the keys into place before anything opens them. A `restore.pending/`
  found at start was cut short, and is dropped. A restore goes on to the
  end once it's begun, whether or not the client waits for it; the restart
  waits for the database to close (a minute at most, or the process stops
  and the next start finishes the restore).
- **By hand**, with the server stopped: copy the backup to
  `bosh.db` (removing `-wal` and `-shm`), and start. The server sees
  a backup, takes the uploaded pictures out of it into `blobs/`, and, if
  the key files are missing and the backup holds keys, waits for the
  passphrase before anything else (with the setup code from the log, as at
  first start; ten wrong codes need a restart for a new one). Until the web
  client has a screen for it, the log says how to give it:
  `POST /api/v1/auth/setup/keys` with the code and the passphrase (or
  `without_keys`), or `bosh restore <file>` instead. Choosing to go on without the keys makes new ones. With the key
  files there, they're kept.
- **From the command line**: `bosh restore <file>`, which does the
  same and asks for the passphrase (`--passphrase-file` for scripts,
  `--without-keys` to go on without), backing up the present database
  first (`--no-backup-first` when it's damaged).
- **A backup from a newer version** isn't restored; one from an older
  version is migrated, as an upgrade is. A backup from a build before the
  first release's baseline schema reads as a newer version's, and isn't
  restored ([practices.md](practices.md#the-database)).
- After restoring, downloaded artwork and generated files are fetched or
  made again in the background as they're missing.
- **Everyone signs in again**: a restored server has no sessions or apps'
  tokens, from the backup or from before; accounts sign in with the
  passwords they had when the backup was made.
- Every restore path assigns the restored server a fresh feed generation
  before it answers federation requests. With its identity restored,
  pairings resume. Peers reading this server reconcile against its full
  listing. For feeds it reads from other servers, it resumes from the
  cursors in the backup ([federation.md](federation.md#the-change-feed)).
  This comes with federation.

## Moving to another computer

Choose how to move the server state (OPS-3):

- **The whole data folder**, copied with the server stopped, to the same
  place or set with `--data-dir`. This includes recordings inside the
  data folder. Copy or remount any recording folders outside it.
- **A backup with its passphrase**, restored on the new computer (at its
  first start, with the setup code from its log, or with `bosh restore`
  before it starts). Artwork
  and previews are fetched and made again there. Copy or remount every
  recording folder listed under Settings → Backups on the old server,
  including its default recording folder if used. With either method,
  make the rest of the library media available on the new computer.

Then:

- **Media at other paths**: locations whose root isn't found are offline,
  never empty ([scanning.md](scanning.md#finding-changes)). Settings →
  Libraries offers **Change folder** (planned) for each: the new root is checked
  against files the location knows (names and sizes match), and every
  file keeps its id, copies, progress and history.
- **Hardware**: the transcoder finds the new computer's encoders, and
  the conversion limits are offered again for the owner to confirm
  ([playback.md](playback.md#the-transcoder)).
- **Addresses**: pairings find the server again by its key, wherever it
  is ([pairing.md](pairing.md#connections)); apps that saved its address
  are told where it went only if the owner kept the same address or name.

## Upgrades

- **Versions** are semantic ([practices.md](practices.md#versions)): a patch
  never migrates, so going back a patch is safe. The schema migrates forward
  only, at start, after the before-upgrade backup. Going back to an older
  version is restoring that backup with the older version. The schema
  starts from the first release's baseline: a database from a build before
  it isn't upgraded (the server says so and doesn't start), so that server
  starts again from an empty data folder
  ([practices.md](practices.md#the-database)).
- **The transcoder and the server** are the same release: neither keeps
  fields or fallbacks for another's. The server checks the transcoder's
  version and protocol version at connect; where either differs, the server shows Playback as
  unhealthy with the version each side has, and plays only what needs no
  transcoder. A managed transcoder is always the same release. A separate
  one, or one given by hand (`transcoder` in `bosh.toml`), is updated with
  the server: one from another release isn't supported, and may not start
  with the server's flags or be read.
- **No updating itself.** The server doesn't download or install new
  versions: Docker's tags, the Windows installer, Synology's Package
  Center and package managers do. Settings → Server checks for a new
  version only when turned on (off by default), asking the project's
  latest release on GitHub once a day with the current version in the
  user agent. A newer stable version [notifies administrators](notifications.md#the-api).
- **Release notes** say, for each version, whether the schema changes
  and how long migrating a large library takes.
- **Pairings across versions** follow [pairing.md](pairing.md#versions).

## Starting and stopping

- **Start**: takes the lock (a second server on the same data folder stops
  at once, saying which process holds it), opens the database, runs the
  checks and migrations, then listens. Everything else starts alongside, not
  before: the transcoder (a play waits for it, briefly), watching locations,
  sources and Live TV providers connecting, and the queue's jobs
  ([overview.md](overview.md#work-and-the-scheduler)). Start is kept as
  quick as it can be: within a second where it can, 5 seconds at most,
  migrations aside, at the target library size ([the overview's
  targets](overview.md#quality-targets)), and a benchmark in CI watches it.
  The setup code appears in the log, in a link to the setup page, until the
  owner's account exists ([accounts.md](accounts.md#first-start)).
- **Stop** (SIGTERM, a service stop, the planned Settings → Server → Restart): stops
  taking requests, tells players and paired servers, saves progress of
  every session, ends recordings at the point reached (kept, marked cut
  short), lets running database writes finish, stops the transcoder, and
  exits within 30 seconds. Docker's examples set `--stop-timeout 30`.
- **Restart from the web client** (planned) asks first when something is
  recording or people are watching, and says who.
- **A crash** loses nothing written: SQLite's WAL makes every change
  durable when it's made. Scans and background work pick up where they
  were.

## Logs

- **Where**: standard error, always (so Docker, systemd and Windows'
  event log keep them), and `logs/bosh.log` and
  `logs/transcoder.log`, each kept as 4 files of 10 MB.
- **Format**: standard error is one line per event, readable by people
  (JSON lines with `--log-format json`, for collectors). The files are
  always JSON lines, one object per event: `time` (UTC, to the
  millisecond), `level`, `area`, `target`, `message`, `fields`, and
  `request` and `route` when a request caused it. Every line a request
  causes carries its request id, in the server's log, the transcoder's
  and a paired server's ([practices.md](practices.md#rust)), so one
  failure is one search; Settings → Logs filters by it. The server sends
  it to the transcoder as `X-Request-Id`, whose span for it is kept
  whatever its levels; the transcoder writes JSON
  lines (`--log-format json`) on its standard error, which the server
  keeps as `logs/transcoder.log` in the same shape. A line that isn't
  JSON is kept as a message. A panic, in the server or the transcoder,
  is logged as an error with where it happened and a backtrace.
- **Areas** are what the levels, the filters and Settings → Logs name,
  each covering parts of the code (`crates/logs/src/areas.rs`). The
  server's: requests, signin, scan, metadata, playback, live, jobs,
  backups, connections, database, settings, and server for the rest.
  Every part of Bosh is in one, so its level reaches it; a library in
  none shows under server and stays at the level for everything.
  Settings holds a line for each change to a server setting that decides
  who's believed: so far the trusted proxies ("trusted proxies changed",
  with the account's id, the address the change came from, what was
  added or removed, and the list after). The
  transcoder's: streams (and the rest), probing, previews, hardware,
  ffmpeg.
- **Levels**: error, warn, info (the default), debug, trace; set for the
  whole server or per area (`scan=debug,live=trace`) in the config file,
  or for an hour from Settings → Logs (`POST /api/v1/server/logs/levels`,
  administrators only). An hour's raise isn't saved: a restart goes back
  to the config's levels. The transcoder's levels change the same way,
  sent to it with `PUT /v1/log`.
- **No secrets or personal data** (OPS-2):
  - secrets never reach a log: the integrations layer redacts them, and
    addresses carrying credentials are logged without their query and
    user information ([integrations.md](integrations.md#settings-and-secrets));
  - people appear by account and profile id, never by name or email;
  - tokens, passwords, setup codes after first use, invitation secrets
    and passphrases are never logged;
  - client IP addresses are logged only for sign-in failures, rate
    limiting and security events;
  - titles and paths are logged (they're the owner's own library), but
    never in what leaves the server ([Support bundles](#support-bundles),
    [Telemetry](#telemetry)).
- **Settings → Logs** shows the server's log and the transcoder's in the
  web client, following new lines, filtered by level, area, time and
  words, and one request's lines from both by its request id; the lines
  shown can be copied with titles, paths and names replaced as in a
  support bundle ([web.md](web.md#administration)).
- **Reading them**: `GET /api/v1/server/logs` reads a log backwards a
  page at a time, filtered, with a place (`before`) for the page before
  and how far back the log reaches; `/follow` sends new lines as they're
  written, under the same filters; `/requests/{id}` gives one request's
  lines from both logs. `?as=support` gives the lines as text with
  titles, paths, names and addresses replaced by numbered placeholders
  (`title-1`, `path-2`), made by the server. All are for administrators
  with a confirmed session.
- **Errors carry their request id** (`request_id` in the body,
  [api.md](api.md#errors)), so an administrator can open its lines.
- A test in CI (`crates/api/tests/it/log_secrets.rs`) runs a whole scenario
  (setup, sign-in, connections with secrets, app passwords, invitations,
  a password change) at trace level and fails if any secret or test
  person's name appears in the log, or a line isn't the file's shape.

## Health

When [both name lookups fail](integrations.md#outside-requests), the
server remembers one DNS problem in memory. The administrators'
`GET /api/v1/connections` includes `dns_down: true` until a lookup finds
a public address or the check name. A name on the local network or in the
hosts file doesn't clear it. The connections' health check (every 5
minutes) looks the check name up again while it lasts. It also ends once
no lookup has failed for it between two health checks, so on a server with
no internet access it goes away after the name is put right. Settings and
Activity show one notice and check again every 30 seconds while open. A
failed test can raise the notice even without a saved connection. The bell
doesn't list each connection affected by the same DNS failure. One still
offline for its own reason afterwards counts its outage from then.

| Route | Who | Answers |
|---|---|---|
| `GET /health/live` | Anyone | 200 while the process runs; nothing else |
| `GET /health/ready` | Anyone | 200 when the database is open and migrated and the server takes requests, else 503; no detail |
| `GET /api/v1/server/health` (planned) | Administrators, and tool tokens with `activity` | Each check with its state and a translated reason |

Settings → Network → Address already shows the last daily DNS check
under Address health ([remote.md](remote.md#the-check)). It has no
bearing on readiness. The planned route reports these checks.

- the database (open, last integrity check), and the last good backup's
  age;
- the transcoder (reachable, protocol version, hardware found, its load);
- free space in the data folder, `transcode/`, `backups/` and recordings'
  folder ([Disk space](#disk-space));
- each connection's health ([integrations.md](integrations.md#health)):
  sources, Live TV providers, guides, metadata providers, notifiers, and
  Radarr and Sonarr from phase 7;
- each pairing, and the relay when it's on;
- the update check, when it's on.

Settings will show the same checks, with what to do about each, and Home
any that are unhealthy, to administrators.

Docker's image and the Synology package use `/health/ready`, through
`bosh health`. The systemd unit doesn't check it.

## Metrics

- **Prometheus's format** (planned) at `GET /metrics`, off by default, turned on in
  Settings → Server. It takes a tool token with the `activity` scope
  ([accounts.md](accounts.md#scopes)), or answers on its own address (say
  `127.0.0.1:9091`) for a collector on the same computer.
- **What it says** (planned): requests by route family and status, and their duration;
  streams by method (direct, remux, audio, transcode) and source kind;
  conversions and the transcoder's load; bytes sent, relayed and read
  from each backend; scans, files waiting to be read, background work
  waiting; Live TV connections by provider; budgets used by connection;
  pairings' feed lag; the database's size and the slowest queries' count;
  backups' age; free space.
- **What Bosh sends**: every answer's body, the Jellyfin-compatible API's
  too, counted as it goes out (not its headers or what TCP adds), for the
  profile and device its sign-in names (the web client's session, a
  Jellyfin app's token, a session's stream by its key) or else its
  address, and at home or away by that address. The server keeps each
  minute's bytes, at home and away, with its other numbers, whether or
  not the processor and memory could be read in it, and tallies
  who it's sending to every 10 seconds; up to 512 clients are counted
  apart (those with no sign-in, 256 at most, so they can't crowd out the
  signed in), the rest together, on one line that still says how many
  clients it holds.
- **The computer and Bosh**: the processor's use (all of it, as a share
  of every core) and memory (used, available and the total) of the
  computer, and of Bosh: the server's process, and the transcoder and the
  FFmpeg it runs when the server manages it on the same computer, added
  together. In a container they're the container's view: the host's
  processor, and memory against the container's limit where one is set.
  A transcoder on another computer reports its own computer's and its own
  over its protocol. Read every 10 seconds with the `sysinfo` crate
  (processor and memory only, without its other parts), which reads
  `/proc` and the cgroup files on Linux, `host_statistics` and
  `proc_pidinfo` on macOS, and the system's performance counters on
  Windows, all without root or an administrator's rights, and builds for
  every target in CI (Linux glibc and musl on x86-64 and ARM64, macOS on
  Apple silicon, Windows on x86-64 and ARM64). The server keeps the last
  hour, a sample every 10 seconds, in memory, and an average a minute for
  30 days in the database, for the dashboard
  ([below](#history-and-the-dashboards-numbers)).
- **Conversions by encoder**: the transcoder says which encoder each
  conversion uses, so video conversions count as `hardware` (with the
  encoder's name: Intel Quick Sync, VAAPI, NVENC, VideoToolbox, AMF,
  Rockchip MPP) or
  `software`; audio conversions are always the processor's.
- **Not measured**: the processor's temperature, and the GPU's or the
  hardware encoder's own load. Temperatures need root or an
  administrator's rights on Windows, and aren't there in most containers or
  on a Synology; a GPU's load has no common way to read it (each maker's
  own tools, often root). The count of hardware conversions against the
  transcoder's limit stands in for the encoder's load.
- **Never** titles, names, paths, addresses or ids of people: a metric's
  labels come from a fixed list, so a library's contents can't leak
  through them.
- The web client's Activity ([web.md](web.md#activity)) reads the same
  numbers from the API (`/api/v1/activity/server` now and for the last
  hour; `/api/v1/activity/dashboard` over 24 hours, 7 or 30 days), so it
  works without Prometheus. Free space comes from [Disk space](#disk-space)'s
  checks, a row per disk naming the folders on it, with the libraries'
  locations on local disks added. Btrfs subvolumes (a Synology's shared
  folders) are one disk when Linux's mounts say they're on one volume. A folder that doesn't answer within 5
  seconds (a share that hangs) is left out until it does.


### History and the dashboard's numbers

- **History** (Activity's plays: who played what, on which device, how
  it played and for how long) is kept for **1 year** by default, set in
  Settings → Server → History: 3 months, 1 year, 2 years or Forever.
- **Pruning**: a daily Upkeep job removes plays older than that, and the
  dashboard's minute averages and background work's runs
  ([overview.md](overview.md#work-and-the-scheduler)) older than 30 days
  (that length isn't a setting). It touches nothing else: watched marks, resume points,
  Continue Watching and ratings are the profile's own and stay. A play
  still going is never removed. Shortening the setting asks first, saying
  how many plays will go ("Remove 4,212 plays from before 26 November
  2025?"), and the job runs within the hour; lengthening it brings back
  nothing already removed.
- **Backups carry both**: they're in the database, so a backup holds the
  History and minute averages it had when made, and a restore brings them
  back; the next pruning applies the setting to them again. A deleted
  profile's plays go with it, in backups made after.

## Disk space

The server watches free space where it writes and acts before it runs
out. Each answer says whether it's built:

| Folder | Low: below 5 GB (or 5%), as set | Below 1 GB |
|---|---|---|
| Data folder | Warns administrators (built, and for the disks of `transcode/`, `backups/` and libraries); background work pauses (not yet) | Refuses new scans' writes and uploads (not yet); playback and sign-in go on (built) |
| `transcode/` | The transcoder prunes old segments first (not yet) | New conversions refused with `no_space` (not yet); direct play goes on (built) |
| Recordings' folder | Warns, naming the recordings coming up (not yet) | New recordings don't start, and say why in the guide (not yet) |
| `backups/` | Older backups beyond the newest 3 removed (not yet) | Backups fail, and health says so (not yet: one fails only once the disk is full, and administrators are told) |
| `conversions/` (on the data folder's disk) | Files kept after their devices collected them go where that makes enough room; otherwise new converted downloads wait (built) | Converted downloads in progress stop, back in the queue, and their people are told, below 1 GB or 5% of the disk where that's less (built) |

- **When a disk is low** is set in Settings → Playback → Low disk space
  (built): a size, 1 to 1,000 GB (5 GB unless set), and a share of the
  disk, 1 to 50% (5% unless set); the smaller applies to each disk. It's
  one setting for the administrators' warning, Activity's Free space and
  the wait of new converted downloads. There's no environment variable for it.
- **Where converted downloads in progress stop** isn't a setting: 1 GB,
  or 5% of the disk where that's less, so a download never fills the disk
  the database is on. A disk counts as low by then at the latest, however
  low the setting: 5% of a 10 GB disk is 500 MB, and with the share set to
  1% it's low at 500 MB still.
- Activity shows each disk's free space, and a folder below its first
  threshold with what that affects, or what to do: only what's built
  ([web.md](web.md#activity)).
- Database writes never fail half-done: SQLite rolls back, and the
  error says the disk is full (the words aren't built yet).

## Clean-up

Each kind of file is cleared as below. A pass over the whole data folder, as
Pley's, after scans that removed something, once a day and on demand
(Settings → Server → Storage, which shows the space each folder uses), is
planned.

- Pictures nothing uses any more are removed by a daily look at the whole
  blob store (`metadata.pictures_clear_up`), once nothing has used them for
  7 days ([catalog.md](catalog.md#artwork)). One found damaged goes at
  once. Activity → Tasks lists the next look in Coming up, as "Clearing
  unused pictures".
- Generated files nothing uses any more are removed by the planned
  pass, never younger than an hour, nor any handed out in the last hour.
  Built so far: seek previews no file uses.
- A converted download's file is kept once every download that uses it
  is on its device or ended, for another device to take the same, for 30
  days at most or until its copy goes; a file nobody has collected goes 7
  days after it's ready, its downloads waiting for their device.
  `conversions/` keeps to its budget (Settings → Playback, 50 GB unless
  set), kept files going first, then the oldest file no device is
  fetching; a device unseen for a year is forgotten, with what it held,
  and a download that failed is removed 30 days after. This runs every hour, apart from the rest
  ([playback.md](playback.md#converted-downloads)).
- Uploaded subtitles go when their file's copy goes (a day after the
  file goes missing; [scanning.md](scanning.md#finding-changes)).
- `cache/` by age, each kind with its own (resized pictures 30 days,
  converted subtitles 90, channel logos refreshed after 7), and oldest
  first past a size where one is set. Resized pictures
  (`cache/pictures/`) are kept to 1 GiB, the least recently served going
  first, by the server as it makes them
  ([jellyfin.md](jellyfin.md#pictures)). An original's size, kept beside
  its resized copies, goes when the last of them does.
- `transcode/` is the transcoder's to prune
  ([playback.md](playback.md#the-transcoder)).

## The database's statistics

SQLite plans each query from statistics about its tables and indexes
(`sqlite_stat1`). Without them it guesses, and on a large library some
of its guesses cost hundreds of milliseconds where the right plan costs
a few. So the server gathers them as upkeep, in a `db.statistics` job:

- **Hourly**, on its schedule, as a check: it measures only the tables
  never measured, or whose rows grew or shrank tenfold since
  (`PRAGMA optimize`), so most runs do nothing and aren't kept as runs
  ([overview.md](overview.md#work-and-the-scheduler)).
- **After a location's first scan** reads it to the end, and **after a
  move in** finishes: the times the tables grow most. Matching may still
  be filling credits and genres after a first scan; their lookups are by
  work, which plan well from their indexes alone, and the hourly check
  measures them once they've grown tenfold.
- **Readers see the new figures at once**: a run that changed them
  changes the schema too (a view made and dropped), so every connection
  loads them again at its next query.
- **Cheap on a large database**: each index is read only so far (1,000
  rows, `PRAGMA analysis_limit`), so a run takes milliseconds. It holds
  the writer while it runs, never a request.

The figures are averages, so they can mislead: beside movies, each its own
root, SQLite takes a show to have a few episodes, or one. A query this would
slow names its index (`INDEXED BY`), as finding a show's latest episode does.

Activity → Tasks lists a run that measured something, with how many tables;
the log names them.
The queries are checked to stay quick with statistics and without, on a
generated library (`crates/api/tests/it/bench.rs`, ignored by default:
`cargo nextest run -p api --release --run-ignored only bench::main_pages --no-capture`).
It keeps the shows' watch states first, as the `background.watch_states`
upkeep does on a running server ([catalog.md](catalog.md#a-shows-watch-state)),
and `BOSH_BENCH_ANSWERS=<folder>` writes each call's answer there, to
compare two builds.

## The command line

The commands below are implemented unless marked planned. Before the
first account exists, starting the server prints a fresh setup code
([first start](accounts.md#first-start)).

| Command | Does |
|---|---|
| `bosh` (or `bosh run`) | Runs the server |
| `bosh backup [--to <folder>]` | Makes a backup, the server running or not (it reads one snapshot beside the server); `--to` leaves the backups folder's own alone |
| `bosh restore <file> [--without-keys] [--passphrase-file <file>] [--no-backup-first]` | Restores a backup, asking for its passphrase if it holds keys; the server stopped |
| `bosh check` (planned) | Checks the database's integrity and the data folder's files, and says what's wrong |
| `bosh reset-password <name> [--password-file <file>]` | With the server stopped, sets a password from the file or terminal. Ends every sign-in and leaves two-step sign-in unchanged ([accounts.md](accounts.md#getting-back-in)) |
| `bosh reset-two-step <name>` | Turns off an account's two-step sign-in and removes its passkeys, for someone locked out with no app, passkey or recovery code left, and ends every sign-in, its apps' too; the server stopped ([accounts.md](accounts.md#getting-back-in)) |
| `bosh setup-code` (planned) | Prints a new setup code, only while no owner account exists |
| `bosh support-bundle` (planned) | Writes a support bundle |
| `bosh health` | Asks the server on this computer whether it's ready (`/health/ready`), for Docker's health check; exits 0 if it is |
| `bosh --version` | The server version. Reporting the transcoder protocol version is planned. |

- Commands that change the database need the server stopped, or go
  through the running server when it's up; they take the same lock.
- In Docker: `docker exec -it <container> bosh …`.

## Support bundles

Support bundles are planned.

- Made from Settings → Server → Support bundle or the command line: a zip
  with the last logs, the version, the platform, the transcoder's
  hardware and FFmpeg's version, the settings with every secret removed,
  library counts, connection kinds and health, and the health checks.
- **Nothing personal**: titles, paths, names, addresses and ids in the
  logs are replaced by stable placeholders (`title-17`, `path-4`) in the
  bundle, so a pattern stays readable without the contents.
- Shown before it's saved, and never sent anywhere by the server: the
  owner chooses where it goes.

## Telemetry

None. The server sends nothing about itself to the project. The only
requests it makes on its own are to services the owner added or turned on:
metadata providers, connections, pairings and their relays, and the update
check when it's on (GEN-2).

## Errors

- A start that can't go on (the lock held, a migration failing, the
  before-upgrade backup failing, a key unreadable) exits with a
  non-zero status and a plain message in the log, naming the file or
  setting and what to do; the service's restart policy doesn't loop
  faster than once every 10 seconds.
- A damaged database found at start (integrity check failing): the
  server doesn't start, and the message names the newest good backup and
  `bosh restore`.
- A missing `secret.key` with secrets in the database: the server starts,
  marks those connections as needing their secrets again, and tells
  administrators; it never makes a new key silently over old secrets.
- A missing `identity.key`: the server makes a new one only after an
  administrator agrees in the web client, saying every pairing will need
  making again.

## The web client

- **Built into the server**: release builds embed `web/dist`, the page
  `no-cache` with an `ETag`, the files Vite names by their contents
  (`assets/`) kept a year as `immutable`. The service worker (`sw.js`,
  [web.md](web.md#the-installed-app)) is `no-cache` too, under the page's
  Content Security Policy.
- **Compressed once, when it's built**: each text file (scripts, styles,
  the page, SVG, JSON) is written beside itself as brotli (`.br`, the
  highest quality) and gzip (`.gz`), where either saves a tenth or more.
  The server sends the one the request's `Accept-Encoding` wants most
  (brotli on a tie), with `Content-Encoding`, `Vary: Accept-Encoding` and
  an `ETag` of its own (`"…-br"`, `"…-gzip"`), and the file as it is to a
  request that accepts neither. Nothing is compressed per request, so a
  modest server's processor spends nothing on it. Browsers ask for brotli
  only over HTTPS (a reverse proxy, the away relay); over plain HTTP at
  home they get gzip. A first load of Home is about 0.4 MB rather than
  1.2 MB.
- **The API's answers**: browsing's larger JSON answers are gzipped as
  they're sent ([api.md](api.md#caching)); media, pictures, downloads and
  streams never are.

## Limits

| What | Limit |
|---|---|
| Daily backups kept | 7, plus 4 weekly; settable |
| A backup's uploads | Pictures and subtitles people uploaded; 2 GB in all, beyond which the backup says some were left out |
| Log files | 4 × 10 MB each for the server and the transcoder |
| Debug level from Settings | 1 hour, then back to the configured level |
| Stopping | 30 seconds |
| Support bundle | 50 MB |
| Connections at once | 256 from one network on the internet, 4,096 from the internet in all, 16,384 in all ([Connections](#connections)) |

## Security

- **Runs unprivileged**: never as root; the Docker image as user 1000
  (`PUID`/`PGID` to change), the systemd unit as its own system user
  with `ProtectSystem=strict`, `NoNewPrivileges` and only the data folder
  writable; Windows as a virtual service account.
- **Media mounted read-only** in every Docker example; recordings get a
  writable folder of their own.
- **The data folder** is made 0700, the key files 0600; the server
  refuses to start if the key files are readable by others, and says how
  to fix it.
- **Health** answers say nothing that helps an attacker; the detailed
  checks need an administrator.
- **Metrics** need a token or a local-only address.
- **Backups** hold the database (with secrets encrypted by `secret.key`)
  and, with a passphrase, the keys encrypted by it: a backup without its
  passphrase gives no secrets.
- **Restoring** is an administrator's, in the web client's own session,
  never through a token ([accounts.md](accounts.md#scopes)).
- **Command line** commands run as whoever can read the data folder:
  that access already means control of the server.

## Testing

- **Recovery on another computer**: a paired server with a backup
  passphrase, a working connection that uses a stored credential, and a
  finished recording. It restarts and makes a scheduled backup before
  anyone signs in; it's stopped, the backup is restored on an empty
  machine with its passphrase, and the recording folder is copied as
  Settings → Backups lists. The peer reconnects, the connection works with
  its saved credential, and the recording plays from its library entry.

## Places for addresses

Where an address is, shown beside it: the home network, a private network,
or a country. It fills the place wherever the web client shows an address
(Account → Sessions, Quick Connect, Apps and devices, a user's sessions in
Settings → Users, Activity, an opened log line;
[web.md](web.md#administration), DESIGN.md → Places for addresses).
Built (G1, the `places` crate). Behind a named proxy, the place is the
client's own address's ([remote.md](remote.md#named-proxies), RP1).

- **Off by default.** Turning it on fetches a file from an outside service;
  like update checks, that waits until an administrator turns it on, in
  Settings → Network.
- **Looked up on the server, never sent anywhere.** The list is a file in
  the data folder; each address is looked up in it when an answer is made.
  No address leaves the server, and the place isn't stored: turning it off
  takes every place away at once, and a newer list corrects old rows.
- **What it says**, in order: the home network (the server's own networks,
  this computer (127.0.0.0/8, ::1, and its own addresses, its Tailscale and
  public ones too, reached from the server itself) and link-local
  addresses (169.254.0.0/16, fe80::/10), and a Tailscale device
  connected straight from it); a client through a proxy the owner hasn't
  named has no place ([remote.md](remote.md#named-proxies));
  a private network (RFC 1918, 100.64.0.0/10, fc00::/7), named Tailscale
  in 100.64.0.0/10 and fd7a:115c:a1e0::/48, Tailscale's ranges; then the
  country, as an ISO 3166 code. No list, or an address the list hasn't,
  answers no place, and the client says "Away from home". Answers carry
  `place: { kind: "home" | "private" | "country" | "none", network?: "tailscale", country?, places_by? }`;
  the client names the country in the person's language
  (`Intl.DisplayNames`), so the server keeps no names.
  - The server's own networks are its interfaces' private IPv4 networks
    and IPv6 ones (a home's IPv6 network is public), read at start and
    again in the background every half minute (a request goes on
    with the ones it has, never waiting for the read). A public IPv4 network is a
    hosting provider's, shared with strangers, so it isn't home. A
    tunnel's (an interface that's point-to-point: WireGuard, OpenVPN,
    PPP, Tailscale) is the far side's, not a network the server shares
    with the home: its own address there is the server's, and the
    network's other addresses are a private network's, or outside. On
    Windows only PPP and tunnel adapters are known as such: WireGuard's
    and Tailscale's (Wintun) and OpenVPN's (TAP) look like any network
    card, so their networks still count as home there.
    An IPv6 address keeps its interface's own prefix, or takes the
    on-link network that holds it on the same interface, as Linux's
    routing table lists it (`/proc/net/ipv6_route`: up, no gateway), when
    that's wider and no wider than a LAN's /64: a home that hands out
    addresses by DHCPv6 gives each a /128 and advertises its /64 as
    on-link, so the /64 is home. A route on another interface, or one
    not holding the address, never counts. Elsewhere there's no
    such table to read, and a /128 holds only itself. A private IPv4
    network wider than its block (10.0.0.0/8, 172.16.0.0/12,
    192.168.0.0/16) is narrowed to it, and an IPv6 one wider than a site's
    /48 isn't taken (an interface that gives no netmask reads as one
    holding every address). A hosting provider that gives its servers
    addresses in a /64 shared with other customers (by SLAAC, or by DHCPv6
    with the /64 advertised as on-link) makes those customers home too:
    the server can't tell that /64 from a home's.
  - In a container's bridge network (Docker without the host's network,
    its own addresses all in Docker's default bridge pools as Docker cuts
    them for the networks it makes, a /16 from 172.17.0.0/16 to
    172.31.0.0/16 or a /20 of 192.168.0.0/16; or Podman's, 10.88.0.0/16
    and 10.89.0.0/16), the server can't see the home's, so every private
    address counts as home, as before places; Tailscale's are still named.
    A network of another size there is a home's that the container is on
    (macvlan), as is one made by hand in another size. A container that
    sees its host's bridges (`docker0`, `br-…`) is on the host's network,
    whatever its addresses, so a home that is itself a 192.168 /20 is
    known there. By its address alone, a home that is a 192.168 /20 can't
    be told on macvlan from a network Docker made, nor can pools an owner
    moves elsewhere or Swarm's overlays be known.
  - Whether the server is cut off from the home's devices is a narrower
    question, asked for [casting's notice](casting.md#network), Radarr's
    and Sonarr's webhook address ([automation.md](automation.md)) and the
    address shown for [this network](remote.md#one-address). Each IPv4
    address that reads as a bridge network's, as above, is looked at by
    its interface's kind, from Linux's list of links (netlink, which needs
    no permission in a container). It's on the home network itself on a
    network card (no kind, with a device in `/sys/class/net`), a bridge,
    bond, team, VLAN, or switch or Open vSwitch port (the host's own),
    `macvlan`, or `ipvlan` in L2 mode. Anything else is behind the host:
    `veth` (a container's end of a bridge), `ipvlan` in L3 or L3S mode
    (its own network, which takes no multicasts), `tun` (rootless
    Podman's), and a kind that's unknown or can't be read, as most
    containers are on a bridge. The server is cut off when every IPv4
    address of its own but a tunnel's is behind; on a bridge and macvlan both, the
    bridge's address, and its interface's IPv6 ones, are never given.
    - So a home network that is a 192.168 /20, or a /16 in 172.17 to
      172.31, is known on macvlan, and on the host's network in Podman
      with none of its bridges up.
    - Three cases read wrong. A host that is itself a container (LXC) has a
      `veth` for its card: on its network, with such a home and no bridge
      in sight, the server is said to be cut off. A container run as a
      virtual machine of its own (Kata) has a card on Docker's bridge, so
      it's said not to be; nor is one on a macvlan network made with no
      subnet or parent of the home's, as its link looks the same.
    - What counts as home goes by the addresses alone, never the links: a
      misread one would make home of a bridge's gateway, which connections
      from outside may come from.
  - Activity's session card says home or away by the place when it's the
    home's or a country, and as playback counts it otherwise (a private
    network or no place). Playback's home is the same rule widened to
    every private address but Tailscale's
    ([playback.md](playback.md#automatic)), so what places call home
    playback counts home too. When the connection path decides, a
    [tailnet peer directly at home](remote.md#from-home) gets Home and
    a [proxy nobody named](remote.md#named-proxies) gets no place, with
    the peer address still shown. Quick Connect's bound on codes takes the
    same local rule (the `addresses` crate) without the server's own
    networks, Tailscale's addresses away on both families
    ([jellyfin.md](jellyfin.md)).
- **Country only.** DB-IP's free country list (IP to Country Lite, CC BY
  4.0) in MaxMind DB form is 8 MB; the city one is 120 MB, and city-level
  guesses on free lists are often wrong and say more about a person than
  the household needs. A Raspberry Pi holds the country list in memory
  without notice.
- **Getting it**: Bosh downloads
  `https://download.db-ip.com/free/dbip-country-lite-YYYY-MM.mmdb.gz` into
  `places/`, checks it opens and answers a known address, then swaps it in;
  the old one stays until then. DB-IP publishes monthly: from the 1st,
  Bosh looks for the new month's once a day until it's there. A failed
  download tries again in an hour, then daily, keeping the list it has;
  a try due within five minutes is made by the hourly check before it.
  Turning places on queues the download at once.
  More than two months since the list's month, Settings says it's out of
  date; places still come from it. The download is a `places.update` job,
  looked at hourly, so its runs show in Activity → Tasks' History; it
  reads at most 64 MB, unzips at most 256 MB, and goes through the
  server's outside requests (public addresses only, its own budget).
  The list is written beside the old one and renamed over it.
- **Or a file** the administrator supplies, by its path on the server (or
  `places_file` in the config file, which then shows in Settings as set
  there, and turns places on): any country list in MaxMind DB form, like
  DB-IP's or MaxMind's GeoLite2 Country, by its absolute path, ending
  `.mmdb`. Bosh reads it again when it changes (it looks every 30
  seconds), keeping the list it read until the new one reads whole, and
  downloads nothing. Its maker and month come from the file's own
  metadata. A file Bosh couldn't open is tried at each look, and a path
  given again is read again, as its permissions may have changed.
- **Credit**: DB-IP's license asks for a link to db-ip.com on each page
  that shows its results, worded "IP Geolocation by DB-IP". Every place
  that is a country also carries `places_by`, the list's credit: its
  words and link (in the place, as some answers are bare lists). Bosh knows DB-IP's and MaxMind's GeoLite2 wording, by
  the file's metadata; another maker's file gives its own description and
  no link. The web client shows it at the foot of each list or section
  that shows a country, and in Settings with the license named. Whether a
  supplied file's terms are met beyond that is its administrator's
  business.
- **Turning it off**, or choosing a file, deletes the downloaded list
  (`places/list.mmdb`) and nothing else: a supplied file may be kept in
  the same folder. Backups leave the list out: it's downloaded again.
- **Log lines**: an opened line is placed by the client's address it
  names, `from` or `client`, else `address`; the server's own addresses
  (unspecified, loopback or its interfaces', as a listener's) have no
  place.
- **API**: `GET`/`PATCH /api/v1/network/places` (administrators): on or
  off, the source (`dbip` or `file`, with the file's path), and the state:
  `off`, `downloading` (with bytes), `ready` (list, month, updated),
  `failed` (no list: reason, next try), `stale` (out of date, with since
  when), `waiting` (a file chosen, with no path yet), or `unreadable` (a
  file it can't use, and why). `POST /api/v1/network/places/update`
  tries now, or reads the file again.
- **Other clients**: Jellyfin apps don't see places; their answers are as
  Jellyfin's.

## Open questions

None at present. The default ports were settled with the name:
2674 (B-O-S-H on a phone's keypad), for TCP and UDP. It's clear of the
ports media servers and their companions use (Plex 32400, Jellyfin 8096,
Emby 8096, Pley 7539, Radarr 7878, Sonarr 8989) and of the Synology's
own, and below every system's range for outgoing ports. IANA registers it
to "ewnn", which nothing common uses.
