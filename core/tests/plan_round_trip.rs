//! Round trips over gRPC. The two streets at the ends of the route are disconnected,
//! so a walk cannot mask an absent return.

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use axum::http::StatusCode;
use axum::middleware::{from_fn, Next};
use axum::response::IntoResponse;
use chrono::{DateTime, Duration, FixedOffset};
use common::*;
use tm_core::mock_graph::{self, MockGraph, MockGraphData};
use tm_graph::realtime::{CallUpdate, Prediction, Snapshot, TripChange};
use tm_proto::v1::planner_service_client::PlannerServiceClient;
use tm_proto::v1::*;
use tonic::transport::Channel;
use tonic::Code;

type Client = PlannerServiceClient<Channel>;

const DAY: &str = "2026-12-16";
const A: [f64; 2] = [12.2464, 45.49];
const B: [f64; 2] = [12.5464, 45.49];

fn point([lon, lat]: [f64; 2]) -> Option<LatLon> {
    Some(LatLon { lat, lon })
}

fn request(time: &str) -> PlanRequest {
    PlanRequest {
        from: point(A),
        to: point(B),
        departure: format!("{DAY}T{time}"),
        ..Default::default()
    }
}

fn round(outbound: PlanRequest, minimum_stay_s: u32) -> PlanRoundTripRequest {
    PlanRoundTripRequest { outbound: Some(outbound), minimum_stay_s }
}

fn instant(raw: &str) -> DateTime<FixedOffset> {
    DateTime::parse_from_rfc3339(raw).unwrap()
}

fn ride(it: &Itinerary) -> &Leg {
    it.legs.iter().find(|l| l.trip_id.is_some()).unwrap()
}

async fn plan(client: &mut Client, request: PlanRoundTripRequest) -> PlanRoundTripResponse {
    let stay = Duration::seconds(request.minimum_stay_s.into());
    let result = client.plan_round_trip(request).await.unwrap().into_inner();
    for group in &result.groups {
        assert!(result.outbound_found && !group.returns.is_empty());
        let outbound = group.outbound.as_ref().unwrap();
        let ready = instant(&outbound.legs.last().unwrap().arrival) + stay;
        for back in &group.returns {
            assert!(instant(&back.legs[0].departure) >= ready);
            let first = back.legs.iter().find(|l| l.trip_id.is_some());
            for other in first.into_iter().flat_map(|l| &l.alternatives) {
                assert!(
                    instant(&other.departure) - Duration::seconds(other.walk_before_s().into())
                        >= ready
                );
            }
        }
    }
    result
}

async fn client(graphs: &[(&str, String)]) -> Client {
    let core = start_core(config(graphs, town_path())).await;
    Client::new(connect(tm_core::app(core)).await)
}

fn gym() -> tm_graph::AppState {
    let feed = load_feed(
        "gym",
        &[("A", A[1], A[0]), ("B", B[1], B[0])],
        &["R"],
        &[
            ("R,ALL,T1,,,", &[("A", "17:10:00"), ("B", "17:23:36")]),
            ("R,ALL,T2,,,", &[("A", "17:20:00"), ("B", "17:33:36")]),
            ("R,ALL,T3,,,", &[("A", "17:30:00"), ("B", "17:43:36")]),
            ("R,ALL,U0,,,", &[("B", "20:06:23"), ("A", "20:20:00")]),
            ("R,ALL,U1,,,", &[("B", "20:06:24"), ("A", "20:20:01")]),
            ("R,ALL,U2,,,", &[("B", "20:16:24"), ("A", "20:30:00")]),
            ("R,ALL,U3,,,", &[("B", "20:36:24"), ("A", "20:50:00")]),
        ],
    );
    tm_graph::AppState::ready(feed)
}

