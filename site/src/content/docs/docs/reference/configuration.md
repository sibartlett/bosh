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

### Set the mail server with Docker Compose

You can keep the mail server with the rest of your deployment instead.
Add all four settings to [the `.env` file](#with-docker-compose), then run
`docker compose up -d`.

```sh wrap
BOSH_SMTP_HOST=smtp.example.com
BOSH_SMTP_FROM=bosh@example.com
BOSH_SMTP_USERNAME=bosh@example.com
BOSH_SMTP_PASSWORD='your app password'
```

Bosh uses STARTTLS on port 587. If your provider needs TLS from the
start, add `BOSH_SMTP_ENCRYPTION=tls`, which uses port 465. For any
other port, add `BOSH_SMTP_PORT`.

**Settings → Connections → Manage mail server** now shows this server and
says the environment sets it. Choose **Test connection** to check the
sign-in. To change the server, edit `.env` and run `docker compose up -d`
again. To [use the saved server](#docker-compose-settings), remove all
the `BOSH_SMTP_` variables first.

Bosh won’t start with only some of the required settings.
[The startup log](/docs/troubleshooting/logs/#when-bosh-wont-open) names the missing ones.

To keep the password out of `.env`, replace `BOSH_SMTP_PASSWORD` with
`BOSH_SMTP_PASSWORD_FILE` and use
[a Docker secret](https://github.com/sibartlett/bosh/blob/main/deploy/docker/README.md#the-mail-server).

## Set your TMDB key with Docker Compose

If you use your own [TMDB API key](/docs/managing-your-server/libraries/#connect-to-tmdb),
you can add it to [the `.env` file](#with-docker-compose) instead of
entering it in Bosh. Then run `docker compose up -d`.

```sh wrap
BOSH_TMDB_API_KEY=your-key
```

**Settings → Connections** shows the last four characters, whether the key
works and that the environment sets it. If you take the variable out, Bosh
goes back to the key saved in Settings.

`docker compose config` prints the key. To keep it in a file of its own,
use `BOSH_TMDB_API_KEY_FILE` with
[a Docker secret](https://github.com/sibartlett/bosh/blob/main/deploy/docker/README.md#your-tmdb-key).

## Notifications

You’ll need an administrator account. If you’re
[moving to another ntfy server](/docs/integrations/ntfy/#change-the-ntfy-server),
follow those steps before turning delivery back on.

- For email, [connect a mail server](#mail-server), then choose
  **Notification settings** on the mail server page. This opens
  **Email notifications**. Only main profiles with a verified address
  can receive email.
- To connect your first ntfy or Discord service, open **Settings →
  Connections**. Under **Notifications**, choose **Add ntfy** or
  **Add Discord**.
- If ntfy or Discord is already connected, open **Settings →
  Notifications** to manage it or add the other service.

Before restricting access to ntfy or Discord, check who uses it.
Bosh keeps saved destinations but cancels pending deliveries for
profiles that lose access. Turning the service off also cancels
pending deliveries to the shared administrator destination.

Under **Available to**, choose **Administrators only** or **Everyone**
to turn on delivery. The default is **Off**. When adding ntfy, enter
the server’s HTTPS address without a topic. Choose **Add** for a new
ntfy or Discord connection. People can now
[choose their alerts](/docs/using-bosh/manage-notifications/#get-alerts-by-email-ntfy-or-discord).

For shared server alerts, choose a destination only administrators
can read. [Set up a private ntfy topic](/docs/integrations/ntfy/) or
[create a Discord webhook and test delivery](/docs/integrations/discord/).
Account security alerts never go to either service.

Changing the ntfy server removes all saved topics and access tokens.
Everyone who used ntfy will need to set it up again.

If a webhook address gets out, [replace it in Discord and Bosh](/docs/integrations/discord/#replace-a-compromised-webhook).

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

### Set the backups folder with Docker Compose

To keep [backups](/docs/managing-your-server/backups/) on another drive or a
NAS share, make a folder there that Bosh’s user can write to. Let no one
else open it: a backup holds everyone’s accounts and history. Then create
`compose.override.yaml` beside the supplied Compose file, with the path to
your folder as the `source`.

```yaml
services:
  bosh:
    environment:
      BOSH_BACKUP_DIR: /backups
    volumes:
      - type: bind
        source: /mnt/nas/bosh-backups
        target: /backups
        bind:
          create_host_path: false
```

Run `docker compose up -d`, then open **Settings → Backups**. **Where**
shows the folder and says the environment sets it. If Bosh can’t use the
folder, the reason is there too. Choose **Back up now** to try it.

Earlier backups stay in the old folder. To see them in the list, move
them to the new one. If you take these lines out, Bosh goes back to the
folder saved in Settings.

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

Keep your environment variables in a file named `.env` in
`bosh/deploy/docker`, beside the supplied Compose file. Include the three
from [installation](/docs/getting-started/install-bosh/#docker) so you
don’t have to repeat the `export` commands in each new terminal.

1. Create `.env` with your original values, then add any others you need.
   Run `id -u` and `id -g` to find your user and group numbers.

   ```sh wrap
   BOSH_MEDIA_DIR=/srv/media
   BOSH_UID=1000
   BOSH_GID=1000
   TZ=Europe/London
   ```

2. **Keep the output private.** `docker compose config` prints the
   password if you set `BOSH_SMTP_PASSWORD`. Run the command to check
   the values. A variable set in your terminal takes precedence over
   the one in `.env`.
3. Run `docker compose up -d` to apply the change. Restarting the
   container isn’t enough.
4. Open Bosh and check the setting below. If Bosh doesn’t open, run
   `docker compose logs bosh` and [check the startup log](/docs/troubleshooting/logs/#when-bosh-wont-open).

### Docker Compose settings

| Variable in `.env` | Where to check it |
| --- | --- |
| `TZ` | **Settings → Server → Time zone**. A time zone saved here or during setup takes precedence over `TZ`. The container defaults to UTC. |
| `BOSH_TRUSTED_PROXIES` | **Settings → Network → Reverse proxies**. List every proxy’s address, separated by commas. This replaces the whole list. |
| [`BOSH_SMTP_HOST` and the other mail settings](#set-the-mail-server-with-docker-compose) | **Settings → Connections → Manage mail server**. Choose **Test connection** to check sign-in. |
| [`BOSH_ADDRESS` and `BOSH_ADDRESS_WAY`](#set-boshs-address-with-docker-compose) | **Settings → Network → Address**. Set both together and [test the connection](/docs/managing-your-server/away-from-home/#check-that-it-works). |

The proxy list, mail server and address are read-only in Settings while
you supply them through Compose. To use a saved setting again, remove
all its variables from `.env` and your terminal. If you used Docker
secrets for mail, also remove `BOSH_SMTP_PASSWORD_FILE` and
`BOSH_SMTP_USERNAME_FILE` wherever you set them, including in
`compose.override.yaml`. Run `docker compose up -d` to apply the change.
If the proxy list is still read-only, check for a [startup flag or file setting](#network).

Only [trust addresses you’ve verified](/docs/managing-your-server/away-from-home/#trust-the-proxy).
Use each proxy’s own address, never your whole network. Bosh won’t start
with a list that trusts every address or a wide public network, but it can’t
recognize your home network in the list.

The [Docker settings table](https://github.com/sibartlett/bosh/blob/main/deploy/docker/README.md#running-it)
lists the variables you can use and explains how to add others.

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

### Set Bosh’s address with Docker Compose

You can keep [Bosh’s address](/docs/managing-your-server/away-from-home/#use-one-address-everywhere)
with the rest of your deployment. Follow the guide for your option first,
as these variables don’t set up a proxy, certificate or DNS. Then add both
to [the `.env` file](#with-docker-compose) and run `docker compose up -d`.

```sh wrap
BOSH_ADDRESS=bosh.example.com
BOSH_ADDRESS_WAY=proxy
```

| `BOSH_ADDRESS_WAY` | How people reach Bosh |
| --- | --- |
| `proxy` | [Your own domain](/docs/managing-your-server/away-from-home/#your-own-domain), open to the internet |
| `funnel` | [Tailscale Funnel](/docs/managing-your-server/away-from-home/#tailscale-funnel), open to the internet |
| `tailscale` | [Tailscale](/docs/managing-your-server/away-from-home/#tailscale), for devices on your tailnet |
| `home_https` | [HTTPS at home only](/docs/managing-your-server/away-from-home/#https-at-home-only) |

**Settings → Network → Address** now shows this address and says the
environment sets it. Run the [connection checks](/docs/managing-your-server/away-from-home/#check-that-it-works)
there. To restore the saved address, remove both variables and run
`docker compose up -d` again.

If people already use passkeys at another address, those keep working
there and not at the new one. To move them, the owner opens Bosh at the
new address and goes to **Settings → Users**, which says what will stop
working first.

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
