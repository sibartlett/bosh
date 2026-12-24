#!/usr/bin/env sh
# From Pley's scripts/build-spk.sh (https://github.com/pley-media-server/pley,
# commit 7335b91cc), Copyright (c) 2026 the Pley authors; AGPL-3.0-only.
#
# Synology package from a static Linux release folder (deploy/synology):
#   ./scripts/build-spk.sh dist/bosh-<version>-linux-x86_64-static [<out dir>]
# Output: <out dir>/bosh-<version>-synology-x86_64.spk (default: dist).
# BOSH_SPK_BUILD=<number> adds a build number to the package's version
# (<version>-<number>), so packages of one version from different commits
# upgrade one another in Package Center; CI gives its run number. DSM takes
# only numbers in a version, so 1.2.0-beta.1 is 1.2.0-<number> to it, and
# needs the number to come before the next beta and 1.2.0.
# BOSH_SPK_RELEASE=1 leaves the build number out of the file's name.
# What the package does is in deploy/synology/README.md.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
syn="$root/deploy/synology"

[ $# -ge 1 ] || { echo "usage: $0 <release folder> [<out dir>]" >&2; exit 2; }
release=$(cd "$1" && pwd)
name=$(basename "$release")
case "$name" in
    bosh-*-linux-x86_64-static) ;;
    *) echo "$name isn't a static Linux release folder (bosh-<version>-linux-x86_64-static)" >&2; exit 2 ;;
esac
version=${name#bosh-}
version=${version%-linux-x86_64-static}
file_version=$version
case "$version" in
    *-*)
        [ -n "${BOSH_SPK_BUILD:-}" ] || { echo "a pre-release needs a build number: set BOSH_SPK_BUILD" >&2; exit 2; }
        version=${version%%-*}
        ;;
esac
if [ -n "${BOSH_SPK_BUILD:-}" ]; then
    case "$BOSH_SPK_BUILD" in
        *[!0-9]*) echo "BOSH_SPK_BUILD isn't a number: $BOSH_SPK_BUILD" >&2; exit 2 ;;
    esac
    version="$version-$BOSH_SPK_BUILD"
fi
[ -n "${BOSH_SPK_RELEASE:-}" ] || file_version=$version
# DSM's versions are numbers separated by ".", "-" or "_".
case "$version" in
    "" | *[!0-9._-]*) echo "DSM takes only numbers in a version: $version" >&2; exit 2 ;;
esac
for f in bosh bosh-transcoder LICENSE.txt LICENSING.md README.md; do
    [ -f "$release/$f" ] || { echo "$release has no $f" >&2; exit 2; }
done
out=${2:-$root/dist}
mkdir -p "$out"
out=$(cd "$out" && pwd)

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
# Plain ustar archives, owned by root: no ._ files or extended attributes
# from macOS, and nothing of the builder's account.
export COPYFILE_DISABLE=1
if tar --version 2>/dev/null | grep -q 'GNU tar'; then
    owner="--owner=0 --group=0 --numeric-owner"
else
    owner="--uid 0 --gid 0"
fi

# package.tgz: what DSM extracts to /var/packages/bosh/target. The example
# config file isn't in the release archive, so it comes from this checkout.
mkdir -p "$work/package/bin"
cp "$release/bosh" "$release/bosh-transcoder" "$work/package/bin/"
chmod 755 "$work/package/bin/"*
cp "$release/LICENSE.txt" "$release/LICENSING.md" "$release/README.md" "$work/package/"
cp "$root/crates/bosh/bosh.example.toml" "$work/package/"
cp -R "$syn/app" "$work/package/app"
# shellcheck disable=SC2086 # $owner is several options.
tar --format=ustar $owner -C "$work/package" -czf "$work/package.tgz" .

# The package: INFO, icons, scripts, conf, wizards and package.tgz.
cp -R "$syn/scripts" "$syn/conf" "$syn/WIZARD_UIFILES" "$work/"
chmod 755 "$work/scripts/"*
cp "$syn/PACKAGE_ICON.PNG" "$syn/PACKAGE_ICON_256.PNG" "$work/"
if command -v md5sum > /dev/null 2>&1; then
    checksum=$(md5sum "$work/package.tgz" | cut -d' ' -f1)
else
    checksum=$(md5 -q "$work/package.tgz")
fi
extractsize=$(du -sk "$work/package" | cut -f1)
create_time=$(date -u +%Y%m%d-%H:%M:%S)
sed -e "s/@VERSION@/$version/" -e "s/@CHECKSUM@/$checksum/" -e "s/@EXTRACTSIZE@/$extractsize/" \
    -e "s/@CREATE_TIME@/$create_time/" "$syn/INFO.in" > "$work/INFO"
if grep -q '@' "$work/INFO"; then
    echo "INFO.in has a placeholder build-spk.sh doesn't fill" >&2
    exit 1
fi

spk="$out/bosh-$file_version-synology-x86_64.spk"
rm -f "$spk"
# shellcheck disable=SC2086
(cd "$work" && tar --format=ustar $owner -cf "$spk" INFO PACKAGE_ICON.PNG PACKAGE_ICON_256.PNG package.tgz scripts conf WIZARD_UIFILES)
echo "wrote $spk"