#[tokio::test]
async fn the_stay_includes_neither_walk_and_uses_the_predicted_arrival() {
    let live = gym();
    let mut client = client(&[("gym", serve(tm_graph::app(live.clone())).await)]).await;
    // Each walk takes 384 seconds. U0 would cut the stay short by one second.
    let outbound = PlanRequest {
        from: point(town(0, 0)),
        to: point([12.5528, 45.49]),
        walk_steps: true,
        leg_alternatives: true,
        ..request("17:00")
    };
    let trip = round(outbound.clone(), 9000);
    let result = plan(&mut client, trip.clone()).await;
    assert!(result.warnings.is_empty());
    let [first, second, third] = &result.groups[..] else { panic!("expected three groups") };
    let ids = |g: &RoundTripGroup| {
        g.returns.iter().map(|i| ride(i).trip_id().to_string()).collect::<Vec<_>>()
    };
    assert_eq!(ids(first), ["U1", "U2", "U3"]);
    assert_eq!(ids(second), ["U2", "U3"]);
    assert_eq!(ids(third), ["U3"]);
    let there = first.outbound.as_ref().unwrap();
    assert_eq!(there.arrival, "2026-12-16T17:30:00+01:00");
    assert_eq!(first.returns[0].departure, "2026-12-16T20:00:00+01:00");
    assert!(!first.returns[0].legs[0].steps.is_empty());
    assert!(!ride(&first.returns[0]).alternatives.is_empty());
    let one_way = client.plan(outbound.clone()).await.unwrap().into_inner();
    assert_eq!(one_way.itineraries[0], *there);

    let fast = PlanRequest { walk_speed_mps: Some(2.0), ..outbound };
    let result = plan(&mut client, round(fast, 9000)).await;
    let group = &result.groups[0];
    assert_eq!(group.outbound.as_ref().unwrap().legs[2].duration_s, 250);
    assert_eq!(group.returns[0].legs[0].duration_s, 250);
    assert_eq!(ride(&group.returns[0]).trip_id(), "U0");

    let call = CallUpdate { arrival: Some(Prediction::Delay(60)), ..Default::default() };
    let trips = vec![trip_update("T1", DAY, TripChange::Updated, vec![call])];
    set_realtime(&live, Snapshot { trips, ..Default::default() });
    let updated = plan(&mut client, trip).await;
    let delayed = updated
        .groups
        .iter()
        .find(|g| ride(g.outbound.as_ref().unwrap()).trip_id() == "T1")
        .unwrap();
    assert_eq!(delayed.outbound.as_ref().unwrap().arrival, "2026-12-16T17:31:00+01:00");
    assert_eq!(ids(delayed), ["U2", "U3"]);
}

/// Buses every ten minutes from 06:00 to 08:50. Each takes four minutes.
/// The last day of the feed has no fallback to tomorrow's departures.
fn shuttle(first_back: i32, count: usize) -> MockGraphData {
    let [mut data, ..] = mock_graph::multi_fixture();
    data.feed.valid_to = DAY.parse().unwrap();
    for (stop, [lon, lat]) in data.stops.iter_mut().zip([A, B]) {
        (stop.lon, stop.lat) = (lon, lat);
    }
    let mut back = data.patterns[0].clone();
    back.pattern_id = "back".into();
    back.stop_ids.reverse();
    back.trips.truncate(count);
    for (i, trip) in back.trips.iter_mut().enumerate() {
        let start = first_back + 600 * i as i32;
        trip.trip_id = format!("U{i}");
        trip.departures = vec![start, start + 240];
        trip.arrivals.clone_from(&trip.departures);
    }
    data.patterns.push(back);
    data
}

async fn mock_client(data: MockGraphData) -> (MockGraph, Client) {
    let graph = spawn(data).await;
    let client = client(&[("bus-a", graph.url())]).await;
    (graph, client)
}

#[tokio::test]
async fn the_only_compatible_outbound_can_be_beyond_the_five_one_way_results() {
    let (_graph, mut client) = mock_client(shuttle(9 * 3600 + 240, 1)).await;
    let outbound = PlanRequest { arrive_by: true, max_itineraries: Some(5), ..request("08:54") };
    let one_way = client.plan(outbound.clone()).await.unwrap().into_inner();
    assert_eq!(one_way.itineraries.len(), 5);
    assert!(one_way.itineraries.iter().all(|i| &i.arrival[11..16] > "08:04"));
    let trip =
        plan(&mut client, round(PlanRequest { max_itineraries: None, ..outbound }, 3600)).await;
    assert_eq!(trip.groups.len(), 1);
    let group = &trip.groups[0];
    assert_eq!(group.outbound.as_ref().unwrap().arrival, "2026-12-16T08:04:00+01:00");
    assert_eq!(group.returns[0].departure, "2026-12-16T09:04:00+01:00");
}

