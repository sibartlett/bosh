"""Fast controls for the Live TV comparison."""

import json
import unittest
from datetime import UTC, datetime
from xml.etree import ElementTree

from live import guide
from probe import Probe


class Live(unittest.TestCase):
    def test_guide_has_a_movie_and_two_episodes_with_one_repeat(self):
        xml = ElementTree.fromstring(guide(datetime(2026, 12, 31, 23, 59, 50, tzinfo=UTC)))
        movie, first, second, repeat = xml.findall("programme")
        self.assertEqual(movie.findtext("category"), "Movie")
        self.assertEqual(movie.attrib["stop"], "20270101000035 +0000")
        self.assertNotEqual(first.findtext("episode-num"), second.findtext("episode-num"))
        self.assertEqual(first.findtext("episode-num"), repeat.findtext("episode-num"))
        self.assertIsNotNone(repeat.find("previously-shown"))
        self.assertIsNone(repeat.find("new"))

    def test_generic_defaults_have_no_program(self):
        p = Probe(None)
        empty = "0001-01-01T00:00:00.0000000Z"
        defaults = {"ChannelId": "0" * 32, "StartDate": empty, "EndDate": empty}
        self.assertTrue(p.payload(104, defaults)["generic"])
        self.assertFalse(p.payload(104, defaults | {"Name": "unexpected"})["generic"])
        self.assertNotIn("generic", p.payload(104, defaults | {"ProgramId": "unknown"}))

    def test_timer_and_stream_projections_keep_only_fixture_identities(self):
        p = Probe(None)
        p.live_ids = {"private-program": "first", "private-rule": "series"}
        timer = {"Id": "private-id", "ProgramId": "private-program", "SeriesTimerId": "private-rule",
                 "Name": "private-name", "Status": "New", "PostPaddingSeconds": 60}
        result = p.payload(102, {"Items": [timer]})
        self.assertEqual(result["Items"], [{"Id": "unmapped", "ProgramId": "first", "SeriesTimerId": "series",
                                            "Name": "other", "Status": "New", "PostPaddingSeconds": 60}])
        stream = p.payload(74, {"MediaSource": {"LiveStreamId": "private-stream", "Path": "private-path"}})
        self.assertEqual(stream, {"live": True})
        self.assertNotIn("private", json.dumps(p.payload(104, timer)))
