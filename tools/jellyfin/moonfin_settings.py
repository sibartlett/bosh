"""Rebuild the Moonfin 3.2.0 inventory from two local release trees. See docs/moonfin-settings.md."""

import argparse
import json
from pathlib import Path
import re
import subprocess

CORE = "d0eb05edd1cef0602fbb4483dc924f878547f00c"
PLUGIN = "6d9a6c4e862717b3e841cd34733ad40fd1d3c65a"
INVENTORY = Path(__file__).with_suffix(".jsonl")

# Non-Apple desktop. Keep each platform expression alongside the example value.
DESKTOP = {
    "visualTheme": "moonfin", "navbarPosition": "top", "homeRowsStyle": "v2",
    "detailScreenStyle": "frost", "homeRowInfoOverlay": False, "keyboardStyle": "native",
}
KEYS = {"mdblistApiKey", "tmdbApiKey"}
KIDS = {"kidsModeShowIds", "kidsModeMovieIds", "kidsModeGameIds", "kidsModeGrownUps"}
CONDITIONAL = {"homeRowTypes", "hideDetailsMediaDescriptionMovie", "hideDetailsMediaDescriptionEpisode"}
HIDDEN = {"hiddenContinueWatchingItems", "hiddenNextUpSeries"}
RATINGS = {"mdblistRatingSources", "homeRowsMdblistRatingSources", "mediaBarMdblistRatingSources"}
DEVICE = {
    "autoDownloadBackgroundRefresh", "autoDownloadDeleteAfterHours", "autoDownloadEnabled",
    "autoDownloadKeepUnwatched", "downloadStorageLimitMb", "downloadWifiOnly",
    "crashReportsEnabled", "diagnosticLoggingEnabled", "reportDownloadsAsActivity",
    "enableMultiServerLibraries", "mergeLibrariesByType", "updateNotificationsEnabled",
    "calendarReminders", "watchPartyAlerts", "seerrEnabled",
}


def source(repo, revision, path):
    # Read only the release blobs, even if the checkout contains local changes.
    return subprocess.check_output(["git", "-C", repo, "show", f"{revision}:{path}"], text=True)


def properties(model, name):
    body = model.split(f"class {name}\n{{", 1)[1].split("\n}", 1)[0]
    props = dict(re.findall(r'JsonPropertyName\("(\w+)"\)\]\s*public (.+?)\?? \w+ \{', body))
    if len(props) != body.count("JsonPropertyName"):
        raise ValueError(f"unparsed or duplicate property in {name}")
    return props


def desktop_default(name, codec, expression, constants):
    if name in DESKTOP:
        return DESKTOP[name]
    if codec == "enumName":
        return expression.split(".")[1]
    if codec == "colorAsText":
        return f"#{int(expression, 16):08X}"
    if codec == "intAsText":
        return expression
    if codec == "textAsInt":
        return int(expression.strip("'"))
    if codec == "csvList":
        return list(filter(None, expression.strip("'").split(",")))
    if codec == "text":
        if expression.startswith("'"):
            return re.sub(r"\$(\w+)", lambda m: constants[m[1]], expression[1:-1])
        return constants[expression]
    return json.loads(expression)


def table_fields(table, prefs):
    constants = dict(re.findall(r"static const (\w+) = '([^']*)';", prefs))
    definitions = dict(re.findall(r"static final (\w+)\s*=\s*(?:Enum)?Preference(?:<\w+>)?\(([^;]+?)\);", prefs))
    scoped = prefs.split("_scopedPreferenceKeys = {")[1].split("};")[0]
    pattern = r"SyncedField\('(\w+)', UserPreferences\.(.+?), SyncCodec\.(\w+)(.*)\),"
    fields = {}
    for name, pref, codec, options in re.findall(pattern, table):
        if name == "homeImageTypeContinueWatching":
            value = "poster"  # homeRowsDefaultImageType(resume)
        else:
            definition = definitions[pref]
            key = re.search(r"key: '(\w+)'", definition)[1]
            if f"'{key}'" not in scoped:
                raise ValueError(f"unscoped preference: {name}")
            expression = " ".join(definition.split("defaultValue:")[1].split("values:")[0].split()).rstrip(",")
            value = desktop_default(name, codec, expression, constants)
        field = dict(pref=pref, codec=codec, default=value, post="always", apply="table", reset="clear")
        if name in DESKTOP:
            field["platform"] = expression
        if options:
            field["options"] = options.removeprefix(", ")
        if "receiveOnly: true" in options:
            field.update(post="key" if name in KEYS else "never", reset="keep")
        elif name in CONDITIONAL:
            field["post"] = "stored"
        fields[name] = field
    if len(fields) != table.count("SyncedField('"):
        raise ValueError("unparsed or duplicate synced field")
    return fields


def row_names(constants, name):
    body = constants.split(f"enum {name} {{")[1].split(";")[0]
    return dict(re.findall(r"(\w+)\('([^']+)'\)", body))


