"""Guard the release check and the report without installing either client."""

import unittest
from pathlib import Path
from tempfile import TemporaryDirectory

from clients import numeric_options, unpack
from servers import FixtureError


class ReleasedClients(unittest.TestCase):
    def test_numeric_options_exclude_identifiers_and_credentials(self):
        url = "/Items/item/Images/Primary?tag=private&quality=90&maxHeight=280&api_key=secret&maxWidth=480"
        self.assertEqual(numeric_options(url), "maxWidth=480 maxHeight=280 quality=90")
        self.assertEqual(numeric_options("/Items/item/Images/Primary?api_key=secret"), "")

    def test_offsets_are_distinct_from_absent_values(self):
        self.assertEqual(numeric_options("/Items?limit=40&startIndex=-1"), "Limit=40 StartIndex=-1")
        self.assertEqual(numeric_options("/Items?StartIndex=0"), "StartIndex=0")
        self.assertEqual(numeric_options("/Items"), "")

    def test_wrong_release_stops_before_extraction(self):
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            archive = root / "moon.tar.gz"
            archive.write_bytes(b"another release")
            with self.assertRaisesRegex(FixtureError, "checksum"):
                unpack(root, archive)
            self.assertFalse((root / "moon").exists())
