"""Keep the two sides of the PlaybackInfo permission checks independent."""

import unittest

from compare import records


class PlaybackUsers(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.rows = records()

    def test_permission_failures_never_return_a_source_or_session(self):
        for n in (84, 85):
            for key, status in (("member-other", 403), ("member-unknown", 403), ("member-bad", 400),
                                ("hidden", 404), ("live-other", 403)):
                for side in self.rows[f"b{n}.x-profile-{key}"][3:]:
                    self.assertEqual(side, {"status": status, "session": False, "sources": 0}, key)

    def test_target_limits_and_caller_progress(self):
        for side in (3, 4):
            self.assertEqual(self.rows["b119.x-profile-owner"][side]["caller"], [True])
            for role, ticks in (("admin", 1230000000), ("member", 0)):
                self.assertEqual(self.rows[f"b17.x-profile-{role}"][side]["PlaybackPositionTicks"], ticks)
            for n in (84, 85):
                limited = self.rows[f"b{n}.x-profile-limited"][side]
                self.assertEqual(limited, self.rows[f"b{n}.x-profile-limited-self"][side])
                self.assertFalse(limited["SupportsTranscoding"])
                self.assertTrue(self.rows[f"b{n}.x-profile-unlimited"][side]["SupportsTranscoding"])
