#!/usr/bin/env python3
"""Catalog-driven feed fetch, clip, report, smoke test and docker compose
generation (feeds/catalog.json).

Called by scripts/fetch-data.sh; standard library only (plus curl for
downloads and scripts/clip-gtfs.py for clipping).

  feeds.py get KEY                  print a catalog value, e.g. extract.poly_url
  feeds.py gtfs --report FILE       download, validate and prepare every feed
  feeds.py smoke --report FILE      load every feed output in tm-graph
  feeds.py renew [--restart CMD]    put the new edition of every timetable in place
                                    of the old one (see below)
  feeds.py stop-bbox ZIP [--pad D]  boarding-stop bbox of a GTFS zip, "a,b,c,d"
  feeds.py cells OUT.geojson        grid cells around every boarding stop
  feeds.py compose [--check]        write docker-compose.yml, or the file named
                                    in the catalog's "compose" block
                                    (feeds/italy.json); --check fails when the
                                    committed file is stale; -o FILE writes one
                                    file elsewhere
  feeds.py list                     tab-separated feeds (id, port, file, optional,
                                    feed_name, licence_name, licence_url,
                                    attribution, realtime) for scripts/dev.sh

Common options: --catalog (default feeds/catalog.json), --data-dir (default
the catalog's "compose.data_dir", else data/; catalog paths "data/..." are
mapped into it), --only ID[,ID..].

Every feed must have "usage": "open" (open licence stated by the publisher).
"licence_url" is the text of the licence, "licence_page" where the publisher
states it.
Custom "request_headers" are not allowed. An optional "realtime" list holds the
real-time sources of a feed as tm-graph takes them ("gtfs-rt=https://..."): only
public ones, under the licence of the feed.

A feed is GTFS unless it says "format": "netex". A NeTEx feed is a zip of XML
files or one XML file, plain or gzipped, and is used as published: it cannot be
clipped nor have rules for bicycles, and the "cells" command cannot read its
stops.

"bicycles" lists rules for routes, by short name or id, on which a bicycle that is
not folded can be taken ("allowed": true) or not (false), with the page of the
operator that says so. They go into bikes_allowed of trips.txt, against what the
publisher says there.

For every GTFS feed, assign vivid colours to routes with missing, grey or
nearly black backgrounds. Keep the download as x_published.zip or the configured clip source.

Downloads are skipped when the file exists (--force re-downloads). Feeds
with a "resolve" block get their current URL from the publisher's page first;
when the resolved URL differs from the one recorded for the existing file, a
new version is out and the file is downloaded again. The script rebuilds GTFS
files when the source, colour scheme, clip settings, polygon, clip-gtfs.py or
bicycle rules change. DATA_DIR/.fetch-state.json stores the signatures and
lists the files to remove when the catalogue drops a feed.

"renew" is for a timer, every night. It asks each source for its file only if
it changed (ETag and Last-Modified in the state file, else the content),
prepares the new one in DATA_DIR/next/ as "gtfs" does, compares it with the one
in use and loads it in tm-graph when --binary is there. A good one takes the
place of the old one, which stays in DATA_DIR/previous/, and CMD runs with
{service} replaced by the compose service of the feed, from the repo root. When
the graph is not ready on its port of the catalog after that, the old file comes
back and the new one is refused. When CMD fails, it runs again the next time. The
file in use goes the same way when the catalog prepares it differently.

One that starts later waits in DATA_DIR/waiting/ for its first day, whatever
comes in the meantime, unless that is good and starts no later. A refused one
stays in DATA_DIR/next/ and is looked at again every night. To take it all the
same: "gtfs --force --only ID", which compares nothing. Exits with 1 when
somebody has to look: a source failed, a file was refused, a restart failed or a
timetable is over.
"""

import argparse
import collections
import csv
import datetime
import gzip
import hashlib
import io
import json
import math
import os
import random
import re
import shutil
import socket
import subprocess
import sys
import time
import urllib.request
import zipfile
import zlib

SCRIPTS = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(SCRIPTS)
CLIP_SCRIPT = os.path.join(SCRIPTS, "clip-gtfs.py")
STATE_NAME = ".fetch-state.json"


def log(msg):
    print(f"[feeds] {msg}", file=sys.stderr, flush=True)


class FeedError(Exception):
    pass


# What a broken GTFS zip raises.
UNREADABLE = (KeyError, ValueError, csv.Error, zipfile.BadZipFile, zlib.error)


# ---------------------------------------------------------------- catalog


def load_catalog(path):
    with open(path, encoding="utf-8") as f:
        return json.load(f)


def data_path(data_dir, catalog_path):
    """Maps a catalog path ("data/gtfs/x.zip") into DATA_DIR."""
    if catalog_path.startswith("data/"):
        return os.path.join(data_dir, catalog_path[len("data/") :])
    return os.path.join(REPO, catalog_path)


# No "," (separates the sources in TM_REALTIME) and no "user:password@".
REALTIME_SOURCE = re.compile(r"(gtfs-rt|siri-et|siri-vm|siri-sx)=https?://[^\s,@]+")


def credit(feed):
    """The graph adds the notices specific to the edition it loads."""
    modified = feed.get("clip") or feed.get("bicycles")
    return feed["attribution"] + (", con modifiche" if modified else "")


def is_netex(feed):
    return feed.get("format") == "netex"


def check_feed(feed):
    """Catalog sanity checks, for licensing above all; raises SystemExit."""
    if feed.get("usage") != "open":
        raise SystemExit(f"{feed['id']}: usage must be 'open', got {feed.get('usage')!r}")
    if "request_headers" in feed:
        raise SystemExit(f"{feed['id']}: request_headers are not allowed")
    if feed.get("format", "gtfs") not in ("gtfs", "netex"):
        raise SystemExit(f"{feed['id']}: format must be 'gtfs' or 'netex'")
    if is_netex(feed) and (feed.get("clip") or feed.get("bicycles")):
        raise SystemExit(f"{feed['id']}: a NeTEx feed is used as published, without clip or bicycles")
    if "data_gouv_resource" in feed and (
        is_netex(feed) or not feed["data_gouv_resource"].startswith("https://www.data.gouv.fr/api/1/datasets/")
    ):
        raise SystemExit(f"{feed['id']}: data_gouv_resource requires a GTFS feed and a data.gouv.fr resource URL")
    for rule in feed.get("bicycles", []):
        if not (
            rule.keys() == {"routes", "allowed", "source_url"}
            and rule["routes"]
            and isinstance(rule["routes"], list)
            and isinstance(rule["allowed"], bool)
            and rule["source_url"].startswith("https://")
        ):
            raise SystemExit(f"{feed['id']}: invalid rule for bicycles {rule!r}")
    for source in feed.get("realtime", []):
        if not REALTIME_SOURCE.fullmatch(source):
            raise SystemExit(f"{feed['id']}: invalid realtime source {source!r}")


def realtime(feed):
    """The real-time sources as TM_REALTIME takes them."""
    return ",".join(feed.get("realtime", []))


def selected(catalog, only=None):
    feeds = catalog["feeds"]
    for f in feeds:
        check_feed(f)
    if only:
        wanted = {s.strip() for s in only.split(",") if s.strip()}
        unknown = wanted - {f["id"] for f in feeds}
        if unknown:
            raise SystemExit(f"unknown feed id(s): {', '.join(sorted(unknown))}")
        feeds = [f for f in feeds if f["id"] in wanted]
    return feeds


def raw_file(feed):
    """The file as published: the one in use, unless that has to be prepared."""
    if feed.get("clip"):
        return feed["clip"]["source_file"]
    return feed["file"] if is_netex(feed) else beside(feed["file"])


def beside(path):
    """Path to the original GTFS download for an unclipped feed."""
    return "_published".join(os.path.splitext(path))


# ---------------------------------------------------------------- state


def load_state(data_dir):
    try:
        with open(os.path.join(data_dir, STATE_NAME), encoding="utf-8") as f:
            return json.load(f)
    except (OSError, ValueError):
        return {}


