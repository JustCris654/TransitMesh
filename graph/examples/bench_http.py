"""Warm HTTP benchmark for the M2 ACTV workload (start the release server first)."""

import http.client
import json
import math
import statistics
import sys
import time


def request(conn, path, body=None):
    conn.request("GET" if body is None else "POST", "/v1/" + path, body,
                 {"Content-Type": "application/json"})
    response = conn.getresponse()
    data = response.read()
    if response.status != 200:
        raise RuntimeError((response.status, data))
    return data


def measure(conn, label, path, payload):
    body = json.dumps(payload).encode()
    for _ in range(3):
        request(conn, path, body)
    times = []
    for _ in range(20):
        start = time.perf_counter_ns()
        data = request(conn, path, body)
        times.append((time.perf_counter_ns() - start) / 1e6)
    print(f"{label}: {statistics.median(times):.2f} ms, {len(data)} bytes")
    return json.loads(data)


def benchmark(conn):
    stops = json.loads(request(conn, "stops"))["stops"]
    stops.sort(key=lambda s: ((s["lon"] - 12.2316) * math.cos(math.radians(45.4826))) ** 2
               + (s["lat"] - 45.4826) ** 2)
    for count in (50, 200, 500):
        for hours in (2, 4):
            payload = dict(stop_ids=[s["stop_id"] for s in stops[:count]], date="2026-11-30",
                           from_time=25200, to_time=25200 + hours * 3600)
            response = measure(conn, f"{count} stops, {hours} h", "patterns-by-stops", payload)
            if count == 50 and hours == 2:
                segments = [dict(trip_id=p["trips"][0]["trip_id"], from_index=0,
                                 to_index=len(p["stop_ids"]) - 1)
                            for p in response["patterns"][:10]]
    measure(conn, "10 full trips", "trip-segments", dict(segments=segments))


if __name__ == "__main__":
    benchmark(http.client.HTTPConnection(sys.argv[1] if len(sys.argv) > 1 else "localhost:8081"))
