"""Tests for scripts/feeds.py catalog rules. Run: python3 -m unittest discover -s scripts/tests"""

import importlib.util
import json
import os
import subprocess
import sys
import tempfile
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


if __name__ == "__main__":
    unittest.main()
