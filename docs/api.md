# APIs for client applications

Connect your app to the core, the service that plans journeys across timetable feeds. Both APIs use port 8080 by default.

- **gRPC** provides the full set of client operations, including journey planning, itinerary updates, stop search, departure boards, trip details, vehicle positions and shared vehicles. Browsers can call the same methods directly over gRPC-web.
- The [**JSON API**](api-json.md) supports journey planning, stop queries by area and server status over HTTP. You can use it from `curl` or a script.

The [gRPC reference](https://justcris654.github.io/TransitMesh/api/plan.html) groups methods by task and documents each message and field. The site generates these pages from the [protocol buffer definitions](../proto/transitmesh/v1/). See the [API contract](contracts.md#36-grpc-api) for detailed rules, including how the core identifies duplicate train departures.

## Make your first call

The core supports gRPC server reflection, so [`grpcurl`](https://github.com/fullstorydev/grpcurl) can discover the services and call methods without local schema files. List the services, then search for stops by name.

```bash
grpcurl -plaintext 127.0.0.1:8080 list
grpcurl -plaintext -d '{"query": "longwy bas", "limit": 3}' \
  127.0.0.1:8080 transitmesh.v1.MobilityService/SearchStops
```

You can also try each method in a browser at <http://127.0.0.1:8080/>.

To build an app, generate a client from the protocol buffer definitions using the tools for your language. The [web app](../web/README.md) uses `buf` and Connect. See `web/src/api/client.ts` for a complete browser client.

## Choose a method

A place groups stops that travellers recognise as a single stop or station, even if several feeds serve it.

| Task | Method |
| --- | --- |
| Suggest places as the user types | `SearchStops` |
| Plan a journey | `Plan` |
| Plan a round trip with a minimum stay and a choice of returns | `PlanRoundTrip` |
| Track the selected itinerary | `RefreshItinerary` every 20 to 60 seconds |
| Display departures at a stop or station | `ListDepartures` |
| Show places on a map | `ListPlacesInBbox` |
| Retrieve a trip and its full stop sequence | `GetTrip` |
| Show public transport vehicles, shared vehicles and rental stations | `ListVehiclePositions`, `ListSharingVehicles`, `ListSharingStations` |
| Get coverage, feeds and required credits | `GetInfo` |

## Identifiers, times and units

- A feed is the timetable dataset for a network. Identify each stop, route or trip by its ID together with the `feed_id`. Treat the publisher's IDs as opaque strings. Compare them for equality without interpreting their contents.
- The core returns RFC 3339 timestamps with the local UTC offset at each stop, for example `2027-01-12T08:06:00+01:00`. Display the local time as supplied. Offsets can differ within an itinerary.
- Durations are in seconds (`_s`) and distances in metres (`_m`).
- The JSON output of `grpcurl` uses lower camel case for field names such as `feedId` and normally omits fields with default values.
- Each leg's geometry is an encoded polyline with precision 5.

## Pagination

For paginated methods, copy `next_page_token` from the response into `page_token` in the next request. Keep the other fields unchanged. Stop when the response token is empty or absent.

Treat tokens as opaque. They remain valid across planner rebuilds. If a feed update removes the previous page's last trip from the route, `ListRouteTrips` can reject the token with `INVALID_ARGUMENT`. Restart from the first page. See the [pagination rules](contracts.md#36-grpc-api).

## Errors

An application error includes a gRPC status and a more specific [API error code](contracts.md#11-errors) in the `tm-error-code` trailer. Errors from the gRPC layer itself carry only the status. Examples include an expired `grpc-timeout`, an oversized or malformed message and an unknown method. See the [gRPC contract](contracts.md#36-grpc-api) for details.

| gRPC status | API error code | Meaning |
| --- | --- | --- |
| `INVALID_ARGUMENT` | `invalid_request` | A required field is missing or a value is malformed or out of range. |
| `NOT_FOUND` | `not_found` | The requested stop, route or trip is unknown. |
| `FAILED_PRECONDITION` | `outside_coverage` | The core cannot link the origin or destination to the street network. |
| `FAILED_PRECONDITION` | `date_out_of_range` | The date falls outside every feed's validity period. If the search finds no itinerary, this error also applies when none of the feeds near the origin, or none of those near the destination, covers the date. The message includes the validity dates. |
| `RESOURCE_EXHAUSTED` | `too_many_requests` | The search queue is full. The `retry-after` trailer gives the wait in seconds. |
| `UNAVAILABLE` | `not_ready` | The core is still loading. |
| `UNAVAILABLE` | `graph_unavailable` | The core could not complete the request without data from a graph that did not respond. Retry later. |
| `DEADLINE_EXCEEDED` | `timeout` | The planning request exceeded the 30-second limit, including queue time. |
| `INTERNAL` | `internal` | The server encountered an internal error. |

For an unknown feed, the core returns `NOT_FOUND` in `GetStop`, `GetTrip` and `ListRouteTrips`. Other methods generally reject an unknown feed filter with `INVALID_ARGUMENT`. Methods that accept a list of stops tolerate unknown feeds and stops. When refreshing an itinerary, the core reports unavailable transit legs (rides) individually. See [feed and stop lookup rules](contracts.md#36-grpc-api).

A successful search can return an empty list of itineraries. If a graph fails, the core can still return results from the remaining graphs. `Plan`, `PlanRoundTrip` and `ListDepartures` report partial failures in `warnings`.

## Display data credits

Read `attributions` from `GetInfo` and display the publishers' credits alongside the map or search results.
