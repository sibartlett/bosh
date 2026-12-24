# Bosh on Synology

Bosh installs on a Synology NAS as a package: Package Center starts and
stops it, the DSM desktop gets a Bosh icon, and updates keep your data
([specs/ops.md](../../specs/ops.md#where-it-runs)). It needs DSM 7.0 or
newer on a NAS with an Intel processor: the package is `x86_64`. ARM
models can run the [Docker image](../docker/README.md) instead, on the
CPU. On models with an Intel GPU, such as the DS920+ or the DS224+, Bosh
transcodes with Quick Sync.

Bosh isn't ready for others yet. Until the first release (phase 1d), the
package comes from the Packages workflow: Actions → Packages, a run's
`synology-package` artifact.

The package carries no FFmpeg. It runs the one in SynoCommunity's
`ffmpeg8` package, or `ffmpeg7`, which are built for DSM and, with
SynoCommunity's SynoCli Video Driver, use the NAS's GPU. An FFmpeg for
other Linux systems doesn't run on DSM, whose C library is older than
theirs. FFmpeg 8 is the one to have: with FFmpeg 7, playback works, but a
transcode that falls behind a slow disk catches up more slowly, and
HDR tone mapping keeps no shader cache.

## Install

1. **Add SynoCommunity.** In Package Center, open **Settings → Package
   Sources → Add**, with the name `SynoCommunity` and the location
   `https://packages.synocommunity.com`. Under **General**, set **Trust
   Level** to **Any publisher**: SynoCommunity's packages and Bosh's
   aren't signed by Synology.
2. **Install FFmpeg** from the Community tab: **ffmpeg8** (or
   **ffmpeg7**). For hardware transcoding on an Intel NAS, install
   **SynoCli Video Driver** too.
3. **Install Bosh.** In Package Center, choose **Manual Install** and pick
   `bosh-<version>-synology-x86_64.spk`. Keep **Run after installation**
   ticked.
4. **Make your account.** When Bosh starts for the first time, Package
   Center shows the setup link, `http://<your NAS>:2674/setup?code=…`.
   Open it and make the first account, which is the owner's. Until that
   account exists, the link is also in Bosh's log,
   `/var/packages/bosh/var/logs/bosh.log`. A restart makes a new code.
5. **Give Bosh your media.** Bosh runs as a user of its own, `bosh`, which
   DSM keeps out of shared folders until you let it in. In **Control Panel
   → Shared Folder**, edit the folder that holds your media. Under
   **Permissions**, choose **System internal user**, then give `bosh`
   **Read only**. Do the same for each media folder.
6. **Add your libraries.** After the account, setup asks about your
   server. Then open Bosh from the DSM desktop, or at
   `http://<your NAS>:2674`, and add a library. Libraries are folders under
   `/volume1`, such as `/volume1/video/Movies`.

## Updating

Install the new version's `.spk` with **Manual Install**. Package Center
upgrades the package in place and keeps your data: the database, keys,
backups, artwork and settings, in `/var/packages/bosh/var`. Bosh backs up
its database before an upgrade that changes it, then migrates it when it
starts.

## Uninstalling

Use Package Center. It asks whether to keep Bosh's data for a later
install (the default) or delete it. Deleting it deletes the backups in the
data folder too: copy any you want to keep first. Your media files are
never touched.

## Logs

| Log | Where |
|---|---|
| Bosh's | `/var/packages/bosh/var/logs/bosh.log`, kept as 4 files of 10 MB |
| The transcoder's | `/var/packages/bosh/var/logs/transcoder.log`, kept alike |
| The last start's | `/var/packages/bosh/var/logs/start.log`: what Bosh said as it started, even before its own log opened |

Package Center's **Log** tab for Bosh shows `bosh.log`. Reading the
files over SSH needs `sudo`: the data folder is the `bosh` user's alone.

## Hardware transcoding

With SynoCli Video Driver installed, the package asks DSM for the GPU
(`/dev/dri`), and Bosh's transcoder finds it when it starts.

If Bosh transcodes only on the CPU:

- Check that `/dev/dri` has `card0` and `renderD128` (over SSH), that the
  NAS has an Intel GPU at all (the `+` models with a Celeron or Pentium
  do; the Ryzen and Xeon models don't), and that SynoCli Video Driver is
  installed and running.
- Check that the `bosh` user is in the `videodriver` group: `id bosh` over
  SSH. DSM adds it when the package is installed. Reinstall the package
  if it's missing.

## Firewall and remote access

The package tells DSM its port. With DSM's firewall on, allow **Bosh**
(TCP 2674: the web client, the API, Jellyfin's apps and streams) under
**Control Panel → Security → Firewall → Edit Rules → Select from a list
of built-in applications**. Allow **Bosh (finding the server)** too
(UDP 7359): Jellyfin's apps on your network find Bosh by themselves
through it ([jellyfin.md](../../specs/jellyfin.md#discovery)); Bosh answers
only addresses on the local network, and Settings → Other apps turns it
off. A Jellyfin on the same NAS already has UDP 7359: Bosh then goes on
without it and says so there. The Plex-compatible API on a port of its
own (32400) needs a rule of its own: **Ports: Custom**,
TCP.

Finding Cast and AirPlay devices needs more. Bosh asks for them from a
port of its own each time, and they answer it there, so no fixed port
lets their answers in. Allow your local network instead: a rule for
**All** ports, with **Source IP** set to your network's subnet
(`192.168.1.0/255.255.255.0`, say).

The package doesn't ask DSM to forward any port on your router. From
outside your network, put Bosh behind a reverse proxy with HTTPS: DSM's
own (**Control Panel → Login Portal → Advanced → Reverse Proxy**) or
another.

Then tell Bosh which proxy that is, so it sees each visitor's own address
rather than the proxy's: at home or away, sign-in limits and the sessions
list depend on it ([specs/remote.md](../../specs/remote.md#named-proxies)).
Open **Settings → Network → Reverse proxies** and add its address: once
a request has come through it, Bosh suggests it there. `127.0.0.1` is a
proxy on the NAS itself, DSM's or one in a container with host
networking; a proxy elsewhere is its own address (`192.168.1.2`, say).
Never the whole home network, which Bosh refuses. A change takes effect
at once.

A `trusted_proxies` line in the config file sets the list instead, and
Settings then only shows it.

## Where things are

| What | Where |
|---|---|
| Bosh's programs | `/var/packages/bosh/target/bin/bosh`, `bosh-transcoder` |
| Data folder | `/var/packages/bosh/var` (DSM's `@appdata/bosh` on the volume) |
| Config file | `/var/packages/bosh/var/bosh.toml`, if you make one; `/var/packages/bosh/target/bosh.example.toml` lists its options |
| FFmpeg | SynoCommunity's, in `/var/packages/ffmpeg8/target/bin` or `ffmpeg7` (the newest installed); `ffmpeg` and `ffprobe` in `bosh.toml` pick another |

## How the package works

- Bosh runs as DSM's package user `bosh` (`conf/privilege`), never as
  root, with the data folder DSM gives packages. DSM owns the folder's
  lifetime: kept across upgrades, deleted on uninstall only when the
  wizard says so (`WIZARD_UIFILES/uninstall_uifile`,
  `scripts/postuninst`).
- `conf/resource` asks DSM for the GPU's device files (`video-driver`)
  and tells it the ports (`app/bosh.sc`): TCP 2674, and UDP 7359 for
  Jellyfin's apps looking for servers. `app/config` is the desktop icon.
  The other UDP ports in [specs/ops.md](../../specs/ops.md#ports) join
  `app/bosh.sc` as the parts that use them are built.
- `scripts/start-stop-status` starts `bosh run` with `BOSH_DATA_DIR` set
  to the data folder, and SynoCommunity's FFmpeg in `BOSH_FFMPEG` and
  `BOSH_FFPROBE` unless `bosh.toml` names them. Bosh starts its
  transcoder beside it. The script waits until `bosh health` says Bosh
  takes requests (`/health/ready`) and Bosh's log says it started, so
  another server on the same port doesn't pass for it, and shows the
  setup link in Package Center the first time. A stop gives Bosh 45
  seconds before it's killed. `scripts/preinst` refuses to install without an
  FFmpeg package.
- The programs are the static Linux build (`x86_64-unknown-linux-musl`),
  so DSM's C library doesn't matter. The same programs are in
  `bosh-<version>-linux-x86_64-static.tar.gz`.
- The package is Pley's, renamed, from its `deploy/synology` and
  `scripts/build-spk.sh` (https://github.com/pley-media-server/pley,
  commit 7335b91cc), Copyright (c) 2026 the Pley authors; AGPL-3.0-only.
  The icons are Bosh's own app icon.

Packages from CI carry the workflow's run number in their version
(`0.0.0-123`), so a newer build upgrades an older one of the same
version. A release's does too, but its file is named by the version
alone: `bosh-0.1.0-beta.1-synology-x86_64.spk` is `0.1.0-<run number>` in
Package Center, which takes only numbers. To build the package yourself, make the static Linux archive
(`scripts/build.sh --target x86_64-unknown-linux-musl`; on a Mac,
`BOSH_ZIGBUILD=1` with
[cargo-zigbuild](https://github.com/rust-cross/cargo-zigbuild)), unpack
it in `dist/`, then run
`scripts/build-spk.sh dist/bosh-<version>-linux-x86_64-static`. To
install your own build over one from CI, give it a larger build number:
`BOSH_SPK_BUILD=<number>` before `scripts/build-spk.sh`.
