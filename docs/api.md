# API for apps

An app talks to the core only, on one port, by default 8080. There are two APIs:

- **gRPC** has everything: plans, a journey under way, stops, departures, trips, live vehicles, shared vehicles. A browser uses the same methods with gRPC-web, without a proxy in between.
- **JSON** over HTTP has the plan, the stops of an area and the state of the server. It is handy for `curl` and scripts, and has [a page of its own](api-json.md).

The documentation site has a page for each group of methods, [from the plan on](https://justcris654.github.io/TransitMesh/api/plan.html), with every message and field. The pages are made from the comments of the [proto files](../proto/transitmesh/v1/). For the exact rules, for example what makes two departures the same train, see the [contract](contracts.md#36-grpc-api).

## The first call

The core describes itself, so tools such as [`grpcurl`](https://github.com/fullstorydev/grpcurl) need no files:

```bash
grpcurl -plaintext 127.0.0.1:8080 list
grpcurl -plaintext -d '{"query": "longwy bas", "limit": 3}' \
  127.0.0.1:8080 transitmesh.v1.MobilityService/SearchStops
```

In the browser, <http://127.0.0.1:8080/> has a form for every method.

For an app, generate the client from the proto files with the tools of your language. The [web app](../web/README.md) does it with `buf` and Connect: `web/src/api/client.ts` is a complete example of a client for the browser.

## Which method for what

| You want to | Method |
| --- | --- |
| Suggest places while somebody types | `SearchStops` |
| Find journeys | `Plan` |
| Follow the chosen journey | `RefreshItinerary`, every 20 to 60 seconds |
| Show the board of a stop or a station | `ListDepartures` |
| Show stations on a map | `ListPlacesInBbox` |
| Show one trip with all its stops | `GetTrip` |
| Show what moves now | `ListVehiclePositions`, `ListSharingVehicles`, `ListSharingStations` |
| Know the area, the networks and the credits to show | `GetInfo` |

## Names and times

- An id is unique inside one network. A stop, a line or a trip is always named together with its `feed_id`. The ids are those of the publisher: compare them, and do not read anything into them.
- Times are text in RFC 3339 with the offset at the stop, such as `2027-01-12T08:06:00+01:00`. An app shows the clock time as it is written. Two times of one journey can have different offsets.
- Durations are in seconds (`_s`) and distances in metres (`_m`).
- In JSON, as `grpcurl` writes it, the fields of gRPC have names like `feedId`, and fields with a default value are left out.
- The geometry of a leg is an encoded polyline with precision 5.

## Pages

A list comes in pages. Send the `next_page_token` of an answer as `page_token` of the next request, with the other fields unchanged, until it comes back empty. A token usually stays valid when a network changes. `ListRouteTrips` can refuse one with `INVALID_ARGUMENT` when the line has other trips now: start again from the first page. The [contract](contracts.md#36-grpc-api) has the rule.

## Errors

A call that fails has a gRPC status, and in the trailer `tm-error-code` the [code of the error](contracts.md#11-errors), which says more. An error of gRPC itself has only the status: a call that takes longer than its own `grpc-timeout`, a message that is too large or cannot be decoded, a method that does not exist ([contract](contracts.md#36-grpc-api)).

- `INVALID_ARGUMENT`, `invalid_request`: a field is missing, malformed or out of range.
- `NOT_FOUND`, `not_found`: there is no such stop, line or trip. An unknown network is `NOT_FOUND` only in `GetStop`, `GetTrip` and `ListRouteTrips`. Other calls answer `INVALID_ARGUMENT`, and those that take a list of stops go on without it ([contract](contracts.md#36-grpc-api)).
- `FAILED_PRECONDITION`, `outside_coverage`: an end of the journey is off the street map.
- `FAILED_PRECONDITION`, `date_out_of_range`: no timetable near one of the ends covers the date. The message has the dates.
- `RESOURCE_EXHAUSTED`, `too_many_requests`: too many searches at once. The trailer `retry-after` has the seconds to wait.
- `UNAVAILABLE`, `not_ready`: the core is loading.
- `UNAVAILABLE`, `graph_unavailable`: no network that the call needs has answered. Try again later.
- `DEADLINE_EXCEEDED`, `timeout`: a search took longer than 30 seconds.
- `INTERNAL`, `internal`: anything else.

A journey that cannot be found is no error: the list is empty. When one network does not answer, `Plan` and `ListDepartures` go on without it and say so in `warnings`.

## Show the credits

`GetInfo` has the texts that the publishers of the data want to be shown, in `attributions`. Put them where people see the map or the results.
