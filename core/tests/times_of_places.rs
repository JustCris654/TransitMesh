//! Every time has the offset of the place where the stop is, whatever timezone
//! the feed has (`docs/contracts.md` 1).

mod common;

use std::path::Path;
use std::sync::Arc;

use common::{load_feed, load_feed_in, post_json, send, serve};
use tm_core::{Config, GraphSpec, Planner};
use tm_graph::realtime::{Alert, AlertTarget, Effect, Snapshot};
use tm_proto::v1::mobility_service_client::MobilityServiceClient;
use tm_proto::v1::planner_service_client::PlannerServiceClient;
use tm_proto::v1::realtime_service_client::RealtimeServiceClient;
use tm_proto::v1::*;
use tonic::transport::{Channel, Endpoint};

/// `[lon, lat]` of a crossing in the streets of the fixture `town`.
fn town(row: u32, col: u32) -> [f64; 2] {
    [12.24 + 0.0064 * f64::from(col), 45.49 + 0.0045 * f64::from(row)]
}

/// A bus of a feed in Rome goes from A to B. Close to it a coach of a feed in
/// UTC leaves from C, which has no timezone, for E in London by way of D in
/// Lisbon: only the timezones are far away.
async fn stack() -> (Channel, axum::Router) {
    let stop = |id, [lon, lat]: [f64; 2]| (id, lat, lon);
    let bus = load_feed(
        "bus",
        &[stop("A", town(0, 0)), stop("B", town(0, 4))],
        &["1"],
        &[("1,ALL,B1,B,,", &[("A", "23:00:00"), ("B", "23:10:00")])],
    );
    let [lon, lat] = town(0, 4);
    let coach = load_feed_in(
        "UTC",
        &["Europe/Lisbon", "Europe/London"],
        "coach",
        &[stop("D", town(0, 7)), stop("E", town(2, 10)), ("C", lat, lon + 0.0005)],
        &["2"],
        &[
            (
                "2,ALL,WINTER,E,,",
                &[("C", "22:30:00"), ("D", "23:00:00/23:05:00"), ("E", "23:30:00")],
            ),
            ("2,ALL,SUMMER,E,,", &[("C", "21:30:00"), ("E", "22:30:00")]),
        ],
    );
    let coach = tm_graph::AppState::ready(coach);
    let alert = Alert {
        alert_id: "1".into(),
        header: String::new(),
        description: String::new(),
        url: None,
        effect: Effect::Detour,
        active: vec![(Some(1_797_375_600), None)],
        targets: vec![AlertTarget::default()],
    };
    let now = chrono::DateTime::from_timestamp(1_797_400_000, 0).unwrap();
    let snapshot = Snapshot { alerts: vec![alert], ..Snapshot::default() };
    coach.set_realtime(&[Arc::new(snapshot)], now);
    let streets = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/town.osm.pbf");
    let mut config = Config::single("127.0.0.1:0", "http://unused", streets);
    let bus = tm_graph::app(tm_graph::AppState::ready(bus));
    config.graphs = vec![
        GraphSpec::required(Some("bus"), &serve(bus).await),
        GraphSpec::required(Some("coach"), &serve(tm_graph::app(coach)).await),
    ];
    let planner = Planner::load(&config).await.unwrap();
    let router = tm_core::app(tm_core::AppState::ready(planner));
    let url = serve(router.clone()).await;
    (Endpoint::from_shared(url).unwrap().connect().await.unwrap(), router)
}

fn point([lon, lat]: [f64; 2]) -> Option<LatLon> {
    Some(LatLon { lat, lon })
}

/// `23:30+01:00`, as the client shows it and with the offset.
fn clock(time: &str) -> String {
    format!("{}{}", &time[11..16], &time[19..])
}