def save_state(data_dir, state):
    path = os.path.join(data_dir, STATE_NAME)
    with open(path + ".part", "w", encoding="utf-8") as f:
        json.dump(state, f, indent=2, sort_keys=True)
        f.write("\n")
    os.replace(path + ".part", path)


def polygon(catalog, data_dir):
    """The extract polygon, where fetch-data.sh puts it."""
    return os.path.join(data_dir, "osm", f"{catalog.get('extract', {}).get('name')}.poly")


def rel(data_dir, path):
    return os.path.relpath(path, data_dir)


# ---------------------------------------------------------------- helpers


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def human(n):
    for unit in ("B", "KB", "MB", "GB"):
        if n < 1024 or unit == "GB":
            return f"{n:.1f} {unit}" if unit != "B" else f"{n} B"
        n /= 1024


def curl(url, dest, known=None):
    """Downloads url to dest; raises FeedError on failure.

    Returns the record of the file for the state: its url and the ETag and
    Last-Modified of the server. known is the record of a copy that is already
    here: the answer is None when the server says that nothing changed.
    """
    os.makedirs(os.path.dirname(dest), exist_ok=True)
    cmd = [
        "curl", "-fL", "--retry", "3", "--retry-delay", "5",
        "--connect-timeout", "30",
        # A stalled transfer (seen on Open Data Hub) aborts and is retried.
        "--speed-limit", "20000", "--speed-time", "60",
        "-sS", "-o", dest, "-D", "-", "-w", "\n%{http_code}", url,
    ]
    if known and known.get("url") == url:
        for key, header in (("etag", "If-None-Match"), ("last_modified", "If-Modified-Since")):
            if key in known:
                cmd += ["-H", f"{header}: {known[key]}"]
    res = subprocess.run(cmd, stdout=subprocess.PIPE)
    head, _, status = res.stdout.decode("latin-1").rpartition("\n")
    if res.returncode != 0 or status == "304":
        if os.path.exists(dest):
            os.remove(dest)
        if res.returncode == 0:
            return None
        raise FeedError(f"download failed (curl exit {res.returncode}): {url}")
    record = {
        "url": url,
        "downloaded_at": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
    }
    # The headers of the last answer, after the redirects.
    for line in re.split("^HTTP/", head, flags=re.M)[-1].splitlines():
        name, _, value = line.partition(":")
        if name.lower() in ("etag", "last-modified"):
            record[name.lower().replace("-", "_")] = value.strip()
    return record


def fetch_text(url):
    res = subprocess.run(
        ["curl", "-fsSL", "--retry", "2", "--connect-timeout", "20", "--max-time", "60", url],
        capture_output=True,
    )
    if res.returncode != 0:
        raise FeedError(f"cannot read {url} (curl exit {res.returncode})")
    return res.stdout.decode("utf-8", "replace")


def resolve_url(feed):
    """Returns (url, note); raises FeedError when the publisher's page does not tell."""
    spec = feed.get("resolve")
    if not spec:
        return feed["url"], ""
    if spec.get("kind") != "tper-open-data":
        raise FeedError(f"unknown resolve kind {spec.get('kind')!r}")
    page = fetch_text(spec["page"])
    name = re.escape(spec["filename"])
    versions = re.findall(rf"filename={name}&(?:amp;)?version=(\d+)", page)
    if not versions:
        raise FeedError(f"no version for {spec['filename']} on {spec['page']}")
    version = max(versions)
    url = re.sub(r"version=\d+", f"version={version}", feed["url"])
    return url, f"resolved {spec['filename']} version {version} from {spec['page']}"


def read_csv(z, name):
    if name not in z.namelist():
        return []
    with z.open(name) as raw:
        return list(csv.DictReader(io.TextIOWrapper(raw, "utf-8-sig", newline="")))


def boarding_points(z):
    pts = []
    for s in read_csv(z, "stops.txt"):
        if s.get("location_type", "") in ("", "0"):
            try:
                pts.append((float(s["stop_lon"]), float(s["stop_lat"])))
            except (KeyError, ValueError):
                pass
    return pts


def validate(path):
    """Checks the file is a GTFS zip with boarding stops; returns their count."""
    try:
        with zipfile.ZipFile(path) as z:
            if "stops.txt" not in z.namelist():
                raise FeedError(f"{path} has no stops.txt (nested zip or not GTFS)")
            n = len(boarding_points(z))
    except zipfile.BadZipFile:
        with open(path, "rb") as f:
            head = f.read(64)
        raise FeedError(f"{path} is not a zip (starts with {head[:32]!r}; an HTML page?)")
    if n == 0:
        raise FeedError(f"{path} has no boarding stops")
    return n


def validate_netex(path):
    """Checks that the file, or an entry of it when it is a zip, is NeTEx."""
    if zipfile.is_zipfile(path):
        with zipfile.ZipFile(path) as z:
            name = next((n for n in z.namelist() if n.lower().endswith(".xml")), None)
            start = z.open(name).read(1 << 16) if name else b""
    else:
        with open(path, "rb") as f:
            is_gzip = f.read(2) == b"\x1f\x8b"
        with gzip.open(path) if is_gzip else open(path, "rb") as f:
            start = f.read(1 << 16)
    if b"PublicationDelivery" not in start:
        raise FeedError(f"{path} is not NeTEx (an HTML page?)")


def bbox_of(pts):
    lons = [p[0] for p in pts]
    lats = [p[1] for p in pts]
    return [min(lons), min(lats), max(lons), max(lats)]


def fmt_bbox(b, pad=0.0):
    return ",".join(f"{v:.6f}" for v in (b[0] - pad, b[1] - pad, b[2] + pad, b[3] + pad))


def iso(d):
    return f"{d[:4]}-{d[4:6]}-{d[6:]}" if len(d) == 8 else d


def summary(path):
    """Stats of a GTFS zip for the report."""
    with zipfile.ZipFile(path) as z:
        pts = boarding_points(z)
        dates = []
        for c in read_csv(z, "calendar.txt"):
            dates += [c.get("start_date", ""), c.get("end_date", "")]
        for c in read_csv(z, "calendar_dates.txt"):
            if c.get("exception_type") == "1":
                dates.append(c.get("date", ""))
        dates = [d for d in dates if re.fullmatch(r"\d{8}", d)]
        agencies = [a.get("agency_name", "") for a in read_csv(z, "agency.txt")]
        routes = len(read_csv(z, "routes.txt"))
        info = read_csv(z, "feed_info.txt")
    out = {
        "boarding_stops": len(pts),
        "stop_bbox": fmt_bbox(bbox_of(pts)) if pts else "",
        "calendar": f"{iso(min(dates))}..{iso(max(dates))}" if dates else "unknown",
        "agency": ", ".join(agencies),
        "routes": routes,
    }
    if info:
        f = info[0]
        if f.get("feed_start_date") or f.get("feed_end_date"):
            out["feed_info_validity"] = (
                f"{iso(f.get('feed_start_date', ''))}..{iso(f.get('feed_end_date', ''))}"
            )
        if f.get("feed_version"):
            out["feed_version"] = f["feed_version"]
    return out


# ---------------------------------------------------------------- gtfs


def signature(feed, src_sha, poly):
    """Tells whether a prepared file was made of the same things in the same way."""
    made_of = {
        "src": src_sha, "feed_id": feed["id"], "route_colours": ROUTE_COLOURS,
        "thresholds": (NEAR_BLACK, GREY_SPREAD, NEAR_WHITE), "fill_missing_colours": True,
        "credits": 1, "data_gouv_resource": feed.get("data_gouv_resource"),
    }
    if feed.get("clip"):
        made_of["clip"] = {k: v for k, v in feed["clip"].items() if k != "source_file"}
        made_of["poly"] = sha256(poly) if os.path.exists(poly) else ""
        made_of["script"] = sha256(CLIP_SCRIPT)
    if feed.get("bicycles"):
        made_of["bicycles"] = feed["bicycles"]
    return hashlib.sha256(json.dumps(made_of, sort_keys=True).encode()).hexdigest()


def clip_args(feed, poly):
    to = feed["clip"].get("to")
    if to == "extract":
        if not os.path.exists(poly):
            raise FeedError(f"clip to extract needs the polygon {poly}")
        return ["--poly", poly]
    if to == "bbox":
        return [",".join(str(v) for v in feed["clip"]["bbox"])]
    raise FeedError(f"unsupported clip.to {to!r} (use \"extract\" or \"bbox\")")


