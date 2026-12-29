"""Run from the repository root. See docs/jellyfin-comparison.md."""

import argparse
import json
import signal
import subprocess
import sys

from cases import AREAS
from inventory import audit_coverage, mounted
from probe import ROUTES, Probe
from servers import HERE, PIN, FixtureError, build, pair

EXPECTED = HERE / "expected"
UNTESTED = (
    "person photos and provider box sets",
    "marker providers",
    "hardware tuners and recording in real apps",
    "remote browsing on real devices and event catch-up after read failures",
)


def records():
    expected = {}
    for file in sorted(EXPECTED.glob("*.jsonl")):
        for line in file.read_text().splitlines():
            key, route, finding, bosh, jellyfin = json.loads(line)
            if key in expected or not all("status" in side for side in (bosh, jellyfin)):
                raise ValueError("duplicate or incomplete expectation")
            expected[key] = [file.stem, route, finding, bosh, jellyfin]
    return expected


def collect():
    probes = []
    with pair() as clients:
        for name, client in zip(("Bosh", "Jellyfin"), clients):
            probe = Probe(client)
            probes.append(probe)
            for area in AREAS:
                probe.area = area.__name__
                probe.current = "setup"
                try:
                    area(probe, client)
                except FixtureError:
                    raise
                except Exception as exc:
                    # Do not print exception text. It can contain a request URL or response.
                    print(f"INCOMPLETE {name} {probe.area} at {probe.current} ({type(exc).__name__})")
                    raise
    first, second = probes
    if first.results.keys() != second.results.keys():
        raise ValueError("unpaired cases")
    observed = {}
    for key, (*metadata, bosh) in first.results.items():
        *other, jellyfin = second.results[key]
        if metadata != other:
            raise ValueError("unpaired finding")
        observed[key] = [*metadata, bosh, jellyfin]
    return observed


def changed(before, after, path=""):
    """Report only field names and array indexes. False, zero, null and absent are different."""
    if type(before) is not type(after):
        yield path
    elif isinstance(before, dict):
        for key in sorted(before.keys() | after.keys()):
            field = path + "." + key
            if key not in before or key not in after:
                yield field
            else:
                yield from changed(before[key], after[key], field)
    elif isinstance(before, list):
        if len(before) != len(after):
            yield path + ".length"
        for index, (a, b) in enumerate(zip(before, after)):
            yield from changed(a, b, f"{path}[{index}]")
    elif before != after:
        yield path


def compare(expected, observed):
    for key in sorted(expected.keys() | observed.keys()):
        if key not in observed:
            yield f"missing case {key}"
        elif key not in expected:
            yield f"no expectation {key}"
        else:
            if expected[key][:3] != observed[key][:3]:
                yield f"{key} changed area, operation or finding"
            for i, side in enumerate(("Bosh", "Jellyfin"), 3):
                fields = list(changed(expected[key][i], observed[key][i], side))
                if fields:
                    yield f"{key} {' '.join(fields)}"


def differences(rows):
    statuses = fields = 0
    for *_, bosh, jellyfin in rows:
        if bosh["status"] != jellyfin["status"]:
            statuses += 1
        elif next(changed(bosh, jellyfin), None) is not None:
            fields += 1
    return statuses, fields


def counts(data):
    primary = {k for k in data if "." not in k}
    if primary != {f"b{n}" for n in ROUTES}:
        raise ValueError("missing primary probe")
    variants = {k for k in data if ".v-" in k}
    if len(variants) != 141:
        raise ValueError("incomplete audit variants")
    for keys, label in ((primary, "primary"), (variants, "variants"), (data.keys() - primary - variants, "additional")):
        statuses, fields = differences(data[k] for k in keys)
        print(f"{len(keys)} {label}, {statuses} different statuses, {fields} same status but different fields")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--show", choices=[area.__name__ for area in AREAS], help="print sanitized rows for one area")
    parser.add_argument("--routes", action="store_true", help="check inventory only, without starting servers")
    args = parser.parse_args()
    issues = audit_coverage(ROUTES, mounted())
    print(f"{len(ROUTES)} operations on {len({path for _, path in ROUTES.values()})} paths")
    if issues:
        print(*issues, sep="\n")
        return 1
    if args.routes:
        return 0
    expected = records()
    print(f"Building Bosh and Jellyfin {PIN}", flush=True)
    build()
    print("Outside fixture (not counted): " + ", ".join(UNTESTED))
    for iteration in (1, 2):
        print(f"Clean run {iteration}", flush=True)
        data = collect()
        counts(data)
        if args.show:
            for key, (area, *row) in data.items():
                if area == args.show:
                    print(json.dumps([key, *row], separators=(",", ":")))
        mismatches = list(compare(expected, data))
        if mismatches:
            for issue in mismatches:
                print("MISMATCH", issue)
            return 1
    print("PASS both clean runs matched every expectation")
    return 0


if __name__ == "__main__":
    signal.signal(signal.SIGTERM, signal.default_int_handler)
    try:
        sys.exit(main())
    except (FixtureError, subprocess.CalledProcessError, FileNotFoundError) as error:
        detail = str(error) if isinstance(error, FixtureError) else type(error).__name__
        sys.exit(f"FIXTURE unavailable ({detail})")
    except Exception as error:  # noqa: BLE001 - keep sensitive exception text out of the report.
        sys.exit(f"INCOMPLETE comparison ({type(error).__name__})")