#[tokio::test]
async fn both_places_are_reversed_and_the_return_can_use_yesterdays_service() {
    let mut data = shuttle(24 * 3600 + 600, 2);
    data.feed.valid_to = "2026-12-17".parse().unwrap();
    let (_graph, mut client) = mock_client(data).await;
    let place = |id: &str| Some(StopRef { feed_id: "bus-a".into(), stop_id: id.into() });
    let outbound = PlanRequest {
        // Both stops would exceed the allowed walk without the named places.
        from: point(town(0, 0)),
        to: point([12.5528, 45.49]),
        from_place: place("1"),
        to_place: place("2"),
        max_access_m: Some(100),
        ..request("08:50")
    };
    let result = plan(&mut client, round(outbound, 15 * 3600 + 16 * 60)).await;
    let group = &result.groups[0];
    assert_eq!(group.outbound.as_ref().unwrap().walk_distance_m, 0);
    let back = &group.returns[0];
    assert_eq!(back.walk_distance_m, 0);
    assert_eq!(back.departure, "2026-12-17T00:10:00+01:00");
    assert_eq!(ride(back).service_date(), DAY);
}

#[tokio::test]
async fn an_exclusion_an_absent_return_and_a_failed_graph_have_distinct_answers() {
    let (graph, mut client) = mock_client(shuttle(7 * 3600, 1)).await;
    let normal = round(request("06:00"), 3600);
    let result = plan(&mut client, normal.clone()).await;
    assert!(result.outbound_found && result.groups.is_empty() && result.warnings.is_empty());

    let excluded = PlanRequest { avoid_modes: vec![Mode::Bus.into()], ..request("06:00") };
    let result = plan(&mut client, round(excluded, 3600)).await;
    assert!(!result.outbound_found && result.groups.is_empty() && result.warnings.is_empty());

    graph.set_down(true);
    let failure = client.plan_round_trip(normal).await.unwrap_err();
    assert_eq!(failure.code(), Code::Unavailable);
    assert_eq!(failure.metadata().get("tm-error-code").unwrap(), "graph_unavailable");
}

#[tokio::test]
async fn a_failed_return_search_is_not_a_lack_of_service() {
    let calls = Arc::new(AtomicUsize::new(0));
    let fail_second = from_fn(move |request: axum::extract::Request, next: Next| {
        let calls = calls.clone();
        async move {
            if request.uri().path() == "/v1/trip-segments"
                && calls.fetch_add(1, Ordering::SeqCst) == 1
            {
                return StatusCode::SERVICE_UNAVAILABLE.into_response();
            }
            next.run(request).await
        }
    });
    let mut client = client(&[("gym", serve(tm_graph::app(gym()).layer(fail_second)).await)]).await;
    let failure = client.plan_round_trip(round(request("17:00"), 9000)).await.unwrap_err();
    assert_eq!(failure.code(), Code::Unavailable);
}

#[tokio::test]
async fn a_missing_return_date_does_not_remove_other_groups() {
    let (_graph, mut client) = mock_client(shuttle(23 * 3600 + 58 * 60, 1)).await;
    let result = plan(&mut client, round(request("08:30"), 15 * 3600 + 20 * 60)).await;
    assert_eq!(result.groups.len(), 1);
    assert_eq!(result.warnings.len(), 1);
    assert_eq!(result.warnings[0].code(), plan_warning::Code::GraphOutOfRange);
    let missing = client.plan_round_trip(round(request("08:30"), 16 * 3600)).await.unwrap_err();
    assert_eq!(missing.code(), Code::FailedPrecondition);
    assert_eq!(missing.metadata().get("tm-error-code").unwrap(), "date_out_of_range");
}

#[tokio::test]
async fn several_outbound_times_share_one_return_timetable_and_segment_request() {
    let (graph, mut client) = mock_client(shuttle(7 * 3600 + 1800, 18)).await;
    let outbound =
        PlanRequest { max_itineraries: Some(5), max_transfers: Some(0), ..request("06:00") };
    let before = graph.call_count();
    let result = plan(&mut client, round(outbound, 3600)).await;
    assert_eq!(result.groups.len(), 5);
    assert!(result.groups.iter().all(|g| g.returns.len() == 5));
    // One calendar check, then one pattern request and one segment request per direction.
    assert_eq!(graph.call_count() - before, 5);
    let asked = graph.asked.lock().unwrap();
    assert_eq!(asked.len(), 2);
    assert_eq!(asked[0].stop_ids, ["1"]);
    assert_eq!(asked[1].stop_ids, ["2"]);
}

