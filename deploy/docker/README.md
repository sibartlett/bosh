# Bosh in Docker

One image with Bosh, its transcoder and FFmpeg 9, for x86-64 and ARM64
([specs/ops.md](../../specs/ops.md#where-it-runs)). Bosh isn't usable yet:
in phase 0 the image runs the server, its API and first-start setup, for
checking on devices.

## The image

CI builds it on pull requests that change the packaging, and publishes it
when the Packages workflow is run by hand on `main` (Actions → Packages →
Run workflow):

| Tag | What |
|---|---|
| `ghcr.io/<owner>/bosh:main` | The latest published from `main` |
| `ghcr.io/<owner>/bosh:sha-<commit>` | One commit's |

GitHub keeps a package's visibility apart from its repository's. While
the image's package is private, sign in to the registry first with a
GitHub token that has only `read:packages` (`docker login ghcr.io`). On a Synology, in Container Manager: Registry →
Settings → Add, with `https://ghcr.io`, your GitHub name and that token.

Release tags (`:0.1.0`, `:0.1`, `:latest`, and `:beta` for the newest
version, pre-releases included) come with the first release, in phase 1d
([docs/RELEASING.md](../../docs/RELEASING.md)).

## Running it

```sh
docker run -d --name bosh --restart unless-stopped --stop-timeout 30 \
  -p 2674:2674 -v /srv/bosh:/config -v /srv/media:/media:ro \
  ghcr.io/<owner>/bosh:main
docker logs bosh    # the setup link, with its code
```

The link says `localhost:2674`: from another computer, use the host's name
or address, and the port you published if it isn't 2674.

Or with Compose, from this folder, locked down (read-only image, no
capabilities, published on this computer only):

```sh
mkdir -p config media && chmod 700 config
BOSH_IMAGE=ghcr.io/<owner>/bosh:main BOSH_PULL_POLICY=missing docker compose up -d
```

Without `BOSH_IMAGE`, Compose builds the image from this checkout.

| Setting | Default | What |
|---|---|---|
| `BOSH_CONFIG_DIR` | `./config` | The data folder: database, keys, logs, backups |
| `BOSH_MEDIA_DIR` | `./media` | Your media, read-only at `/media` |
| `BOSH_UID`, `BOSH_GID` | `1000` | The user Bosh runs as: owns the data folder, reads the media |
| `BOSH_PUBLISH` | `127.0.0.1:2674` | Where port 2674 is published |
| `BOSH_IMAGE` | `bosh:local` | The image |
| `BOSH_PULL_POLICY` | `build` | `build` from this checkout, or `missing` for a published image |
| `BOSH_SHM_SIZE` | `2gb` | Shared memory, at most |
| `BOSH_LOG` | `info` | Log levels |
| `BOSH_LISTEN` | Port 2674 | Where Bosh listens: a port, or an address and port (`192.168.1.10:2674`). Only for the host's network: with a published port, change `BOSH_PUBLISH` instead |
| `BOSH_LOG_FORMAT` | `text` | How log lines are written: `text`, or `json` for a log collector |
| `TZ` | UTC | The time zone, as `Europe/London`, until one is set in setup or Settings → Server |
| `BOSH_TRUSTED_PROXIES` | Settings' list | The [reverse proxies](#behind-a-reverse-proxy) in front of Bosh, separated by commas; replaces the list in Settings, which then only shows it. Name each proxy's own address, never your home's network: Bosh doesn't start with a list that holds every address or a wide public network, but can't tell which network is your home's |
| `BOSH_TAILSCALE_SOCKET` | Found by itself | Tailscale's socket in the container, when it's [mounted](#signing-in-with-tailscale) somewhere else |
| `BOSH_VAAPI_DEVICE` | The first Intel or AMD GPU | The GPU to convert on, as `/dev/dri/renderD129`, once the container is given it |
| `BOSH_ADDRESS`, `BOSH_ADDRESS_WAY` | Settings' address | [Bosh's address](#boshs-address), and how it's reached |
| `BOSH_OIDC_ISSUER` and the rest | Settings' provider | The [single sign-on provider](#single-sign-on) |
| `BOSH_SMTP_HOST` and the rest | Settings' mail server | The [mail server](#the-mail-server) |
| `BOSH_TMDB_API_KEY` | Settings' key | Your [TMDB API key](#your-tmdb-key) |
| `BOSH_BACKUP_DIR` | Settings' folder, or `/config/backups` | The folder in the container [backups go to](#backups-on-another-disk) |

Keep them in a `.env` file beside `compose.yaml`, `BOSH_IMAGE` and
`BOSH_PULL_POLICY` too, so every `docker compose` command uses the same
ones. A variable set in the shell wins over the file, and `docker compose
config` shows what's used. After a change, run `docker compose up -d`: a
restart alone keeps the old values.

Any other variable Bosh reads (`docker exec bosh bosh --help`) goes under
`services.bosh.environment` in a `compose.override.yaml`, which Git
ignores.

## Bosh's address

Bosh can take the HTTPS address your household uses from `.env` instead
of **Settings → Network → Address**, which then only shows it and runs
its checks:

| Setting | What |
|---|---|
| `BOSH_ADDRESS` | The name, as `bosh.example.com`, with a port only if it needs one |
| `BOSH_ADDRESS_WAY` | How it's reached: `proxy` (your own domain, open to the internet), `funnel` (Tailscale Funnel), `tailscale` (your tailnet only) or `home_https` (your own domain, at home only) |

Set both or neither. They tell Bosh the address and don't set up the
proxy, its certificate or DNS: follow [the
guide](https://bosh.media/docs/managing-your-server/away-from-home/) for
your way first. With `proxy` and `funnel`, anyone on the internet can
reach the sign-in page. Behind a proxy, set
[`BOSH_TRUSTED_PROXIES`](#behind-a-reverse-proxy) too.

Installed apps, offline downloads and notifications stay at the address
they were made at, so change it as rarely as you can. Passkeys already
made keep the old address too: to move them, the owner opens Bosh at the
new one and goes to **Settings → Users**. To go back to the address Settings had, take both variables out
and run `docker compose up -d`.

## Single sign-on

Bosh can take its OpenID Connect provider from `.env` instead of
**Settings → Users → Sign-in**, which then shows it, tries a sign-in and
keeps the choices about who gets an account:

| Setting | What |
|---|---|
| `BOSH_OIDC_ISSUER` | The provider's issuer address, as `https://auth.example.com` |
| `BOSH_OIDC_CLIENT_ID`, `BOSH_OIDC_CLIENT_SECRET` | What the provider gave for Bosh |
| `BOSH_OIDC_NAME` | Its name, for the button: "Sign in with Authentik" |

Set all four or none: Bosh doesn't start with only some of them, and its
log names what's missing. Sign-ins start and end at [Bosh's
address](#boshs-address), so set that too, here or in Settings, and give the
provider the redirect address `https://<Bosh's address>/api/v1/auth/sso/callback`.
Register Bosh there as [the
guide](https://bosh.media/docs/managing-your-server/single-sign-on/) says.

`docker compose config` and `docker inspect` show the secret, so
`BOSH_OIDC_CLIENT_SECRET_FILE` can name a file instead, as the [mail
server's password](#the-mail-server) does.

Another issuer is another provider. Accounts linked to the one Settings
had, or to an issuer set here before, keep those links, but can't use
them until that provider is back. Meanwhile, someone with no password can
still sign in with a passkey that works at the address they use. A linked
Tailscale account works too, while Tailscale sign-in is on and they open
Bosh straight over Tailscale, not through a proxy. Before you change the
issuer, give a password to anyone who has neither. To go back to the
provider Settings had, take the variables out and run
`docker compose up -d`.

## The mail server

Bosh can take its outgoing mail server from `.env` instead of
**Settings → Connections**, which then only shows it and tests it:

| Setting | Default | What |
|---|---|---|
| `BOSH_SMTP_HOST` | None | The server's name, as `smtp.example.com` |
| `BOSH_SMTP_FROM` | None | The address Bosh sends from |
| `BOSH_SMTP_USERNAME`, `BOSH_SMTP_PASSWORD` | None | The sign-in |
| `BOSH_SMTP_ENCRYPTION` | `starttls` | `starttls`, or `tls` from the start of the connection |
| `BOSH_SMTP_PORT` | `587`, or `465` with `tls` | The port |

The first four go together: Bosh doesn't start with only some of them, and
its log names what's missing. In `.env`, put single quotes around a
password with a `$`, a `#` or a space in it.

`docker compose config` and `docker inspect` show what's in `.env`, the
password too. To keep it out of both, put it alone in a file that
`BOSH_UID` can read and give it to Bosh as a secret, in
`compose.override.yaml`:

```yaml
services:
  bosh:
    environment:
      BOSH_SMTP_PASSWORD_FILE: /run/secrets/smtp_password
    secrets:
      - smtp_password
secrets:
  smtp_password:
    file: ./secrets/smtp_password
```

`BOSH_SMTP_USERNAME_FILE` works the same way. Git ignores the `secrets`
folder here; keep it as private as your data folder. To go back to the mail server Settings
had, take the variables out and run `docker compose up -d`.

## Your TMDB key

To match movies and shows, Bosh needs a [free TMDB API
key](https://bosh.media/docs/integrations/tmdb/) of your own. You can add it at
any time in **Settings → Connections**. Or set the key, or a read access token,
as `BOSH_TMDB_API_KEY` in `.env`: Settings then only shows its last four
characters and whether it works, and setup doesn't ask for one.

`docker compose config` and `docker inspect` show the key, so
`BOSH_TMDB_API_KEY_FILE` can name a file instead, as the [mail server's
password](#the-mail-server) does. (`BOSH_TMDB_KEY` is another: a key to build
into [an image of your own](../../specs/scanning.md#project-keys).) To go back
to the key Settings had, take the variable out and run `docker compose up -d`.

## Backups on another disk

Backups go to `/config/backups` unless you choose another folder. To keep
them on another disk or a NAS share, [mount a folder on it and
name it](https://bosh.media/docs/reference/configuration/#set-the-backups-folder-with-docker-compose)
in `BOSH_BACKUP_DIR`. **Settings → Backups** then only shows it, and says
when Bosh can't use it.

Mount a folder inside the share rather than the share itself, with
`create_host_path: false`: when the share isn't mounted the folder isn't
there, so Docker says so instead of starting Bosh with backups filling the
host's own disk. `docker exec bosh bosh backup` writes there too.

Let only Bosh's user open the folder: a backup holds everyone's accounts and
history.

## Casting

Casting to Google Cast and AirPlay devices (Settings → Network) needs the
host's network: `--network host`, or `network_mode: host` in
`compose.yaml` in place of its `ports:`. On Docker's own network, Bosh's
search for devices stays inside it, and a TV can't fetch what it plays
from Bosh's address there, so Settings → Network says casting won't work.
On the host's network Bosh listens on the host's port 2674: mind the
firewall. A container with an address of its own on your home network
(macvlan, or ipvlan in L2 mode) can cast too, without the host's network.

A TV on another network the search doesn't cross (a VLAN) can be added by
its address in Settings → Network. A server listening only on its own
computer, behind a reverse proxy, can't cast: TVs fetch the stream from
Bosh directly, not through the proxy.

## Behind a reverse proxy

A reverse proxy (Caddy, nginx, Traefik, in a container or on the host)
hands Bosh every visitor's connection from its own address, which is a
local one: until Bosh knows it's a proxy, everyone through it looks at
home, so players start at the original quality, and sign-in limits and
the sessions list see one visitor
([specs/remote.md](../../specs/remote.md#named-proxies)). Tell Bosh which
proxy it is: open **Settings → Network → Reverse proxies** and add its
address, which Bosh suggests there once a request has come through it.
A proxy in a container on the same Docker network as Bosh is its address
there: give it a fixed one first (`ipv4_address` in Compose, `--ip` with
`docker run`), as Docker hands another container a freed address. Trust
that address alone, not the Docker network: with Bosh's port published,
connections to it can arrive from the network's gateway. A proxy on the
host is `127.0.0.1` with Bosh on the host's network; on Docker's own,
it's the Docker network's gateway, which Bosh suggests: then publish
Bosh's port on `127.0.0.1` alone (Compose's default here), so only the
host arrives from it. Never add the home network: with the
host's network Bosh refuses it, but on Docker's own it can't see the
home's to refuse it. A change takes effect at once; a `trusted_proxies`
line in the config file, or `BOSH_TRUSTED_PROXIES`, sets the list
instead, and Settings then only shows it.

## Jellyfin apps finding Bosh

Jellyfin's apps find servers on the local network by a broadcast to UDP
7359 ([jellyfin.md](../../specs/jellyfin.md#discovery)). Broadcasts don't
cross into Docker's own network, and Bosh would answer there with its
address inside it, which apps can't reach: on Docker's own network, give
the apps Bosh's address instead. With the host's network (`--network
host`, as for casting) Bosh answers them on the host's UDP 7359; allow it
in the host's firewall for the local network. Don't publish 7359 with
`-p` on Docker's own network: the answers would name the container's
address. Settings → Other apps turns it off.

## Signing in with Tailscale

Bosh signs people in by asking the host's Tailscale who their device is
([specs/accounts.md](../../specs/accounts.md#tailscale)). Mount its
socket's folder, `/var/run/tailscale`, at the same path in the container
(`compose.yaml` has the lines; the folder, as Tailscale makes its socket
anew each time it starts), and run on the host's network
(`--network host`, as for casting): on Docker's own, every tailnet
connection arrives from Docker's gateway, and Bosh can't tell who it is.
Tailscale in a container of its own works too, with Bosh on that
container's network (`network_mode: service:tailscale`) and its socket
folder shared. Tailscale's userspace networking can't be used: its
connections reach Bosh from the computer itself. Then turn it on in
**Settings → Users → Sign-in**.

On the host's network, a Tailscale device connected straight from your
home network counts as at home. On a Tailscale container's network Bosh
can't see your home's networks, so every Tailscale device counts as away,
at home too.

## Who it runs as

- Started as an ordinary user (`--user`, Compose's `user:`), Bosh runs as
  that user.
- Started as root, as Synology, Unraid and TrueNAS start containers, it
  runs as `PUID`:`PGID` (1000:1000 unless set), gives that user the data
  folder on the first start, and keeps no capabilities. `PUID=0` keeps
  root, for rootless Docker.
- With Rockchip, never run Bosh as root (`BOSH_UID=0` or `PUID=0`)
  outside rootless Docker. `compose.rockchip.yaml` shows Docker's hidden
  system files, the device tree among them, which a user without
  capabilities can read but not change; root could change them, the
  host's kernel settings among them. On a host with AppArmor,
  `compose.rockchip.apparmor.yaml` also takes Docker's whole AppArmor
  profile off Bosh, not only its rule for the device tree: the profile
  keeps a container from mounting and from writing the kernel's settings.
  Bosh is still not root, has no capabilities and can gain none, so it can
  do neither, and its image stays read-only; but the profile is also the
  layer that would still hold if Bosh ran as root. The image warns in its
  log when it starts as the host's root where Docker hasn't mounted the
  kernel's settings read-only, as it hasn't in a privileged container
  either.
- `docker exec bosh bosh …` runs a command as the same user.

The health check is `bosh health`, which asks `/health/ready` at the
address in `BOSH_LISTEN` or `/config/bosh.toml` (port 2674 unless set
there): change the port in one of those, not with a `--listen` flag.

## Hardware transcoding

The transcoder tests each encoder it finds when it starts and uses the
best that works (the log's `detected` line names them); with none, it
converts on the processor.

| Hardware | What it uses | Hand it to the container |
|---|---|---|
| Intel, AMD | VAAPI, Quick Sync (Intel 11th generation and newer), Vulkan tone mapping | `--device /dev/dri` |
| NVIDIA | NVENC, NVDEC, CUDA scaling, Vulkan tone mapping | `--gpus all` (needs the [NVIDIA Container Toolkit](https://docs.nvidia.com/datacenter/cloud-native/container-toolkit/latest/install-guide.html)) |
| Rockchip (RK3588, RK3568 and the like; arm64) | MPP decoding and encoding, RGA scaling | `--device` for `/dev/mpp_service`, `/dev/rga`, `/dev/dma_heap` and `/dev/dri` with `--security-opt systempaths=unconfined` (and `--security-opt apparmor=unconfined` on a host with AppArmor), or [compose.rockchip.yaml](compose.rockchip.yaml) with `BOSH_ROCKCHIP_GID` set to `stat -c %g /dev/mpp_service` (and [compose.rockchip.apparmor.yaml](compose.rockchip.apparmor.yaml) after it on a host with AppArmor) |

- Intel's drivers are in the x86-64 image only; Rockchip's MPP and RGA in
  the ARM64 image only.
- Where no GPU tone maps, the processor does, in 4K at about half the
  work it takes FFmpeg as released, Dolby Vision profile 5 in its colors.
- Rockchip needs Rockchip's own kernel, which has `/dev/mpp_service`
  (board makers' images, Armbian's vendor ones). Without it, and on other
  ARM64 boards such as the Raspberry Pi, Bosh converts on the processor.
  Its encoders take 8 bits: HDR is tone mapped on the processor (RGA
  brings RK3588's 10-bit frames to it) and HDR kept is x265's.
- Rockchip's MPP knows which chip it runs on, and so which codecs it has,
  only from the device tree, which Docker hides. `compose.rockchip.yaml`
  shows it (`security_opt: systempaths=unconfined`; Podman:
  `unmask=/sys/firmware` instead); without it, MPP knows H.264 and none of
  HEVC, VP9 or AV1, the log warns at every start, and Settings → Playback
  says so under Transcoder.
- On a host with AppArmor (`docker info` lists `apparmor` among its
  security options, as on Ubuntu), Docker's AppArmor profile denies
  reading the device tree as well. `compose.rockchip.apparmor.yaml` runs
  Bosh without that profile (`security_opt: apparmor=unconfined`), since
  Docker can't lift one rule of it; [Who it runs as](#who-it-runs-as)
  says what that gives up. On a host with SELinux (Fedora, RHEL), the
  log says SELinux refuses it instead, and the option is
  `security_opt: label=disable`.
- Docker won't start the container if a device it's handed is missing:
  older vendor kernels (4.19, common on RK3568) have no `/dev/dma_heap`,
  so leave it out there.
- If `/dev/rga` or `/dev/dma_heap` belongs to another group than
  `/dev/mpp_service`, add that group too (`group_add` in
  `compose.override.yaml`, or `--group-add`). Bosh sends every frame MPP
  decodes through RGA: without RGA's device the processor decodes while
  the chip still encodes, and the log warns "Bosh may not open /dev/rga"
  at every start. A device only root may open needs a group on the host:
  a udev rule such as `KERNEL=="rga", GROUP="video", MODE="0660"` (the
  group `stat -c %G /dev/mpp_service` names), then `sudo udevadm control
  --reload && sudo udevadm trigger` and the container recreated. A test by
  hand as root (`docker exec -u 0`) opens devices Bosh's user can't. A
  device that is in the container's `/dev` but wasn't passed to it (a
  `/dev` shared from the host) can't be opened by anyone: the log says
  "the container wasn't given it", and it needs `devices:` (`--device`).
- **Still on the processor?** `docker exec bosh ls -l /dev/mpp_service
  /dev/rga /dev/dma_heap` should list them all (missing on the host: not
  Rockchip's kernel), each readable and writable by Bosh's user: by its
  group (`docker exec bosh id` lists them) or by everyone (`crw-rw-rw-`).
  `docker exec bosh ls -l /dev/dri` should list `renderD128` for Intel
  and AMD; `docker exec bosh nvidia-smi` should list NVIDIA's GPU.
- **Rockchip converts H.264 on the chip, but not HEVC, VP9 or AV1?** MPP
  can't read the device tree: the log warns "Rockchip's MPP can't read the
  device tree" and names the option missing, `security_opt:
  systempaths=unconfined`, which `compose.rockchip.yaml` has, and on a
  host with AppArmor `compose.rockchip.apparmor.yaml` too, or on one with
  SELinux `label=disable`.

The ARM64 image's FFmpeg takes Rockchip's libraries, which makes it GPLv3
([LICENSING.md](../../LICENSING.md)); the x86-64 image's is GPLv2.

The other add-ons (Intel and AMD, NVIDIA), a reverse proxy in Docker and
the Unraid template come from Pley's packaging with the first release
(phase 1d).
