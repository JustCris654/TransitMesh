use std::time::Duration;

use chrono::NaiveDate;
use tm_contract::graph::{PatternsByStopsRequest, TripSegmentRef, TripSegmentsRequest};
use tm_core::graph_client::{CallStats, GraphClient};
use tm_core::mock_graph;

async fn client() -> (mock_graph::MockGraph, GraphClient) {
    let mock = mock_graph::spawn(mock_graph::fixture(), "127.0.0.1:0")
        .await
        .unwrap();
    let client = GraphClient::new(&format!("{}/", mock.url()), Duration::from_secs(5));
    (mock, client)
}

fn date(s: &str) -> NaiveDate {
    s.parse().unwrap()
}

#[tokio::test]
async fn reads_startup_endpoints_and_counts_calls() {
    let (mock, client) = client().await;
    let mut stats = CallStats::default();
    let feed = client.feed(&mut stats).await.unwrap();
    assert_eq!(feed.timezone, "Europe/Rome");
    assert_eq!(feed.counts.stops, 6);
    assert_eq!(client.stops(None, &mut stats).await.unwrap().stops.len(), 6);
    let near = client
        .stops(Some([12.239, 45.489, 12.2425, 45.4935]), &mut stats)
        .await
        .unwrap();
    assert_eq!(near.stops.len(), 2, "S1, S2");
    assert_eq!(
        client.routes(&mut stats).await.unwrap().routes[0].route_id,
        "R1"
    );
    let cal = client
        .calendar(date("2027-01-15"), Some(date("2027-01-16")), &mut stats)
        .await
        .unwrap();
    assert!(cal.days[0].in_feed_range && !cal.days[1].in_feed_range);
    assert_eq!(client.health(&mut stats).await.unwrap().service, "graph");
    assert_eq!(stats.calls, 6);
    assert_eq!(mock.call_count(), 6);
    assert!(stats.elapsed > Duration::ZERO);
}

#[tokio::test]
async fn round_and_segment_calls() {
    let (_mock, client) = client().await;
    let mut stats = CallStats::default();
    let request = PatternsByStopsRequest {
        stop_ids: vec!["S2".into(), "NOPE".into()],
        date: date("2026-11-30"),
        from_time: 7 * 3600,
        to_time: 8 * 3600,
        exclude_pattern_ids: vec![],
        alighting: false,
        realtime_version: None,
        bicycles: Vec::new(),
    };
    let round = client
        .patterns_by_stops(&request, &mut stats)
        .await
        .unwrap();
    assert_eq!(round.patterns.len(), 1);
    assert_eq!(
        round.patterns[0].trips.len(),
        7,
        "trips departing 07:00 .. 08:00 overlap the window"
    );
    assert_eq!(round.routes.len(), 1);
    assert_eq!(round.unknown_stop_ids[0], *"NOPE");

    let excluded = PatternsByStopsRequest {
        exclude_pattern_ids: vec!["R1:0".into()],
        alighting: false,
        realtime_version: None,
        ..request
    };
    assert!(client
        .patterns_by_stops(&excluded, &mut stats)
        .await
        .unwrap()
        .patterns
        .is_empty());

    let segments = TripSegmentsRequest {
        segments: vec![TripSegmentRef {
            trip_id: "T03".into(),
            service_date: None,
            from_index: 0,
            to_index: 2,
        }],
        realtime_version: None,
    };
    let seg = client.trip_segments(&segments, &mut stats).await.unwrap();
    assert_eq!(seg.segments[0].stop_ids, ["S1", "S2", "S3"]);
    assert_eq!(stats.calls, 3);
}

#[tokio::test]
async fn reports_errors_as_graph_errors() {
    let (_mock, client) = client().await;
    let mut stats = CallStats::default();
    let unknown = TripSegmentsRequest {
        segments: vec![TripSegmentRef {
            trip_id: "missing".into(),
            service_date: None,
            from_index: 0,
            to_index: 1,
        }],
        realtime_version: None,
    };
    let err = client
        .trip_segments(&unknown, &mut stats)
        .await
        .unwrap_err();
    assert!(
        err.message.contains("404") && err.message.contains("NotFound"),
        "{err}"
    );

    let bad_window = PatternsByStopsRequest {
        stop_ids: vec!["S1".into()],
        date: date("2026-11-30"),
        from_time: 10,
        to_time: 5,
        exclude_pattern_ids: vec![],
        alighting: false,
        realtime_version: None,
        bicycles: Vec::new(),
    };
    let err = client
        .patterns_by_stops(&bad_window, &mut stats)
        .await
        .unwrap_err();
    assert!(err.message.contains("400"), "{err}");

    let huge = axum::Router::new().fallback(|| async { vec![b' '; (64 << 20) + 1] });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async { axum::serve(listener, huge).await });
    let huge = GraphClient::new(&url, Duration::from_secs(60));
    let err = huge.feed(&mut CallStats::default()).await.unwrap_err();
    assert!(err.message.contains("larger than"), "{err}");

    let down = GraphClient::new("http://127.0.0.1:9", Duration::from_millis(500));
    assert!(down.feed(&mut stats).await.is_err());
    assert_eq!(stats.calls, 3, "failed calls are counted too");
}
