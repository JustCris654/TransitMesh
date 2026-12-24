"""Tests for scripts/feeds.py catalog rules. Run: python3 -m unittest discover -s scripts/tests"""

import argparse
import datetime
import http.server
import importlib.util
import json
import os
import subprocess
import sys
import tempfile
import threading
import unittest
import zipfile

SCRIPTS = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
REPO = os.path.dirname(SCRIPTS)

spec = importlib.util.spec_from_file_location("feeds", os.path.join(SCRIPTS, "feeds.py"))
feeds = importlib.util.module_from_spec(spec)
spec.loader.exec_module(feeds)

EXPECTED_COUNTS = {
    "feeds/catalog.json": 10,
    "feeds/italy.json": 44,
}


def feed(id_, **kw):
    f = {
        "id": id_,
        "port": 1,
        "file": f"data/gtfs/{id_}.zip",
        "usage": "open",
    }
    f.update(kw)
    return f


class UsageTest(unittest.TestCase):
    def test_open_usage_required(self):
        feeds.check_feed(feed("a", usage="open"))
        for bad in (None, "", "restricted", "maybe"):
            with self.assertRaises(SystemExit):
                feeds.check_feed(feed("b", usage=bad))
        missing = feed("c")
        del missing["usage"]
        with self.assertRaises(SystemExit):
            feeds.check_feed(missing)

    def test_request_headers_rejected(self):
        for hdrs in ({"Authorization": "Bearer x"}, {"X-Api-Key": "x"}, {"X-Custom": "y"}, {}):
            with self.assertRaises(SystemExit):
                feeds.check_feed(feed("x", request_headers=hdrs))

    def test_format_rules(self):
        feeds.check_feed(feed("x", format="netex"))
        for bad in ({"format": "siri"}, {"format": "netex", "clip": {"to": "extract"}}):
            with self.assertRaises(SystemExit):
                feeds.check_feed(feed("x", **bad))

    def test_realtime_sources_are_checked(self):
        feeds.check_feed(feed("a", realtime=["gtfs-rt=https://x.example/tu", "siri-et=http://y.example/et"]))
        for bad in ("https://x.example/tu", "gtfs=https://x.example", "gtfs-rt=https://a,b", "gtfs-rt=https://u:p@x"):
            with self.assertRaises(SystemExit):
                feeds.check_feed(feed("b", realtime=[bad]))

    def test_selected_filters_by_id(self):
        cat = {"feeds": [feed("a"), feed("b"), feed("c")]}
        self.assertEqual([f["id"] for f in feeds.selected(cat)], ["a", "b", "c"])
        self.assertEqual([f["id"] for f in feeds.selected(cat, "b,c")], ["b", "c"])
        with self.assertRaises(SystemExit):
            feeds.selected(cat, "missing")

    def test_catalogs_are_consistent(self):
        for rel, expected in EXPECTED_COUNTS.items():
            with self.subTest(catalog=rel):
                self.check_catalog(rel, expected)

    def test_sharing_catalog_is_consistent(self):
        systems = feeds.load_catalog(os.path.join(REPO, feeds.SHARING_CATALOG))["systems"]
        self.assertEqual(len({s["id"] for s in systems}), 5)
        with open(os.path.join(REPO, "docs", "data-licences.md"), encoding="utf-8") as f:
            licences = f.read()
        for s in systems:
            feeds.check_feed(s)
            for key in ("name", "website", "operator", "area", "licence_name", "attribution", "notes"):
                self.assertTrue(s[key], f"{s['id']}: {key}")
            for key in ("url", "licence_url"):
                self.assertRegex(s[key], r"^https://[^@?]+$", s["id"])
            self.assertIn(f"- `{s['id']}`: `{s['attribution']}`", licences)

    def check_catalog(self, rel, expected_count):
        with open(os.path.join(REPO, rel), encoding="utf-8") as f:
            cat = json.load(f)
        self.assertEqual(len(cat["feeds"]), expected_count, rel)
        with open(os.path.join(REPO, "docs", "data-licences.md"), encoding="utf-8") as f:
            licences = f.read()
        self.assertLessEqual(set(cat.get("compose") or {}), {"file", "data_dir", "region", "project"}, rel)
        ids, ports, services, files = set(), set(), set(), set()
        for f in cat["feeds"]:
            feeds.check_feed(f)
            self.assertEqual(f.get("usage"), "open", f["id"])
            self.assertIn(f"- `{f['id']}`: `{f['attribution']}`", licences)
            self.assertIn(f["licence_url"], licences, f["id"])
            self.assertNotIn("request_headers", f, f["id"])
            self.assertNotIn("terms", f, f["id"])
            self.assertNotIn("terms_url", f, f["id"])
            self.assertNotIn(f["port"], ports)
            self.assertNotIn(f["service"], services)
            self.assertNotIn(f["id"], ids)
            ids.add(f["id"])
            ports.add(f["port"])
            services.add(f["service"])
            # Two feeds writing the same file would overwrite each other.
            outs = {f["file"], feeds.raw_file(f)}
            self.assertFalse(outs & files, f["id"])
            files |= outs
            self.assertNotIn(f["port"], (8080, 5173), f["id"])  # core and web


