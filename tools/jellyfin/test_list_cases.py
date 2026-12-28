"""Controls for names, entry identity and parent links in the paired comparison."""

import json
import unittest
from copy import deepcopy
from types import SimpleNamespace

from compare import compare, records
from probe import Probe


class ListCases(unittest.TestCase):
    def test_offset_does_not_change_membership_or_the_total(self):
        rows = records()
        for side in (3, 4):
            for route in ("b26", "b27"):
                for start, ids in ((-1, ["alpha"]), (0, ["alpha"]), (1, ["beta"]), (9, [])):
                    page = rows[f"{route}.x-offset-{start}"][side]["body"]
                    self.assertEqual([item["Id"] for item in page["Items"]], ids)
                    self.assertEqual(page["TotalRecordCount"], 2)
                    self.assertEqual(page["StartIndex"], start)
            for route in ("b6", "b7"):
                self.assertEqual(rows[route + ".v-page"][side]["body"],
                                 {"Items": [], "TotalRecordCount": 0, "StartIndex": 1})

    def test_later_reads_do_not_hide_a_failed_rename_or_move(self):
        rows = records()
        changed = deepcopy(rows)
        changed["b28.x-renamed"][4]["body"]["Name"] = "Private"
        changed["b58.x-moved"][3]["body"]["Items"].reverse()
        differences = list(compare(rows, changed))
        self.assertIn("b28.x-renamed Jellyfin.body.Name", differences)
        self.assertTrue(any("b58.x-moved Bosh.body.Items[0]" in diff for diff in differences))

    def test_an_entry_can_be_an_occurrence_or_the_work_itself(self):
        p = Probe(SimpleNamespace(alpha="movie"))
        p.area = "lists"
        for entry, number, same in (("first", 1, False), ("second", 2, False), ("first", 1, False), ("movie", 3, True)):
            projected = p.item({"Id": "movie", "PlaylistItemId": entry})
            self.assertEqual(projected, {"Id": "alpha", "entry": number, "entryIsWork": same})

    def test_ancestors_map_later_parents_without_printing_their_ids_or_paths(self):
        p = Probe(SimpleNamespace(view="visible"))
        p.area = "browse"
        chain = p.payload(42, [
            {"Id": "visible", "ParentId": "private-root", "Type": "CollectionFolder"},
            {"Id": "private-root", "Name": "private-name", "Type": "UserRootFolder", "Path": "/private"},
        ])
        self.assertEqual(chain[0]["ParentId"], chain[1]["Id"])
        self.assertNotEqual(chain[1]["Id"], "unmapped")
        self.assertNotIn("private", json.dumps(chain))
