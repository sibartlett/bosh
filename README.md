# Bosh

A self-hosted media server in Rust, under the AGPL ([LICENSING.md](LICENSING.md)),
that learns from Pley, Plex and Jellyfin. The website, with a demo in the
browser, is [bosh.media](https://bosh.media).

It isn't ready for others yet. Phases 1a to 1b3 (movies, the household,
shows, and Activity) are built and wait on their checks by hand. Most of
phase 1c (leaving Plex) and of phase 3 (Live TV) is built ahead of its
phase; what's left of 1c, mainly the Plex-compatible API for tools, is
listed in the plan. The first
public release is phase 1d. The order of work, and where it stands, is in
[PLAN.md](PLAN.md), and what it is and must do in [specs/](specs/), starting
with [specs/overview.md](specs/overview.md).

Built so far:

- Movie and show libraries from local folders, matched on TMDB, with
  artwork, people, search, Home's rows, and seek previews and intro and
  credits markers made in the background.
- Playing in the browser, as it is or converted, with Automatic quality,
  subtitles, the queue, and hardware conversion where there's hardware.
- The household: accounts and profiles, limits and age limits,
  invitations, PINs, app passwords, backups and restoring.
- Collections, playlists and smart rules, TMDB's box sets, My List and
  each profile's own ratings.
- Live TV from IPTV and HDHomeRun, with guides, the pause buffer and
  recordings by rule.
- Casting to Google Cast and AirPlay devices, and remote control between
  the web client and other devices.
- Jellyfin's apps, through the Jellyfin-compatible API: browsing and
  playing movies and shows, Live TV and recordings, favorites,
  collections and playlists, seek previews, markers and remote control.
- Moving in from Plex: people, watch state and history, ratings,
  collections, playlists, edits, artwork, markers and recording rules.
- Activity, with what's playing, background work and the server's
  numbers, and Settings → Logs.

## Building

```sh
cargo build            # the server's crates (Rust from rust-toolchain.toml)
cargo nextest run      # the tests (cargo-nextest: nexte.st)
cargo test --doc       # the doc tests, which nextest doesn't run
cargo clippy --workspace --all-targets -- -D warnings   # on Windows: without --workspace
cargo deny check licenses bans sources
cargo deny check advisories
bun scripts/check-spelling.mjs
```

The web client is in [web/](web/README.md): `bun install`, then `bun run dev`
beside `cargo run -p bosh`.

`scripts/build.sh` makes a release archive in `dist/`,
[deploy/docker](deploy/docker/README.md) has the Docker image, and
[deploy/synology](deploy/synology/README.md) the Synology package.

`--workspace` includes `tools/iroh-bench`, which builds on Linux and macOS
only. How it's built, tested and released is in
[specs/practices.md](specs/practices.md).
