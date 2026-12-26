---
title: Update Bosh
description: Install a newer server build while keeping your libraries and settings.
sidebar:
  order: 9
---

## Before you update

These instructions cover development builds. A newer build may change
the database in ways an older one can’t read.

A build from before December 26, 2026 can’t be updated. Newer builds
don’t open its data folder or restore its backups. Start the new build
with an empty data folder and set it up again.

1. [Make a backup](/docs/managing-your-server/backups/#make-a-backup)
   and keep a copy off the server. Keep the current build too.
2. Note the data folder, media paths and startup options you use now.
3. Check **Activity** and wait for playback and recordings to finish.

## Docker

If you followed the [Docker installation guide](/docs/getting-started/install-bosh/#docker),
open a terminal in `bosh/deploy/docker`. Repeat the three `export`
commands with your original values, unless you
[keep them in `.env`](/docs/reference/configuration/#with-docker-compose). Check that `config` still contains
your server data.

If you use extra Compose files, include the same ones when you update.
Keep the logs private. They can contain a setup link.

Run `git status` to check that you’re on `main` and have no changes
to tracked files. Then rebuild and start the server.

```sh wrap
git pull --ff-only
docker compose up -d --build
docker compose logs bosh
```

## Synology

[Download the new development build](/docs/getting-started/install-bosh/#get-a-development-build)
named `synology-package` and extract the ZIP.
Open **Package Center → Manual Install** and select the new `.spk`.
Install it over the existing package to keep your data.

## Linux

[Download the matching Linux build](/docs/getting-started/install-bosh/#linux)
and extract it to a new folder. Stop the running server with **Ctrl+C**
in its terminal. Start the new `bosh` alongside the new `bosh-transcoder`
using the same account, data folder and listen address as before.

## Check the update

Open your usual Bosh address. Sign in, check that your libraries are
there and play a movie. If you see first-time setup, stop the server
and check the data folder and its permissions before creating an account.

If the new build can’t open the database, keep the data folder intact.
To go back, use the previous build with a separate empty data folder
and [restore the backup from before the update](/docs/managing-your-server/backups/#restore-on-a-new-server).
Running the older build against an upgraded database can damage it.
