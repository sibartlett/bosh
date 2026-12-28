"""Keep the paired fixtures useful even if expectations are edited."""

import json
import unittest
from types import SimpleNamespace
from unittest.mock import patch

from catalog import catalog
from compare import differences, records
from probe import Probe, path_kind, picture


class Catalog(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.rows = records()

    def test_disjoint_counts_include_numeric_types_and_ignore_the_number_of_changes(self):
        base = {"status": 200, "a": 1}
        self.assertEqual(differences([
            (base, base), (base, {"status": 404}), (base, {"status": 200, "a": 1.0}),
            (base, {"status": 200, "a": 2, "b": None}),
        ]), (1, 2))

    def test_catalog_failure_reports_the_inner_case(self):
        parent = Probe(None)
        parent.area = "catalog"

        def fail(probe, client, folder):
            probe.current = "b28.x-nfo"
            raise ValueError()

        with (
            patch("catalog.fixtures"),
            patch("catalog.run"),
            patch("catalog.os.utime"),
            patch("catalog.server"),
            patch("catalog.library"),
            patch("catalog.metadata", side_effect=fail),
            self.assertRaises(ValueError),
        ):
            catalog(parent, SimpleNamespace(bosh=True))
        self.assertEqual(parent.current, "b28.x-nfo")

    def test_projection_discards_image_tags_paths_and_credentials(self):
        probe = Probe(SimpleNamespace(viewer="private-id"))
        probe.area = "catalog"
        user = {"Id": "private-id", "Name": "private-name", "PrimaryImageTag": "private-tag"}
        login = probe.payload(101, {"AccessToken": "private-token", "User": user})
        self.assertEqual(login, {"token": True, "user": {"Id": "viewer", "Name": "other"}})
        self.assertEqual(path_kind("/Audit Show S01E01.mp4"), "filename")
        self.assertEqual(path_kind("/private/Audit Show S01E01.mp4"), "full")
        image = SimpleNamespace(body=b"private", headers={"ETag": "private-tag", "Cache-Control": "private"})
        stream = {"codec_name": "mjpeg", "nb_read_frames": "1", "width": 320, "height": 480, "tags": {"name": "private"}}
        with patch("probe.subprocess.check_output", return_value=json.dumps({"streams": [stream]})) as read:
            self.assertEqual(picture(image), dict(empty=False, etag=True, private=True, width=320, height=480, jpeg=True))
            image.body = b""
            self.assertTrue(picture(image)["empty"])
            read.assert_called_once()

    def test_readable_header_without_a_decoded_frame_fails(self):
        image = SimpleNamespace(body=b"truncated", headers={})
        stream = {"codec_name": "mjpeg", "width": 640, "height": 960}
        with patch("probe.subprocess.check_output", return_value=json.dumps({"streams": [stream]})):
            with self.assertRaisesRegex(ValueError, "decoded picture"):
                picture(image)

    def test_imported_fields_and_filter_results_are_distinct(self):
        for i in (3, 4):
            movie = self.rows["b28.x-nfo"][i]
            for key in ("plot", "imdb", "tmdb"):
                self.assertTrue(movie[key], key)
            self.assertEqual(movie["OfficialRating"], "PG")
            self.assertTrue(movie["actor"])
            self.assertEqual(movie["Tags"], ["Sample"])
            self.assertEqual(self.rows["b28.x-episode"][i]["OfficialRating"], "PG")
            for key in ("b0.x-nfo", "b1.x-nfo", "b1.x-nfo-movies"):
                self.assertEqual(self.rows[key][i]["body"]["Tags"], ["Sample"])
            for route in ("b26", "b27"):
                for query in (".x-actor", ".x-tag"):
                    page = self.rows[route + query][i]["body"]
                    self.assertEqual(page["TotalRecordCount"], 1)
                    self.assertEqual([item["Id"] for item in page["Items"]], ["alpha"])

    def test_audio_filter_values_select_the_right_movies_and_respect_access(self):
        for side in (3, 4):
            choices = self.rows["b1.x-audio-mixed"][side]["body"]["AudioLanguages"]
            self.assertEqual([choice["Value"] for choice in choices], ["eng", "und"])
            for code, movie in (("eng", "alpha"), ("und", "beta")):
                page = self.rows[f"b26.x-{code}-mixed"][side]["body"]
                self.assertEqual([item["Id"] for item in page["Items"]], [movie])
                self.assertEqual(page["TotalRecordCount"], 1)
        for scope in ("hidden", "restricted"):
            self.assertEqual(self.rows["b1.x-audio-" + scope][3]["body"]["AudioLanguages"], [])
            for code in ("eng", "und"):
                self.assertEqual(self.rows[f"b26.x-{code}-{scope}"][3]["body"],
                                 {"Items": [], "TotalRecordCount": 0, "StartIndex": 0})

    def test_artwork_is_present_and_resized_on_both_servers(self):
        for key, width, height in (
            ("b43.x-poster", 640, 960), ("b43.x-bounded", 320, 480), ("b45.x-height", 240, 360),
            ("b43.x-rounded", 200, 300), ("b43.x-moonfin", 187, 280), ("b43.x-moonfin-box", 187, 280),
            ("b43.x-home-assistant", 500, 750),
        ):
            for side in self.rows[key][3:]:
                self.assertEqual((side["status"], side["type"], side["width"], side["height"]),
                                 (200, "image/jpeg", width, height))
                self.assertTrue(side["jpeg"])
        for key in ("b44.x-bounded", "b46.x-height"):
            for side in self.rows[key][3:]:
                self.assertEqual(side["status"], 200)
                self.assertTrue(side["empty"])

    def test_access_changes_follow_the_paired_profile(self):
        for i in (3, 4):
            login = self.rows["b101.x-viewer"][i]["body"]
            self.assertTrue(login["token"])
            self.assertEqual(login["user"]["Id"], "viewer")
            self.assertEqual(self.rows["b152.x-paired"][i]["body"]["Id"], "viewer")
            for key in ("b28.x-before-limits", "b28.x-unrestricted", "b43.x-visible",
                        "b152.x-caller", "b152.x-independent", "b158.x-changed"):
                self.assertEqual(self.rows[key][i]["status"], 200, key)
            for key in ("b28.x-restricted", "b28.x-restricted-movie", "b43.x-restricted"):
                self.assertEqual(self.rows[key][i]["status"], 404, key)
            for key in ("b152.x-ended", "b152.x-old-token"):
                self.assertEqual(self.rows[key][i]["status"], 401, key)
        self.assertEqual(self.rows["b16.x-sibling"][3]["status"], 403)
        self.assertEqual(self.rows["b17.x-main-after-sibling"][3]["body"]["PlayCount"], 0)
        self.assertEqual(self.rows["b100.x-viewer"][3]["status"], 403)
        self.assertEqual(self.rows["b162.x-outsider"][3]["status"], 404)