class NetexTest(unittest.TestCase):
    def fetch(self, tmp, url):
        """Runs the download step on a catalog with one NeTEx feed; returns the report."""
        texts = ("service", "operator", "feed_name", "licence_name", "licence_url", "attribution")
        one = feed("nx", format="netex", url=url, **{k: k for k in texts})
        catalog, report = os.path.join(tmp, "catalog.json"), os.path.join(tmp, "report.txt")
        with open(catalog, "w", encoding="utf-8") as f:
            json.dump({"feeds": [one]}, f)
        cmd = ["--catalog", catalog, "--data-dir", tmp, "gtfs", "--report", report]
        run = subprocess.run(
            [sys.executable, os.path.join(SCRIPTS, "feeds.py"), *cmd], capture_output=True, text=True
        )
        if run.returncode != 0:
            raise RuntimeError(run.stderr)
        with open(report, encoding="utf-8") as f:
            return f.read()

    def test_netex_feed_is_used_as_published(self):
        with tempfile.TemporaryDirectory() as tmp:
            source = os.path.join(tmp, "source.zip")
            with zipfile.ZipFile(source, "w") as z:
                z.write(os.path.join(REPO, "graph/tests/fixtures/tiny-netex/shared.xml"), "a/b.xml")
            report = self.fetch(tmp, f"file://{source}")
            self.assertIn("clip: none (file used as published)", report)
            with open(source, "rb") as a, open(os.path.join(tmp, "gtfs/nx.zip"), "rb") as b:
                self.assertEqual(a.read(), b.read())

    def test_page_instead_of_netex_is_not_kept(self):
        with tempfile.TemporaryDirectory() as tmp:
            page = os.path.join(tmp, "page.html")
            with open(page, "w", encoding="utf-8") as f:
                f.write("<html>Not found</html>")
            with self.assertRaisesRegex(RuntimeError, "is not NeTEx"):
                self.fetch(tmp, f"file://{page}")
            self.assertFalse(os.path.exists(os.path.join(tmp, "gtfs/nx.zip")))


