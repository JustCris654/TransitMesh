use std::future::IntoFuture;

use tm_core::serve::serve;
use tm_core::{app, metrics, start, Config};
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> std::io::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();

    let config = Config::from_env();
    tracing::info!(
        addr = %config.addr,
        graphs = %config
            .graphs
            .iter()
            .map(|g| format!("{}={}{}", g.id.as_deref().unwrap_or("?"), g.url, if g.optional { " (optional)" } else { "" }))
            .collect::<Vec<_>>()
            .join(","),
        osm_path = %config.osm_path.display(),
        registration = config.register_token.is_some(),
        sharing_systems = config.sharing.len(),
        "starting core"
    );

    let addr = config.addr.clone();
    let metrics_addr = config.metrics_addr.clone();
    let (state, worker) = start(config);
    tokio::spawn(async move {
        let error = match worker.await {
            Ok(Ok(())) => return,
            Ok(Err(e)) => e,
            Err(e) => e.to_string(),
        };
        tracing::error!(error = %error, "startup failed");
        std::process::exit(1);
    });

    if let Some(addr) = metrics_addr {
        let listener = tokio::net::TcpListener::bind(&addr).await?;
        tokio::spawn(axum::serve(listener, metrics::app(state.clone())).into_future());
    }
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    serve(listener, app(state), async {
        let _ = tokio::signal::ctrl_c().await;
    })
    .await;
    Ok(())
}
