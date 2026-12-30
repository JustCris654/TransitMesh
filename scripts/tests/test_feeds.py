"""Tests for scripts/feeds.py catalog rules. Run: python3 -m unittest discover -s scripts/tests"""

import argparse
import datetime
import hashlib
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
from unittest import mock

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


def rule(routes, allowed):
    """A rule for bicycles."""
    return {"routes": routes, "allowed": allowed, "source_url": "https://x.example/bici"}


def run_feeds(tmp, one, *cmd):
    """Runs feeds.py on a catalog with one feed, whose texts are their own names."""
    texts = ("service", "feed_name", "licence_name", "licence_url", "attribution")
    catalog = os.path.join(tmp, "catalog.json")
    with open(catalog, "w", encoding="utf-8") as f:
        json.dump({"feeds": [{**{k: k for k in texts}, **one}]}, f)
    cmd = [sys.executable, os.path.join(SCRIPTS, "feeds.py"), "--catalog", catalog, "--data-dir", tmp, *cmd]
    return subprocess.run(cmd, capture_output=True, text=True)


def fetch(tmp, one):
    """The report of the download step."""
    report = os.path.join(tmp, "report.txt")
    run = run_feeds(tmp, one, "gtfs", "--report", report)
    if run.returncode != 0:
        raise RuntimeError(run.stderr)
    with open(report, encoding="utf-8") as f:
        return f.read()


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

    def test_rules_for_bicycles_are_checked(self):
        feeds.check_feed(feed("a", bicycles=[rule(["IC"], True)]))
        good = rule(["IC"], True)
        bad = [{**good, **change} for change in (
            {"routes": []}, {"routes": "IC"}, {"allowed": "yes"}, {"source_url": "http://x.example"}, {"mode": "rail"}
        )]
        del good["source_url"]
        for one in (*bad, good):
            with self.subTest(one), self.assertRaises(SystemExit):
                feeds.check_feed(feed("b", bicycles=[one]))
        with self.assertRaises(SystemExit):
            feeds.check_feed(feed("b", format="netex", bicycles=[rule(["IC"], True)]))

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
        for s in systems:
            feeds.check_feed(s)
            for key in ("name", "website", "operator", "area", "licence_name", "attribution", "notes"):
                self.assertTrue(s[key], f"{s['id']}: {key}")
            for key in ("url", "licence_url"):
                self.assertRegex(s[key], r"^https://[^@?]+$", s["id"])

    def test_venice_is_closed_to_bicycles_and_the_ways_to_it_are_open(self):
        with open(os.path.join(REPO, "feeds", "venice-no-bicycles.geojson"), encoding="utf-8") as f:
            rings = [a["geometry"]["coordinates"][0] for a in json.load(f)["features"]]

        def closed(x, y):
            return any(
                sum((ay > y) != (by > y) and x < ax + (y - ay) * (bx - ax) / (by - ay)
                    for (ax, ay), (bx, by) in zip(ring, ring[1:])) % 2
                for ring in rings)

        for name, lon, lat, expected in (
            ("San Marco", 12.3388, 45.4341, True),
            ("Giudecca", 12.328, 45.4265, True),
            ("Murano", 12.3535, 45.4575, True),
            ("Burano", 12.417, 45.4855, True),
            ("Piazzale Roma", 12.3185, 45.438, False),
            ("Santa Lucia station", 12.321, 45.441, False),
            ("Tronchetto", 12.305, 45.4415, False),
            ("Lido", 12.3685, 45.418, False),
            ("Sant'Erasmo", 12.4, 45.455, False),
        ):
            self.assertEqual(closed(lon, lat), expected, name)

    def check_catalog(self, rel, expected_count):
        with open(os.path.join(REPO, rel), encoding="utf-8") as f:
            cat = json.load(f)
        self.assertEqual(len(cat["feeds"]), expected_count, rel)
        self.assertLessEqual(set(cat.get("compose") or {}), {"file", "data_dir", "region", "project", "no_bicycles_file"}, rel)
        ids, ports, services, files = set(), set(), set(), set()
        for f in cat["feeds"]:
            feeds.check_feed(f)
            # The graphs pass these on to every client: nothing else has them.
            for key in ("licence_name", "attribution"):
                self.assertTrue(f[key], f"{f['id']}: {key}")
            self.assertRegex(f["licence_url"], r"^https?://", f["id"])
            self.assertFalse(f.keys() & {"terms", "terms_url"}, f["id"])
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
    def test_netex_feed_is_used_as_published(self):
        with tempfile.TemporaryDirectory() as tmp:
            source = os.path.join(tmp, "source.zip")
            with zipfile.ZipFile(source, "w") as z:
                z.write(os.path.join(REPO, "graph/tests/fixtures/tiny-netex/shared.xml"), "a/b.xml")
            report = fetch(tmp, feed("nx", format="netex", url=f"file://{source}"))
            self.assertIn("prepared: none (file used as published)", report)
            with open(source, "rb") as a, open(os.path.join(tmp, "gtfs/nx.zip"), "rb") as b:
                self.assertEqual(a.read(), b.read())

    def test_a_feed_can_be_an_xml_file_and_the_report_be_left_out(self):
        with tempfile.TemporaryDirectory() as tmp:
            source = os.path.join(REPO, "graph/tests/fixtures/tiny-netex/shared.xml")
            one = feed("nx", format="netex", url=f"file://{source}", file="data/nx.xml")
            run = run_feeds(tmp, one, "gtfs", "--force", "--only", "nx")
            self.assertEqual(run.returncode, 0, run.stderr)
            self.assertTrue(os.path.exists(os.path.join(tmp, "nx.xml")))

    def test_page_instead_of_netex_is_not_kept(self):
        with tempfile.TemporaryDirectory() as tmp:
            page = os.path.join(tmp, "page.html")
            with open(page, "w", encoding="utf-8") as f:
                f.write("<html>Not found</html>")
            with self.assertRaisesRegex(RuntimeError, "is not NeTEx"):
                fetch(tmp, feed("nx", format="netex", url=f"file://{page}"))
            self.assertFalse(os.path.exists(os.path.join(tmp, "gtfs/nx.zip")))