#[tokio::test]
async fn invalid_round_trip_requests_fail_before_any_search() {
    let (graph, mut client) = mock_client(shuttle(8 * 3600, 2)).await;
    let invalid = |out| round(out, 60);
    let parked = OwnVehicle {
        mode: Mode::Car.into(),
        uses: vec![own_vehicle::Use::Park.into()],
        parked_at: point(A),
        ..Default::default()
    };
    let ask = request("06:00");
    let riding = OnBoard {
        feed_id: "bus-a".into(),
        trip_id: "BA00".into(),
        service_date: DAY.into(),
        next_index: 1,
    };
    let before = graph.call_count();
    for bad in [
        PlanRoundTripRequest { outbound: None, minimum_stay_s: 60 },
        round(ask.clone(), 0),
        invalid(PlanRequest { on_board: Some(riding), ..ask.clone() }),
        invalid(PlanRequest { own_vehicle: Some(parked), ..ask.clone() }),
        invalid(PlanRequest { max_itineraries: Some(6), ..ask.clone() }),
        invalid(PlanRequest { walk_speed_mps: Some(0.0), ..ask.clone() }),
        invalid(PlanRequest { arrive_by: true, departure: String::new(), ..ask }),
    ] {
        let error = client.plan_round_trip(bad).await.unwrap_err();
        assert_eq!(error.code(), Code::InvalidArgument);
        assert_eq!(error.metadata().get("tm-error-code").unwrap(), "invalid_request");
    }
    assert_eq!(graph.call_count(), before);
}

#[tokio::test]
async fn saving_one_minute_with_a_transfer_can_make_the_last_return() {
    let feed = load_feed(
        "last",
        &[("A", A[1], A[0]), ("B", B[1], B[0]), ("C", 45.49, 12.2912)],
        &["R"],
        &[
            ("R,ALL,first,,,", &[("A", "17:00:00"), ("C", "17:10:00")]),
            ("R,ALL,second,,,", &[("C", "17:12:00"), ("B", "17:20:00")]),
            ("R,ALL,direct,,,", &[("A", "17:02:00"), ("B", "17:21:00")]),
            ("R,ALL,last,,,", &[("B", "19:50:00"), ("A", "20:05:00")]),
        ],
    );
    let mut client = client(&[("last", serve(graph(feed)).await)]).await;
    let outbound = PlanRequest { departure: "2027-12-31T17:00".into(), ..request("17:00") };
    let one_way = client.plan(outbound.clone()).await.unwrap().into_inner();
    assert_eq!(one_way.itineraries.len(), 1);
    assert_eq!(ride(&one_way.itineraries[0]).trip_id(), "direct");
    let result = plan(&mut client, round(outbound.clone(), 9000)).await;
    assert_eq!(result.groups.len(), 1);
    assert_eq!(result.groups[0].outbound.as_ref().unwrap().transfers, 1);
    assert_eq!(ride(&result.groups[0].returns[0]).trip_id(), "last");
    // When both make the return, leaving two minutes later avoids the transfer.
    let both = plan(&mut client, round(outbound.clone(), 8940)).await;
    assert_eq!(both.groups.len(), 2);
    assert_eq!(ride(both.groups[0].outbound.as_ref().unwrap()).trip_id(), "direct");
    let direct = PlanRequest { max_transfers: Some(0), ..outbound };
    let result = plan(&mut client, round(direct, 9000)).await;
    assert!(result.outbound_found && result.groups.is_empty());
}

#[tokio::test]
async fn no_service_does_not_extend_the_same_timetable_once_per_arrival() {
    let (graph, mut client) = mock_client(shuttle(5 * 3600, 1)).await;
    let outbound =
        PlanRequest { max_itineraries: Some(5), max_transfers: Some(0), ..request("06:00") };
    let trip = plan(&mut client, round(outbound, 3600)).await;
    assert!(trip.outbound_found && trip.groups.is_empty());
    let requests = graph.asked.lock().unwrap();
    let intervals: Vec<_> =
        requests.iter().filter(|q| q.stop_ids == ["2"]).map(|q| (q.from_time, q.to_time)).collect();
    // The initial span exceeds three hours. Doubling it three times covers
    // the whole horizon of all ten possible return starts.
    assert!(intervals.len() <= 4, "{intervals:?}");
}