#[tokio::test]
async fn a_plan_across_timezones() {
    let (channel, router) = stack().await;
    let request = PlanRequest {
        from: point(town(1, 0)),
        to: point(town(2, 9)),
        departure: "2026-12-16T22:30:00".into(),
        ..Default::default()
    };
    let plan = PlannerServiceClient::new(channel).plan(request).await.unwrap().into_inner();
    let ridden = |it: &&Itinerary| it.legs.iter().filter(|l| l.trip_id.is_some()).count() == 2;
    let it = plan.itineraries.iter().find(ridden).unwrap_or_else(|| panic!("{plan:#?}"));
    let legs = it.legs.iter().map(|l| (l.departure.as_str(), l.arrival.as_str()));
    let offsets: Vec<_> = legs.map(|(from, to)| (&from[19..], &to[19..])).collect();
    let (rome, london) = ("+01:00", "Z");
    // On foot, bus, on foot, coach, on foot.
    let expected = [(rome, rome), (rome, rome), (rome, rome), (rome, london), (london, london)];
    assert_eq!(offsets, expected, "{it:#?}");
    let coach = &it.legs[3];
    assert_eq!([&coach.departure, &coach.arrival].map(|t| clock(t)), ["23:30+01:00", "23:30Z"]);
    assert_eq!(clock(&coach.intermediate_stops[0].departure), "23:05Z");
    assert_eq!(coach.duration_s, 3600);
    assert_eq!((&it.departure, &it.arrival), (&it.legs[0].departure, &it.legs[4].arrival));

    let [from, to] = [town(1, 0), town(2, 9)]
        .map(|[lon, lat]| serde_json::json!({ "lat": lat, "lon": lon }));
    let body = serde_json::json!({ "from": from, "to": to, "departure": "2026-12-16T22:30:00" });
    let (_, _, json) = send(&router, post_json("/plan", &body.to_string())).await;
    let of_json = |it: &serde_json::Value| (it["departure"].clone(), it["arrival"].clone());
    let known = plan.itineraries.iter().map(|it| (it.departure.clone().into(), it.arrival.clone().into()));
    let itineraries = json["itineraries"].as_array().unwrap();
    assert_eq!(itineraries.iter().map(of_json).collect::<Vec<_>>(), known.collect::<Vec<_>>());
}

#[tokio::test]
async fn timetables_and_alerts_across_timezones() {
    let (channel, _) = stack().await;
    let mut mobility = MobilityServiceClient::new(channel.clone());
    // A clock in Rome, in Lisbon and in London; in summer in Rome and in London.
    for (trip_id, date, departures) in [
        ("WINTER", "2026-12-16", &["23:30+01:00", "23:05Z", "23:30Z"][..]),
        ("SUMMER", "2026-07-01", &["23:30+02:00", "23:30+01:00"]),
    ] {
        let request = GetTripRequest {
            feed_id: "coach".into(),
            trip_id: trip_id.into(),
            date: date.into(),
        };
        let trip = mobility.get_trip(request).await.unwrap().into_inner();
        let calls = trip.stop_times.iter();
        let found: Vec<_> = calls.clone().map(|s| clock(s.departure())).collect();
        assert_eq!(found, departures);
        assert!(calls.clone().all(|s| s.departure == s.scheduled_departure));
    }

    let stop = |stop_id: &str| StopRef { feed_id: "coach".into(), stop_id: stop_id.into() };
    let request = ListDeparturesRequest {
        stops: vec![stop("C"), stop("D")],
        from: "2026-12-16T23:00:00".into(),
        ..Default::default()
    };
    let board = mobility.list_departures(request).await.unwrap().into_inner();
    let departures = board.stops.iter().flat_map(|s| &s.departures);
    let departures: Vec<_> = departures.map(|d| (clock(&d.departure), d.service_date())).collect();
    let expected = [("23:30+01:00", "2026-12-16"), ("23:05Z", "2026-12-16")];
    assert_eq!(departures, expected.map(|(time, date)| (time.to_string(), date)));

    // The clocks in London go forward during the second walk.
    for (date, walk_after_s, end) in
        [("2026-12-16", 60, "23:31Z"), ("2027-03-27", 7200, "02:30+01:00")]
    {
        let ride = ItineraryRide {
            feed_id: "coach".into(),
            trip_id: "WINTER".into(),
            service_date: date.into(),
            from_index: 0,
            to_index: 2,
            walk_after_s,
            ..Default::default()
        };
        let request = RefreshItineraryRequest { rides: vec![ride], ..Default::default() };
        let refreshed = PlannerServiceClient::new(channel.clone()).refresh_itinerary(request).await;
        let refreshed = refreshed.unwrap().into_inner();
        let ride = &refreshed.rides[0];
        let times = [ride.departure(), &ride.stops[1].arrival, ride.arrival(), refreshed.arrival()];
        assert_eq!(times.map(clock), ["23:30+01:00", "23:00Z", "23:30Z", end]);
    }

    let request = ListAlertsRequest::default();
    let alerts = RealtimeServiceClient::new(channel).list_alerts(request).await.unwrap();
    assert_eq!(alerts.into_inner().alerts[0].starts_at(), "2026-12-16T00:00:00+01:00");
}
