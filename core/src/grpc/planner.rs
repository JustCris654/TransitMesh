//! `PlannerService`: the calls behind `POST /plan` and `GET /info`, and the
//! refresh of a chosen journey.

use std::sync::Arc;

use chrono::Utc;
use tm_proto::v1::planner_service_server::PlannerService;
use tm_proto::v1::{
    GetInfoRequest, GetInfoResponse, PlanRequest, PlanResponse, RefreshItineraryRequest,
    RefreshItineraryResponse,
};
use tonic::{Request, Response, Status};

use super::realtime::Realtime;
use super::{convert, refresh};
use crate::AppState;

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
