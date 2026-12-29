"""Offline guards. The released app and server checks run separately."""

import unittest
from io import BytesIO
from pathlib import Path
from tempfile import TemporaryDirectory

from inventory import MOONBASE, audit_coverage, mounted
from probe import ROUTES
from moonbase import check_switches, install, rating_scores, updated
from moonbase_web import label, profile_shape, verify
from servers import FixtureError


class Moonbase(unittest.TestCase):
    def test_extension_inventory_is_separate_and_exhaustive(self):
        self.assertEqual((len(ROUTES), len(set(path for _, path in ROUTES.values()))), (169, 132))
        self.assertFalse(any(path.startswith("/moonfin/") for _, path in ROUTES.values()))
        routes = mounted()
        self.assertCountEqual([r for r in routes.elements() if r[1].startswith("/moonfin/")], MOONBASE)
        routes["GET", "/moonfin/ping"] -= 1
        routes["POST", "/moonfin/unexpected"] += 1
        self.assertEqual(audit_coverage(ROUTES, routes), [
            "uncovered POST /moonfin/unexpected", "no longer mounted GET /moonfin/ping"
        ])

    def test_rejects_wrong_plugin_before_extraction(self):
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            archive = root / "plugin.zip"
            archive.write_bytes(b"wrong release")
            with self.assertRaisesRegex(FixtureError, "checksum"):
                install(root, archive, "fresh")
            self.assertFalse((root / "plugins").exists())

    def test_only_fixed_names_for_observed_routes(self):
        self.assertEqual(label("/Moonfin/Items/private/Similar"), "Similar")
        self.assertEqual(label("/Moonfin/Collections/private/Order"), "Order")
        self.assertEqual(label("/Moonfin/Avatars/private/Thumb"), "Thumb")
        self.assertIsNone(label("/Moonfin/Settings/private"))
        self.assertIsNone(label("/Moonfin/Ping?api_key=private"))
        self.assertIsNone(label("/Users/private/Images/Primary"))

    def test_stream_update_is_only_an_invalidation(self):
        updated(BytesIO(b'data: {"type":"settingsUpdated"}\n\n'))
        with self.assertRaises(FixtureError):
            updated(BytesIO(b'data: {"type":"settingsUpdated","private":true}\n\n'))

    def test_clean_browser_profile(self):
        profile = {"use24HourClock": True, "autoplayNextEpisode": False, "homeSections": [], "seerrRows": {}}
        body = {"profile": profile, "clientId": "moonfin-flutter"}
        self.assertTrue(profile_shape(body))
        for key in ("tmdbApiKey", "mdblistApiKey", "seerrApiKey"):
            self.assertFalse(profile_shape(body | {"profile": profile | {key: "example"}}))

    def test_disabled_sync_still_requires_authenticated_ping_and_no_push(self):
        calls = {("Ping", "GET", 200, True)}
        verify("disabled", calls, [])
        with self.assertRaises(FixtureError):
            verify("disabled", {("Ping", "GET", 200, False)}, [])
        with self.assertRaises(FixtureError):
            verify("disabled", calls | {("Settings/Profile/desktop", "POST", 503, True)}, [True])

    def test_retry_cannot_hide_a_failed_request(self):
        with self.assertRaises(FixtureError):
            verify("plain", {("Ping", "GET", 404, True), ("Ping", "GET", 500, True)}, [])

    def test_numeric_switches_do_not_match_booleans(self):
        for value in (True, False):
            with self.assertRaises(FixtureError):
                check_switches({"use24HourClock": int(value)}, {"use24HourClock": value})

    def test_rating_requires_a_number_and_a_boolean(self):
        entry = {"ItemId": "film", "Rating": 1, "Likes": False}
        self.assertEqual(rating_scores([entry]), {"film": (1, False)})
        for invalid in ({"Rating": True}, {"Likes": 0}):
            with self.assertRaises(FixtureError):
                rating_scores([entry | invalid])