def download(feed, url, data_dir, outputs, known=None):
    """Downloads the file of a feed, which takes its place only when it is one.
    Nothing happens when it is the one of the record known, by what the server
    says (see curl) or by its content."""
    raw = data_path(data_dir, raw_file(feed))
    part = raw + ".part"
    log(f"{feed['id']}: asking for {url}")
    record = curl(url, part, known)
    if record is None:
        return
    try:
        check_file(feed, part)
    except FeedError:
        os.remove(part)  # an error page, for example
        raise
    record["sha256"] = sha256(part)
    if known and known.get("sha256") == record["sha256"]:
        known.update(record)
        os.remove(part)
        return
    os.replace(part, raw)
    outputs[rel(data_dir, raw)] = record


def check_file(feed, path):
    try:
        return validate_netex(path) if is_netex(feed) else validate(path)
    except UNREADABLE + (gzip.BadGzipFile, EOFError) as e:
        raise FeedError(f"cannot read {path}: {e}") from e


NEAR_BLACK = 40
GREY_SPREAD = 32
NEAR_WHITE = 200  # The web app uses the mode colour above this threshold.

# Each background has at least 4.5:1 contrast with white text.
ROUTE_COLOURS = (
    "7C3AED", "007C72", "DB2777", "2563EB", "078043", "CF4800",
    "9333EA", "0369A1", "D02041", "4F46E5", "A21CAF", "007A99",
)


def dull_colour(colour):
    low, _, high = sorted(bytes.fromhex(colour))
    return low < NEAR_WHITE and (high <= NEAR_BLACK or high - low <= GREY_SPREAD)


def set_route_colours(routes, feed_id):
    """Choose one background per source colour, independently of CSV row order."""
    groups = collections.defaultdict(list)
    for route in routes:
        raw = (route.get("route_color") or "").strip()
        match = re.fullmatch(r"#?([0-9a-fA-F]{6})", raw)
        if match:
            groups[match[1].upper()].append(route)
        elif not raw:
            groups[""].append(route)

    used = set(groups)
    changed = 0
    # Assign the fallback last so it cannot change the replacements for explicit shades.
    for colour in sorted(groups, key=lambda c: (not c, c)):
        if colour and not dull_colour(colour):
            continue
        rng = random.Random(f"{feed_id}:{colour}")
        choices = rng.sample(ROUTE_COLOURS, len(ROUTE_COLOURS))
        replacement = next((c for c in choices if c not in used), choices[0])
        while replacement in used:
            # If the palette runs out, darker variants retain the text contrast.
            base = bytes.fromhex(rng.choice(choices))
            replacement = "".join(f"{max(0, v - rng.randrange(32)):02X}" for v in base)
        used.add(replacement)
        for route in groups[colour]:
            route["route_color"] = replacement
            route["route_text_color"] = "FFFFFF"
            changed += 1
    return changed


def set_bicycles(routes, trips, rules):
    """Apply the catalogue's bicycle rules to trips and report any unmatched routes."""
    def assign(table, key, value):
        if table.setdefault(key, value) != value:
            raise FeedError(f"conflicting bicycle rules for route {key}")

    allowed = {}
    for rule in rules:
        for name in rule["routes"]:
            assign(allowed, name, "1" if rule["allowed"] else "2")
    by_route, found = {}, set()
    for route in routes:
        for name in {route["route_id"], route.get("route_short_name")} & allowed.keys():
            assign(by_route, route["route_id"], allowed[name])
            found.add(name)
    before = sum(t.get("bikes_allowed") == "1" for t in trips)
    for t in trips:
        t["bikes_allowed"] = by_route.get(t["route_id"], t.get("bikes_allowed"))
    after = sum(t["bikes_allowed"] == "1" for t in trips)
    note = f"bicycles on {after} of {len(trips)} trips (published: {before})"
    missing = sorted(allowed.keys() - found)
    return note + (f", no route {', '.join(missing)}" if missing else "")


def source_update(feed, raw):
    """Match the date of the data.gouv.fr resource to the original download before clipping."""
    if "data_gouv_resource" not in feed:
        return ""
    try:
        resource = json.loads(fetch_text(feed["data_gouv_resource"]))
        # The portal records a SHA-1 checksum when it detects a new edition.
        with open(raw, "rb") as f:
            digest = hashlib.sha1(f.read(), usedforsecurity=False).hexdigest()
        if resource["extras"]["analysis:checksum"] != digest:
            raise FeedError("data.gouv.fr metadata does not match the downloaded GTFS")
        return datetime.date.fromisoformat(resource["last_modified"][:10]).isoformat()
    except (ValueError, KeyError, TypeError) as e:
        raise FeedError(f"invalid data.gouv.fr resource metadata: {e}") from e


def update_gtfs(source, target, feed, updated=""):
    """Write all changed tables in one pass, even when source is the clipped target."""
    tables, notes = {}, []
    with zipfile.ZipFile(source) as z:
        routes = read_csv(z, "routes.txt")
        changed = set_route_colours(routes, feed["id"])
        if changed:
            tables["routes.txt"] = routes
            notes.append(f"updated colours on {changed} of {len(routes)} routes")
        if feed.get("bicycles"):
            trips = read_csv(z, "trips.txt")
            notes.append(set_bicycles(routes, trips, feed["bicycles"]))
            if trips:
                tables["trips.txt"] = trips
        if updated:
            notes.append(f"source updated {updated}")
        if not tables and not updated:
            if source != target:
                shutil.copyfile(source, target)
            return notes
        with zipfile.ZipFile(target + ".part", "w", zipfile.ZIP_DEFLATED) as out:
            if changed or updated:
                out.writestr("transitmesh_credits.txt", f"route_colours_changed,source_updated\n{int(bool(changed))},{updated}\n")
            for name in z.namelist():
                if name == "transitmesh_credits.txt":
                    continue
                if name in tables:
                    text = io.StringIO()
                    fields = list(tables[name][0])
                    if name == "routes.txt" and "route_text_color" not in fields:
                        fields.append("route_text_color")
                    writer = csv.DictWriter(text, fields, lineterminator="\n")
                    writer.writeheader()
                    writer.writerows(tables[name])
                    out.writestr(name, text.getvalue())
                else:
                    with z.open(name) as a, out.open(name, "w") as b:
                        shutil.copyfileobj(a, b, 1 << 20)
    os.replace(target + ".part", target)
    return notes


def published(feed, data_dir, outputs):
    """The file as published of the one in use: elsewhere than raw_file says when the
    catalog has it prepared for the first time, or not any more."""
    raw = data_path(data_dir, raw_file(feed))
    final = data_path(data_dir, feed["file"])
    record = outputs.get(rel(data_dir, final), {})
    if raw == final:
        return beside(final) if "clip_sig" in record and os.path.exists(beside(final)) else raw
    # Older downloads without clipping or bicycle rules could be the only copy.
    plain = not feed.get("clip") and not feed.get("bicycles")
    is_published = ("sha256" in record or plain) and "clip_sig" not in record and os.path.exists(final)
    return final if is_published and not os.path.exists(raw) else raw


def settle(feed, data_dir, outputs):
    """Puts that file where raw_file says; the one in use stays until the new one is ready."""
    raw = data_path(data_dir, raw_file(feed))
    source = published(feed, data_dir, outputs)
    if source != raw:
        (os.replace if source == beside(data_path(data_dir, feed["file"])) else shutil.copy2)(source, raw)
        outputs[rel(data_dir, raw)] = outputs.pop(rel(data_dir, source), {})


def is_prepared(feed, data_dir, outputs, poly):
    """Whether the file in use is what the catalog makes of the one as published. One that
    somebody has put back is left alone: that of before is still beside it."""
    raw = data_path(data_dir, raw_file(feed))
    final = data_path(data_dir, feed["file"])
    record = outputs.get(rel(data_dir, final), {})
    if raw == final:
        return True
    if not os.path.exists(final):
        return False
    is_other = "clip_sig" in record and record.get("sha256") not in (None, sha256(final))
    return is_other or record.get("clip_sig") == signature(feed, sha256(raw), poly)


