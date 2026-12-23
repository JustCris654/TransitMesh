//! gRPC API (`proto/transitmesh/v1/`, `docs/contracts.md` 3.6), served on the
//! port of the HTTP API: native gRPC over HTTP/2 and gRPC-web for browsers.

mod convert;
mod mobility;
mod planner;
pub mod realtime;
pub mod refresh;
mod sharing;

use std::sync::Arc;
use std::time::Duration;

use axum::extract::Request;
use axum::http::header;
use axum::middleware::{from_fn, Next};
use axum::response::Response;
use axum::Router;
use tm_proto::v1::mobility_service_server::MobilityServiceServer;
use tm_proto::v1::planner_service_server::PlannerServiceServer;
use tm_proto::v1::realtime_service_server::RealtimeServiceServer;
use tm_proto::v1::sharing_service_server::SharingServiceServer;
use tonic::codec::CompressionEncoding::Gzip;
use tonic::service::Routes;
use tonic::Status;
use tonic_web::GrpcWebLayer;

use crate::AppState;

/// Of a request message after decompression, so that a few bytes do not become
/// millions of objects. The largest valid ones in use are below 16 KiB.
const MAX_REQUEST_BYTES: usize = 64 * 1024;

/// Every gRPC service. A path that is not one of their methods answers
/// `UNIMPLEMENTED`.
pub fn router(state: AppState) -> Router {
    let reflection = tonic_reflection::server::Builder::configure()
        .register_encoded_file_descriptor_set(tm_proto::FILE_DESCRIPTOR_SET)
        .build_v1()
        .expect("the descriptor set is built with the crate");
    let live = Arc::new(realtime::Realtime::new(state.clone()));
    // A new service of the API is one more `add_service` here.
    Routes::new(reflection)
        .add_service(
            PlannerServiceServer::new(planner::Planner { state: state.clone(), live: live.clone() })
                .max_decoding_message_size(MAX_REQUEST_BYTES)
                .accept_compressed(Gzip)
                .send_compressed(Gzip),
        )
        .add_service(
            MobilityServiceServer::new(mobility::Mobility(state.clone()))
                .max_decoding_message_size(MAX_REQUEST_BYTES)
                .accept_compressed(Gzip)
                .send_compressed(Gzip),
        )
        .add_service(
            RealtimeServiceServer::from_arc(live)
                .max_decoding_message_size(MAX_REQUEST_BYTES)
                .accept_compressed(Gzip)
                .send_compressed(Gzip),
        )
        .add_service(
            SharingServiceServer::new(sharing::SharedVehicles(state))
                .max_decoding_message_size(MAX_REQUEST_BYTES)
                .accept_compressed(Gzip)
                .send_compressed(Gzip),
        )
        .into_axum_router()
        .layer(from_fn(deadline))
        .layer(GrpcWebLayer::new())
}

/// Stops a call when the time in its `grpc-timeout` header is over. Only the
/// transport of tonic does this by itself.
async fn deadline(request: Request, next: Next) -> Response {
    let header = request.headers().get("grpc-timeout");
    let timeout = header.and_then(|v| parse_timeout(v.to_str().ok()?));
    let call = next.run(request);
    match timeout {
        None => call.await,
        Some(timeout) => tokio::time::timeout(timeout, call)
            .await
            .unwrap_or_else(|_| Status::deadline_exceeded("grpc-timeout is over").into_http()),
    }
}

/// At most 8 digits and a unit, such as `500m` for half a second.
fn parse_timeout(raw: &str) -> Option<Duration> {
    let (value, unit) = raw.split_at_checked(raw.len().checked_sub(1)?)?;
    let value = u64::from(value.parse::<u32>().ok()?);
    Some(match unit {
        "H" => Duration::from_secs(value * 3600),
        "M" => Duration::from_secs(value * 60),
        "S" => Duration::from_secs(value),
        "m" => Duration::from_millis(value),
        "u" => Duration::from_micros(value),
        "n" => Duration::from_nanos(value),
        _ => return None,
    })
}

/// Whether this is a gRPC or gRPC-web call (`application/grpc`,
/// `application/grpc-web+proto`, ...).
pub fn is_grpc(request: &Request) -> bool {
    request
        .headers()
        .get(header::CONTENT_TYPE)
        .is_some_and(|v| v.as_bytes().starts_with(b"application/grpc"))
}
