---
title: Install the Bosh server
description: Run Bosh on the computer or NAS that can read your movies and shows.
sidebar:
  order: 1
---

:::caution[Before the first release]
Bosh is still in development. These instructions use development builds.
Start with a separate data folder and a few test files. To explore Bosh
without installing anything, [try the demo](/demo/).
:::

If someone already runs Bosh for you, ask for their server address and
[install the web app](/docs/using-bosh/install-the-web-app/) instead.

## Choose an installation

- [Docker](#docker) builds Bosh and includes FFmpeg on x86-64 and ARM64.
- [Synology](#synology) uses Package Center on an Intel NAS running DSM 7 or later.
- [Linux](#linux) runs Bosh directly on x86-64 or ARM64 with FFmpeg 8 or newer.

Keep the server on while you watch. Give it read access to your media and
a separate writable folder for its database, settings, artwork and backups.
Bosh uses TCP port `2674`. Keep setup on a trusted network and keep the
setup link private. Whoever uses it first can become the server owner.

## Docker

On a Linux computer with Git, Docker and Docker Compose, open a terminal
as a regular user who can run Docker and read your media. The included
Compose file builds from source, so you don’t need a published Bosh image.

```sh wrap
git clone https://github.com/sibartlett/bosh.git
cd bosh/deploy/docker
mkdir -m 700 config
```

Replace `/srv/media` below with the full path to your existing media folder.
For example, if your movies are in `/srv/media/Movies`, use `/srv/media`.

```sh wrap
export BOSH_MEDIA_DIR="/srv/media"
export BOSH_UID="$(id -u)"
export BOSH_GID="$(id -g)"
docker compose up -d
docker compose logs bosh
```

The first build can take a while. Bosh keeps its data in `config` and sees
your media as read-only under `/media`. Keep the same environment variables
when running Compose again.

By default, only this computer can open Bosh. Open the setup link from the
log in a browser on this computer. If the server has no screen, use
SSH from the computer where you’ll watch. Replace `user@server` with your
usual SSH login.

```sh wrap
ssh -N -L 2674:127.0.0.1:2674 user@server
```

Leave that terminal open and open the setup link on your computer.

[Create your owner account](/docs/getting-started/first-library/).

## Synology

1. In **Package Center → Settings → Package Sources**, add **SynoCommunity**
   with the location `https://packages.synocommunity.com`. Install **ffmpeg8**
   from **Community**. Bosh also accepts **ffmpeg7**.
2. [Get the development build](#get-a-development-build) named
   `synology-package`. Extract the ZIP to find the `.spk` file.
3. In **Package Center**, choose **Manual Install**, select the `.spk` and
   keep **Run after installation** selected.
4. Copy the setup link from Package Center. If you missed it, check the
   Bosh log at `/var/packages/bosh/var/logs/bosh.log`.
5. In **Control Panel → Shared Folder**, edit your media folder. Under
   **Permissions**, choose **System internal user** and give `bosh`
   **Read only** access. Repeat for each share you want Bosh to scan.

Open the setup link and [create your owner account](/docs/getting-started/first-library/).
A folder on the NAS might look like `/volume1/video/Movies`.

## Linux

Run `uname -m` to check your processor. [Get the development build](#get-a-development-build)
that matches it.

| Processor | Artifact |
| --- | --- |
| `x86_64` | `archive-x86_64-unknown-linux-gnu` |
| `aarch64` | `archive-aarch64-unknown-linux-gnu` |

If your x86-64 system has an older version of glibc, choose
`archive-x86_64-unknown-linux-musl` for the static build.

Install FFmpeg 8 or newer, including FFprobe. Check that both commands work
in the terminal where you’ll start Bosh.

```sh wrap
ffmpeg -version
ffprobe -version
```

Extract the ZIP, then the `.tar.gz` inside it. In the folder containing
`bosh` and `bosh-transcoder`, run the following as a regular user with
read access to your media.

```sh wrap
./bosh --data-dir "$HOME/bosh-test" --listen 127.0.0.1:2674
```

This starts Bosh on this computer only. Leave the terminal open while
you watch. Use the same data folder the next time you start Bosh.
Open the setup link in the terminal to [create your owner account](/docs/getting-started/first-library/).

## Get a development build

Sign in to GitHub and open [Bosh’s Packages workflow](https://github.com/sibartlett/bosh/actions/workflows/packages.yml).
Choose a successful run started manually on the `main` branch.
Under **Artifacts**, download the ZIP named in the instructions for your platform.
If the artifacts have expired, look for a newer successful run on `main`.