def prepare_feed(feed, data_dir, outputs, poly, force=False):
    """Makes the file in use from the one as published, as the catalog says; returns a note."""
    raw = data_path(data_dir, raw_file(feed))
    final = data_path(data_dir, feed["file"])
    if raw == final:
        return "none (file used as published)"
    if not force and is_prepared(feed, data_dir, outputs, poly):
        log(f"{feed['id']}: keeping existing {rel(data_dir, final)}")
        return outputs[rel(data_dir, final)].get("clip_summary", "kept existing file")
    log(f"{feed['id']}: preparing {rel(data_dir, raw)} -> {rel(data_dir, final)}")
    source, new, notes = raw, final + ".new", []
    if feed.get("clip"):
        cmd = [sys.executable, "-I", CLIP_SCRIPT, raw, new, *clip_args(feed, poly)]
        res = subprocess.run(cmd, capture_output=True, text=True)
        if res.returncode != 0:
            raise FeedError(f"clip failed: {res.stderr.strip() or res.stdout.strip()}")
        notes.append(res.stdout.strip().replace(data_dir.rstrip("/") + "/", ""))
        source = new
    try:
        notes.extend(update_gtfs(source, new, feed, source_update(feed, raw)))
    except UNREADABLE as e:
        raise FeedError(f"cannot update routes or trips in {source}: {e!r}") from e
    note = "; ".join(notes) or "none (file used as published)"
    log(f"{feed['id']}: {note}")
    validate(new)
    os.replace(new, final)
    outputs[rel(data_dir, final)] = {
        "clip_sig": signature(feed, sha256(raw), poly), "clip_summary": note, "sha256": sha256(final)
    }
    return note


def process_feed(feed, args, state, poly):
    data_dir = args.data_dir
    outputs = state.setdefault("outputs", {})
    raw = data_path(data_dir, raw_file(feed))
    final = data_path(data_dir, feed["file"])
    try:
        url, note = resolve_url(feed)
    except FeedError as e:
        url, note = feed["url"], f"{e}; using catalog url"
    if note:
        log(f"{feed['id']}: {note}")
    settle(feed, data_dir, outputs)
    rec = outputs.get(rel(data_dir, raw), {})
    new_version = bool(feed.get("resolve")) and rec.get("url") not in (None, url)
    # Still a prepared file: that of a cut feed as published is not known any more.
    old = new_version or "clip_sig" in rec
    if os.path.exists(raw) and os.path.getsize(raw) > 0 and not args.force and not old:
        log(f"{feed['id']}: keeping existing {rel(data_dir, raw)} (FORCE=1 to re-download)")
        download_note = "kept existing file"
    else:
        download(feed, url, data_dir, outputs)
        download_note = "downloaded"
    raw_boarding = check_file(feed, raw)
    prepared = prepare_feed(feed, data_dir, outputs, poly, args.force or download_note == "downloaded")

    s = {} if is_netex(feed) else summary(final)
    lines = [
        f"[{feed['id']}]",
        "usage: open",
        f"operator: {feed.get('operator', 'not stated')}",
        f"feed_name: {feed['feed_name']}",
        f"service: {feed['service']} port {feed['port']}{' (optional)' if feed.get('optional') else ''}",
        f"url: {url}",
    ]
    if note:
        lines.append(f"url_note: {note}")
    lines += [
        f"licence: {feed['licence_name']} <{feed['licence_url']}>",
        f"attribution: {credit(feed)}",
        f"download: {rel(data_dir, raw)} ({download_note}, {human(os.path.getsize(raw))}, sha256 {sha256(raw)})",
        f"raw_boarding_stops: {'unknown (NeTEx)' if is_netex(feed) else raw_boarding}",
        f"prepared: {prepared}",
        f"file: {rel(data_dir, final)} ({human(os.path.getsize(final))}"
        + (f", sha256 {sha256(final)})" if final != raw else ", same as download)"),
    ]
    lines += [f"{key}: {value}" for key, value in s.items()]
    return lines + [""]


def cleanup(catalog, data_dir, state):
    """Deletes files this script wrote earlier that the catalog no longer uses."""
    wanted = set()
    for f in catalog["feeds"]:
        wanted.add(rel(data_dir, data_path(data_dir, f["file"])))
        wanted.add(rel(data_dir, data_path(data_dir, raw_file(f))))
    outputs = state.get("outputs", {})
    for path in sorted(set(outputs) - wanted):
        if not path.startswith("gtfs/"):
            continue
        full = os.path.join(data_dir, path)
        if os.path.exists(full):
            log(f"removing {path} (written by this script, no longer in the catalog)")
            os.remove(full)
        del outputs[path]


def cmd_gtfs(args):
    catalog = load_catalog(args.catalog)
    state = load_state(args.data_dir)
    poly = polygon(catalog, args.data_dir)
    report = []
    failed = []
    feeds = selected(catalog, args.only)
    for feed in feeds:
        try:
            report += process_feed(feed, args, state, poly)
        except FeedError as e:
            save_state(args.data_dir, state)
            if feed.get("optional"):
                log(f"WARNING: optional feed {feed['id']} skipped: {e}")
                report += [f"[{feed['id']}]", f"FAILED (optional, skipped): {e}", ""]
                failed.append(feed["id"])
                continue
            log(f"error: required feed {feed['id']} failed: {e}")
            log("fix the source (or the catalog url) and rerun; finished feeds are kept")
            sys.exit(1)
        save_state(args.data_dir, state)
    if not args.only:
        cleanup(catalog, args.data_dir, state)
        save_state(args.data_dir, state)
    head = [
        f"usage: {len(feeds) - len(failed)} open feeds ready"
        + (f", {len(failed)} optional failed" if failed else ""),
        "",
    ]
    if args.report:
        with open(args.report, "w", encoding="utf-8") as f:
            f.write("\n".join(head + report))
    for line in head[:-1]:
        log(line)
    if failed:
        log(f"optional feeds skipped: {', '.join(failed)}")


# ---------------------------------------------------------------- smoke


def port_free(port):
    with socket.socket() as s:
        try:
            s.bind(("127.0.0.1", port))
            return True
        except OSError:
            return False


def http_json(url):
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    with opener.open(url, timeout=5) as r:
        return json.loads(r.read())


def proc_mem_kb(pid):
    out = {}
    try:
        with open(f"/proc/{pid}/status") as f:
            for line in f:
                if line.startswith(("VmRSS:", "VmHWM:")):
                    out[line.split(":")[0]] = int(line.split()[1])
    except OSError:
        pass
    return out


