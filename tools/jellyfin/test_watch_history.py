"""Guard decision 345 independently of changes to the captured responses."""

import unittest

from compare import records
from watch_history import POSITIONS_MS, state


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

    def test_explicit_history_keeps_ticks_and_omits_unknown_text(self):
        fields = {"PlayCount": 9, "PlaybackPositionTicks": 450000001, "LastPlayedDate": "2021-02-03T04:05:06.1234567Z"}
        self.assertEqual(state(fields | {"ItemId": "private"}), fields)
        self.assertEqual(state({"LastPlayedDate": "private"}), {"LastPlayedDate": "invalid"})
        for side in self.rows["b17.x-restart-movie"][3:]:
            self.assertEqual(side["read"], {"Played": False, **fields})
            self.assertIs(side["resume"], True)
