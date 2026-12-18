---
title: Server configuration
description: Choose server defaults and look up the options Bosh reads at startup.
sidebar:
  order: 1
---

## Server defaults

As an administrator, open **Settings → Server**. The **Server name**
helps people recognize your server when they sign in.

- **Language and country** sets the default language for titles and
  summaries and the country for age ratings and streaming services.
  Individual libraries can override these defaults. Changing the language
  leaves Bosh’s menus in English.
- **Time zone** determines when the [daily backup](/docs/managing-your-server/backups/)
  runs. If backups start at the wrong hour, check this setting first.
- **History** controls how long plays appear in **Activity → History**.
  Shortening this period can permanently remove older plays for everyone.
  Check the number of plays before confirming.

## Data folder

The data folder holds your database, keys, logs and backups. Keep it
private and separate from your media. The [installation guides](/docs/getting-started/install-bosh/)
use these locations.

- **Docker** — `deploy/docker/config` in the checkout, mounted at
  `/config` inside the container.
- **Synology** — `/var/packages/bosh/var`.
- **Linux** — `$HOME/bosh-test` in the example. Without `--data-dir`
  or `BOSH_DATA_DIR`, Bosh uses `$XDG_DATA_HOME/bosh` or, if that variable
  isn’t set, `$HOME/.local/share/bosh`.

If a familiar server suddenly asks you to create an owner account,
check that you started it with the original data folder.

## Which setting wins?

Use **Settings** for everyday changes. For startup options, Bosh uses
the first value it finds in this order.

1. A command-line flag such as `--log debug`.
2. An environment variable such as `BOSH_LOG=debug`.
3. A line such as `log = "info"` in `bosh.toml` inside the data folder.
4. The built-in default.

Set the data folder itself with `--data-dir` or `BOSH_DATA_DIR`.
Bosh needs that location before it can read the file. Restart Bosh
after editing the file. If it fails to start, undo your last edit and
[check the startup log](/docs/troubleshooting/logs/#when-bosh-wont-open).

## Network

| Setting in `bosh.toml` | What it controls |
| --- | --- |
| `listen` | HTTP address and TCP port. The default is port `2674` on all IPv4 addresses. |
| `discovery_port` | UDP port for Jellyfin apps looking for Bosh on your network. Leave it at `7359` for discovery. |
| `trusted_proxies` | Addresses Bosh trusts to report the viewer’s address. Initially empty. |
| `places_file` | Local country database for showing where connections come from. |
| `tailscale_socket` | Path to the local Tailscale service’s socket for Tailscale sign-in. |

For example, on Linux without Docker, this line lets only programs
on the same computer connect directly. Remove any conflicting
`--listen` flag if you want the file to take effect.

```toml wrap
listen = "127.0.0.1:2674"
```

With Docker, leave Bosh listening inside the container and control
access with the published port. The supplied Compose file publishes it
on `127.0.0.1` only. Use [HTTPS](/docs/managing-your-server/https/)
to reach Bosh from other devices.

If **Reverse proxies** is read-only in **Settings → Network**, check
`--trusted-proxies`, `BOSH_TRUSTED_PROXIES` and `trusted_proxies`.
Only [trust addresses you’ve verified](/docs/managing-your-server/https/#identify-reverse-proxies-in-bosh).

## Logs and video tools

| Setting in `bosh.toml` | Default |
| --- | --- |
| `log` | `"info"` |
| `log_format` | `"text"`. Use `"json"` for a log collector. |
| `transcoder` | `bosh-transcoder` beside the server executable |
| `ffmpeg` | `ffmpeg` on the server’s program search path |
| `ffprobe` | `ffprobe` on the same search path |

The supplied Compose file sets `BOSH_LOG` to `info` unless you override it.
For a temporary change, [log more detail for an hour](/docs/troubleshooting/logs/#record-more-detail)
in Bosh.

Run `bosh --help` to see the flags in your build. For examples of each
file setting, see [the sample configuration](https://github.com/sibartlett/bosh/blob/main/crates/bosh/bosh.example.toml).
