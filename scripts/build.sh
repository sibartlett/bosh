#!/usr/bin/env bash
# From Pley's scripts/build.sh (https://github.com/pley-media-server/pley,
# commit 3451249c2), Copyright (c) 2026 the Pley authors; AGPL-3.0-only.
#
# A release archive: the server, with the web client built into it, and its
# transcoder, side by side, with the license and, on Linux and macOS, the
# service file, or on Windows the programs' symbols
# (specs/practices.md#releases). Needs bun for the client.
#
#   scripts/build.sh [--target <rust target triple>]
#
# Writes dist/bosh-<version>-<os>-<arch>[-static].tar.gz (.zip on Windows).
# BOSH_ZIGBUILD=1 cross-compiles with cargo-zigbuild (a Mac building the
# static Linux one, say).
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n1)

target=""
while [ $# -gt 0 ]; do
    case "$1" in
        --target) target=$2; shift ;;
        *) echo "unknown option: $1" >&2; exit 2 ;;
    esac
    shift
done
[ -n "$target" ] || target=$(rustc -vV | sed -n 's/^host: //p')

# The web client first: release builds embed web/dist.
(cd web && bun install --frozen-lockfile && bun run build)

build=build
[ -n "${BOSH_ZIGBUILD:-}" ] && build=zigbuild
"${BOSH_CARGO:-cargo}" "$build" --release --locked --target "$target" -p bosh -p transcoder
bin="target/$target/release"

case "$target" in
    *-apple-darwin) os=macos ;;
    *-linux-*) os=linux ;;
    *-windows-*) os=windows ;;
    *) echo "no archive for $target" >&2; exit 2 ;;
esac
arch=${target%%-*}
[ "$arch" = aarch64 ] && arch=arm64
# A musl build is static: it runs on a Linux whose glibc is too old for the
# other archive, such as a Synology NAS's.
static=""
case "$target" in *-linux-musl) static=-static ;; esac
exe=""
[ "$os" = windows ] && exe=.exe

name="bosh-$version-$os-$arch$static"
out="dist/$name"
rm -rf "$out" && mkdir -p "$out"
cp "$bin/bosh$exe" "$bin/bosh-transcoder$exe" "$out/"
cp LICENSE "$out/LICENSE.txt"
cp LICENSING.md README.md "$out/"
case "$os" in
    linux) cp deploy/systemd/bosh.service "$out/" ;;
    macos) cp deploy/launchd/bosh.plist "$out/" ;;
    # The names of functions, which a panic's backtrace reads from beside
    # the program, by the name the program has for the file: rustc's, with
    # underscores.
    windows) cp "$bin/bosh.pdb" "$bin/bosh_transcoder.pdb" "$out/" ;;
esac

if [ "$os" = windows ]; then
    rm -f "dist/$name.zip"
    powershell -NoProfile -Command "Compress-Archive -Path 'dist/$name' -DestinationPath 'dist/$name.zip'"
    echo "wrote dist/$name.zip"
else
    tar -C dist -czf "dist/$name.tar.gz" "$name"
    echo "wrote dist/$name.tar.gz"
fi
