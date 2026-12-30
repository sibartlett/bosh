"""A successful response and delivery to the right socket are separate observations."""

import json
import unittest
from io import StringIO
from types import SimpleNamespace

from compare import compare, records
from servers import Client, FixtureError
from session_events import Player, command, listing


class SessionEvents(unittest.TestCase):
    def test_an_early_session_list_survives_the_keep_alive(self):
        frames = [
            {"MessageType": "ForceKeepAlive", "Data": 60},
            {"MessageType": "Sessions", "Data": []},
            {"MessageType": "KeepAlive"},
        ]
        proc = SimpleNamespace(stdin=StringIO(), stdout=map(json.dumps, frames))
        sock = Player(proc, Client(0, True))
        sock.take("KeepAlive")
        self.assertEqual(sock.take("Sessions"), frames[1])
        self.assertEqual(sock.pending, [])

    def test_devices_cannot_stand_in_for_another_profile(self):
        auth = SimpleNamespace(data={"SessionInfo": {"Id": "expected"}})
        clients = {"screen": SimpleNamespace(device="screen", user="owner", auth=auth)}
        with self.assertRaises(FixtureError):
            listing([{"DeviceId": "screen", "UserId": "owner", "Id": "stale"}], clients)
        with self.assertRaises(FixtureError):
            listing([{"DeviceId": "screen", "UserId": "other"}], clients)

    def test_payloads_check_ids_and_arguments_without_printing_them(self):
        data = {
            "Name": "DisplayContent",
            "Arguments": {"ItemId": "other", "ItemName": "Audit Alpha", "ItemType": "Movie"},
        }
        frame = {"MessageType": "GeneralCommand", "Data": data}
        self.assertEqual(command(frame, "alpha"), {"general": "DisplayContent", "arguments": False})
        data["Name"] = "private"
        self.assertEqual(command(frame, "alpha"), {"general": "unknown"})

    def test_an_http_success_alone_cannot_pass(self):
        expected = records()
        key = "b126.x-message"
        self.assertEqual(expected[key][3]["status"], 204)
        self.assertEqual(expected[key][3]["delivery"], {"screen": [{"general": "DisplayMessage", "arguments": True}]})
        actual = {**expected, key: list(expected[key])}
        actual[key][3] = {"status": 204, "delivery": {}}
        self.assertEqual(list(compare(expected, actual)), [key + " Bosh.delivery.screen"])

    def test_reconnect_clears_syncplay_before_the_remote_command(self):
        expected = records()
        key = "b119.x-reconnected"
        self.assertIs(expected[key][3]["syncPlayReset"], True)
        self.assertNotIn("syncPlayReset", expected[key][4])
        actual = {**expected, key: list(expected[key])}
        actual[key][3] = {**expected[key][3], "syncPlayReset": False}
        self.assertEqual(list(compare(expected, actual)), [key + " Bosh.syncPlayReset"])

    def test_stop_after_reconnect_reaches_only_the_selected_socket(self):
        for side in records()["b123.x-reconnected"][3:]:
            self.assertEqual(side["delivery"], {"screen": [{"playstate": "Stop"}]})

    def test_browsing_delivers_the_catalog_item_only_to_the_selected_player(self):
        expected = records()
        for label, player in (("complete", "screen"), ("reconnected", "screen"), ("member-visible", "member")):
            for side in expected["b127.x-" + label][3:]:
                self.assertEqual(side["status"], 204)
                self.assertEqual(side["delivery"], {player: [{"general": "DisplayContent", "arguments": True}]})
        bosh, jellyfin = expected["b127.x-stale-metadata"][3:]
        self.assertEqual(bosh["delivery"], expected["b127.x-complete"][3]["delivery"])
        self.assertEqual(jellyfin["delivery"]["screen"][0]["arguments"], "supplied")

    def test_rejected_browsing_reveals_no_item(self):
        expected = records()
        for label in (
            "missing-item", "unsupported", "withdrawn", "no-control", "logged-out", "hidden-both",
            "hidden-player", "hidden-remote", "revoked-player", "revoked-remote",
        ):
            with self.subTest(label=label):
                side = expected["b127.x-" + label][3]
                self.assertGreaterEqual(side["status"], 400)
                self.assertEqual(side["delivery"], {})
                self.assertIs(side["metadata"], False)
