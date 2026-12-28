"""Keep raw comparison output out of the public job log."""

import re
import sys

from compare import PIN, records

PASS = "PASS both clean runs matched every expectation"
COUNTS = r"[0-9]+ (primary|variants|additional), [0-9]+ different statuses, [0-9]+ same status but different fields"


def field_paths(value, path):
    yield path
    if isinstance(value, dict):
        for key, child in value.items():
            yield from field_paths(child, f"{path}.{key}")
    elif isinstance(value, list):
        yield path + ".length"
        for index, child in enumerate(value):
            yield from field_paths(child, f"{path}[{index}]")


def mismatch(issue, expected):
    # Only checked-in identifiers are public. Even a response's keys can contain private data.
    if issue.startswith("missing case "):
        key = issue.removeprefix("missing case ")
        return f"missing case {key}" if key in expected else "missing case"
    key, _, detail = issue.partition(" ")
    if key not in expected:
        return "unexpected case"
    *_, bosh, jellyfin = expected[key]
    known = set(field_paths(bosh, "Bosh")) | set(field_paths(jellyfin, "Jellyfin"))
    fields = [field for field in detail.split() if field in known]
    return " ".join([key, *fields])


def report(lines):
    expected = records()
    progress = []
    failed = False
    last = None
    for line in lines:
        last = line.rstrip("\n")
        if last == f"Building Bosh and Jellyfin {PIN}" or re.fullmatch(r"[0-9]+ operations on [0-9]+ paths", last):
            print(last, flush=True)
        elif last in ("Clean run 1", "Clean run 2"):
            progress.append(last)
            print(last, flush=True)
        elif counts := re.fullmatch(COUNTS, last):
            progress.append(counts[1])
            print(last)
        elif last.startswith("MISMATCH "):
            failed = True
            print("MISMATCH", mismatch(last.removeprefix("MISMATCH "), expected))
        elif last.startswith(("FIXTURE ", "INCOMPLETE ")):
            failed = True
            print(last.split()[0])
    groups = ["primary", "variants", "additional"]
    complete = progress == ["Clean run 1", *groups, "Clean run 2", *groups]
    return 0 if complete and last == PASS and not failed else 1


if __name__ == "__main__":
    sys.exit(report(sys.stdin))
