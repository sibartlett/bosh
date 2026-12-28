"""Guard decision 345 independently of changes to the captured responses."""

import unittest
from unittest.mock import patch

from compare import records
from servers import FixtureError
from watch_history import POSITIONS_MS, rapid_seek, state


class WatchHistory(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.rows = records()

    def test_each_report_has_the_shared_thresholds_with_and_without_a_session(self):
        for ms in POSITIONS_MS:
            for prefix in ("bare", "named"):
                for n in (79, 80, 82, 81):
                    key = f"b{n}.x-{prefix}-{ms}"
                    for bosh, side in ((True, self.rows[key][3]), (False, self.rows[key][4])):
                        if n == 82:
                            progress = self.rows[f"b80.x-{prefix}-{ms}"][3 if bosh else 4]
                            self.assertEqual(side, progress | {"status": 400 if prefix == "bare" else 204}, key)
                        at = 0 if n == 79 else ms
                        watched = at >= 540000 if bosh else at > 540000
                        resume = not watched and at >= (60000 if bosh else 30000)
                        expected = {
                            "Played": watched,
                            "PlayCount": int(watched or not bosh),
                            "PlaybackPositionTicks": at * 10000 if resume else 0,
                        }
                        if watched or resume or not bosh:
                            expected["LastPlayedDate"] = "now"
                        self.assertEqual(side["read"], expected, key)
                        self.assertIs(side["resume"], resume, key)

    def test_rapid_seek_reads_both_sides_of_the_write_interval(self):
        for key, ticks in (("within-second", (0, 1200000000)), ("after-second", (1800000000, 1800000000))):
            for side, position in zip(self.rows["b80.x-" + key][3:], ticks):
                self.assertEqual(side["status"], 204)
                self.assertEqual(side["read"]["PlaybackPositionTicks"], position)
                self.assertIs(side["resume"], position > 0)

    def test_missing_the_timing_window_fails_without_retry(self):
        with (
            patch("watch_history.data"),
            patch("watch_history.new_play", return_value="play"),
            patch("watch_history.report") as report,
            patch("watch_history.time.monotonic", side_effect=[0, 1]),
            self.assertRaisesRegex(FixtureError, "missed first second"),
        ):
            rapid_seek(None, None, "movie")
        self.assertEqual(report.call_count, 2)

    def test_explicit_history_keeps_ticks_and_omits_unknown_text(self):
        fields = {"PlayCount": 9, "PlaybackPositionTicks": 450000001, "LastPlayedDate": "2021-02-03T04:05:06.1234567Z"}
        self.assertEqual(state(fields | {"ItemId": "private"}), fields)
        self.assertEqual(state({"LastPlayedDate": "private"}), {"LastPlayedDate": "invalid"})
        for side in self.rows["b17.x-restart-movie"][3:]:
            self.assertEqual(side["read"], {"Played": False, **fields})
            self.assertIs(side["resume"], True)
