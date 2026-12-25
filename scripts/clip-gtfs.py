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
  the shape still works near the edge. Stops at the wrong place of a shape go
  back to theirs (see shape_order_fix).
- Every other file (agency, feed_info, attributions, levels...) is copied.

Standard library only. Prints a one-line summary on stdout.
"""

import csv
import math
import re
import io
import sys
import zipfile
from collections import defaultdict

SHAPE_PAD_DEG = 0.05
# The order of a shape is wrong when another makes its line this much shorter.
MIN_SHAPE_GAIN_KM = 1.0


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


def fill_times(z, calls, kept, boarding):
    """Interpolate before losing a time or a stop outside the clip. As in the
    graph, use distance when the whole trip has it, else the order of calls."""
    def timed(row):
        return row.get("departure_time") or row.get("arrival_time")

    def seconds(text):
        h, m, s = map(int, text.split(":"))
        if not (0 <= h <= 999 and 0 <= m < 60 and 0 <= s < 60):
            raise ValueError(text)
        return h * 3600 + m * 60 + s

    whole = {t: list(calls[t]) for t in kept if any(not timed(r) for r in calls[t])}
    if not whole:
        return

    def add_outside(row):
        if row["trip_id"] in whole and row["stop_id"] not in boarding:
            whole[row["trip_id"]].append(row)

    read(z, "stop_times.txt", add_outside)
    for trip, rows in whole.items():
        if len(rows) == len(calls[trip]):
            continue
        try:
            rows.sort(key=lambda r: int(r["stop_sequence"]))
        except (TypeError, ValueError):
            continue
        try:
            dist = [float(r["shape_dist_traveled"]) for r in rows]
            if not all(map(math.isfinite, dist)):
                dist = None
        except (KeyError, TypeError, ValueError):
            dist = None
        anchors = [i for i, r in enumerate(rows) if timed(r)]
        for a, b in zip(anchors, anchors[1:]):
            if b == a + 1:
                continue
            try:
                start = seconds(timed(rows[a]))
                end = seconds(rows[b].get("arrival_time") or timed(rows[b]))
            except ValueError:
                continue
            if end < start:
                continue
            for i in range(a + 1, b):
                share = (i - a) / (b - a)
                if dist and dist[b] > dist[a]:
                    share = (dist[i] - dist[a]) / (dist[b] - dist[a])
                time = start + math.floor((end - start) * min(1, max(0, share)) + 0.5)
                h, rest = divmod(time, 3600)
                rows[i]["arrival_time"] = rows[i]["departure_time"] = f"{h:02}:{rest // 60:02}:{rest % 60:02}"


def short_name_fix(route):
    """Trenitalia's NeTEx conversion names lines "0083_RV", "0083_REG": keep the
    category after the operator-code prefix so riders see "RV", "REG", "FR"."""
    m = re.fullmatch(r"\d{4}_(\w+)", route.get("route_short_name", ""))
    if m:
        route["route_short_name"] = m.group(1)
    return route


def point(row, prefix):
    return float(row[prefix + "_lon"]), float(row[prefix + "_lat"])


def km(a, b):
    return math.hypot((a[0] - b[0]) * 111.32 * math.cos(math.radians(a[1])), (a[1] - b[1]) * 110.54)


def line_km(rows):
    line = [point(r, "shape_pt") for r in rows]
    return sum(map(km, line, line[1:]))


def shape_order_fix(rows, stops):
    """Trenitalia publishes many lines with a station some points too early: they go
    to the station, back, and there again. `rows` are those of a
    shape, `stops` the places (lon, lat) where a trip calls. Puts each stop where it
    makes the line least longer, after the stop before it. None when the line gets no
    shorter, or when it does not go from the first stop to the last by way of all."""
    ends = [point(r, "shape_pt") for r in (rows[0], rows[-1])]
    if ends != [stops[0], stops[-1]] or any(r.get("shape_dist_traveled") for r in rows):
        return None
    left = list(rows)
    calls = []
    for stop in stops[1:-1]:
        call = next((r for r in left[1:-1] if point(r, "shape_pt") == stop), None)
        if call is None:
            return None
        left.remove(call)
        calls.append(call)
    # Stops can only make it longer: this ends most shapes early.
    longest = line_km(rows) - MIN_SHAPE_GAIN_KM
    if line_km(left) > longest:
        return None
    at = 0
    for call, stop in zip(calls, stops[1:-1]):
        way = [point(r, "shape_pt") for r in left]
        detour = [km(a, stop) + km(stop, b) - km(a, b) for a, b in zip(way, way[1:])]
        at = min(range(at, len(detour)), key=detour.__getitem__) + 1
        left.insert(at, call)
    if line_km(left) > longest:
        return None
    return [{**r, "shape_pt_sequence": old["shape_pt_sequence"]} for r, old in zip(left, rows)]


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
    if len(argv) != 3 or argv[2].startswith("--"):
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
        if {"arrival_time", "departure_time"}.issubset(st_fields):
            fill_times(z, calls, kept_trips, boarding)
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
            # With the stops outside the area: they are points of the shape too.
            place = {s["stop_id"]: point(s, "stop") for s in stops if s["stop_lon"]}
            shape_of = {t["trip_id"]: t["shape_id"] for t in trips if t.get("shape_id")}
            whole = defaultdict(list)
            read(
                z,
                "stop_times.txt",
                lambda r: r["trip_id"] in shape_of
                and whole[r["trip_id"]].append((int(r["stop_sequence"]), r["stop_id"])),
            )
            ways = defaultdict(set)
            for trip, rows in whole.items():
                ways[shape_of[trip]].add(tuple(place.get(stop) for _, stop in sorted(rows)))
            by_shape = defaultdict(list)
            for r in shapes:
                if r["shape_id"] in shapes_used:
                    by_shape[r["shape_id"]].append(r)
            kept = []
            for shape, rows in by_shape.items():
                rows.sort(key=lambda r: int(r["shape_pt_sequence"]))
                fixes = (shape_order_fix(rows, way) for way in sorted(ways[shape], key=len, reverse=True))
                rows = next(filter(None, fixes), rows)
                kept += [r for r in rows if inside(shape_bbox, *point(r, "shape_pt"))]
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
