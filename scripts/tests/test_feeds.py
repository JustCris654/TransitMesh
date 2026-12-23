"""Tests for scripts/feeds.py catalog rules. Run: python3 -m unittest discover -s scripts/tests"""

import importlib.util
import json
import os
import unittest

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
        self.assertLessEqual(set(cat.get("compose") or {}), {"file", "data_dir", "region", "project"}, rel)
        ids, ports, services, files = set(), set(), set(), set()
        for f in cat["feeds"]:
            feeds.check_feed(f)
            self.assertEqual(f.get("usage"), "open", f["id"])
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


if __name__ == "__main__":
    unittest.main()