class RouteColourTest(unittest.TestCase):
    def test_credit_date_belongs_to_the_download_and_survives_clipping(self):
        with tempfile.TemporaryDirectory() as tmp:
            one = feed("x", clip={"source_file": "data/gtfs/full.zip", "to": "bbox", "bbox": [11, 44, 13, 46]},
                       data_gouv_resource="https://www.data.gouv.fr/api/1/datasets/x/resources/y/")
            os.mkdir(os.path.join(tmp, "gtfs"))
            raw = os.path.join(tmp, "gtfs/full.zip")
            used = os.path.join(tmp, "gtfs/x.zip")
            with zipfile.ZipFile(raw, "w") as z:
                for name, text in BicyclesTest.FILES.items():
                    z.writestr(name, text)
            with open(raw, "rb") as f:
                digest = hashlib.sha1(f.read(), usedforsecurity=False).hexdigest()
            resource = {"extras": {"analysis:checksum": digest}, "last_modified": "2026-12-30T06:45:26+00:00"}
            with mock.patch.object(feeds, "fetch_text", return_value=json.dumps(resource)):
                feeds.prepare_feed(one, tmp, {}, "")
            with zipfile.ZipFile(used) as z:
                self.assertEqual(feeds.read_csv(z, "transitmesh_credits.txt"),
                                 [{"route_colours_changed": "1", "source_updated": "2026-12-30"}])
            previous = feeds.sha256(used)
            resource["extras"]["analysis:checksum"] = "other"
            with mock.patch.object(feeds, "fetch_text", return_value=json.dumps(resource)):
                with self.assertRaisesRegex(feeds.FeedError, "does not match"):
                    feeds.prepare_feed(one, tmp, {}, "")
            self.assertEqual(feeds.sha256(used), previous)

    def test_one_colour_per_shade_regardless_of_spelling_or_order(self):
        source = ["000000", "  #6e6f70 ", "6E6F70", "000020", "222222", "FFA020",
                  "00135d", "FFFFFF", "F8F8FF", "invalid"]

        def prepare(colours):
            rows = [{"route_color": c, "route_text_color": "123456"} for c in colours]
            self.assertEqual(feeds.set_route_colours(rows, "a"), 5)
            self.assertEqual(feeds.set_route_colours(rows, "a"), 0)
            return rows

        rows = prepare(source)
        self.assertEqual(prepare(reversed(source)), rows[::-1])
        self.assertEqual(rows[1], rows[2])
        self.assertEqual(len({r["route_color"] for r in rows[:5]}), 4)
        for r in rows[:5]:
            self.assertIn(r["route_color"], feeds.ROUTE_COLOURS)
            self.assertEqual(r["route_text_color"], "FFFFFF")
        for raw, r in zip(source[5:], rows[5:]):
            self.assertEqual(r, {"route_color": raw, "route_text_color": "123456"})

    def test_missing_colours_share_one_background_without_displacing_existing_colours(self):
        explicit = [{"route_color": c} for c in ("000000", "808080", "2563EB")]
        routes = [dict(r) for r in explicit] + [{}, {"route_color": ""}, {"route_color": "  ", "route_text_color": "000000"}]
        feeds.set_route_colours(explicit, "a")
        self.assertEqual(feeds.set_route_colours(routes, "a"), 5)
        self.assertEqual(routes[:3], explicit)
        fallback = routes[3]["route_color"]
        self.assertIn(fallback, feeds.ROUTE_COLOURS)
        self.assertNotIn(fallback, {r["route_color"] for r in explicit})
        self.assertEqual(routes[3:], [{"route_color": fallback, "route_text_color": "FFFFFF"}] * 3)
        self.assertEqual(feeds.set_route_colours(routes, "a"), 0)

    def test_import_adds_both_colour_columns_when_absent(self):
        with tempfile.TemporaryDirectory() as tmp:
            source = os.path.join(tmp, "source.zip")
            with zipfile.ZipFile(source, "w") as z:
                z.writestr("stops.txt", "stop_id,stop_lat,stop_lon\na,45,12\n")
                z.writestr("routes.txt", "route_id,route_short_name\na,1\nb,2\n")
            fetch(tmp, feed("x", url=f"file://{source}"))
            with zipfile.ZipFile(os.path.join(tmp, "gtfs/x.zip")) as z:
                first, second = feeds.read_csv(z, "routes.txt")
            self.assertIn(first["route_color"], feeds.ROUTE_COLOURS)
            self.assertEqual(first["route_color"], second["route_color"])
            self.assertEqual(first["route_text_color"], "FFFFFF")
            self.assertEqual(second["route_text_color"], "FFFFFF")

    def test_distinct_readable_backgrounds_even_if_the_feed_uses_the_whole_palette(self):
        colours = [*feeds.ROUTE_COLOURS, *(f"{n:02X}" * 3 for n in range(50))]
        routes = [{"route_color": c} for c in colours]
        self.assertEqual(feeds.set_route_colours(routes, "a"), 50)
        self.assertEqual(len({r["route_color"] for r in routes}), len(routes))
        for route in routes:
            rgb = bytes.fromhex(route["route_color"])
            self.assertGreater(max(rgb) - min(rgb), 80)
            linear = [v / 12.92 if v <= 0.04045 else ((v + 0.055) / 1.055) ** 2.4 for v in (x / 255 for x in rgb)]
            luminance = sum(v * w for v, w in zip(linear, (0.2126, 0.7152, 0.0722)))
            self.assertGreaterEqual(1.05 / (luminance + 0.05), 4.5)

    def test_existing_download_without_text_colour_or_bicycle_rules(self):
        with tempfile.TemporaryDirectory() as tmp:
            os.mkdir(os.path.join(tmp, "gtfs"))
            path = os.path.join(tmp, "gtfs/x.zip")
            with zipfile.ZipFile(path, "w") as z:
                z.writestr("stops.txt", "stop_id,stop_lat,stop_lon\na,45,12\n")
                z.writestr("routes.txt", '\ufeffroute_id,route_color\n"1,2",EE2200\n3,000000\n4,000000\n')
            original = feeds.sha256(path)
            one = feed("x", url="file:///absent")
            self.assertIn("updated colours on 2 of 3 routes", fetch(tmp, one))
            self.assertEqual(feeds.sha256(feeds.beside(path)), original)
            with zipfile.ZipFile(path) as z:
                first, second, third = feeds.read_csv(z, "routes.txt")
            self.assertEqual(first, {"route_id": "1,2", "route_color": "EE2200", "route_text_color": ""})
            self.assertEqual(second["route_text_color"], "FFFFFF")
            self.assertEqual(second["route_color"], third["route_color"])
            self.assertNotEqual(second["route_color"], "000000")
            prepared = feeds.sha256(path)
            fetch(tmp, one)
            self.assertEqual(feeds.sha256(path), prepared)


