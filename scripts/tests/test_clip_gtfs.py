"""Tests for scripts/clip-gtfs.py. Run: python3 -m unittest discover -s scripts/tests"""

import csv
import importlib.util
import io
import os
import subprocess
import sys
import tempfile
import unittest
import zipfile

SCRIPTS = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
CLIP = os.path.join(SCRIPTS, "clip-gtfs.py")

spec = importlib.util.spec_from_file_location("clip_gtfs", CLIP)
clip = importlib.util.module_from_spec(spec)
spec.loader.exec_module(clip)

# A 10x10 square with a 2x2 hole in the middle.
POLY = """test
1
   0.0 0.0
   10.0 0.0
   10.0 10.0
   0.0 10.0
   0.0 0.0
END
!hole
   4.0 4.0
   6.0 4.0
   6.0 6.0
   4.0 6.0
END
END
"""


def gtfs(path, missing=False):
    """Four stops on one trip: A (1,1), H in the hole (5,5), B (9,9), and
    T (11,1) outside the polygon but inside the bbox 0,0,12,12."""
    files = {
        "agency.txt": [["agency_id", "agency_name"], ["a", "A"]],
        "stops.txt": [
            ["stop_id", "stop_name", "stop_lat", "stop_lon", "location_type"],
            ["A", "A", "1", "1", ""],
            ["H", "H", "5", "5", "0"],
            ["B", "B", "9", "9", ""],
            ["T", "T", "1", "11", ""],
        ],
        "routes.txt": [["route_id", "route_short_name", "route_type"], ["r", "1", "3"]],
        "trips.txt": [["route_id", "service_id", "trip_id"], ["r", "s", "t"]],
        "stop_times.txt": [
            ["trip_id", "arrival_time", "departure_time", "stop_id", "stop_sequence"],
            ["t", "08:00:00", "08:00:00", "A", "1"],
            ["t", "08:10:00", "08:10:00", "H", "2"],
            ["t", "08:20:00", "08:20:00", "B", "3"],
            ["t", "08:30:00", "08:30:00", "T", "4"],
        ],
        "calendar_dates.txt": [["service_id", "date", "exception_type"], ["s", "20260101", "1"]],
    }
    if missing:
        times = files["stop_times.txt"]
        times[2][1:3] = ["", ""]
        for row, dist in zip(times, ["shape_dist_traveled", "0", "1", "4", "5"]):
            row.append(dist)
    with zipfile.ZipFile(path, "w") as z:
        for name, rows in files.items():
            buf = io.StringIO()
            csv.writer(buf, lineterminator="\n").writerows(rows)
            z.writestr(name, buf.getvalue())


def stop_ids(path):
    with zipfile.ZipFile(path) as z:
        rows = csv.DictReader(io.TextIOWrapper(z.open("stop_times.txt"), "utf-8"))
        return [r["stop_id"] for r in rows]


class PolygonTest(unittest.TestCase):
    def test_parse_and_contains(self):
        poly = clip.parse_poly(POLY)
        self.assertEqual(poly.bbox, [0.0, 0.0, 10.0, 10.0])
        self.assertTrue(poly.contains(1, 1))
        self.assertFalse(poly.contains(5, 5))  # hole
        self.assertFalse(poly.contains(11, 1))
        self.assertFalse(poly.contains(-0.1, 5))

    def test_scientific_notation_and_errors(self):
        poly = clip.parse_poly("x\n1\n 0.0E+00 0.0E+00\n 1.0E+01 0\n 0 1.0E+01\nEND\nEND\n")
        self.assertTrue(poly.contains(1, 1))
        self.assertFalse(poly.contains(9, 9))
        with self.assertRaises(ValueError):
            clip.parse_poly("x\n1\n0 0\n1 1\nEND\nEND\n")  # 2 points
        with self.assertRaises(ValueError):
            clip.parse_poly("x\n!h\n0 0\n1 0\n0 1\nEND\nEND\n")  # only a hole
        with self.assertRaises(ValueError):
            clip.parse_poly("x\n1\n0 0\n1 0\n0 1\nEND\n")  # no final END


class ClipTest(unittest.TestCase):
    def run_clip(self, *args):
        with tempfile.TemporaryDirectory() as tmp:
            src, dst = os.path.join(tmp, "in.zip"), os.path.join(tmp, "out.zip")
            gtfs(src)
            args = [a.replace("POLYFILE", os.path.join(tmp, "a.poly")) for a in args]
            with open(os.path.join(tmp, "a.poly"), "w") as f:
                f.write(POLY)
            out = subprocess.run(
                [sys.executable, "-I", CLIP, src, dst, *args],
                check=True,
                capture_output=True,
                text=True,
            ).stdout
            return out, stop_ids(dst)

    def test_bbox_cli_unchanged(self):
        out, ids = self.run_clip("0,0,12,12")
        self.assertEqual(ids, ["A", "H", "B", "T"])
        self.assertIn("4 boarding stops inside", out)
        self.assertEqual(self.run_clip("-1,0,12,12")[1], ids)

    def test_a_missing_time_at_the_edge_uses_the_stop_outside(self):
        with tempfile.TemporaryDirectory() as tmp:
            src, dst = os.path.join(tmp, "in.zip"), os.path.join(tmp, "out.zip")
            gtfs(src, missing=True)
            subprocess.run([sys.executable, "-I", CLIP, src, dst, "4,4,10,10"], check=True)
            with zipfile.ZipFile(dst) as z:
                _, rows = clip.read(z, "stop_times.txt")
            self.assertEqual([r["stop_id"] for r in rows], ["H", "B"])
            self.assertEqual(rows[0]["departure_time"], "08:05:00")

    def test_poly_drops_stops_outside_and_in_holes(self):
        for args in (["--poly", "POLYFILE"], ["--poly=POLYFILE"]):
            out, ids = self.run_clip(*args)
            self.assertEqual(ids, ["A", "B"])
            self.assertIn("2 boarding stops inside", out)

    def test_stops_go_back_to_their_place_in_the_shape(self):
        def line(*places):
            return [
                {"shape_pt_lon": str(lon), "shape_pt_lat": str(lat), "shape_pt_sequence": str(i)}
                for i, (lon, lat) in enumerate(places)
            ]

        a, b, c, d = (0, 0), (1, 0), (2, 0), (3, 0)
        ab, bc, cd = (0.5, 0.1), (1.5, 0.1), (2.5, 0.1)
        right = line(a, ab, b, bc, c, cd, d)
        early = line(a, b, ab, c, bc, cd, d)
        self.assertEqual(clip.shape_order_fix(early, [a, b, c, d]), right)
        self.assertIsNone(clip.shape_order_fix(right, [a, b, c, d]))
        # Who does not call at a point of the line says nothing about it.
        self.assertIsNone(clip.shape_order_fix(early, [a, (1, 1), d]))


if __name__ == "__main__":
    unittest.main()
