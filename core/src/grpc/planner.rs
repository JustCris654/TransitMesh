//! `PlannerService`: the calls behind `POST /plan` and `GET /info`.

use tm_proto::v1::planner_service_server::PlannerService;
use tm_proto::v1::{GetInfoRequest, GetInfoResponse, PlanRequest, PlanResponse};
use tonic::{Request, Response, Status};

use super::convert;
use crate::AppState;

pub struct Planner(pub AppState);

#[tonic::async_trait]
impl PlannerService for Planner {
    async fn plan(&self, request: Request<PlanRequest>) -> Result<Response<PlanResponse>, Status> {
        let request = convert::plan_request(request.into_inner())?;
        let planner = self.0.planner()?;
        let (now, fleets) = (chrono::Utc::now(), self.0.fleets());
        let plan = planner.clone().plan(request, now, fleets).await?;
        Ok(Response::new(convert::plan_response(plan, &planner)))
    }

    async fn get_info(
        &self,
        _: Request<GetInfoRequest>,
    ) -> Result<Response<GetInfoResponse>, Status> {
        let info = self.0.planner()?.info();
        Ok(Response::new(convert::info_response(info)))
    }
}
