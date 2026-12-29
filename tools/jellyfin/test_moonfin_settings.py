"""Offline checks and synthetic profile requests for the Moonfin release audit."""

from collections import Counter
from copy import deepcopy
import hashlib
import json
import unittest

from moonbase_web import profile_shape
from moonfin_settings import INVENTORY, KEYS, KIDS, table_fields

ROWS = [json.loads(line) for line in INVENTORY.read_text().splitlines()]
FIELDS = {row["name"]: row for row in ROWS if "name" in row}
MODELS = {row["model"]: row for row in ROWS if "model" in row}


def desktop(*, customized=False, keys=False):
    """A full Settings/Profile/desktop request. No browser or provider data."""
    profile = {name: deepcopy(row["default"]) for name, row in FIELDS.items() if row["post"] == "always"}
    if customized:
        profile.update(
            hideDetailsMediaDescriptionMovie=True,
            hideDetailsMediaDescriptionEpisode=False,
            homeRowImageTypes="nextup:thumb",
            homeRowTypes='{"all":{"type":"modern","details":true},"builtin:nextup":{"type":"","imageType":"thumb"}}',
        )
    if keys:
        profile.update(tmdbApiKey="synthetic-tmdb", mdblistApiKey="synthetic-mdblist")
    return {"profile": profile, "clientId": "moonfin-flutter"}


def mixed():
    """Adversarial additions for later server tests. No marker belongs in ordinary settings."""
    body = desktop(customized=True, keys=True)
    profile = body["profile"]
    params = {"id": "123", "token": "synthetic-nested"}
    definition = {"source": "tmdb", "type": "user_list", "params": params}
    profile.update(
        seerrApiKey="synthetic-seerr",
        unknown={"accessToken": "synthetic-unknown"},
        kidsModeGrownUps=[{"userId": "synthetic-user", "title": "synthetic-title"}],
        seerrRows={"rowOrder": ["trending"], "apiKey": "synthetic-object"},
        homeRowTypes='{"all":{"type":"modern"},"pluginDynamic:custom:synthetic-id":{"type":"classic"}}',
        mediaBarExternalLists=["synthetic-list"],
    )
    profile["homeSections"].append({
        "kind": "pluginDynamic", "type": "none", "enabled": True, "order": 55,
        "serverId": "custom", "pluginSource": "custom", "pluginSection": "custom_row_123",
        "pluginDisplayText": "synthetic-label", "pluginAdditionalData": json.dumps(definition),
    })
    return body