def smoke_feed(feed, args, data_dir, trips=None):
    """Loads the file of a feed in tm-graph; returns a line, whether it went
    well and the answer of /v1/feed. For renewal, fill trips with the counts
    by date from /v1/calendar while that graph is still running."""
    path = data_path(data_dir, feed["file"])
    if not os.path.exists(path):
        return f"{feed['id']}: SKIPPED (no {rel(data_dir, path)})", False, {}
    port = args.port
    while not port_free(port):
        port += 1
    log(f"smoke {feed['id']} on 127.0.0.1:{port}")
    env = dict(os.environ)
    env.update(
        TM_FEED_ID=feed["id"],
        TM_FEED_PATH=path,
        TM_GRAPH_ADDR=f"127.0.0.1:{port}",
        TM_FEED_NAME=feed["feed_name"],
        TM_FEED_LICENCE_NAME=feed["licence_name"],
        TM_FEED_LICENCE_URL=feed["licence_url"],
        TM_FEED_ATTRIBUTION=credit(feed),
        RUST_LOG=env.get("RUST_LOG", "info"),
        NO_COLOR="1",  # the log is read below
    )
    for k in ("TM_REGISTER_URL", "TM_REGISTER_TOKEN", "TM_ADVERTISE_URL", "TM_REALTIME"):
        env.pop(k, None)
    start = time.monotonic()
    proc = subprocess.Popen(
        [args.binary], env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True
    )
    status, mem, feed_info = "timeout", {}, {}
    try:
        while time.monotonic() - start < args.timeout:
            if proc.poll() is not None:
                status = f"exited {proc.returncode}"
                break
            mem = proc_mem_kb(proc.pid) or mem
            try:
                h = http_json(f"http://127.0.0.1:{port}/health")
                if h.get("status") == "ok":
                    status = "ok"
                    break
                if h.get("status") not in ("loading", None):
                    status = h.get("status")
                    break
            except Exception:
                pass
            time.sleep(0.1)
        elapsed = time.monotonic() - start
        if status == "ok":
            mem = proc_mem_kb(proc.pid) or mem
            base = f"http://127.0.0.1:{port}/v1"
            feed_info = http_json(f"{base}/feed")
            if trips is not None:
                first = datetime.date.fromisoformat(feed_info["valid_from"])
                last = datetime.date.fromisoformat(feed_info["valid_to"])
                span = (last - first).days
                for offset in range(0, span + 1, 32):
                    start = first + datetime.timedelta(days=offset)
                    end = first + datetime.timedelta(days=min(offset + 31, span))
                    page = http_json(f"{base}/calendar?from={start}&to={end}")
                    for day in page["days"]:
                        if day["trip_count"]:
                            trips[day["date"].replace("-", "")] = day["trip_count"]
    finally:
        if proc.poll() is None:
            proc.terminate()
        try:
            out, _ = proc.communicate(timeout=10)
        except subprocess.TimeoutExpired:
            proc.kill()
            out, _ = proc.communicate()
    loaded = re.search(r"feed loaded (.*)", out or "")
    fields = dict(re.findall(r"(\w+)=(\S+)", loaded.group(1))) if loaded else {}
    ok = status == "ok" and feed_info.get("feed_id") == feed["id"]
    if ok and feed_info.get("licence", {}).get("name") != feed["licence_name"]:
        ok, status = False, "licence mismatch"
    counts = feed_info.get("counts", {})
    line = (
        f"{feed['id']}: health {status}, ready in {elapsed:.1f} s"
        f" (load_ms {fields.get('load_ms', '?')}),"
        f" RSS {mem.get('VmRSS', 0) // 1024} MB, peak {mem.get('VmHWM', 0) // 1024} MB,"
        f" stops {counts.get('stops', '?')}, trips {counts.get('trips', '?')},"
        f" dropped_trips {fields.get('dropped_trips', '?')},"
        f" valid {feed_info.get('valid_from', '?')}..{feed_info.get('valid_to', '?')}"
    )
    if not ok and out:
        line += "\n  last log: " + " | ".join(out.strip().splitlines()[-3:])
    log(line)
    return line, ok, feed_info


def has_binary(args):
    return os.path.isfile(args.binary) and os.access(args.binary, os.X_OK)


def cmd_smoke(args):
    catalog = load_catalog(args.catalog)
    if not has_binary(args):
        raise SystemExit(f"tm-graph binary not found: {args.binary} (cargo build --release)")
    lines = [f"[smoke] tm-graph {args.binary}, ports from {args.port}"]
    bad = []
    for feed in selected(catalog, args.only):
        line, ok, _ = smoke_feed(feed, args, args.data_dir)
        lines.append(line)
        if not ok:
            bad.append(feed["id"])
    lines.append("")
    with open(args.report, "w", encoding="utf-8") as f:
        f.write("\n".join(lines))
    if bad:
        log(f"smoke failed for: {', '.join(bad)}")
        sys.exit(1)


# ---------------------------------------------------------------- renew

# A day with a smaller share of the trips of the busiest one is neither the first
# nor the last of a timetable: many files have a few trips far outside their
# period (one train until February in an Italo file that ended in December).
TAIL_SHARE = 0.05
# A new edition keeps at least this share of the stops, and of the trips of a
# working day. Two editions of one timetable differ by a few per cent, rarely by
# more than a tenth; without one depot or one province a file loses more.
KEPT_SHARE = 0.7
# A new edition with a smaller share of today's trips than the one in use has not
# begun in earnest: files that hold a part of the service before their real first
# day have 20 to 30% of it. A holiday or August leaves more than a third.
BEGUN_SHARE = 1 / 3
ENDS_SOON_DAYS = 14
WEEKDAYS = ("monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday")

# What decide() compares: the boarding stops, the first and the last day and the
# trips of each day. Days are "YYYYMMDD".
Edition = collections.namedtuple("Edition", "stops first last trips")


def day_of(text):
    return datetime.datetime.strptime(text, "%Y%m%d").date()


def read_edition(path):
    """The Edition of a GTFS zip."""
    try:
        with zipfile.ZipFile(path) as z:
            stops = len(boarding_points(z))
            runs = collections.Counter(t["service_id"] for t in read_csv(z, "trips.txt"))
            days = {service: set() for service in runs}
            info = read_csv(z, "feed_info.txt")
            for c in read_csv(z, "calendar.txt"):
                start = day_of(c["start_date"])
                for n in range((day_of(c["end_date"]) - start).days + 1):
                    day = start + datetime.timedelta(n)
                    if c["service_id"] in days and c[WEEKDAYS[day.weekday()]] == "1":
                        days[c["service_id"]].add(f"{day:%Y%m%d}")
            for c in read_csv(z, "calendar_dates.txt"):
                if c["service_id"] in days:
                    change = set.add if c["exception_type"] == "1" else set.discard
                    change(days[c["service_id"]], c["date"])
    except UNREADABLE as e:
        raise FeedError(f"cannot read the timetable of {path}: {e!r}")
    # The calendars of a new edition often begin long before the edition does.
    start = info[0].get("feed_start_date") or "" if info else ""
    trips = collections.Counter()
    for service, count in runs.items():
        for day in days[service]:
            if day >= start:
                trips[day] += count
    return timetable(path, stops, trips)


def timetable(path, stops, trips):
    if not trips:
        raise FeedError(f"{path} has no trips")
    threshold = TAIL_SHARE * max(trips.values())
    full = [day for day, count in trips.items() if count >= threshold]
    return Edition(stops, min(full), max(full), trips)


def edition(feed, data_dir, args, summary=False):
    path = data_path(data_dir, feed["file"])
    # The report also lists unchanged feeds. Only load a GTFS in the graph
    # for a comparison, when dropped trips count against the new edition.
    if not is_netex(feed) and (summary or not has_binary(args)):
        return read_edition(path)
    if not has_binary(args):
        raise FeedError("only tm-graph can read a NeTEx feed, and there is no binary")
    trips = {}
    line, ok, info = smoke_feed(feed, args, data_dir, trips)
    if not ok:
        raise FeedError(line)
    return timetable(path, info["counts"]["stops"], trips)


def edition_in_use(feed, args, summary=False):
    """None when there is no file, or one that cannot be read."""
    if not os.path.exists(data_path(args.data_dir, feed["file"])):
        return None
    try:
        return edition(feed, args.data_dir, args, summary)
    except FeedError as e:
        log(f"{feed['id']}: {e}")
        return None


def is_over(timetable, today):
    """Whether nothing at all runs from today on: a network in its low season may
    have only a few trips a day, on days after its last one."""
    return max(timetable.trips, default=timetable.last) < today


def decide(old, new, today):
    """What to do with a new edition: "renewed", "waiting" or "refused", and why.

    old is None when there is no timetable in use.
    """
    if is_over(new, today):
        return "refused", f"it ended on {iso(new.last)}"
    if old is None:
        return "renewed", f"until {iso(new.last)}, {new.stops} stops"
    change = f"until {iso(new.last)} (was {iso(old.last)}), stops {old.stops} -> {new.stops}"
    if is_over(old, today):
        # Whatever it lost, it is more than a timetable that is over.
        return "renewed", change
    if new.last < old.last:
        return "refused", f"it ends on {iso(new.last)}, the one in use on {iso(old.last)}"
    if new.stops < KEPT_SHARE * old.stops:
        return "refused", f"stops {old.stops} -> {new.stops}"
    both = sorted(day for day in old.trips.keys() & new.trips.keys() if day_of(day).weekday() < 5)
    if both and both[-1] >= today:
        # The day on which both run the most: no holiday, and in the period of both. It
        # may be over: a new edition often has fewer trips in the holidays to come.
        day = max(both, key=lambda day: min(old.trips[day], new.trips[day]))
        trips = f"trips on {iso(day)} {old.trips[day]} -> {new.trips[day]}"
        if new.trips[day] < KEPT_SHARE * old.trips[day]:
            return "refused", trips
        change += f", {trips}"
    if new.first > today:
        return "waiting", f"starts on {iso(new.first)}, {change}"
    now = [e.trips.get(today, 0) for e in (old, new)]
    if now[1] < BEGUN_SHARE * now[0]:
        return "waiting", f"trips today {now[0]} -> {now[1]}, {change}"
    return "renewed", change


