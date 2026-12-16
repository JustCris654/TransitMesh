#!/usr/bin/env python3
"""Clips a GTFS zip to a bbox or a polygon, for turning a national feed into a
regional one.

Usage: clip-gtfs.py IN.zip OUT.zip MIN_LON,MIN_LAT,MAX_LON,MAX_LAT
       clip-gtfs.py IN.zip OUT.zip --poly AREA.poly

AREA.poly is an Osmosis/Geofabrik polygon file (rings of "lon lat" lines, a
ring whose name starts with "!" is a hole). A point is inside when it is in an
outer ring and in none of the holes.

- stops.txt: boarding stops (location_type empty/0) inside the area, plus the
  parent stations they reference; everything else is dropped.
- stop_times.txt: only rows at kept boarding stops. A trip that leaves and
  re-enters the area keeps all its inside calls (the gap becomes one hop).
- trips.txt: trips with at least 2 remaining calls; the others are dropped
  with their stop times.
- routes, calendar, calendar_dates, shapes: only what kept trips reference.
  Shape points are cut to the area's bbox padded by 0.05 deg so stop projection on
  the shape still works near the edge.
- Every other file (agency, feed_info, attributions, levels...) is copied.

Standard library only. Prints a one-line summary on stdout.
"""

import csv
import re
import io
import sys
import zipfile

SHAPE_PAD_DEG = 0.05


def read(z, name, keep=None):
    """Header and rows of a file. With keep, only the rows it accepts, read one
    at a time, so a multi-GB stop_times.txt (the Swiss national feed) never
    sits in memory whole."""
    if name not in z.namelist():
        return None, []
    with z.open(name) as raw:
        reader = csv.DictReader(io.TextIOWrapper(raw, "utf-8-sig", newline=""))
        return reader.fieldnames, [r for r in reader if keep is None or keep(r)]


def write(out, name, fields, rows):
    buf = io.StringIO()
    writer = csv.DictWriter(buf, fieldnames=fields, lineterminator="\n")
    writer.writeheader()
    writer.writerows(rows)
    out.writestr(name, buf.getvalue())


def short_name_fix(route):
    """Trenitalia's NeTEx conversion names lines "0083_RV", "0083_REG": keep the
    category after the operator-code prefix so riders see "RV", "REG", "FR"."""
    m = re.fullmatch(r"\d{4}_(\w+)", route.get("route_short_name", ""))
    if m:
        route["route_short_name"] = m.group(1)
    return route


def inside(bbox, lon, lat):
    return bbox[0] <= lon <= bbox[2] and bbox[1] <= lat <= bbox[3]


def ring_contains(ring, lon, lat):
    """Even-odd ray casting; ring is a list of (lon, lat), closed or not."""
    hit = False
    j = len(ring) - 1
    for i in range(len(ring)):
        xi, yi = ring[i]
        xj, yj = ring[j]
        if (yi > lat) != (yj > lat) and lon < (xj - xi) * (lat - yi) / (yj - yi) + xi:
            hit = not hit
        j = i
    return hit


def ring_bbox(ring):
    lons = [p[0] for p in ring]
    lats = [p[1] for p in ring]
    return [min(lons), min(lats), max(lons), max(lats)]


class Polygon:
    """Outer rings and holes of an Osmosis .poly file."""

    def __init__(self, outers, holes):
        if not outers:
            raise ValueError("polygon has no outer ring")
        self.outers = [(ring_bbox(r), r) for r in outers]
        self.holes = [(ring_bbox(r), r) for r in holes]
        boxes = [b for b, _ in self.outers]
        self.bbox = [
            min(b[0] for b in boxes),
            min(b[1] for b in boxes),
            max(b[2] for b in boxes),
            max(b[3] for b in boxes),
        ]

    def contains(self, lon, lat):
        def any_ring(rings):
            return any(inside(b, lon, lat) and ring_contains(r, lon, lat) for b, r in rings)

        return any_ring(self.outers) and not any_ring(self.holes)


def parse_poly(text):
    """Parses the Osmosis polygon format: a name line, then rings (a name line,
    "lon lat" lines, "END"), then a final "END"."""
    lines = [l.strip() for l in text.splitlines()]
    lines = [l for l in lines if l]
    if not lines:
        raise ValueError("empty polygon file")
    outers, holes = [], []
    i = 1
    while i < len(lines):
        name = lines[i]
        if name == "END":
            return Polygon(outers, holes)
        ring = []
        i += 1
        while i < len(lines) and lines[i] != "END":
            parts = lines[i].split()
            if len(parts) < 2:
                raise ValueError(f"bad polygon line {lines[i]!r}")
            ring.append((float(parts[0]), float(parts[1])))
            i += 1
        if i == len(lines):
            raise ValueError(f"ring {name!r} has no END")
        if len(ring) < 3:
            raise ValueError(f"ring {name!r} has fewer than 3 points")
        (holes if name.startswith("!") else outers).append(ring)
        i += 1
    raise ValueError("polygon file has no final END")


