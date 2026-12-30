"""Match explicit route registrations to the numbered rows in the audit."""

import re
from collections import Counter
from pathlib import Path

from servers import ROOT


def inventory():
    text = (ROOT / "docs/jellyfin-endpoints.md").read_text()
    rows = re.findall(r"\[`([A-Z]+) (/[^`]+)`\]\[b(\d+)\] \| (\d+) \| (\d+) \|", text)
    routes = {int(n): (method, path) for method, path, n, _, _ in rows}
    if len(rows) != len(routes) or not set(range(183)) <= routes.keys():
        raise ValueError("missing or duplicate audit row")
    return routes


def mounted(src=ROOT / "crates/jellyfin/src"):
    """Follow the router's merge tree. Reject unfamiliar builders instead of losing a verb."""
    routes = Counter()
    seen = set()

    def visit(module, name):
        if (module, name) in seen:
            raise ValueError("duplicate mount")
        seen.add((module, name))
        source = (Path(src) / f"{module}.rs").read_text()
        start = re.search(rf"fn {name}\([^)]*\) -> Router[^{{]*\{{", source).end()
        body = source[start : source.index("\n    }" if name == "router" else "\n}", start)]
        body = re.sub(r"//.*", "", body)
        if re.search(r"\.(?:nest|nest_service|route_service)\s*\(", body):
            raise ValueError("unknown route mount")
        # Start at the returned expression. A local builder is mounted only when the
        # fallback clones it or another mounted builder merges it.
        declaration = re.compile(r"let (\w+) = (Router::new\(\)[^;]*);")
        local = dict(declaration.findall(body))
        body = declaration.sub("", body)
        while local:
            used = next((var for var in local if re.search(rf"\.merge\({var}\)|\b{var}\.clone\(\)", body)), None)
            if used is None:
                break
            body = body.replace(f".merge({used})", "") + "\n" + local.pop(used)
        for merge in re.split(r"\.merge\s*\(", body)[1:]:
            child = re.match(r"(?:crate::)?(?:(\w+)::)?(\w+)\(\)\)", merge)
            if not child:
                raise ValueError("unknown route merge")
            visit(child[1] or module, child[2])
        for call in re.split(r"\.route\s*\(", body)[1:]:
            match = re.match(r'\s*"([^"]+)"\s*,\s*((?:\w+\([^()]*\)|\w+\(erased\([^()]*\)\)|\.)+)\s*,?\s*\)', call)
            if not match:
                raise ValueError("unknown route builder")
            path, chain = match.groups()
            for verb in chain.split("."):
                routes[verb.partition("(")[0].upper(), path] += 1

    visit("lib", "router")
    return routes


def coverage(routes, registered, *, extensions=()):
    expected = Counter(routes.values()) + Counter(extensions)
    return [
        f"{kind} {method} {path}"
        for kind, delta in (("uncovered", registered - expected), ("no longer mounted", expected - registered))
        for method, path in sorted(delta.elements())
    ]


# Moonbase has its own fixtures in moonbase.py and the Jellyfin integration
# tests (including the loopback TMDB). Count duplicates on both sides.
MOONBASE = (
    ("GET", "/moonfin/customrows/items"),
    ("GET", "/moonfin/tmdb/nextepisode"),
    ("GET", "/moonfin/tmdb/episoderating"),
    ("GET", "/moonfin/tmdb/seasonratings"),
    ("GET", "/moonfin/tmdb/details"),
    ("GET", "/moonfin/tmdb/thumb"),
    ("GET", "/moonfin/tmdb/personlinks"),
    ("GET", "/moonfin/tmdb/reviews"),
    ("GET", "/moonfin/tmdb/productioncompanies"),
    ("GET", "/moonfin/tmdb/studiologos"),
    ("GET", "/moonfin/tmdb/studioimage/{id}"),
    ("GET", "/moonfin/userratings/mine"),
    ("GET", "/moonfin/collections/{id}/order"),
    ("POST", "/moonfin/collections/{id}/order"),
    ("GET", "/moonfin/ping"),
    ("GET", "/moonfin/defaults"),
    ("GET", "/moonfin/items/{id}/similar"),
    ("GET", "/moonfin/transcodes/mine"),
    ("GET", "/moonfin/settings"),
    ("POST", "/moonfin/settings"),
    ("DELETE", "/moonfin/settings"),
    ("GET", "/moonfin/settings/resolved/{profile}"),
    ("POST", "/moonfin/settings/profile/{profile}"),
    ("DELETE", "/moonfin/settings/profile/{profile}"),
    ("GET", "/moonfin/settings/stream"),
)


def audit_coverage(routes, registered):
    return coverage(routes, registered, extensions=MOONBASE)