class BicyclesTest(unittest.TestCase):
    FILES = {
        "stops.txt": "stop_id,stop_lat,stop_lon\na,45,12\nb,45.1,12\n",
        "routes.txt": "route_id,route_short_name,route_color\nr1,1,808080\nr2,IC,000000\nr3,X,\nr4,Y,\n",
        # A byte order mark, a comma in a name and an answer of the publisher.
        "trips.txt": "\ufeffroute_id,service_id,trip_id,bikes_allowed,trip_headsign\n"
        'r1,s,1,,"A, B"\nr2,s,2,,C\nr3,s,3,1,D\nr4,s,4,1,E\n',
        "stop_times.txt": "trip_id,stop_id,stop_sequence\n"
        + "".join(f"{trip},a,1\n{trip},b,2\n" for trip in range(1, 5)),
    }
    RULES = [rule(["r1", "IC", "gone"], True), rule(["X"], False)]

    def check(self, **clip):
        with tempfile.TemporaryDirectory() as tmp:
            source, used = os.path.join(tmp, "source.zip"), os.path.join(tmp, "gtfs/x.zip")

            def publish(headsign):
                with zipfile.ZipFile(source, "w") as z:
                    for name, text in self.FILES.items():
                        z.writestr(name, text.replace(",E", headsign))
                with open(source, "rb") as f:
                    return f.read()

            def bicycles(**kw):
                report = fetch(tmp, feed("x", url=f"file://{source}", **kw, **clip))
                with zipfile.ZipFile(used) as z:
                    trips = feeds.read_csv(z, "trips.txt")
                    routes = feeds.read_csv(z, "routes.txt")
                    self.assertIn(routes[0]["route_color"], feeds.ROUTE_COLOURS)
                    self.assertNotEqual(routes[0]["route_color"], routes[1]["route_color"])
                    self.assertEqual(set(z.namelist()), set(self.FILES) | {"transitmesh_credits.txt"})
                self.assertEqual([t["trip_headsign"] for t in trips], ["A, B", "C", "D", "E"])
                return [t["bikes_allowed"] for t in trips], report

            original = publish(",E")
            self.assertEqual(bicycles()[0], ["", "", "1", "1"])
            publish(",another edition")  # and nobody asked for it
            found, report = bicycles(bicycles=self.RULES)
            self.assertEqual(found, ["1", "1", "2", "1"])
            self.assertIn("bicycles on 3 of 4 trips (published: 2), no route gone", report)
            published = "x_full.zip" if clip else "x_published.zip"
            with open(os.path.join(tmp, "gtfs", published), "rb") as f:
                self.assertEqual(f.read(), original)
            self.assertEqual(bicycles(bicycles=[rule(["IC"], True)])[0], ["", "1", "1", "1"], "other rules")
            self.assertEqual(bicycles()[0], ["", "", "1", "1"], "no rules any more")

    def test_the_id_and_name_of_a_route_cannot_disagree_about_bicycles(self):
        with tempfile.TemporaryDirectory() as tmp:
            source, used = os.path.join(tmp, "source.zip"), os.path.join(tmp, "used.zip")
            with zipfile.ZipFile(source, "w") as z:
                for name, text in self.FILES.items():
                    z.writestr(name, text)
            rules = [rule(["r2"], False), rule(["IC"], True)]
            with self.assertRaisesRegex(feeds.FeedError, "r2"):
                feeds.update_gtfs(source, used, feed("x", bicycles=rules))
            self.assertFalse(os.path.exists(used))

    def test_rules_go_into_the_file_in_use(self):
        self.check()

    def test_rules_go_into_a_clipped_file(self):
        self.check(clip={"source_file": "data/gtfs/x_full.zip", "to": "bbox", "bbox": [11, 44, 13, 46]})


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
        holidays = edition("20261201", "20270201", trips=60)
        holidays.trips["20261223"] = 100
        stray = edition("20270118", "20270601")
        stray.trips["20261223"] = 5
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
            ("fewer in the holidays", old, holidays, "renewed", "100 -> 100"),
            ("a few trips before today", old, stray, "waiting", "starts on 2027-01-18"),
            ("lost trips", old, edition("20270107", "20270601", trips=60), "refused", "100 -> 60"),
        ]
        for name, current, new, verdict, reason in cases:
            with self.subTest(name):
                result = feeds.decide(current, new, self.TODAY)
                self.assertEqual(result[0], verdict, result)
                self.assertIn(reason, result[1])

    def write_feed(self, path, first, last, last_trip_day=None, colour="2563EB"):
        """A GTFS with 40 trips a day and one more on last_trip_day, by default the last."""
        with zipfile.ZipFile(path, "w") as z:
            z.writestr("stops.txt", "stop_id,stop_lat,stop_lon\na,45,12\n")
            z.writestr("routes.txt", f"route_id,route_color\nr,{colour}\n")
            trips = "".join(f"{n},all,r\n" for n in range(40)) + "x,one,r\n"
            z.writestr("trips.txt", "trip_id,service_id,route_id\n" + trips)
            days = ",".join(feeds.WEEKDAYS)
            z.writestr(
                "calendar.txt",
                f"service_id,start_date,end_date,{days}\nall,{first},{last},1,1,1,1,1,1,1\n",
            )
            z.writestr("calendar_dates.txt", f"service_id,date,exception_type\none,{last_trip_day or last},1\n")

    def test_the_check_loads_the_file_of_the_feed(self):
        with tempfile.TemporaryDirectory() as tmp:
            graph, loaded = os.path.join(tmp, "graph"), os.path.join(tmp, "loaded")
            with open(graph, "w", encoding="utf-8") as f:
                f.write(f'#!/bin/sh\nprintf %s "$TM_FEED_PATH" >"{loaded}"\n')
            os.chmod(graph, 0o755)
            one = feed("x", **{k: k for k in ("feed_name", "licence_name", "licence_url", "attribution")})
            used = feeds.data_path(tmp, one["file"])
            os.makedirs(os.path.dirname(used))
            open(used, "w").close()
            with mock.patch.dict(os.environ, TM_FEED_PATH="other.zip"):
                feeds.smoke_feed(one, argparse.Namespace(port=9301, binary=graph, timeout=5), tmp)
            with open(loaded, encoding="utf-8") as f:
                self.assertEqual(f.read(), used)

    def test_renew_compares_the_trips_that_the_graph_can_use(self):
        def answer(url):
            if "/health" in url:
                return {"status": "ok"}
            if "/calendar" in url:
                return {"days": [{"date": "2026-12-24", "trip_count": 3}]}
            return {"feed_id": "x", "licence": {"name": "licence_name"}, "counts": {"stops": 1},
                    "valid_from": "2026-12-24", "valid_to": "2026-12-24"}

        with tempfile.TemporaryDirectory() as tmp, mock.patch.object(feeds, "http_json", answer):
            args = argparse.Namespace(port=23073, binary=sys.executable, timeout=5)
            one = feed("x", **{k: k for k in ("feed_name", "licence_name", "licence_url", "attribution")})
            os.mkdir(os.path.join(tmp, "gtfs"))
            self.write_feed(os.path.join(tmp, "gtfs/x.zip"), self.TODAY, self.TODAY)
            with mock.patch.object(feeds.subprocess, "Popen") as process:
                process.return_value.poll.return_value = None
                process.return_value.communicate.return_value = ("", "")
                for fmt in ("gtfs", "netex"):
                    new = feeds.edition(dict(one, format=fmt), tmp, args)
                    self.assertEqual(new.trips, {self.TODAY: 3})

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
            with zipfile.ZipFile(source, "w") as z:
                z.writestr("stops.txt", b"stop_id,stop_lat,stop_lon\n\xff,45,12\n")
            self.assertEqual(renew("20261230"), ["failed", "refused", "renewed"])
            self.assertFalse(os.path.exists(os.path.join(data, "next/gtfs/x.zip.part")))
            used = os.path.join(data, "gtfs/x.zip")
            self.assertEqual(content(used), good)
            with open(source, "wb") as f:
                f.write(later)
            self.assertEqual(renew("20261231"), ["waiting"])
            self.assertEqual(renew("20270116"), ["renewed"])
            self.assertEqual(content(used), later)

    def test_renew_recolours_an_existing_download_once_and_keeps_the_colour_next_edition(self):
        with tempfile.TemporaryDirectory() as data:
            os.makedirs(os.path.join(data, "gtfs"))
            os.mkdir(os.path.join(data, "next"))
            source, used = os.path.join(data, "source.zip"), os.path.join(data, "gtfs/x.zip")
            one = feed("x", url=f"file://{source}")
            args = argparse.Namespace(data_dir=data, binary="none", restart=None)
            states = {os.path.join(data, name): {"outputs": {}} for name in ("", "next", "waiting")}
            self.write_feed(used, "20261201", "20270110", colour="")
            original = feeds.sha256(used)
            states[os.path.join(data, "")]["outputs"]["gtfs/x.zip"] = {"sha256": original}

            def renew():
                verdicts = [v for v, _ in feeds.renew_feed(one, args, states, "", self.TODAY)]
                with zipfile.ZipFile(used) as z:
                    return verdicts, feeds.read_csv(z, "routes.txt")[0]["route_color"]

            with mock.patch.object(feeds, "curl", return_value=None):
                verdicts, colour = renew()
                self.assertEqual(verdicts, ["renewed"])
                self.assertIn(colour, feeds.ROUTE_COLOURS)
                self.assertEqual(feeds.sha256(feeds.beside(used)), original)
                self.assertEqual(renew(), ([], colour))
            self.write_feed(source, "20261201", "20270201", colour="")
            self.assertEqual(renew(), (["renewed"], colour))

    def test_other_rules_for_bicycles_prepare_the_edition_in_use_again(self):
        with tempfile.TemporaryDirectory() as data:
            source, used = os.path.join(data, "source.zip"), os.path.join(data, "gtfs/x.zip")
            args = argparse.Namespace(data_dir=data, binary="none", restart="true")
            states = {os.path.join(data, name): {"outputs": {}} for name in ("", "next", "waiting")}
            os.makedirs(os.path.join(data, "next"))

            def renew(*rules):
                states[os.path.join(data, "")]["restart"] = []
                one = feed("x", url=f"file://{source}", bicycles=list(rules))
                verdicts = [verdict for verdict, _ in feeds.renew_feed(one, args, states, "", "20261224")]
                with zipfile.ZipFile(used) as z:
                    allowed = {t.get("bikes_allowed") for t in feeds.read_csv(z, "trips.txt")}
                return verdicts, allowed, states[os.path.join(data, "")]["restart"]

            self.write_feed(source, "20261201", "20270110")
            self.assertEqual(renew(), (["renewed"], {None}, ["x"]))
            self.assertEqual(renew(rule(["r"], True)), (["renewed"], {"1"}, ["x"]))
            self.assertEqual(renew(rule(["r"], True)), ([], {"1"}, []), "nothing changed")
            with open(used, "rb") as f:
                old = f.read()
            self.write_feed(source, "20261201", "20261202")
            for verdicts in (["refused", "renewed"], ["refused"]):
                pending = ["x"] if "renewed" in verdicts else []
                self.assertEqual(renew(rule(["r", "gone"], False)), (verdicts, {"2"}, pending))
            self.assertEqual(renew(), (["refused", "renewed"], {None}, ["x"]))
            self.assertTrue(os.path.exists(os.path.join(data, "gtfs/x_published.zip")))
            self.assertEqual(renew(rule(["r"], False)), (["refused", "renewed"], {"2"}, ["x"]))
            with open(used, "wb") as f:
                f.write(old)
            self.assertEqual(renew(rule(["r", "gone"], False)), (["refused"], {"1"}, []), "put back by hand")

    def test_the_new_file_takes_the_place_of_the_old_one(self):
        with tempfile.TemporaryDirectory() as data:
            source = os.path.join(data, "source.zip")
            used, touch = os.path.join(data, "gtfs/x.zip"), f"touch {data}/{{service}}"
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
            one = feed("x", url=f"file://{source}", service="graph-x", port=graph.server_port)

            def renew(restart):
                run = run_feeds(data, one, "renew", "--binary", "none", "--timeout", "3", "--restart", restart)
                return run.returncode, run.stdout

            def day(n):
                return f"{datetime.date.today() + datetime.timedelta(n):%Y%m%d}"

            self.write_feed(source, day(-9), day(60))
            first = content(source)
            self.assertIn("renewed: x", renew(touch)[1])
            self.assertTrue(os.path.exists(os.path.join(data, "graph-x")))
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
