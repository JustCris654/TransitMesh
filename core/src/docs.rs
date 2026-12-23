//! Interactive documentation of the public gRPC API: the page at `GET /` and
//! the files it reads. The page takes everything it shows about the API from
//! the descriptor set.

use axum::http::header::CONTENT_TYPE;
use axum::response::Html;
use axum::routing::get;
use axum::Router;

const TEXT: &str = "text/plain; charset=utf-8";

pub fn routes<S: Clone + Send + Sync + 'static>() -> Router<S> {
    let file = |mime: &'static str, bytes: &'static [u8]| {
        get(move || async move { ([(CONTENT_TYPE, mime)], bytes) })
    };
    macro_rules! proto {
        ($name:literal) => {
            file(TEXT, include_bytes!(concat!("../../proto/", $name)))
        };
    }
    Router::new()
        .route("/", get(|| async { Html(include_str!("docs/index.html")) }))
        .route(
            "/docs/descriptors.binpb",
            file("application/octet-stream", tm_proto::FILE_DESCRIPTOR_SET),
        )
        .route("/docs/transitmesh/v1/common.proto", proto!("transitmesh/v1/common.proto"))
        .route("/docs/transitmesh/v1/mobility.proto", proto!("transitmesh/v1/mobility.proto"))
        .route("/docs/transitmesh/v1/planner.proto", proto!("transitmesh/v1/planner.proto"))
        .route("/docs/transitmesh/v1/realtime.proto", proto!("transitmesh/v1/realtime.proto"))
        .route("/docs/transitmesh/v1/sharing.proto", proto!("transitmesh/v1/sharing.proto"))
}
