"""Fast controls. The real server comparison is a separate, local check."""

import json
import unittest
from collections import Counter
from copy import deepcopy
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
from unittest.mock import patch

from compare import compare, differences, records
from inventory import audit_coverage, coverage, mounted
from probe import ROUTES, Probe
from servers import ROOT, FixtureError, Response, run, wait


class Inventory(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.rows = records()

    def test_primary_cases_and_variants(self):
        rows = self.rows
        self.assertEqual(audit_coverage(ROUTES, mounted()), [])
        self.assertEqual({f"b{i}" for i in ROUTES}, {k for k in rows if "." not in k})
        variants = Counter()
        for key, (area, route, reason, bosh, jellyfin) in rows.items():
            n = int(key.split(".")[0][1:])
            self.assertEqual(route, " ".join(ROUTES[n]))
            self.assertRegex(reason, r"^(B[1-7]|I[1-3]|D[1-3]|U1)$")
            self.assertIsInstance(bosh["status"], int)
            self.assertIsInstance(jellyfin["status"], int)
            if ".v-" in key:
                variants[area] += 1
        self.assertEqual(
            variants,
            {"query_variants": 96, "browse": 28, "history": 11, "media": 2, "playback": 1, "settings": 2, "lists": 1},
        )

    def test_primary_results_in_the_report_match_the_paired_evidence(self):
        table = (ROOT / "docs/jellyfin-endpoints.md").read_text()
        for key, row in self.rows.items():
            if "." in key:
                continue
            area, route, _, bosh, jellyfin = row
            statuses, fields = differences([row])
            result = "status" if statuses else "fields" if fields else "same"
            self.assertIn(
                f"[`{route}`][{key}] | {bosh['status']} | {jellyfin['status']} | "
                f"[{result}](../tools/jellyfin/expected/{area}.jsonl)", table, key,
            )

    def test_only_mounted_verbs_and_new_routes(self):
        with TemporaryDirectory() as folder:
            root = Path(folder)
            (root / "lib.rs").write_text("""    pub fn router(&self) -> Router {
        let unused = Router::new().route("/disconnected", get(gone));
        let active = Router::new().merge(test::routes());
        let routes = Router::new().merge(active);
        Router::new().fallback(move || routes.clone())
    }
""")
            (root / "test.rs").write_text("""fn routes() -> Router<Jellyfin> {
    Router::new().route("/socket", get(socket))
        .route("/a", post(create).get(erased(read)).head(erased(read)))
        .route("/alias", get(read))
}
fn unused() -> Router<Jellyfin> {
    Router::new().route("/unused", get(unused))
}
""")
            actual = mounted(root)
            self.assertEqual(sum(actual.values()), 5)
            self.assertEqual(
                coverage(
                    {
                        0: ("GET", "/socket"),
                        1: ("GET", "/alias"),
                        2: ("POST", "/a"),
                        3: ("GET", "/a"),
                        4: ("GET", "/gone"),
                    },
                    actual,
                ),
                ["uncovered HEAD /a", "no longer mounted GET /gone"],
            )

    def test_unrecognized_mount_fails_closed(self):
        with TemporaryDirectory() as folder:
            root = Path(folder)
            (root / "lib.rs").write_text("""    pub fn router(&self) -> Router {
        Router::new().merge(test::routes(extra))
    }
""")
            with self.assertRaisesRegex(ValueError, "unknown route merge"):
                mounted(root)


class Comparison(unittest.TestCase):
    def setUp(self):
        self.expected = records()
        self.actual = deepcopy(self.expected)

    def test_control_and_mismatch_with_same_status(self):
        self.assertEqual(list(compare(self.expected, self.actual)), [])
        # Both preferences writes still return 204. Only the subsequent read has changed.
        del self.actual["b156.v-saved"][3]["body"]["SortBy"]
        self.assertEqual(list(compare(self.expected, self.actual)), ["b156.v-saved Bosh.body.SortBy"])

    def test_missing_extra_status_and_header(self):
        del self.actual["b1"]
        self.actual["b2.x-new"] = self.actual["b2"]
        self.actual["b95"][4]["status"] = 404
        self.actual["b88"][3]["range"] = False
        self.assertCountEqual(
            compare(self.expected, self.actual),
            ["missing case b1", "no expectation b2.x-new", "b95 Jellyfin.status", "b88 Bosh.range"],
        )

    def test_order_total_presence_type_date_and_count(self):
        page = self.actual["b26.v-Fields=Path"][3]["body"]
        page["Items"].reverse()
        page["TotalRecordCount"] = 1
        page["Items"][0]["Path"] = None
        data = self.actual["b17"][3]["body"]
        data.update(PlayCount=4, Played=1, LastPlayedDate="2024-05-01T00:00:00.1234566Z")
        report = " ".join(compare(self.expected, self.actual))
        for field in ("TotalRecordCount", "Items[0].Id", "Items[0].Path", "PlayCount", "Played", "LastPlayedDate"):
            self.assertIn(field, report)


class Projection(unittest.TestCase):
    def test_projection_keeps_identity_and_discards_secrets(self):
        probe = Probe(SimpleNamespace(alpha="movie-a", beta="movie-b"))
        probe.area = "history"
        token = "private-token"
        path = "/private/movie.mp4"
        item = {
            "Id": "movie-a",
            "Path": path,
            "Name": token,
            "PlaylistItemId": "first",
            "UserData": {"ItemId": "movie-b", "LastPlayedDate": "1969-12-31T23:59:59.9999999Z"},
        }
        first = probe.item(item)
        self.assertEqual(first["Id"], "alpha")
        self.assertEqual(first["UserData"]["ItemId"], "beta")
        self.assertEqual(first["UserData"]["LastPlayedDate"], item["UserData"]["LastPlayedDate"])
        self.assertNotEqual(first["entry"], probe.item(item | {"PlaylistItemId": "second"})["entry"])
        self.assertEqual(first, probe.item(item))
        out = json.dumps(
            [
                first,
                probe.payload(97, {"Code": "123456", "Secret": token}),
                probe.payload(158, {"AccessToken": token, "User": {"Name": path}}),
            ]
        )
        for private in (token, path, "movie-a", "movie-b", "first", "123456"):
            self.assertNotIn(private, out)

    def test_missing_timer_requires_explicit_json_null(self):
        response = SimpleNamespace(status=200, headers={"Content-Type": "application/json"}, read=lambda: b"null")
        self.assertIsNone(Response(response).data)
        response.read = lambda: b""
        self.assertIsNone(Response(response, head=True).data)
        with self.assertRaises(json.JSONDecodeError):
            Response(response)
        response.status = 404
        self.assertIsNone(Response(response).data)

    def test_build_omits_metadata_key(self):
        with patch.dict("os.environ", {"BOSH_TMDB_KEY": "unused"}), patch("servers.subprocess.check_output") as build:
            run("cargo", "build")
            self.assertNotIn("BOSH_TMDB_KEY", build.call_args.kwargs["env"])

    def test_system_info_checks_host_fields_without_recording_them(self):
        probe = Probe(SimpleNamespace(port=12345))
        info = {
            "ServerName": "private", "Id": "f" * 32, "LocalAddress": "private", "ProgramDataPath": "private",
            "OperatingSystem": "private", "WebSocketPortNumber": 12345, "CastReceiverApplications": [{"Id": "private"}],
        }
        result = probe.payload(139, info)
        for field in ("named", "serverId", "address", "paths", "os", "socketPort"):
            self.assertTrue(result[field])
        for value in ("private", "f" * 32, "12345"):
            self.assertNotIn(value, json.dumps(result))

    def test_ping_requires_the_advertised_encoding(self):
        probe = Probe(None)
        response = SimpleNamespace(status=200, headers={}, mime="text/plain", body=b'"Jellyfin Server"')
        self.assertFalse(probe.observe(140, response)["ping"])
        response.mime = "application/json"
        response.headers["Content-Type"] = "application/json; charset=utf-8"
        self.assertTrue(probe.observe(140, response)["ping"])
        self.assertTrue(probe.observe(141, response)["utf8"])
        response.body = b"Jellyfin Server"
        self.assertFalse(probe.observe(141, response)["ping"])

    def test_missing_fixture_is_not_an_empty_pass(self):
        with (
            patch("servers.time.monotonic", side_effect=[0, 91]),
            self.assertRaisesRegex(FixtureError, "two probed movies"),
        ):
            wait("two probed movies", lambda: False)