#[tokio::test]
async fn the_return_obeys_mode_and_transfer_limits() {
    let mut bus = shuttle(7 * 3600, 0);
    bus.patterns.truncate(1);
    let mock = spawn(bus).await;
    let rail = load_feed(
        "rail",
        &[("A", A[1], A[0]), ("B", B[1], B[0]), ("C", 45.49, 12.2912)],
        &["R"],
        &[
            ("R,ALL,first,,,", &[("B", "09:00:00"), ("C", "09:10:00")]),
            ("R,ALL,second,,,", &[("C", "09:12:00"), ("A", "09:20:00")]),
        ],
    );
    let mut client = client(&[("bus-a", mock.url()), ("rail", serve(graph(rail)).await)]).await;
    let ask = request("06:00");
    let result = plan(&mut client, round(ask.clone(), 3600)).await;
    assert_eq!(result.groups[0].returns[0].transfers, 1);
    for limited in [
        PlanRequest { max_transfers: Some(0), ..ask.clone() },
        PlanRequest { avoid_modes: vec![Mode::Rail.into()], ..ask },
    ] {
        let result = plan(&mut client, round(limited, 3600)).await;
        assert!(result.outbound_found && result.groups.is_empty());
    }
}

#[tokio::test]
async fn one_warning_covers_a_graph_missing_in_both_directions() {
    let working = spawn(shuttle(8 * 3600, 5)).await;
    let offline = spawn(shuttle(8 * 3600, 5).with_feed_id("offline")).await;
    let mut client = client(&[("bus-a", working.url()), ("offline", offline.url())]).await;
    offline.set_down(true);
    let trip = plan(&mut client, round(request("06:00"), 3600)).await;
    assert!(!trip.groups.is_empty());
    assert_eq!(trip.warnings.len(), 1);
    assert_eq!(trip.warnings[0].feed_id(), "offline");
    assert_eq!(trip.warnings[0].code(), plan_warning::Code::GraphUnavailable);
}

#[tokio::test]
async fn a_trip_in_overlapping_timetable_intervals_is_only_one_return() {
    // U0 arrives at the end of the first timetable interval at 10:50:46.
    let (_graph, mut client) = mock_client(shuttle(10 * 3600 + 46 * 60 + 46, 3)).await;
    let outbound = PlanRequest { search_window_s: Some(43200), ..request("06:00") };
    let trip = plan(&mut client, round(outbound, 3600)).await;
    assert_eq!(trip.groups.len(), 3);
    for group in trip.groups {
        let ids: Vec<_> = group.returns.iter().map(|i| ride(i).trip_id()).collect();
        assert_eq!(ids, ["U0", "U1", "U2"]);
    }
}

#[tokio::test]
async fn each_outbound_gets_its_own_inclusive_return_window() {
    let (_graph, mut client) = mock_client(shuttle(7 * 3600 + 240, 18)).await;
    let ask =
        PlanRequest { max_itineraries: Some(5), search_window_s: Some(1800), ..request("06:00") };
    let trip = plan(&mut client, round(ask, 3600)).await;
    assert_eq!(trip.groups.len(), 4);
    for group in trip.groups {
        let ready = instant(&group.outbound.unwrap().arrival) + Duration::hours(1);
        let minutes = group.returns.iter().map(|it| (instant(&it.departure) - ready).num_minutes());
        assert_eq!(minutes.collect::<Vec<_>>(), [0, 10, 20, 30]);
    }
}

#[tokio::test]
async fn the_last_return_can_require_arriving_well_before_the_deadline() {
    // The six latest arrivals, from 08:04 to 08:54, all miss the last bus.
    let (_graph, mut client) = mock_client(shuttle(8 * 3600 + 54 * 60, 1)).await;
    let ask = PlanRequest { arrive_by: true, ..request("08:54") };
    let trip = plan(&mut client, round(ask, 3600)).await;
    assert!(!trip.groups.is_empty() && trip.warnings.is_empty());
    assert_eq!(trip.groups[0].outbound.as_ref().unwrap().arrival, "2026-12-16T07:54:00+01:00");
    assert_eq!(trip.groups[0].returns[0].departure, "2026-12-16T08:54:00+01:00");
    let short = PlanRequest { arrive_by: true, search_window_s: Some(1800), ..request("08:54") };
    let trip = plan(&mut client, round(short, 3600)).await;
    assert!(trip.outbound_found && trip.groups.is_empty());
}

