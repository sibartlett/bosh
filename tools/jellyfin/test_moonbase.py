"""Offline guards. The released app and server checks run separately."""

import unittest
from io import BytesIO
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace

from inventory import MOONBASE, audit_coverage, mounted
from probe import ROUTES
from moonbase import install, rating_scores, updated
from moonbase_web import WEB_KEYS, carries_marker, check_switches, label, profile_shape, settings_write, verify
from servers import FixtureError


class Moonbase(unittest.TestCase):
    def test_extension_inventory_is_separate_and_exhaustive(self):
        self.assertEqual(len(MOONBASE), 25)
        self.assertEqual((len(ROUTES), len(set(path for _, path in ROUTES.values()))), (183, 146))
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

    def test_controls_block_all_settings_writes_but_allow_reads_and_collection_order(self):
        def blocked(method, path):
            return settings_write(SimpleNamespace(method=method, url="http://127.0.0.1" + path))

        for target in ("desktop", "mobile", "tv", "global"):
            self.assertTrue(blocked("POST", "/Moonfin/Settings/Profile/" + target))
            self.assertTrue(blocked("DELETE", "/moonfin/settings/profile/" + target))
        self.assertTrue(blocked("POST", "/Moonfin/Settings?profile=desktop"))
        self.assertFalse(blocked("GET", "/Moonfin/Settings/Stream"))
        self.assertFalse(blocked("HEAD", "/Moonfin/Settings"))
        self.assertFalse(blocked("POST", "/Moonfin/Collections/example/Order"))

    def test_browser_markers_are_blocked_even_outside_settings(self):
        request = SimpleNamespace(url="http://127.0.0.1/Items", headers={}, post_data_buffer=None)
        self.assertFalse(carries_marker(request))
        for value in WEB_KEYS.values():
            for field, data in (
                ("url", request.url + "?key=" + value),
                ("headers", {"authorization": "Bearer " + value}),
                ("post_data_buffer", b"key=" + value.encode()),
            ):
                self.assertTrue(carries_marker(SimpleNamespace(**(vars(request) | {field: data}))))

    def test_controlled_discovery_requires_an_attempt_but_no_upload_response(self):
        calls = {(name, "GET", 200, True) for name in (
            "Ping", "Settings/Resolved/desktop", "Settings/Stream", "UserRatings/Mine", "Order", "Seerr/Config", "Themes"
        )}
        verify("minimal", calls, [True])
        for profiles in ([], [False]):
            with self.assertRaises(FixtureError):
                verify("minimal", calls, profiles)
        with self.assertRaises(FixtureError):
            verify("minimal", calls | {("Settings/Profile/desktop", "POST", 200, True)}, [True])

    def test_fresh_bosh_and_plain_jellyfin_do_not_upload_or_open_a_stream(self):
        bosh = {("Ping", "GET", 200, True), ("Settings/Resolved/desktop", "GET", 404, True),
                ("Similar", "GET", 200, True)}
        plain = {("Ping", "GET", 404, True)}
        for mode, calls in (("bosh", bosh), ("plain", plain)):
            verify(mode, calls, [])
            with self.assertRaises(FixtureError):
                verify(mode, calls, [True])
            with self.assertRaises(FixtureError):
                verify(mode, calls ^ {("Similar", "GET", 200, True)}, [])
            for route in ("Transcodes/Mine", "Messages", "Avatars", "Settings/Stream", "UserRatings/Mine", "Order"):
                with self.assertRaises(FixtureError):
                    verify(mode, calls | {(route, "GET", 200, True)}, [])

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
