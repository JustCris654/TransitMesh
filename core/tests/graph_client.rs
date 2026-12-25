use std::time::Duration;

use tm_contract::graph::{PatternsByStopsRequest, TripSegmentRef, TripSegmentsRequest};
use tm_core::graph_client::{CallStats, GraphClient};
use tm_core::mock_graph;

#[tokio::test]
async fn reports_errors_as_graph_errors() {
    let mock = mock_graph::spawn(mock_graph::fixture(), "127.0.0.1:0").await.unwrap();
    let client = GraphClient::new(&format!("{}/", mock.url()), Duration::from_secs(5));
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
        date: "2026-11-30".parse().unwrap(),
        from_time: 10,
        to_time: 5,
        exclude_pattern_ids: vec![],
        alighting: false,
        realtime_version: None,
        bicycles: false,
    };
    let err = client
        .patterns_by_stops(&bad_window, &mut stats)
        .await
        .unwrap_err();
    assert!(err.message.contains("400"), "{err}");
    assert_eq!(client.counts(), (2, 2));
    // The graph is well when it does not know what somebody asks for.
    assert!(client.trip_detail("missing", None, &mut stats).await.is_err());
    assert_eq!(client.counts(), (3, 2));

    let huge = axum::Router::new().fallback(|| async { vec![b' '; (64 << 20) + 1] });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async { axum::serve(listener, huge).await });
    let huge = GraphClient::new(&url, Duration::from_secs(60));
    let err = huge.feed(&mut CallStats::default()).await.unwrap_err();
    assert!(err.message.contains("larger than"), "{err}");

    let down = GraphClient::new("http://127.0.0.1:9", Duration::from_millis(500));
    assert!(down.feed(&mut stats).await.is_err());
    assert_eq!(stats.calls, 4, "failed calls are counted too");
}
