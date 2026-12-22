//! The server of the core: HTTP/1.1 and h2c on one port, with a limit on what
//! one connection can hold.

use std::future::Future;
use std::pin::pin;
use std::time::Duration;

use axum::Router;
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use hyper_util::server::conn::auto::Builder;
use hyper_util::server::graceful::GracefulShutdown;
use hyper_util::service::TowerToHyperService;
use tokio::net::TcpListener;
use tokio_io_timeout::TimeoutStream;

/// Requests in progress on one HTTP/2 connection. A client that does not read
/// its answers makes the core keep this many of them in memory.
pub const MAX_CONCURRENT_STREAMS: u32 = 16;

/// A connection is closed when for this long its client accepts no bytes while
/// the core writes, does not answer a PING, or does not complete the headers of
/// its next request over HTTP/1.1. An HTTP/2 client that answers PINGs but does
/// not read stays connected: [`MAX_CONCURRENT_STREAMS`] bounds what it holds.
const CLIENT_SILENCE: Duration = Duration::from_secs(120);

/// How long the requests in progress may take to finish at a shutdown.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(10);

/// Serves `app` until `shutdown`, then lets the requests in progress finish,
/// for at most [`SHUTDOWN_GRACE`]: a client that does not read must not keep
/// the core alive.
pub async fn serve(listener: TcpListener, app: Router, shutdown: impl Future<Output = ()>) {
    let mut builder = Builder::new(TokioExecutor::new());
    builder
        .http1()
        .timer(TokioTimer::new())
        .header_read_timeout(CLIENT_SILENCE);
    builder
        .http2()
        .timer(TokioTimer::new())
        .keep_alive_interval(CLIENT_SILENCE / 2)
        .keep_alive_timeout(CLIENT_SILENCE / 2)
        .max_concurrent_streams(MAX_CONCURRENT_STREAMS);
    let connections = GracefulShutdown::new();
    let mut shutdown = pin!(shutdown);
    loop {
        let accepted = tokio::select! {
            accepted = listener.accept() => accepted,
            () = &mut shutdown => break,
        };
        let mut stream = match accepted {
            Ok((stream, _)) => TimeoutStream::new(stream),
            Err(e) => {
                // Such as too many open files: wait for some to close.
                tracing::warn!(error = %e, "cannot accept a connection");
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
        };
        stream.set_write_timeout(Some(CLIENT_SILENCE));
        let io = TokioIo::new(Box::pin(stream));
        let service = TowerToHyperService::new(app.clone());
        let connection = builder.serve_connection(io, service).into_owned();
        tokio::spawn(connections.watch(connection));
    }
    drop(listener);
    let _ = tokio::time::timeout(SHUTDOWN_GRACE, connections.shutdown()).await;
}
