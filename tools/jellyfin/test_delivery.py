"""Generated media and cancellation checks for the server comparison."""

import unittest
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import patch

import delivery
import item_queries


class Fixtures(unittest.TestCase):
    def test_both_sidecars_are_ready_for_the_first_scan(self):
        with TemporaryDirectory() as tmp, patch("item_queries.movies", side_effect=Path.mkdir):
            root = Path(tmp)
            item_queries.fixtures(root)
            sidecars = list(root.rglob("*.nfo"))
            self.assertEqual(len(sidecars), 2)
            self.assertEqual({path.stat().st_mtime for path in sidecars}, {1700000000})


class Cancellation(unittest.TestCase):
    def test_only_the_fixture_transcoder_supplies_a_memory_folder(self):
        work = Path("/tmp/fixture/server/transcode")
        processes = [
            f"  20 bosh-transcoder --work-dir {work} --log-format json",
            f"  21 bosh-transcoder --work-dir {work}-other --log-format json",
        ]
        self.assertEqual(list(delivery.segment_folders(work, processes)), [
            work / "jobs", Path("/dev/shm/bosh-transcoder-20"),
        ])

    def test_one_job_in_memory_and_on_disk_is_released_only_when_both_are_gone(self):
        with TemporaryDirectory() as tmp, patch("delivery.run") as ps:
            root = Path(tmp)
            disk, ram = root / "jobs", root / "ram"
            ps.return_value = f"  22 ffmpeg -i file:{root / delivery.MOVIE}"
            with patch("delivery.segment_folders", return_value=[disk, ram]):
                (ram / "first").mkdir(parents=True)
                (ram / "first/0.ts").touch()
                first = delivery.resources(root, True)
                self.assertEqual(first, ({"22"}, {(disk / "first", ram / "first")}))
                (disk / "first").mkdir(parents=True)
                (disk / "first/1.ts").touch()
                self.assertEqual(delivery.resources(root, True), first)
                ps.return_value = ""
                (disk / "first/1.ts").unlink()
                (disk / "first").rmdir()
                self.assertFalse(delivery.released(root, True, first))
                (ram / "first/0.ts").unlink()
                (ram / "first").rmdir()
                self.assertTrue(delivery.released(root, True, first))
