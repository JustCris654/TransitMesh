//! The documentation page at `GET /` and the files it reads.

use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use tm_core::{app, AppState};
use tower::ServiceExt;

#[tokio::test]
async fn serves_the_page_and_the_api_description() {
    // A core that is still loading serves them too.
    let router = app(AppState::loading());
    let get = |path: String| {
        let request = Request::get(&path).body(Body::empty()).unwrap();
        let response = router.clone().oneshot(request);
        async move {
            let response = response.await.unwrap();
            assert_eq!(response.status(), StatusCode::OK, "{path}");
            let mime = response.headers()["content-type"].to_str().unwrap().to_owned();
            let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
            (mime, String::from_utf8_lossy(&body).into_owned())
        }
    };

    let (mime, page) = get("/".into()).await;
    assert!(mime.starts_with("text/html"), "{mime}");
    assert!(page.contains("docs/descriptors.binpb"));

    let (_, descriptors) = get("/docs/descriptors.binpb".into()).await;
    // Both services, with a comment of each. The page links the proto files by
    // their names in the descriptor set.
    for part in [
        "PlannerService",
        "The best journeys between two points.",
        "MobilityService",
        "One stop, with the routes that serve it",
    ] {
        assert!(descriptors.contains(part), "{part}");
    }
    let protos = concat!(env!("CARGO_MANIFEST_DIR"), "/../proto/transitmesh/v1");
    for file in std::fs::read_dir(protos).unwrap() {
        let file = file.unwrap();
        let name = format!("transitmesh/v1/{}", file.file_name().to_str().unwrap());
        assert!(descriptors.contains(&name), "{name}");
        let served = get(format!("/docs/{name}")).await.1;
        assert_eq!(served, std::fs::read_to_string(file.path()).unwrap(), "{name}");
    }
}
