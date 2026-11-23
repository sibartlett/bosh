# Bosh

A self-hosted media server in Rust, under the AGPL ([LICENSING.md](LICENSING.md)),
that learns from Pley, Plex and Jellyfin. Bosh is a working name.

It isn't usable yet: this is phase 0, the foundations. The order of work is
in [PLAN.md](PLAN.md), and what it is and must do in [specs/](specs/), starting
with [specs/overview.md](specs/overview.md).

## Building

```sh
cargo build            # the server's crates (Rust from rust-toolchain.toml)
cargo test
cargo clippy --workspace --all-targets -- -D warnings
cargo deny check licenses bans sources
bun scripts/check-spelling.mjs
```

How it's built, tested and released is in
[specs/practices.md](specs/practices.md).
