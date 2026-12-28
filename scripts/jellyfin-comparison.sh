#!/usr/bin/env bash
# Run in a fresh Linux checkout. Only the report filter writes comparison output to the job log.
set -euo pipefail
umask 077
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
export TMPDIR="$work" SQLX_OFFLINE=true CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
export DOTNET_CLI_TELEMETRY_OPTOUT=1

changes=$(git status --porcelain)
test -z "$changes"
python3 --version
rustc --version
bun --version | sed 's/^/Bun /'
dotnet --version | sed 's/^/.NET SDK /'
ffmpeg -version | awk 'NR == 1 {print "FFmpeg", $3}'

echo "Python tests"
python3 -m unittest discover -s tools/jellyfin >"$work/tests" 2>&1
tests=$(sed -nE 's/^Ran ([1-9][0-9]*) tests? in .*/\1/p' "$work/tests")
test -n "$tests"
echo "$tests tests passed"
echo "Route inventory"
python3 tools/jellyfin/compare.py --routes >/dev/null 2>&1

# Leave time for SIGTERM to unwind the server contexts before the job deadline.
echo "Build and compare"
if ! timeout -k 1m 90m python3 -u tools/jellyfin/compare.py 2>&1 | python3 tools/jellyfin/ci_report.py 2>/dev/null; then
    case ${PIPESTATUS[0]} in
        124|137) echo "Comparison timed out or was killed" ;;
        *) echo "Comparison failed or incomplete" ;;
    esac
    exit 1
fi
echo "PASS both clean runs matched every expectation"