class Bbox:
    def __init__(self, bbox):
        self.bbox = bbox

    def contains(self, lon, lat):
        return inside(self.bbox, lon, lat)


def parse_args(argv):
    """Returns (src, dst, area, label) for `IN OUT BBOX` or `IN OUT --poly FILE`."""
    if len(argv) == 4 and argv[2] == "--poly":
        src, dst, _, poly = argv
        with open(poly, encoding="utf-8") as f:
            return src, dst, parse_poly(f.read()), f"polygon {poly}"
    if len(argv) == 3 and argv[2].startswith("--poly="):
        src, dst, flag = argv
        poly = flag.split("=", 1)[1]
        with open(poly, encoding="utf-8") as f:
            return src, dst, parse_poly(f.read()), f"polygon {poly}"
    if len(argv) != 3 or argv[2].startswith("-"):
        sys.exit(__doc__)
    src, dst, raw_bbox = argv
    bbox = [float(v) for v in raw_bbox.split(",")]
    if len(bbox) != 4:
        sys.exit("bbox needs 4 values")
    return src, dst, Bbox(bbox), raw_bbox


def main():
    src, dst, area, label = parse_args(sys.argv[1:])
    bbox = area.bbox
    shape_bbox = [
        bbox[0] - SHAPE_PAD_DEG,
        bbox[1] - SHAPE_PAD_DEG,
        bbox[2] + SHAPE_PAD_DEG,
        bbox[3] + SHAPE_PAD_DEG,
    ]

    with zipfile.ZipFile(src) as z, zipfile.ZipFile(
        dst + ".part", "w", zipfile.ZIP_DEFLATED
    ) as out:
        stop_fields, stops = read(z, "stops.txt")
        boarding = set()
        for s in stops:
            if s.get("location_type", "") in ("", "0"):
                try:
                    lon, lat = float(s["stop_lon"]), float(s["stop_lat"])
                except ValueError:
                    continue
                if area.contains(lon, lat):
                    boarding.add(s["stop_id"])

        st_fields, stop_times = read(z, "stop_times.txt", lambda r: r["stop_id"] in boarding)
        calls = {}
        for row in stop_times:
            calls.setdefault(row["trip_id"], []).append(row)
        del stop_times
        kept_trips = {t for t, rows in calls.items() if len(rows) >= 2}

        trip_fields, trips = read(z, "trips.txt", lambda t: t["trip_id"] in kept_trips)
        routes_used = {t["route_id"] for t in trips}
        services_used = {t["service_id"] for t in trips}
        shapes_used = {t.get("shape_id", "") for t in trips} - {""}

        used_stops = {r["stop_id"] for t in kept_trips for r in calls[t]}
        parents = {
            s.get("parent_station", "")
            for s in stops
            if s["stop_id"] in used_stops
        } - {""}
        kept_stops = [
            s for s in stops if s["stop_id"] in used_stops or s["stop_id"] in parents
        ]
        write(out, "stops.txt", stop_fields, kept_stops)
        write(out, "trips.txt", trip_fields, trips)
        write(
            out,
            "stop_times.txt",
            st_fields,
            [r for t in trips for r in calls[t["trip_id"]]],
        )

        route_fields, routes = read(z, "routes.txt")
        write(
            out,
            "routes.txt",
            route_fields,
            [short_name_fix(r) for r in routes if r["route_id"] in routes_used],
        )
        for name in ("calendar.txt", "calendar_dates.txt"):
            fields, rows = read(z, name, lambda r: r["service_id"] in services_used)
            if fields is not None:
                write(out, name, fields, rows)
        shape_fields, shapes = read(z, "shapes.txt")
        if shape_fields is not None:
            kept = [
                r
                for r in shapes
                if r["shape_id"] in shapes_used
                and inside(shape_bbox, float(r["shape_pt_lon"]), float(r["shape_pt_lat"]))
            ]
            write(out, "shapes.txt", shape_fields, kept)

        handled = {
            "stops.txt",
            "stop_times.txt",
            "trips.txt",
            "routes.txt",
            "calendar.txt",
            "calendar_dates.txt",
            "shapes.txt",
        }
        for name in z.namelist():
            if name not in handled:
                out.writestr(name, z.read(name))

    import os

    os.replace(dst + ".part", dst)
    print(
        f"clipped {src} to {label}: {len(boarding)} boarding stops inside, "
        f"{len(used_stops)} served, {len(trips)} trips, {len(routes_used)} routes, "
        f"{len(services_used)} services"
    )


if __name__ == "__main__":
    main()
