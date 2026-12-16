//! Fake graph service for running the core without the real graph.
//!
//! `TM_MOCK_GRAPH_ADDR` (default `127.0.0.1:8081`) and optionally
//! `TM_MOCK_STOPS`: a JSON file shaped like a `GET /v1/stops` response to
//! serve instead of the built-in fixture stops (no transit service then).

use tm_contract::graph::StopsResponse;
use tm_core::mock_graph;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let addr = std::env::var("TM_MOCK_GRAPH_ADDR").unwrap_or_else(|_| "127.0.0.1:8081".into());
    let data = match std::env::var("TM_MOCK_STOPS") {
        Ok(path) => {
            let stops: StopsResponse = serde_json::from_slice(&std::fs::read(&path)?)?;
            mock_graph::data_with_stops(stops.stops)
        }
        Err(_) => mock_graph::fixture(),
    };
    let stops = data.stops.len();
    let mock = mock_graph::spawn(data, &addr).await?;
    println!("mock graph on {} with {stops} stops", mock.url());
    tokio::signal::ctrl_c().await?;
    Ok(())
}