#[tokio::test]
async fn choose_a_copy_of_the_same_train_only_after_checking_the_stay() {
    let stops = [("A", A[1], A[0]), ("B", B[1], B[0])];
    let local = load_feed(
        "local-rail",
        &stops,
        &["L"],
        &[
            ("L,ALL,O1,,1,", &[("A", "09:50:00"), ("B", "10:00:00")]),
            ("L,ALL,O2,,2,", &[("A", "09:52:00"), ("B", "10:02:00")]),
            ("L,ALL,L,,101,", &[("B", "11:01:00"), ("A", "11:11:00")]),
        ],
    );
    let national = load_feed(
        "national-rail",
        &stops,
        &["N"],
        &[("N,ALL,N,,101,", &[("B", "11:02:00"), ("A", "11:12:00")])],
    );
    let mut client = client(&[
        ("local-rail", serve(graph(local)).await),
        ("national-rail", serve(graph(national)).await),
    ])
    .await;
    let trip = plan(&mut client, round(request("09:50"), 3600)).await;
    let trains = trip.groups.iter().map(|g| {
        assert_eq!(g.returns.len(), 1);
        (ride(g.outbound.as_ref().unwrap()).trip_id(), ride(&g.returns[0]).trip_id())
    });
    assert_eq!(trains.collect::<Vec<_>>(), [("O1", "L"), ("O2", "N")]);
}

#[tokio::test]
async fn reusing_time_bounds_keeps_the_same_outbounds_and_returns() {
    let graph = spawn(shuttle(7 * 3600 + 1500, 18)).await;
    let mut config = config(&[("bus-a", graph.url())], town_path());
    config.params.large_search = usize::MAX;
    let mut full = Client::new(connect(tm_core::app(start_core(config.clone()).await)).await);
    config.params.large_search = 0;
    let mut bounded = Client::new(connect(tm_core::app(start_core(config).await)).await);
    for (ask, count) in [
        (round(PlanRequest { max_itineraries: Some(5), ..request("06:00") }, 3600), 5),
        // Only arrivals before 06:45 can make the last return at 10:15.
        (round(PlanRequest { arrive_by: true, ..request("08:54") }, 12600), 3),
    ] {
        let expected = plan(&mut full, ask.clone()).await;
        assert_eq!(expected.groups.len(), count);
        assert_eq!(plan(&mut bounded, ask).await, expected);
    }
}

#[tokio::test]
async fn an_earlier_arrival_can_avoid_waiting_for_tomorrows_first_return() {
    let mut data = shuttle(8 * 3600 + 54 * 60, 1);
    data.feed.valid_to = "2026-12-17".parse().unwrap();
    let (_graph, mut client) = mock_client(data).await;
    let ask = PlanRequest { arrive_by: true, ..request("08:54") };
    let trip = plan(&mut client, round(ask, 3600)).await;
    assert_eq!(trip.groups[0].returns[0].departure, "2026-12-16T08:54:00+01:00");
}

#[tokio::test]
async fn the_earlier_copy_of_an_outbound_can_be_the_only_one_with_a_return() {
    let stops = [("A", A[1], A[0]), ("B", B[1], B[0])];
    let local = load_feed(
        "local-rail",
        &stops,
        &["L"],
        &[
            ("L,ALL,late,,101,", &[("A", "09:52:00"), ("B", "10:02:00")]),
            ("L,ALL,back,,102,", &[("B", "11:00:00"), ("A", "11:10:00")]),
        ],
    );
    let national = load_feed(
        "national-rail",
        &stops,
        &["N"],
        &[("N,ALL,early,,101,", &[("A", "09:50:00"), ("B", "10:00:00")])],
    );
    let mut client = client(&[
        ("local-rail", serve(graph(local)).await),
        ("national-rail", serve(graph(national)).await),
    ])
    .await;
    let ask = PlanRequest { departure: "2027-12-31T09:50".into(), ..request("09:50") };
    let trip = plan(&mut client, round(ask.clone(), 3600)).await;
    assert_eq!(trip.groups.len(), 1);
    assert_eq!(ride(trip.groups[0].outbound.as_ref().unwrap()).trip_id(), "early");
    let both = plan(&mut client, round(ask, 3000)).await;
    assert_eq!(both.groups.len(), 1);
}

#[tokio::test]
async fn earlier_return_probes_skip_departures_before_the_first_outbound_can_arrive() {
    // Service to B starts at 07:50. Many returns run before anyone from A
    // can finish a one-hour stay. Only the last one works.
    let mut data = shuttle(6 * 3600 + 54 * 60, 13);
    data.patterns[0].trips.drain(..11);
    let (_graph, mut client) = mock_client(data).await;
    let ask = PlanRequest { arrive_by: true, ..request("08:54") };
    let trip = plan(&mut client, round(ask, 3600)).await;
    assert_eq!(trip.groups.len(), 1);
    assert_eq!(trip.groups[0].outbound.as_ref().unwrap().arrival, "2026-12-16T07:54:00+01:00");
    assert_eq!(trip.groups[0].returns[0].departure, "2026-12-16T08:54:00+01:00");
}