def edition(first, last, stops=100, trips=100, thin_before="", thin=10):
    """The same trips every day; only thin per cent of them before thin_before."""
    start, end = feeds.day_of(first), feeds.day_of(last)
    days = [f"{start + datetime.timedelta(n):%Y%m%d}" for n in range((end - start).days + 1)]
    return feeds.Edition(stops, first, last, {d: trips * thin // 100 if d < thin_before else trips for d in days})


class RenewTest(unittest.TestCase):
    TODAY = "20261224"

    def test_what_happens_to_a_new_edition(self):
        old = edition("20261201", "20270115")
        over = edition("20261001", "20261212")
        low = edition("20261001", "20261212")
        low.trips.update({"20261224": 4, "20270331": 4})
        cases = [
            # The one in use, the new one, what happens, a part of the reason.
            ("longer", old, edition("20261220", "20270601"), "renewed", "until 2027-06-01 (was 2027-01-15)"),
            ("same last day", old, edition("20261220", "20270115", 98, 97), "renewed", "100 -> 98"),
            ("none in use", None, edition("20270107", "20270601"), "renewed", "until 2027-06-01"),
            ("starts later", old, edition("20270107", "20270601"), "waiting", "starts on 2027-01-07"),
            ("starts in full later", old, edition("20261210", "20270601", thin_before="20270107"), "waiting", "today"),
            ("holidays first", old, edition("20261220", "20270601", thin_before="20270107", thin=37), "renewed", "100 -> 100"),
            ("old over, starts later", over, edition("20270107", "20270601"), "renewed", "was 2026-12-12"),
            ("old over, much smaller", over, edition("20261220", "20270601", 20, 20), "renewed", "100 -> 20"),
            ("low season, much smaller", low, edition("20261220", "20270601", 20, 20), "refused", "stops 100 -> 20"),
            ("over as well", over, edition("20261101", "20261220"), "refused", "ended on 2026-12-20"),
            ("ends earlier", old, edition("20261220", "20270114"), "refused", "ends on 2027-01-14"),
            ("lost stops", old, edition("20261220", "20270601", stops=60), "refused", "stops 100 -> 60"),
            ("lost trips", old, edition("20270107", "20270601", trips=60), "refused", "100 -> 60"),
        ]
        for name, current, new, verdict, reason in cases:
            with self.subTest(name):
                result = feeds.decide(current, new, self.TODAY)
                self.assertEqual(result[0], verdict, result)
                self.assertIn(reason, result[1])

    def write_feed(self, path, first, last, last_trip_day=None):
        """A GTFS with 40 trips a day and one more on last_trip_day, by default the last."""
        with zipfile.ZipFile(path, "w") as z:
            z.writestr("stops.txt", "stop_id,stop_lat,stop_lon\na,45,12\n")
            z.writestr("trips.txt", "trip_id,service_id\n" + "".join(f"{n},all\n" for n in range(40)) + "x,one\n")
            days = ",".join(feeds.WEEKDAYS)
            z.writestr(
                "calendar.txt",
                f"service_id,start_date,end_date,{days}\nall,{first},{last},1,1,1,1,1,1,1\n",
            )
            z.writestr("calendar_dates.txt", f"service_id,date,exception_type\none,{last_trip_day or last},1\n")

    def test_a_few_trips_do_not_move_the_last_day(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = os.path.join(tmp, "x.zip")
            self.write_feed(path, "20261201", "20261212", "20270202")
            found = feeds.read_edition(path)
        self.assertEqual((found.stops, found.first, found.last), (1, "20261201", "20261212"))
        self.assertEqual((found.trips["20261212"], found.trips["20270202"]), (40, 1))

    def test_a_good_edition_waits_whatever_comes_in_the_meantime(self):
        with tempfile.TemporaryDirectory() as data:
            source = os.path.join(data, "source.zip")
            one = feed("x", url=f"file://{source}")
            args = argparse.Namespace(data_dir=data, binary="none", restart=None)
            states = {os.path.join(data, name): {"outputs": {}} for name in ("", "next", "waiting")}

            def renew(today):
                return [verdict for verdict, _ in feeds.renew_feed(one, args, states, "", today)]

            def content(path):
                with open(path, "rb") as f:
                    return f.read()

            self.write_feed(source, "20261201", "20270110")
            os.makedirs(os.path.join(data, "next"))
            self.assertEqual(renew("20261224"), ["renewed"])
            self.write_feed(source, "20261230", "20270115")
            good = content(source)
            self.assertEqual(renew("20261224"), ["waiting"])
            self.write_feed(source, "20270116", "20270601")
            later = content(source)
            self.assertEqual(renew("20261225"), ["waiting", "waiting"])
            os.remove(source)
            self.assertEqual(renew("20261226"), ["failed", "waiting", "waiting"])
            self.write_feed(source, "20261201", "20261202")
            self.assertEqual(renew("20261227"), ["refused", "waiting"])
            self.assertEqual(renew("20261230"), ["refused", "renewed"])
            used = os.path.join(data, "gtfs/x.zip")
            self.assertEqual(content(used), good)
            with open(source, "wb") as f:
                f.write(later)
            self.assertEqual(renew("20261231"), ["waiting"])
            self.assertEqual(renew("20270116"), ["renewed"])
            self.assertEqual(content(used), later)

    def test_the_new_file_takes_the_place_of_the_old_one(self):
        texts = ("operator", "feed_name", "licence_name", "licence_url", "attribution")
        with tempfile.TemporaryDirectory() as tmp:
            source, data = os.path.join(tmp, "source.zip"), os.path.join(tmp, "data")
            used, touch = os.path.join(data, "gtfs/x.zip"), f"touch {tmp}/{{service}}"
            broken = []

            def content(path):
                with open(path, "rb") as f:
                    return f.read()

            class Graph(http.server.BaseHTTPRequestHandler):
                """A graph that cannot load the files of broken."""

                def do_GET(self):
                    self.send_response(200)
                    self.end_headers()
                    status = "loading" if content(used) in broken else "ok"
                    self.wfile.write(json.dumps({"status": status}).encode())

                def log_message(self, *args):
                    pass

            graph = http.server.HTTPServer(("127.0.0.1", 0), Graph)
            self.addCleanup(graph.server_close)
            self.addCleanup(graph.shutdown)
            threading.Thread(target=graph.serve_forever, daemon=True).start()
            one = feed(
                "x", url=f"file://{source}", service="graph-x", port=graph.server_port, **{k: k for k in texts}
            )
            catalog = os.path.join(tmp, "catalog.json")
            with open(catalog, "w", encoding="utf-8") as f:
                json.dump({"feeds": [one]}, f)

            def renew(restart):
                cmd = [sys.executable, os.path.join(SCRIPTS, "feeds.py"), "--catalog", catalog]
                cmd += ["--data-dir", data, "renew", "--binary", "none", "--timeout", "3", "--restart", restart]
                run = subprocess.run(cmd, capture_output=True, text=True)
                return run.returncode, run.stdout

            def day(n):
                return f"{datetime.date.today() + datetime.timedelta(n):%Y%m%d}"

            self.write_feed(source, day(-9), day(60))
            first = content(source)
            self.assertIn("renewed: x", renew(touch)[1])
            self.assertTrue(os.path.exists(os.path.join(tmp, "graph-x")))
            self.assertEqual(renew("false"), (0, "unchanged: 1\n"), "the same file: no restart")

            self.write_feed(source, day(-9), day(90))
            code, report = renew("false")
            self.assertEqual(code, 1)
            self.assertIn("renewed: x", report)
            self.assertIn("restart failed: x: exit 1 of false", report)
            self.assertEqual(content(used), content(source))
            self.assertEqual(content(os.path.join(data, "previous/gtfs/x.zip")), first)

            code, report = renew("false")
            self.assertEqual(code, 1)
            self.assertNotIn("renewed", report)
            self.assertIn("restart failed: x", report, "repeated until it works")

            broken.append(content(used))
            for _ in range(2):
                code, report = renew(touch)
                self.assertEqual(code, 1)
                self.assertNotIn("renewed", report)
                self.assertIn("refused: x: its graph did not start", report)
                self.assertEqual(content(used), first)

            self.write_feed(source, day(-9), day(91))
            self.assertEqual(renew(touch)[0], 0)
            self.assertEqual(content(used), content(source))
            os.replace(os.path.join(data, "previous/gtfs/x.zip"), used)
            self.assertEqual(renew("false"), (0, "unchanged: 1\n"), "an old file put back by hand stays")

            self.write_feed(source, day(-9), day(30))
            code, report = renew(touch)
            self.assertEqual(code, 1)
            self.assertIn("refused: x", report)
            self.assertNotEqual(content(used), content(source))


if __name__ == "__main__":
    unittest.main()
