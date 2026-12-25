mod register;
use tm_contract::admin::RegisterRequest;
use tm_graph::{
    config::{parse_config, Command, USAGE},
    realtime, AppState, Feed,
};
use std::time::Duration;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> std::io::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();

    let config = match parse_config(std::env::args().skip(1), |key| std::env::var(key).ok()) {
        Ok(Command::Run(config)) => config,
        Ok(Command::Help) => {
            println!("{USAGE}");
            return Ok(());
        }
        Err(message) => {
            eprintln!("{message}\n\n{USAGE}");
            std::process::exit(2);
        }
    };
    tracing::info!(addr = %config.addr, feed_path = %config.feed_path.display(), feed_id = %config.meta.feed_id, "starting graph");
    if config.meta.licence_name.is_none() {
        tracing::warn!("no licence set, clients are told so: --licence-name, --licence-url, --attribution");
    }

    // Bind first so /health answers "loading" while the feed loads.
    let listener = tokio::net::TcpListener::bind(&config.addr).await?;
    let state = AppState::loading();
    let loader_state = state.clone();
    let urls = config.register_urls.clone();
    let token = config.register_token.clone();
    let period = Duration::from_secs(config.register_interval_s);
    let (ready, loaded) = tokio::sync::oneshot::channel();
    tokio::task::spawn_blocking(
        move || match Feed::load(&config.feed_path, config.meta) {
            Ok(feed) => {
                tm_graph::release_freed_memory();
                let counts = &feed.info.counts;
                let (rss_kb, peak_kb) = tm_graph::memory_kb().unwrap_or_default();
                tracing::info!(
                    load_ms = feed.stats.load_ms,
                    feed_version = %feed.info.feed_version,
                    stops = counts.stops,
                    routes = counts.routes,
                    trips = counts.trips,
                    patterns = counts.patterns,
                    stop_sequences = feed.stats.stop_sequences,
                    dropped_trips = feed.stats.dropped_trips,
                    repaired_times = feed.stats.repaired_times,
                    rss_mb = rss_kb / 1024,
                    peak_rss_mb = peak_kb / 1024,
                    "feed loaded"
                );
                for (reason, count) in &feed.stats.skipped_rows {
                    tracing::warn!(%reason, count, "skipped rows or objects of the feed");
                }
                let request = RegisterRequest {
                    feed_id: feed.info.feed_id.clone(),
                    feed_version: feed.info.feed_version.clone(),
                    url: config.advertise_url,
                };
                loader_state.set_feed(feed);
                if !config.realtime.is_empty() {
                    let period = Duration::from_secs(config.realtime_interval_s);
                    let poll = realtime::poll::run(loader_state, config.realtime, period);
                    tokio::runtime::Handle::current().spawn(poll);
                }
                let _ = ready.send(request);
            }
            Err(error) => {
                tracing::error!(%error, "cannot load the feed");
                std::process::exit(1);
            }
        },
    );

    axum::serve(listener, tm_graph::app(state))
        .with_graceful_shutdown(async move {
            let signal = shutdown_signal();
            tokio::pin!(signal);
            tokio::select! {
                biased;
                _ = &mut signal => (),
                Ok(request) = loaded => {
                    let registration = register::Registration::start(urls, token, request, period, Duration::from_secs(1));
                    signal.await;
                    registration.shutdown().await;
                }
            }
        })
        .await
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut term = signal(SignalKind::terminate()).expect("install SIGTERM handler");
        tokio::select! { _ = term.recv() => (), _ = tokio::signal::ctrl_c() => () }
    }
    #[cfg(not(unix))]
    let _ = tokio::signal::ctrl_c().await;
}
