# Bosh

A self-hosted media server in Rust, under the AGPL ([LICENSING.md](LICENSING.md)),
that learns from Pley, Plex and Jellyfin.

It isn't ready for others yet: phases 1a to 1b3 (movies, the household,
shows, and Activity) are built and wait on their checks by hand, most of Live TV
is built ahead of its phase, and phase 1c (leaving Plex) is next. The
first public release is phase 1d. The order of work, and where it stands, is in
[PLAN.md](PLAN.md), and what it is and must do in [specs/](specs/), starting
with [specs/overview.md](specs/overview.md).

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
