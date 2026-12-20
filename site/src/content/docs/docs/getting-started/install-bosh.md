---
title: Install the Bosh server
description: Run Bosh on a computer or NAS with access to your movies and shows.
sidebar:
  order: 1
---

:::caution[Before the first release]
These instructions use development builds of Bosh.
Start with a separate data folder and a few test files. To explore Bosh
without installing anything, [try the demo](/demo/).
:::

If someone already runs Bosh for you, ask for their server address and
[install the web app](/docs/using-bosh/install-the-web-app/) instead.

## Choose an installation

- [Docker](#docker) on x86-64 or ARM64 Linux. The build includes FFmpeg.
- [Synology](#synology) on an Intel NAS running DSM 7 or later.
- [Linux](#linux) on x86-64 or ARM64 without Docker. You’ll need FFmpeg 8 or newer.

Keep the server on while you watch. Give Bosh read access to your media
and a separate folder for its database, settings, artwork and backups.
Bosh listens on TCP port `2674`. Once you’ve created your owner account,
[use HTTPS to connect from other devices](/docs/managing-your-server/https/).

Set up Bosh on a trusted network. Keep the setup link private because
the first person to use it can take control of the server.

## Docker

You’ll need Git, Docker and Docker Compose. Open a terminal on the Linux
server as a regular user who can run Docker and read your media.
Get the Bosh source code and create a folder for your server data.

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

The first build can take a while. Bosh stores its data in `config` and
has read-only access to your media under `/media`.
In a new terminal session, return to `bosh/deploy/docker` and run the three
`export` commands again before using Compose.

By default, only the server itself can connect to Bosh. If you’re using
a browser on the server, follow the setup link in the log to
[create your owner account](/docs/getting-started/first-library/).

If you’re on another computer, run this command there to connect over SSH.
Replace `user@server` with your usual SSH login.

```sh wrap
ssh -N -L 2674:127.0.0.1:2674 user@server
```

Keep the SSH connection open. Follow the setup link in the Docker log to
[create your owner account](/docs/getting-started/first-library/).

Once you’ve finished setup, you can [run Tailscale alongside Bosh in Docker](/docs/managing-your-server/https/#run-tailscale-in-docker)
to [watch away from home](/docs/managing-your-server/away-from-home/).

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
   **Read only** access. Repeat for each shared folder you want Bosh to scan.

Open the setup link and [create your owner account](/docs/getting-started/first-library/).
When you add a library, look for a path such as `/volume1/video/Movies`.

## Linux

Run `uname -m` in a terminal. Use the result to [download the right build](#get-a-development-build).

| `uname -m` result | GitHub artifact |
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

Leave the terminal open while you watch. On the same computer, open the
setup link printed in the terminal to [create your owner account](/docs/getting-started/first-library/).
Use the same data folder next time so Bosh can find your settings and library.

## Get a development build

Sign in to GitHub and open [Bosh’s Packages workflow](https://github.com/sibartlett/bosh/actions/workflows/packages.yml).
Choose a successful run started manually on the `main` branch.
Under **Artifacts**, download the ZIP named in the instructions for your platform.
If the artifacts have expired, look for a newer successful run on `main`.

For startup options, data folders and ports, see [Server configuration](/docs/reference/configuration/).