#[tokio::test]
async fn the_earlier_return_search_can_begin_before_the_first_day_of_service() {
    let mut data = shuttle(8 * 3600 + 54 * 60, 1);
    data.feed.valid_from = data.feed.valid_to;
    let (_graph, mut client) = mock_client(data).await;
    let ask = PlanRequest { arrive_by: true, search_window_s: Some(43200), ..request("08:54") };
    let trip = plan(&mut client, round(ask, 3600)).await;
    assert_eq!(trip.groups[0].outbound.as_ref().unwrap().arrival, "2026-12-16T07:54:00+01:00");
    assert!(trip.warnings.is_empty());
}

#[tokio::test]
async fn even_a_one_minute_headway_can_determine_the_last_connection() {
    let mut data = shuttle(7 * 3600 + 240, 1);
    data.patterns[0].trips.truncate(2);
    let next = &mut data.patterns[0].trips[1];
    next.arrivals = vec![6 * 3600 + 60, 6 * 3600 + 300];
    next.departures.clone_from(&next.arrivals);
    let (_graph, mut client) = mock_client(data).await;
    let ask = PlanRequest { arrive_by: true, ..request("06:05") };
    let trip = plan(&mut client, round(ask, 3600)).await;
    assert_eq!(trip.groups.len(), 1);
    assert_eq!(trip.groups[0].outbound.as_ref().unwrap().arrival, "2026-12-16T06:04:00+01:00");
}

#[tokio::test]
async fn a_walk_or_a_bicycle_does_not_hide_an_earlier_bus_home() {
    for (end, usage) in [
        (town(0, 8), None),
        (town(2, 10), Some(own_vehicle::Use::WholeWay)),
        (B, Some(own_vehicle::Use::OnBoard)),
    ] {
        let mut data = shuttle(8 * 3600 + 54 * 60, 1);
        // Only the very first outbound takes a bicycle. Its return cutoff
        // does not apply to anyone leaving the bicycle at home.
        data.with_bicycles.insert("BA00".into());
        for (stop, [lon, lat]) in data.stops.iter_mut().zip([town(0, 0), end]) {
            (stop.lon, stop.lat) = (lon, lat);
        }
        let (_graph, mut client) = mock_client(data).await;
        let own_vehicle = usage.map(|u| OwnVehicle {
            mode: Mode::Bicycle.into(),
            uses: vec![u.into()],
            ..Default::default()
        });
        let ask = PlanRequest {
            from: point(town(0, 0)),
            to: point(end),
            arrive_by: true,
            own_vehicle,
            ..request("08:54")
        };
        let trip = plan(&mut client, round(ask, 3600)).await;
        let best = &trip.groups[0];
        assert_eq!(
            best.outbound.as_ref().unwrap().arrival,
            "2026-12-16T07:54:00+01:00",
            "{usage:?}"
        );
        assert_eq!(best.returns[0].arrival, "2026-12-16T08:58:00+01:00", "{usage:?}");
    }
}

#[tokio::test]
async fn a_park_and_ride_with_a_later_return_keeps_the_earlier_bus_option() {
    // In the second case both ways home require an earlier outbound,
    // with different cutoffs for the bus home and the bus to the car.
    let at = |h, m| h * 3600 + m * 60;
    for (to_home, to_parking) in [(at(8, 54), at(10, 10)), (at(7, 54), at(8, 54))] {
        let mut data = shuttle(to_home, 1);
        let home = town(2, 5);
        (data.stops[0].lon, data.stops[0].lat) = (home[0], home[1]);
        let station = tm_contract::graph::Stop {
            stop_id: "P".into(),
            name: "Station".into(),
            lat: 45.49,
            lon: 12.244,
            ..data.stops[0].clone()
        };
        data.stops.push(station);
        let mut to = data.patterns[0].clone();
        to.pattern_id = "from-parking".into();
        to.stop_ids[0] = "P".into();
        for trip in &mut to.trips {
            trip.trip_id.insert(0, 'P');
        }
        let mut back = data.patterns[1].clone();
        back.pattern_id = "to-parking".into();
        back.stop_ids[1] = "P".into();
        let run = &mut back.trips[0];
        run.trip_id = "to-parking".into();
        run.arrivals = vec![to_parking, to_parking + 1500];
        run.departures.clone_from(&run.arrivals);
        data.patterns.extend([to, back]);
        let graph = spawn(data).await;
        let mut config = config(&[("bus-a", graph.url())], town_path());
        config.parking_path = Some(parking_path());
        let mut client = Client::new(connect(tm_core::app(start_core(config).await)).await);
        let car = OwnVehicle {
            mode: Mode::Car.into(),
            uses: vec![own_vehicle::Use::Park.into()],
            ..Default::default()
        };
        let ask = PlanRequest {
            from: point(home),
            arrive_by: true,
            max_transfers: Some(0),
            own_vehicle: Some(car),
            ..request("08:54")
        };
        let trip = plan(&mut client, round(ask, 3600)).await;
        assert_eq!(ride(&trip.groups[0].returns[0]).trip_id(), "U0");
        assert_eq!(
            trip.groups[0].outbound.as_ref().unwrap().vehicle_use(),
            own_vehicle::Use::Unspecified
        );
    }
}