def move(feed, source, target, states):
    """Moves an edition to another directory. The download goes last: while it is
    in its place, a run that was interrupted is done again."""
    old = data_path(target, beside(feed["file"]))
    if os.path.exists(old) and raw_file(feed) != beside(feed["file"]):
        os.remove(old)
        states[target]["outputs"].pop(rel(target, old), None)
    for path in dict.fromkeys((feed["file"], raw_file(feed))):
        new = data_path(target, path)
        os.makedirs(os.path.dirname(new), exist_ok=True)
        os.replace(data_path(source, path), new)
        key = rel(target, new)
        states[target]["outputs"][key] = states[source]["outputs"].pop(key, {})


def drop(feed, place, states):
    for path in {feed["file"], raw_file(feed)}:
        path = data_path(place, path)
        if os.path.exists(path):
            os.remove(path)
        states[place]["outputs"].pop(rel(place, path), None)


def renew_feed(feed, args, states, poly, today):
    """Yields the verdict on each file of a feed that is not in use, and why: the
    newest of the publisher and the one that waits for its first day. A good one
    takes the place of the old one. states has the state of each directory."""
    used, coming, waiting = states
    # For the one in use, when the catalog prepares it differently now.
    again = os.path.join(used, "again")
    states = {**states, again: {"outputs": {}}}
    raw = {place: data_path(place, raw_file(feed)) for place in states}
    key = rel(used, raw[used])
    source = published(feed, used, states[used]["outputs"])
    for place in (coming, waiting):
        settle(feed, place, states[place]["outputs"])

    # What the publisher had the last time.
    last = next((place for place in (coming, waiting) if os.path.exists(raw[place])), None)
    known = states[last]["outputs"].get(key) if last else states[used]["outputs"].get(rel(used, source))
    try:
        url, _ = resolve_url(feed)
        download(feed, url, coming, states[coming]["outputs"], known)
    except FeedError as e:
        yield "failed", str(e)  # and go on: the one that waits may start today
    save_state(coming, states[coming])

    for place in (coming, again, waiting):
        if place == again:
            outputs = states[used]["outputs"]
            shutil.rmtree(again, ignore_errors=True)  # of a run that was interrupted
            if os.path.exists(source) and (source != raw[used] or not is_prepared(feed, used, outputs, poly)):
                os.makedirs(os.path.dirname(raw[again]))
                shutil.copy2(source, raw[again])
                states[again]["outputs"][key] = outputs.get(rel(used, source), {})
        if not os.path.exists(raw[place]):
            continue
        record, in_use = (states[p]["outputs"].get(key, {}) for p in (place, used))
        content = sha256(raw[place])
        if place != again and os.path.exists(raw[used]) and content == sha256(raw[used]):
            if content != in_use.get("sha256"):
                states[used]["outputs"][key] = record
            drop(feed, place, states)
            continue
        older = record.get("downloaded_at", "") < in_use.get("downloaded_at", "")
        if place == waiting and older and "refused" not in in_use:
            drop(feed, place, states)  # a newer one was good at once
            continue
        try:
            note = prepare_feed(feed, place, states[place]["outputs"], poly)
            new = edition(feed, place, args)
            verdict, reason = decide(edition_in_use(feed, args), new, today)
            # A line that the publisher calls something else now has lost its rule.
            reason += "".join(re.findall(", no route .*", note))
        except FeedError as e:
            verdict, reason = "refused", str(e)
        if place == again:
            reason = f"prepared again, {reason}"
        if verdict == "renewed":
            final, previous = (data_path(d, feed["file"]) for d in (used, os.path.join(used, "previous")))
            pending = states[used].setdefault("restart", [])
            # Without its restart nobody knows yet whether the file in use is good.
            if feed["id"] not in pending:
                if os.path.exists(final):
                    os.makedirs(os.path.dirname(previous), exist_ok=True)
                    shutil.copy2(final, previous)
                if args.restart:
                    pending.append(feed["id"])
                save_state(used, states[used])
            move(feed, place, used, states)
        # One that starts later does not push out the one that waits already.
        elif verdict == "waiting" and place == coming and (
            not os.path.exists(raw[waiting]) or new.first <= edition(feed, waiting, args).first
        ):
            move(feed, coming, waiting, states)
        yield verdict, reason
        if place == again:
            shutil.rmtree(again)
        elif not os.path.exists(raw[place]):
            return


def raw_record(feed, data_dir, state):
    """What the state has of the downloaded file of a feed."""
    return state["outputs"].setdefault(rel(data_dir, data_path(data_dir, raw_file(feed))), {})


def answers(feed, args):
    """Whether the graph of a feed is ready before --timeout."""
    end = time.monotonic() + args.timeout
    while time.monotonic() < end:
        try:
            if http_json(f"http://127.0.0.1:{feed['port']}/health")["status"] == "ok":
                return True
        except Exception:
            pass
        time.sleep(0.5)
    return False


def restart(feed, args, state):
    """Restarts the graph of a feed; one that does not come up gets the old file
    back. Returns what went wrong; then the next run does it again."""
    final, previous = (
        data_path(d, feed["file"]) for d in (args.data_dir, os.path.join(args.data_dir, "previous"))
    )
    command = args.restart.replace("{service}", feed["service"])
    while True:
        log(f"{feed['id']}: {command}")
        code = subprocess.run(command, shell=True, cwd=REPO, stdout=sys.stderr).returncode
        if code:
            return f"exit {code} of {command}"
        if answers(feed, args):
            state["restart"].remove(feed["id"])
            return None
        if not os.path.exists(previous):
            return f"no answer on 127.0.0.1:{feed['port']} after {command}"
        raw_record(feed, args.data_dir, state)["refused"] = "its graph did not start with it, so the old file is back"
        save_state(args.data_dir, state)
        os.replace(previous, final)


def cmd_renew(args):
    if not args.restart and not has_binary(args):
        raise SystemExit("renew needs --restart or a tm-graph binary, to see that a new file loads")
    catalog = load_catalog(args.catalog)
    poly = polygon(catalog, args.data_dir)
    today = datetime.date.today()
    soon = f"{today + datetime.timedelta(ENDS_SOON_DAYS):%Y%m%d}"
    today = f"{today:%Y%m%d}"
    states = {}
    for place in (args.data_dir, *(os.path.join(args.data_dir, name) for name in ("next", "waiting"))):
        os.makedirs(place, exist_ok=True)
        states[place] = load_state(place)
        states[place].setdefault("outputs", {})
    report = collections.defaultdict(list)
    unchanged = 0
    for feed in selected(catalog, args.only):
        verdicts = []
        try:
            for verdict in renew_feed(feed, args, states, poly, today):
                verdicts.append(verdict)
        except Exception as e:  # whatever it is, the other feeds go on
            verdicts.append(("failed", str(e) if isinstance(e, FeedError) else repr(e)))
        for place in states:
            save_state(place, states[place])
        state = states[args.data_dir]
        if args.restart and feed["id"] in state.get("restart", []):
            problem = restart(feed, args, state)
            if problem:
                verdicts.append(("restart failed", problem))
            save_state(args.data_dir, state)
        record = raw_record(feed, args.data_dir, state)
        if "refused" in record:
            verdicts = [v for v in verdicts if v[0] != "renewed"] + [("refused", record["refused"])]
        unchanged += not verdicts
        current = edition_in_use(feed, args, summary=True)
        if current and current.last <= soon:
            kind = "over" if is_over(current, today) else "ends soon"
            verdicts.append((kind, f"last day {iso(current.last)}"))
        for verdict, reason in verdicts:
            log(f"{feed['id']}: {verdict} {reason}")
            report[verdict].append(f"{feed['id']}: {reason}".replace(args.data_dir + os.sep, ""))
    for kind in ("renewed", "waiting", "refused", "failed", "restart failed", "over", "ends soon"):
        for line in report[kind]:
            print(f"{kind}: {line}")
    print(f"unchanged: {unchanged}")
    if any(report[kind] for kind in ("refused", "failed", "restart failed", "over")):
        sys.exit(1)


