//! `PlannerService` for one-way and round trips, journey updates and feed information.

use std::sync::Arc;

use chrono::Utc;
use tm_proto::v1::planner_service_server::PlannerService;
use tm_proto::v1::{
    GetInfoRequest, GetInfoResponse, PlanRequest, PlanResponse, PlanRoundTripRequest,
    PlanRoundTripResponse, RefreshItineraryRequest, RefreshItineraryResponse, RoundTripGroup,
};
use tonic::{Request, Response, Status};

use super::realtime::Realtime;
use super::{convert, refresh};
use crate::{ApiError, AppState};

pub struct Planner {
    pub state: AppState,
    /// Shares its answers of the graphs with the refresh.
    pub live: Arc<Realtime>,
}

#[tonic::async_trait]
impl PlannerService for Planner {
    async fn plan(&self, request: Request<PlanRequest>) -> Result<Response<PlanResponse>, Status> {
        let request = convert::plan_request(request.into_inner())?;
        let search = async {
            let planner = self.state.planner()?;
            let (now, fleets) = (Utc::now(), self.state.fleets());
            let plan = planner.clone().plan(request, now, fleets).await?;
            Ok(convert::plan_response(plan, &planner))
        };
        Ok(Response::new(self.state.searches().run(search).await?))
    }

    async fn plan_round_trip(
        &self,
        request: Request<PlanRoundTripRequest>,
    ) -> Result<Response<PlanRoundTripResponse>, Status> {
        let PlanRoundTripRequest { outbound, minimum_stay_s } = request.into_inner();
        let outbound = outbound.ok_or_else(|| ApiError::invalid_request("outbound is required"))?;
        let outbound = convert::plan_request(outbound)?;
        let search = async {
            let planner = self.state.planner()?;
            let trip = planner
                .round_trip(outbound, minimum_stay_s, Utc::now(), self.state.fleets())
                .await?;
            let itinerary = |i| convert::itinerary(i, &planner);
            let groups = trip.groups.into_iter().map(|group| RoundTripGroup {
                outbound: Some(itinerary(group.outbound)),
                returns: group.returns.into_iter().map(itinerary).collect(),
            });
            Ok(PlanRoundTripResponse {
                groups: groups.collect(),
                warnings: trip.warnings.into_iter().map(convert::warning).collect(),
                outbound_found: trip.outbound_found,
            })
        };
        Ok(Response::new(self.state.searches().run(search).await?))
    }

    async fn refresh_itinerary(
        &self,
        request: Request<RefreshItineraryRequest>,
    ) -> Result<Response<RefreshItineraryResponse>, Status> {
        let planner = self.state.planner()?;
        let request = request.into_inner();
        let refreshed = refresh::refresh(&planner, &self.live, request, Utc::now()).await?;
        Ok(Response::new(refreshed))
    }

    async fn get_info(
        &self,
        _: Request<GetInfoRequest>,
    ) -> Result<Response<GetInfoResponse>, Status> {
        let info = self.state.planner()?.info();
        Ok(Response::new(convert::info_response(info)))
    }
}
