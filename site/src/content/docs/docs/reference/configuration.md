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

## Mail server

In development builds, an administrator can connect one outgoing mail
server for Bosh. Have your provider’s SMTP settings and sign-in details
ready. If the provider requires an app password, create one for Bosh.

1. Open **Settings → Connections → Set up email**.
2. Enter the **SMTP server** name without a protocol or port.
   Choose **STARTTLS** (usually port **587**) or **TLS** (usually **465**).
   Use the port your provider specifies.
3. Enter a **From address** the provider lets you send from, then your
   **Username** and **Password**. Choose **Test and save**.

When Bosh signs in, you’ll see the server, port, encryption and sender.
Bosh keeps the sign-in details encrypted and hides them after saving.
**Test connection** checks sign-in again. Neither test sends a message
or checks whether the provider accepts the sender address.

To [verify an account email address](/docs/managing-your-household/accounts-and-profiles/#verify-your-email-address),
the owner must also set Bosh’s HTTPS address in **Settings → Network**.
People who saved an address before setup can then request a link in
**Account → Email**.

If the test fails, check the host name, port and encryption together.
Bosh requires a valid certificate for that name. For a refused sign-in,
check whether your provider allows SMTP and requires an app password.
After five tests in a minute, wait a minute before trying again.

Open **Manage mail server → Replace** to change settings. Enter both
sign-in fields again. The old server stays connected until the new one
passes the test. To stop future mail, choose **Disconnect** and confirm.
This removes the saved credentials. It leaves notification preferences alone.

## Notifications

To offer email alerts, [connect a mail server](#mail-server) and open
**Settings → Connections → Email notifications**. For other services,
choose **Add ntfy** or **Add Discord** in **Connections**. For ntfy,
enter the HTTPS address of the server without a topic. Choose who can
use the service under **Available to**, then choose **Add**.

Manage these services in **Settings → Notifications**. Each starts
**Off**. Choose **Administrators only** or **Everyone**. Only main
profiles with a verified address can receive email. People can now
[choose their alerts](/docs/using-bosh/lists-and-playlists/#hear-about-new-episodes).

For shared server alerts, set up a topic or webhook under **Server alerts
for administrators**. Choose **Test and save** and look for the test in
the topic or channel. Anyone who can read it can see the alerts.
Account security alerts never go there.

Turning a service off pauses delivery and keeps saved destinations.
Changing the ntfy server removes all saved topics and access tokens.
Everyone who used ntfy will need to set it up again.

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

### With Docker Compose

Put environment variables in a file named `.env` in `deploy/docker`,
beside the supplied Compose file, with one on each line.

```sh wrap
TZ=Europe/London
BOSH_TRUSTED_PROXIES=192.168.1.2
```

Replace `192.168.1.2` with your own reverse proxy’s address, or leave
that line out. Only [trust addresses you’ve verified](/docs/managing-your-server/away-from-home/#trust-the-proxy).

Run `docker compose up -d` in that folder to apply a change. Restarting
the container isn’t enough. A time zone chosen in **Settings → Server**
is used instead of `TZ`.

The Compose file passes on only the variables it names. The
[Docker settings table](https://github.com/sibartlett/bosh/blob/main/deploy/docker/README.md#running-it)
lists them.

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
Only [trust addresses you’ve verified](/docs/managing-your-server/away-from-home/#trust-the-proxy).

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
