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

    def test_stop_after_reconnect_reaches_only_the_selected_socket(self):
        for side in records()["b123.x-reconnected"][3:]:
            self.assertEqual(side["delivery"], {"screen": [{"playstate": "Stop"}]})