#[tokio::test]
async fn an_unrelated_calendar_cannot_turn_no_return_into_a_date_error() {
    let mut data = shuttle(5 * 3600, 0);
    data.patterns.truncate(1);
    data.feed.valid_from = data.feed.valid_to;
    let bus = spawn(data).await;
    let [_, _, far] = mock_graph::multi_fixture();
    let far = spawn(far).await;
    let mut client = client(&[("bus-a", bus.url()), ("far-c", far.url())]).await;
    let ask = PlanRequest { arrive_by: true, search_window_s: Some(43200), ..request("08:54") };
    let trip = plan(&mut client, round(ask, 3600)).await;
    assert!(trip.outbound_found && trip.groups.is_empty() && trip.warnings.is_empty());
}

#[tokio::test]
async fn a_bus_inside_only_the_walkers_window_cannot_hide_an_earlier_return() {
    // The last bus arrives at 10:09. The walk ends at 11:00. Only the
    // walker's three-hour return window includes the bus at 14:30.
    let mut data = shuttle(10 * 3600 + 600, 2);
    for (stop, [lon, lat]) in data.stops.iter_mut().zip([town(0, 0), town(0, 8)]) {
        (stop.lon, stop.lat) = (lon, lat);
    }
    data.patterns[0].trips.truncate(14);
    for (i, trip) in data.patterns[0].trips.iter_mut().enumerate() {
        let start = 9 * 3600 + 300 * i as i32;
        trip.arrivals = vec![start, start + 240];
        trip.departures.clone_from(&trip.arrivals);
    }
    let late = &mut data.patterns[1].trips[1];
    late.arrivals = vec![14 * 3600 + 1800, 14 * 3600 + 2040];
    late.departures.clone_from(&late.arrivals);
    let (_graph, mut client) = mock_client(data).await;
    for cap in [3, 5] {
        let ask = PlanRequest {
            from: point(town(0, 0)),
            to: point(town(0, 8)),
            max_itineraries: Some(cap),
            arrive_by: true,
            ..request("11:00")
        };
        let trip = plan(&mut client, round(ask, 3600)).await;
        let best = &trip.groups[0];
        assert_eq!(best.outbound.as_ref().unwrap().arrival, "2026-12-16T09:09:00+01:00");
        assert_eq!(best.returns[0].departure, "2026-12-16T10:10:00+01:00");
    }
}

#[tokio::test]
async fn an_earlier_outbound_deadline_before_the_first_service_day_is_not_a_date_error() {
    let mut data = shuttle(10 * 3600, 1);
    data.feed.valid_from = data.feed.valid_to;
    let (_graph, mut client) = mock_client(data).await;
    let ask = PlanRequest { arrive_by: true, search_window_s: Some(43200), ..request("08:54") };
    // A twelve-hour stay would require arrival by 22:00 the previous day.
    let trip = plan(&mut client, round(ask, 43200)).await;
    assert!(trip.outbound_found && trip.groups.is_empty() && trip.warnings.is_empty());
}

#[tokio::test]
async fn an_earlier_calendar_check_does_not_warn_about_an_unrequested_day() {
    let mut data = shuttle(5 * 3600, 0);
    data.patterns.truncate(1);
    let other = spawn(data.clone().with_feed_id("other")).await;
    data.feed.valid_from = data.feed.valid_to;
    let bus = spawn(data).await;
    let mut client = client(&[("bus-a", bus.url()), ("other", other.url())]).await;
    let ask = PlanRequest { arrive_by: true, search_window_s: Some(43200), ..request("08:54") };
    let trip = plan(&mut client, round(ask, 3600)).await;
    assert!(trip.outbound_found && trip.groups.is_empty());
    assert!(trip.warnings.is_empty(), "{:?}", trip.warnings);
}
