//! `RealtimeService`: alerts and vehicle positions, asked from the graphs when
//! a client asks (`docs/contracts.md` 2.12, 2.13).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tm_contract::realtime::{AlertsResponse, Vehicle, VehiclesResponse};
use tm_contract::wire::WireType;
use tm_proto::v1;
use tm_proto::v1::realtime_service_server::RealtimeService;
use tonic::{Request, Response, Status};

use super::convert;
use super::mobility::{bbox, graph_error, graphs_from, page, page_size, PageToken};
use crate::geo::contains;
use crate::graph_client::{CallStats, GraphClient, GraphError};
use crate::graphs::RegionalGraph;
use crate::{ApiError, AppState};

/// How long an answer of a graph is used again.
const KEPT_FOR: Duration = Duration::from_secs(10);
const MAX_ALERTS_PER_PAGE: usize = 1000;
const MAX_VEHICLES_PER_PAGE: usize = 5000;

pub struct Realtime {
    state: AppState,
    pub(super) alerts: Answers<AlertsResponse>,
    pub(super) vehicles: Answers<VehiclesResponse>,
}

impl Realtime {
    pub fn new(state: AppState) -> Realtime {
        Realtime {
            state,
            alerts: Answers::new("/v1/alerts"),
            vehicles: Answers::new("/v1/vehicles"),
        }
    }
}

#[tonic::async_trait]
impl RealtimeService for Realtime {
    async fn list_alerts(
        &self,
        request: Request<v1::ListAlertsRequest>,
    ) -> Result<Response<v1::ListAlertsResponse>, Status> {
        let r = request.into_inner();
        let size = page_size(r.page_size, MAX_ALERTS_PER_PAGE)?;
        let token = PageToken::decode(&r.page_token)?;
        let planner = self.state.planner()?;
        let graphs = graphs_from(&planner, &r.feed_id, token.as_ref())?;
        let found = self.alerts.of(&graphs, &r.feed_id).await?;
        let alerts = found.iter().flat_map(|(graph, after, answer)| {
            let start = after.map_or(0, |id| {
                answer.alerts.partition_point(|a| a.alert_id.as_str() <= id)
            });
            let alerts = answer.alerts[start..].iter().cloned();
            alerts.map(|a| convert::alert(graph, a))
        });
        let (alerts, next_page_token) =
            page(alerts, size, |a| PageToken::encode(&a.feed_id, &a.alert_id));
        Ok(Response::new(v1::ListAlertsResponse {
            alerts,
            next_page_token,
        }))
    }

    async fn list_vehicle_positions(
        &self,
        request: Request<v1::ListVehiclePositionsRequest>,
    ) -> Result<Response<v1::ListVehiclePositionsResponse>, Status> {
        let r = request.into_inner();
        if r.feed_id.is_empty() && !r.route_id.is_empty() {
            return Err(ApiError::invalid_request("route_id needs feed_id").into());
        }
        let size = page_size(r.page_size, MAX_VEHICLES_PER_PAGE)?;
        let token = PageToken::decode(&r.page_token)?;
        let bbox = bbox(r.bbox)?;
        let is_listed = |v: &&Vehicle| {
            let is_inside = bbox.is_none_or(|bbox| contains(bbox, [v.lon, v.lat]));
            let is_on_route = || v.route_id.as_ref() == Some(&r.route_id);
            is_inside && (r.route_id.is_empty() || is_on_route())
        };
        let planner = self.state.planner()?;
        let graphs = graphs_from(&planner, &r.feed_id, token.as_ref())?;
        let found = self.vehicles.of(&graphs, &r.feed_id).await?;
        let vehicles = found.iter().flat_map(|(graph, after, answer)| {
            let start = after.map_or(0, |id| {
                answer.vehicles.partition_point(|v| v.vehicle_id.as_str() <= id)
            });
            let listed = answer.vehicles[start..].iter().filter(is_listed);
            listed.map(|v| convert::vehicle(graph, v))
        });
        let (vehicles, next_page_token) =
            page(vehicles, size, |v| PageToken::encode(&v.feed_id, &v.vehicle_id));
        Ok(Response::new(v1::ListVehiclePositionsResponse {
            vehicles,
            next_page_token,
        }))
    }
}

type Answer<T> = Result<Arc<T>, GraphError>;
/// A graph can restart at the same URL with another feed or timetable.
type Timetable = (String, String);

/// A graph, and the id after which the page starts in its list.
pub(super) type Listed<'a> = (&'a RegionalGraph, Option<&'a str>);

/// The last answer of every graph on one path. However many clients follow the
/// map, a graph gets one call at a time and at most one every [`KEPT_FOR`] per timetable.
pub(super) struct Answers<T> {
    path: &'static str,
    /// Per URL of a graph. The inner lock is held during the call.
    #[allow(clippy::type_complexity)]
    kept: Mutex<HashMap<String, Arc<tokio::sync::Mutex<Option<(Instant, Timetable, Answer<T>)>>>>>,
}

impl<T: WireType + Send + Sync + 'static> Answers<T> {
    fn new(path: &'static str) -> Answers<T> {
        Answers {
            path,
            kept: Mutex::default(),
        }
    }

    /// The answers of `graphs`. When the client asks for all feeds (no
    /// `feed_id`), the graphs that do not answer are left out.
    pub(super) async fn of<'a>(
        &self,
        graphs: &[Listed<'a>],
        feed_id: &str,
    ) -> Result<Vec<(&'a RegionalGraph, Option<&'a str>, Arc<T>)>, ApiError> {
        let mut calls = Vec::new();
        for &(graph, after) in graphs {
            let timetable = (graph.id.clone(), graph.feed.feed_version.clone());
            let call = tokio::spawn(self.of_graph(graph.client.clone(), timetable));
            calls.push((graph, after, call));
        }
        let mut found = Vec::new();
        for (graph, after, call) in calls {
            match call.await.map_err(|e| ApiError::internal(e.to_string()))? {
                Ok(answer) => found.push((graph, after, answer)),
                Err(e) if feed_id.is_empty() => tracing::debug!(error = e.for_log(), "left out"),
                Err(e) => return Err(graph_error(e)),
            }
        }
        Ok(found)
    }

    fn of_graph(
        &self,
        client: GraphClient,
        timetable: Timetable,
    ) -> impl std::future::Future<Output = Answer<T>> {
        let path = self.path;
        let mut kept = self.kept.lock().expect("answers lock");
        let entry = kept.entry(client.base_url().to_string()).or_default().clone();
        async move {
            let mut last = entry.lock().await;
            if let Some((at, known, answer)) = last.as_ref() {
                if known == &timetable && at.elapsed() < KEPT_FOR {
                    return answer.clone();
                }
            }
            let answer = client.get(path, &mut CallStats::default()).await.map(Arc::new);
            *last = Some((Instant::now(), timetable, answer.clone()));
            answer
        }
    }
}
