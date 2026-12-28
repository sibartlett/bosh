"""Check the public report with the same CLI and expectations as a live run."""

import io
import unittest
from contextlib import redirect_stdout
from unittest.mock import patch

import ci_report
import compare


class Report(unittest.TestCase):
    def comparison(self, second):
        private = io.StringIO()
        with (
            patch("sys.argv", ["compare.py"]),
            patch("compare.build"),
            patch("compare.collect", side_effect=[compare.records(), second]),
            redirect_stdout(private),
        ):
            status = compare.main()
        public = io.StringIO()
        with redirect_stdout(public):
            self.assertEqual(ci_report.report(private.getvalue().splitlines()), status)
        return status, public.getvalue()

    def test_control_and_changed_second_run(self):
        observed = compare.records()
        status, log = self.comparison(observed)
        self.assertEqual(status, 0)
        self.assertIn("Clean run 2", log)
        self.assertNotIn("Outside fixture", log)

        body = observed["b156.v-saved"][3]["body"]
        body["SortBy"] = "private-value"
        body["private-key"] = "private-value"
        body["SortBy[123456]"] = True
        del observed["b1.x-movies"]
        observed["b1.x-private-case"] = observed["b1"]
        status, log = self.comparison(observed)
        self.assertEqual(status, 1)
        self.assertIn("MISMATCH b156.v-saved Bosh.body.SortBy", log)
        self.assertIn("MISMATCH missing case b1.x-movies", log)
        self.assertIn("MISMATCH unexpected case", log)
        self.assertNotIn("private", log)
        self.assertNotIn("123456", log)
        self.assertNotIn(ci_report.PASS, log)

    def test_truncated_or_failed_run(self):
        runs = ["Clean run 1", "Clean run 2"]
        for lines in ([], runs, runs + [ci_report.PASS], runs + ["FIXTURE private", ci_report.PASS]):
            log = io.StringIO()
            with redirect_stdout(log):
                self.assertEqual(ci_report.report(lines), 1)
            self.assertNotIn("private", log)
            self.assertNotIn(ci_report.PASS, log)
