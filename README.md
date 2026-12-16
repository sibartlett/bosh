# <img src="site/public/assets/bosh-icon.svg" width="36" height="36" alt=""> Bosh

Bosh is a self-hosted media server for the whole family. Watch your movies,
shows and live TV in a browser, cast to your TV or send a season to a tablet
to watch offline.

**[Try the live demo](https://bosh.media/demo/)** · [Website](https://bosh.media/) · [Features](https://bosh.media/features/) · [Roadmap](https://bosh.media/features/checklist/#roadmap-next)

[![Bosh Home showing the movie Low Water and a row of titles to continue watching](site/public/assets/preview-library.webp)](https://bosh.media/demo/)

## Why I’m building Bosh

I want a media player that feels thoughtfully designed from the moment
you open it.

My daughter’s library should grow with her, with new movies and shows
opening up as she gets older. Before we hit the road, loading up her tablet
should take just a few taps from my phone or computer.

I’m building Bosh because I think a self-hosted media player deserves
that kind of attention to detail.

## What you can do today

- **Run it on your own hardware.** Accounts stay on your server. Bosh
  requires no central account and sends no telemetry.
- **Choose how to sign in.** Use a local password, an OpenID Connect
  provider or Tailscale in a browser directly over your tailnet.
- **Give everyone a profile.** Set library access, download permissions and
  age limits that adjust automatically as children grow up.
- **Watch across devices.** Pick up where you left off in the web player
  or a compatible Jellyfin app. Cast with Google Cast or AirPlay.
- **[Try TV mode](https://bosh.media/demo/?tv).** Browse the library, open
  the TV guide and change settings with a remote, controller or keyboard.
- **Take your library offline.** Install the web app, queue a download
  from another device and open Bosh on the destination device to collect it.
- **Watch and record live TV.** Connect IPTV or an HDHomeRun tuner, pause
  live channels and find recorded episodes alongside the rest of the series.
- **Move from Plex.** Preview the import and bring over profiles, watch
  history, ratings, collections and playlists. Your Plex server stays unchanged.

## Development status

Bosh is in active development. **0.1 will be the first public release.**
Our goal for 1.0 is a reliable experience for a household running one server,
including built-in requests and approvals backed by Radarr and Sonarr.

The [feature checklist](https://bosh.media/features/checklist/) shows what
works today and what’s planned.

## Getting started

The [browser demo](https://bosh.media/demo/) opens a sample library without
an account or installation. Try switching profiles, queuing a download for
Alex’s iPad or scheduling a recording. The demo simulates downloads and recordings.

### Run from source

Install the [pinned Rust toolchain](rust-toolchain.toml), Bun and FFmpeg
with `ffprobe`. From the repository root, build the transcoder and start
the server.

```sh
cargo build -p transcoder --bin bosh-transcoder
cargo run -p bosh
```

In a second terminal, start the web client from the repository root.

```sh
bun install
cd web
bun install
bun run dev
```

Open [localhost:5173](http://localhost:5173). The development server forwards
API requests to Bosh on port 2674.

For packaging, see the [Docker image](deploy/docker/README.md),
[Synology package](deploy/synology/README.md) or [release archive build script](scripts/build.sh).

## Contributing

Start with the [project plan](PLAN.md) and [architecture overview](specs/overview.md).
The [development practices](specs/practices.md) cover testing and review.
See the [web client](web/README.md) and [demo](demo/README.md) guides for local workflows.

## License

Bosh is licensed under the [GNU Affero General Public License v3.0 only](LICENSE).
See [Licensing](LICENSING.md) for credits and dependency licenses.

---

For my brother, Billy · _Forever 25_