class MoonfinSettings(unittest.TestCase):
    def test_pinned_release(self):
        # CI has neither upstream checkout. Pin the reviewed evidence independently of proposed policy.
        evidence = [{k: v for k, v in row.items() if k not in {"scope", "rule"}} for row in ROWS]
        digest = hashlib.sha256(json.dumps(evidence, sort_keys=True).encode()).hexdigest()
        self.assertEqual(digest, "444f88a2d3968c5f4ff1cadfbbd79e723bd1f524cdee5127adf389f0b38c543d")

    def test_union_and_directions(self):
        self.assertEqual((len(ROWS), len(FIELDS), len(MODELS)), (438, 433, 5))
        self.assertEqual(Counter(row["apply"] for row in FIELDS.values()), dict(table=408, manual=13, never=12))
        self.assertEqual(Counter(row["post"] for row in FIELDS.values()),
                         dict(always=411, stored=3, pairs=1, key=2, never=16))
        self.assertEqual({k for k, v in FIELDS.items() if v["plugin"] is None}, {"mediaBarEnabled"})
        self.assertEqual({k for k, v in FIELDS.items() if v["reset"] == "keep"}, KEYS | KIDS | {"homeRowImageTypes"})
        self.assertEqual({k for k, v in FIELDS.items() if v["scope"] == "credential"}, {"tmdbApiKey", "mdblistApiKey"})
        self.assertEqual({k for k, v in FIELDS.items() if v["merge"] == "key"}, KEYS | {"seerrApiKey"})
        self.assertEqual(Counter(row["scope"] for row in FIELDS.values()),
                         dict(ordinary=396, device=15, unsupported=13, server=7, credential=2))
        for name, field in FIELDS.items():
            if field["apply"] == "never" or name in KIDS or field["scope"] in {"device", "server", "unsupported"}:
                self.assertEqual(field["rule"], "drop", name)

    def test_full_uploads(self):
        clean = desktop()
        self.assertTrue(profile_shape(clean))
        self.assertEqual(len(clean["profile"]), 411)
        self.assertIs(clean["profile"]["use24HourClock"], False)
        self.assertIs(clean["profile"]["autoplayNextEpisode"], True)
        self.assertEqual(clean["profile"]["detailsScreenBlur"], "10")
        self.assertEqual(clean["profile"]["mediaBarItemCount"], 10)
        self.assertEqual(clean["profile"]["subtitlesTextColor"], "#FFFFFFFF")
        self.assertEqual(clean["profile"]["hiddenDetailButtonsTv"], ["download"])
        marked = desktop(keys=True)
        self.assertFalse(profile_shape(marked))
        self.assertEqual(marked["profile"].keys() - clean["profile"].keys(), KEYS)
        for name in KEYS:
            self.assertIn("receiveOnly: true", FIELDS[name]["options"])
        full = desktop(customized=True, keys=True)["profile"]
        self.assertEqual(full.keys(), {name for name, row in FIELDS.items() if row["post"] != "never"})
        types = {"bool": bool, "string": str, "int": int, "double": float, "List<string>": list,
                 "List<MoonfinHomeSectionConfig>": list, "SeerrRowsConfig": dict, None: bool}
        for name, value in full.items():
            plugin = FIELDS[name]["plugin"]
            self.assertIs(type(value), types[plugin], name)
            if plugin == "List<string>":
                self.assertTrue(all(type(item) is str for item in value), name)

    def test_nested_values_and_envelope(self):
        profile = desktop(customized=True)["profile"]
        home = MODELS["MoonfinHomeSectionConfig"]
        self.assertEqual((len(home["properties"]), len(home["rows"])), (9, 90))
        sections = profile["homeSections"]
        self.assertEqual(len(sections), 46)
        self.assertTrue(all(s["type"] in home["rows"] for s in sections))
        self.assertEqual([s["type"] for s in sections if s["enabled"]], profile["homeRowOrder"])
        self.assertEqual(profile["seerrRows"]["rowOrder"], MODELS["SeerrRowsConfig"]["rows"])
        self.assertEqual(json.loads(profile["homeRowTypes"])["builtin:nextup"]["imageType"], "thumb")
        envelope = MODELS["MoonfinUserSettings"]["properties"]
        self.assertEqual(len(envelope), 58)
        self.assertEqual({k for k, v in envelope.items() if v == "MoonfinSettingsProfile"},
                         {"global", "desktop", "mobile", "tv"})
        unsafe = mixed()["profile"]
        self.assertEqual(len(desktop()["profile"]["homeSections"]), 46)
        dynamic = unsafe["homeSections"][-1]
        self.assertEqual(dynamic.keys(), home["properties"].keys())
        self.assertIn("token", json.loads(dynamic["pluginAdditionalData"])["params"])
        self.assertEqual(unsafe.keys() - FIELDS.keys(), {"unknown"})
        for name, value in unsafe.items():
            if "synthetic-" in json.dumps(value) and name in FIELDS:
                self.assertIn(FIELDS[name]["rule"], {"drop", "sealed", "seerrRows", "homeSections",
                                                     "homeRowTypes", "mediaBarExternalLists"})

    def test_table_parser_rejects_unaccounted_fields(self):
        prefs = "_scopedPreferenceKeys = {'clock'}; static final clock = Preference(key: 'clock', defaultValue: false);"
        entry = "SyncedField('clock', UserPreferences.clock, SyncCodec.boolean),"
        self.assertIs(table_fields(entry, prefs)["clock"]["default"], False)
        for other in (entry, "SyncedField('new', different),"):
            with self.assertRaises(ValueError):
                table_fields(entry + "\n" + other, prefs)