def manual_fields(core, sync):
    constants = source(core, CORE, "lib/preference/preference_constants.dart")
    home = row_names(constants, "HomeSectionType")
    seerr = row_names(constants, "SeerrRowType")
    layout = source(core, CORE, "lib/preference/home_section_config.dart").split("defaults() => const [")[1].split("];")[0]
    sections = [
        dict(type=home[row], enabled=enabled == "true", order=int(order))
        for row, enabled, order in re.findall(r"HomeSectionType\.(\w+),\s*enabled: (\w+),\s*order: (\d+)", layout)
    ]
    rows = source(core, CORE, "lib/preference/seerr_row_config.dart").split("defaults() => [")[1].split("];")[0]
    order = [seerr[row] for row in re.findall(r"type: SeerrRowType\.(\w+)", rows)]
    defaults = {
        "seerrHideNsfw": True, "sinceYouWatchedNumRows": 1, "mediaBarEnabled": True,
        "mediaBarMode": "moonfin", "mediaBarContentType": "both",
        **{name: ["stars", "imdb", "tmdb", "tomatoes", "metacritic"] for name in RATINGS},
        "homeSections": sections, "homeRowOrder": [row["type"] for row in sections if row["enabled"]],
        "seerrRows": {"rowOrder": order}, "homeRowImageTypes": None,
    }
    builder = sync.split("Map<String, dynamic> _buildProfileFromLocal() {")[1].split("return payload;")[0]
    payload = re.findall(r"^      '(\w+)':|^      payload\['(\w+)'\] =", builder, re.M)
    names = {key or extra for key, extra in payload}
    if "_seerrHideNsfwKey: _seerrPrefs.blockNsfw" in builder:
        names.add("seerrHideNsfw")
    if names != defaults.keys() | KEYS:
        raise ValueError("check the manual profile serializer")
    fields = {name: dict(codec="manual", default=value, post="always", apply="manual", reset="clear")
              for name, value in defaults.items()}
    fields["mediaBarMode"]["platform"] = "PlatformDetection.useMobileUi ? 'gallery' : 'moonfin'"
    fields["homeRowImageTypes"].update(post="pairs", reset="keep")
    fields["kidsModeGrownUps"] = dict(codec="manual", default=[], post="never", apply="manual", reset="keep")
    return fields, home, seerr


def policy(name, field):
    if name in KEYS:
        return "credential", "opt-in"
    if name in KIDS or name in {"blockedRatings", "recommendationsApplyParentalRatingCap", "seerrHideNsfw"}:
        return "server", "drop"
    if name in DEVICE:
        return "device", "drop"
    if field["apply"] == "never" or name in HIDDEN:
        return "unsupported", "drop"
    if name in RATINGS:
        return "ordinary", "ratings"
    if name in {"mediaBarLibraryIds", "screensaverLibraryIds", "calendarLibraryIds",
                "mediaBarCollectionIds", "screensaverCollectionIds", "studiosRowSelectedIds"}:
        return "ordinary", "visibleIds"
    if name in {"mediaBarExcludedGenres", "screensaverExcludedGenres"}:
        return "ordinary", "genres"
    if field["codec"] == "manual" or name in {
        "homeRowTypes", "mediaSegmentActions", "mediaBarNewReleaseKinds", "mediaBarExternalLists", "customThemeId",
    }:
        return "ordinary", name
    return "ordinary", field["codec"]


def inventory(core, plugin):
    models = "Jellyfin/backend/Models/"
    profile = source(plugin, PLUGIN, models + "MoonfinSettingsProfile.cs")
    envelope = source(plugin, PLUGIN, models + "MoonfinUserSettings.cs")
    types = properties(profile, "MoonfinSettingsProfile")
    sync = source(core, CORE, "lib/data/services/plugin_sync_service.dart")
    fields = table_fields(source(core, CORE, "lib/data/services/synced_fields.dart"),
                          source(core, CORE, "lib/preference/user_preferences.dart"))
    manual, home, seerr = manual_fields(core, sync)
    if fields.keys() & manual.keys():
        raise ValueError("manual field shadows the table")
    fields.update(manual)
    for name in sorted(fields.keys() | types.keys()):
        field = fields.get(name, dict(codec=None, default=None, post="never", apply="never", reset="none"))
        scope, rule = policy(name, field)
        merge = "set"
        if name not in types:
            merge = "ignore"
        elif name.endswith("ApiKey"):
            merge = "key"
        elif name in HIDDEN:
            merge = "globalMap"
        elif name in {"homeSections", "homeRowOrder"}:
            merge = "layout"
        yield dict(name=name, **field, plugin=types.get(name), merge=merge, scope=scope, rule=rule)

    yield dict(model="MoonfinUserSettings", properties=properties(envelope, "MoonfinUserSettings"))
    yield dict(model="HiddenContentBaseline", properties=properties(envelope, "HiddenContentBaseline"))
    yield dict(model="MoonfinHomeSectionConfig", properties=properties(profile, "MoonfinHomeSectionConfig"),
               rows=list(home.values()))
    yield dict(model="SeerrRowsConfig", properties=properties(envelope, "SeerrRowsConfig"), rows=list(seerr.values()))
    kids = source(plugin, PLUGIN, "shared/Notifications/KidsAsks.cs")
    yield dict(model="KidsGrownUp", properties=properties(kids, "KidsGrownUp"))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("core", type=Path)
    parser.add_argument("plugin", type=Path)
    parser.add_argument("--write", action="store_true")
    args = parser.parse_args()
    data = "".join(json.dumps(row, separators=(",", ":")) + "\n" for row in inventory(args.core, args.plugin))
    if args.write:
        INVENTORY.write_text(data)
    elif data != INVENTORY.read_text():
        raise SystemExit("Moonfin inventory differs from the release audit")
    else:
        print("Moonfin inventory matches both pinned sources and the audit rules")


if __name__ == "__main__":
    main()