# ---------------------------------------------------------------- osm helpers


def cmd_stop_bbox(args):
    with zipfile.ZipFile(args.zip) as z:
        pts = boarding_points(z)
    if not pts:
        raise SystemExit(f"{args.zip}: no boarding stops")
    print(fmt_bbox(bbox_of(pts), args.pad))


def cmd_cells(args):
    """GeoJSON MultiPolygon of grid cells within margin_m of any boarding stop.

    Cells of one row are merged into runs (rectangles). Parts never overlap,
    so even-odd point-in-polygon tests (osmium) treat shared edges correctly.
    """
    catalog = load_catalog(args.catalog)
    deg = args.cell_deg
    cells = set()
    n = 0
    for feed in selected(catalog, args.only):
        path = data_path(args.data_dir, feed["file"])
        if not os.path.exists(path):
            log(f"cells: skipping {feed['id']} (no {path})")
            continue
        if is_netex(feed):
            raise SystemExit(f"cells: cannot read the stops of {feed['id']} (NeTEx)")
        with zipfile.ZipFile(path) as z:
            pts = boarding_points(z)
        n += len(pts)
        for lon, lat in pts:
            dlat = args.margin_m / 111320.0
            dlon = args.margin_m / (111320.0 * math.cos(math.radians(lat)))
            for i in range(math.floor((lon - dlon) / deg), math.floor((lon + dlon) / deg) + 1):
                for j in range(math.floor((lat - dlat) / deg), math.floor((lat + dlat) / deg) + 1):
                    cells.add((i, j))
    rows = {}
    for i, j in cells:
        rows.setdefault(j, []).append(i)
    polys = []
    for j, cols in rows.items():
        cols.sort()
        start = prev = cols[0]
        for c in cols[1:] + [None]:
            if c is not None and c == prev + 1:
                prev = c
                continue
            x0, x1 = round(start * deg, 9), round((prev + 1) * deg, 9)
            y0, y1 = round(j * deg, 9), round((j + 1) * deg, 9)
            polys.append([[[x0, y0], [x1, y0], [x1, y1], [x0, y1], [x0, y0]]])
            if c is not None:
                start = prev = c
    gj = {
        "type": "Feature",
        "properties": {"cells": len(cells), "rectangles": len(polys), "stops": n},
        "geometry": {"type": "MultiPolygon", "coordinates": polys},
    }
    with open(args.out, "w") as f:
        json.dump(gj, f)
    area = sum(
        (deg * 111.32) * (deg * 111.32 * math.cos(math.radians((j + 0.5) * deg))) for _, j in cells
    )
    print(f"{len(cells)} cells of {deg} deg ({len(polys)} rectangles, ~{area:.0f} km2) around {n} stops")

# ---------------------------------------------------------------- compose

COMPOSE_FILE = "docker-compose.yml"
DEFAULT_CATALOG = "feeds/catalog.json"
DEFAULT_DATA_DIR = "data"
GRAPH_IMAGE = "transitmesh-graph"
CORE_OSM_PATH = "data/osm/region-walk.osm.pbf"
CORE_BOUNDARIES_PATH = "data/osm/boundaries.osm.pbf"
CORE_PARKING_PATH = "data/osm/parking.osm.pbf"
# GBFS systems of the core (shared vehicles), the same for every catalog.
SHARING_CATALOG = "feeds/sharing.json"


def compose_settings(catalog):
    """Output name and data dir of the catalog's compose file.

    feeds/catalog.json keeps the defaults (docker-compose.yml, data/); other
    catalogs (feeds/italy.json) name their own file and data directory, so their downloads and fetch state never mix
    with the default ones.
    """
    c = catalog.get("compose") or {}
    return {
        "file": c.get("file", COMPOSE_FILE),
        "data_dir": c.get("data_dir", DEFAULT_DATA_DIR).rstrip("/"),
        # Web panel subtitle region (VITE_TM_REGION); None names none.
        "region": c.get("region"),
        # Compose project name, so this stack never takes over the default
        # stack's containers; None keeps the directory-based default.
        "project": c.get("project"),
        # Areas closed to bicycles (TM_NO_BICYCLES_FILE); None closes nothing.
        "no_bicycles_file": c.get("no_bicycles_file"),
    }


def yq(value):
    """A YAML double-quoted scalar safe for compose: JSON string syntax (a
    subset of YAML double-quoted strings, keeps accents) with "$" doubled so
    compose does not interpolate it."""
    return json.dumps(str(value), ensure_ascii=False).replace("$", "$$")


def health_test(port):
    cmd = f"curl -fsS http://127.0.0.1:{port}/health | grep -q '\"status\":\"ok\"'"
    return f'["CMD-SHELL", {yq(cmd)}]'


def regenerate(catalog_path):
    """The command that writes the compose file of a catalog."""
    option = "" if catalog_path == DEFAULT_CATALOG else f"--catalog {catalog_path} "
    return f"scripts/feeds.py {option}compose"


def healthcheck(test, retries, start_period, interval=2, timeout=2):
    return f"""\
    healthcheck:
      test: {test}
      interval: {interval}s
      timeout: {timeout}s
      retries: {retries}
      start_period: {start_period}s
"""


def graph_service(feed, is_first):
    """The first graph builds the image, the others only use it."""
    port = int(feed["port"])
    build = """\
    build:
      context: .
      dockerfile: Dockerfile.rust
      args:
        BIN: tm-graph
""" if is_first else ""
    sources = f"      TM_REALTIME: {yq(realtime(feed))}\n" if realtime(feed) else ""
    return f"""\
  {feed['service']}:
    <<: *graph
{build}\
    environment:
      TM_GRAPH_ADDR: {yq(f'0.0.0.0:{port}')}
      TM_FEED_ID: {yq(feed['id'])}
      TM_FEED_PATH: {yq(feed['file'])}
      TM_FEED_NAME: {yq(feed['feed_name'])}
      TM_FEED_LICENCE_NAME: {yq(feed['licence_name'])}
      TM_FEED_LICENCE_URL: {yq(feed['licence_url'])}
      TM_FEED_ATTRIBUTION: {yq(credit(feed))}
{sources}\
    ports:
      - "{port}:{port}"
{healthcheck(health_test(port), retries=30, start_period=60)}
"""


