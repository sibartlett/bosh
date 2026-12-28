"""Checks for the B3–B5 comparison cases."""

import json
import unittest
from types import SimpleNamespace

from compare import records
from probe import problem


class Validation(unittest.TestCase):
    def test_bad_limits_are_scoped_to_the_17_list_operations(self):
        bad = [row for key, row in records().items() if key.endswith(".v-bad") and row[0] == "query_variants"]
        self.assertEqual(len(bad), 24)
        for index in (3, 4):
            self.assertEqual(sum(row[index]["status"] == 400 for row in bad), 17)
            for row in bad:
                side = row[index]
                if side["status"] == 400:
                    self.assertEqual(side["errors"], {"limit": True})
                else:
                    self.assertEqual(side["status"], 200)

    def test_problem_details_keep_only_known_fields_and_checks(self):
        data = {
            "title": "private",
            "traceId": "private",
            "status": 400,
            "type": "private",
            "errors": {"limit": ["private"], "private": ["private"], "itemId": []},
        }
        result = problem(SimpleNamespace(data=data, status=400, mime="application/json"))
        self.assertEqual(result["problem"], {"title": False, "status": True, "type": False})
        self.assertEqual(result["errors"], {"limit": True, "other": True, "itemId": False})
        self.assertNotIn("private", json.dumps(result))