def compose_text(catalog, out_name=None, catalog_path=DEFAULT_CATALOG):
    """docker-compose.yml content for the catalog's open feeds.

    catalog_path is the repo-relative catalog file, named in the header and in
    the regenerate and fetch commands.
    """
    cs = compose_settings(catalog)
    feeds = selected(catalog)
    if not feeds:
        raise SystemExit("compose: no feeds selected")
    for f in feeds:
        for key in ("service", "port", "file", "feed_name", "licence_name", "licence_url", "attribution"):
            if f.get(key) in (None, ""):
                raise SystemExit(f"compose: {f['id']} has no {key}")
    if all(f.get("optional") for f in feeds):
        raise SystemExit("compose: at least one feed must be required (not optional)")
    regen = regenerate(catalog_path)
    if catalog_path == DEFAULT_CATALOG:
        up, fetch = "docker compose up", "scripts/fetch-data.sh"
    else:
        up = f"docker compose -f {out_name or cs['file']} up"
        fetch = f"CATALOG={catalog_path} scripts/fetch-data.sh"
    data_dir, no_bicycles = cs["data_dir"], cs["no_bicycles_file"]
    project = f"name: {cs['project']}\n\n" if cs["project"] else ""
    closed_areas = f"""\
      # Areas where nobody may take a bicycle, not even pushed.
      TM_NO_BICYCLES_FILE: {yq(no_bicycles)}
""" if no_bicycles else ""
    region = f"      VITE_TM_REGION: {yq(cs['region'])}\n" if cs["region"] else ""
    services = "".join(graph_service(f, f is feeds[0]) for f in feeds)
    graphs = ",\n        ".join(
        f"{f['id']}{'?' if f.get('optional') else ''}=http://{f['service']}:{int(f['port'])}" for f in feeds
    )
    files = "".join(f"      - ./{path}:/app/{path}:ro\n" for path in (no_bicycles, SHARING_CATALOG) if path)
    # A graph that cannot start (its file failed to download) only warns; the core
    # then lists it in /info unavailable_graphs.
    waits = "".join(
        f"      {f['service']}:\n        condition: service_healthy\n"
        + ("        required: false\n" if f.get("optional") else "")
        for f in feeds
    )
    script = "fetch('http://127.0.0.1:5173').then(r=>process.exit(r.ok?0:1)).catch(()=>process.exit(1))"
    web_test = f'["CMD-SHELL", {yq(f"node -e {yq(script)}")}]'
    return f"""\
# GENERATED by {regen} from {catalog_path}. Do not edit by hand;
# run `{regen}` to regenerate (`{regen} --check` fails when stale).
#
# Every catalog feed ({len(feeds)} open graphs).
# Run with: {up} --build
#
# One tm-graph service per feed (same image, different env), the core
# planning across all of them on the whole-extract walk network, and the web
# dev server. Needs {data_dir}/ from {fetch}. Open http://localhost:5173
# /health returns HTTP 200 with status "loading" while data loads, so the
# checks look for "ok". The core waits for every graph, the web for the core;
# an optional graph that fails to start (missing file) is skipped with a warning.
# The graph image is built once (by the first graph service); the other
# graph services only reference {GRAPH_IMAGE} (pull_policy: never).
# Static TM_GRAPHS is the source of truth; graph self-registration
# (docs/internals/hot-reload.md) is not enabled here.
{project}\
x-graph: &graph
  image: {GRAPH_IMAGE}
  pull_policy: never
  volumes:
    - ./{data_dir}:/app/data:ro

services:
{services}\
  core:
    build:
      context: .
      dockerfile: Dockerfile.rust
      args:
        BIN: tm-core
    image: transitmesh-core
    environment:
      TM_CORE_ADDR: "0.0.0.0:8080"
      TM_OSM_PATH: {yq(CORE_OSM_PATH)}
      # Municipalities, for the town of every place; without the file there is none.
      TM_BOUNDARIES_PATH: {yq(CORE_BOUNDARIES_PATH)}
      # Where an own vehicle can be left; without the file no car can.
      TM_PARKING_PATH: {yq(CORE_PARKING_PATH)}
{closed_areas}\
      # Shared vehicles, read live from public GBFS feeds; empty turns them off.
      TM_SHARING_FILE: {yq(SHARING_CATALOG)}
      # id=url per graph; id?=url marks a graph flagged optional in the catalog.
      TM_GRAPHS: >-
        {graphs}
    volumes:
      - ./{data_dir}:/app/data:ro
{files}\
    depends_on:
{waits}\
    ports:
      - "8080:8080"
{healthcheck(health_test(8080), retries=60, start_period=120)}
  web:
    build:
      context: .
      dockerfile: Dockerfile.web
    image: transitmesh-web
    environment:
      TM_CORE_URL: http://core:8080
{region}\
    depends_on:
      core:
        condition: service_healthy
    ports:
      - "5173:5173"
{healthcheck(web_test, retries=12, start_period=20, interval=5, timeout=3)}"""


def repo_rel(path):
    """Repo-relative form of a path inside the repo, for generated headers."""
    path = os.path.abspath(path)
    return os.path.relpath(path, REPO) if path.startswith(REPO + os.sep) else path


def cmd_compose(args):
    catalog = load_catalog(args.catalog)
    path = args.output or os.path.join(REPO, compose_settings(catalog)["file"])
    catalog_path, name = repo_rel(args.catalog), repo_rel(path)
    text = compose_text(catalog, os.path.basename(path), catalog_path)
    try:
        with open(path, encoding="utf-8") as f:
            current = f.read()
    except OSError:
        current = None
    if current == text:
        log(f"compose: {name} up to date")
        return
    if args.check:
        log(f"compose: stale {name}: run {regenerate(catalog_path)}")
        sys.exit(1)
    with open(path, "w", encoding="utf-8") as f:
        f.write(text)
    log(f"compose: wrote {name}")


def cmd_list(args):
    """One tab-separated line per feed for shell scripts (scripts/dev.sh)."""
    catalog = load_catalog(args.catalog)
    cols = ("id", "port", "file", "optional", "feed_name", "licence_name", "licence_url")
    for f in selected(catalog, args.only):
        values = [("1" if f.get("optional") else "0") if c == "optional" else str(f[c]) for c in cols]
        values += [credit(f), realtime(f)]
        if any(ch in v for v in values for ch in "\t\n\r"):
            raise SystemExit(f"{f['id']}: tab or newline in a catalog field")
        print("\t".join(values))


def cmd_get(args):
    value = load_catalog(args.catalog)
    try:
        for key in args.key.split("."):
            value = value[int(key)] if isinstance(value, list) else value[key]
    except (KeyError, IndexError, ValueError):
        if args.default is None:
            raise SystemExit(f"{args.key}: not in {args.catalog}")
        value = args.default
    print(value if not isinstance(value, (dict, list)) else json.dumps(value))


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--catalog", default=os.path.join(REPO, "feeds", "catalog.json"))
    p.add_argument("--data-dir", help="default: the catalog's compose.data_dir, else data/")
    sub = p.add_subparsers(dest="cmd", required=True)

    g = sub.add_parser("get")
    g.add_argument("key")
    g.add_argument("--default", help="printed when the key is missing")
    g.set_defaults(fn=cmd_get)

    g = sub.add_parser("gtfs")
    g.add_argument("--force", action="store_true")
    g.add_argument("--only")
    g.add_argument("--report", help="file for what was done with each feed")
    g.set_defaults(fn=cmd_gtfs)

    load = argparse.ArgumentParser(add_help=False)
    load.add_argument("--binary", default=os.path.join(REPO, "target", "release", "tm-graph"))
    load.add_argument("--port", type=int, default=9301)
    load.add_argument("--timeout", type=float, default=300)
    load.add_argument("--only")

    g = sub.add_parser("smoke", parents=[load])
    g.add_argument("--report", required=True)
    g.set_defaults(fn=cmd_smoke)

    g = sub.add_parser("renew", parents=[load], help="put new timetables in place of the old ones")
    g.add_argument("--restart", help="command that restarts the graph of a renewed feed")
    g.set_defaults(fn=cmd_renew)

    g = sub.add_parser("stop-bbox")
    g.add_argument("zip")
    g.add_argument("--pad", type=float, default=0.0)
    g.set_defaults(fn=cmd_stop_bbox)

    g = sub.add_parser("cells")
    g.add_argument("out")
    g.add_argument("--cell-deg", type=float, default=0.02)
    g.add_argument("--margin-m", type=float, default=1500)
    g.add_argument("--only")
    g.set_defaults(fn=cmd_cells)

    g = sub.add_parser("compose", help="write docker-compose.yml (or catalog compose.file)")
    g.add_argument("-o", "--output", help="write only this file (default: docker-compose.yml or compose.file)")
    g.add_argument("--check", action="store_true", help="fail if the file differs from the catalog")
    g.set_defaults(fn=cmd_compose)

    g = sub.add_parser("list", help="tab-separated feed list for scripts")
    g.add_argument("--only")
    g.set_defaults(fn=cmd_list)

    args = p.parse_args()
    if args.data_dir is None:
        # stop-bbox reads only its zip: it must not need a catalog.
        catalog = None if args.cmd == "stop-bbox" else load_catalog(args.catalog)
        rel_dir = compose_settings(catalog or {})["data_dir"]
        args.data_dir = os.path.join(REPO, rel_dir)
    args.data_dir = os.path.abspath(args.data_dir)
    args.fn(args)


if __name__ == "__main__":
    main()
