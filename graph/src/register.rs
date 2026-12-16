//! Registration and heartbeat loop for one core.
use http_body_util::{BodyExt, Full, Limited};
use hyper::{body::Bytes, Method, Request, StatusCode};
use hyper_util::{
    client::legacy::{connect::HttpConnector, Client},
    rt::TokioExecutor,
};
use tm_contract::{
    admin::{RegisterRequest, RegisterResponse},
    ErrorBody,
};
use std::{error::Error, time::Duration};
use tokio::{
    task::JoinSet,
    time::{sleep, timeout},
};

#[derive(Clone)]
struct Core {
    client: Client<HttpConnector, Full<Bytes>>,
    endpoint: String,
    token: Option<String>,
}

impl Core {
    async fn send(
        &self,
        method: Method,
        suffix: &str,
        body: Bytes,
    ) -> Result<(StatusCode, Bytes), Box<dyn Error + Send + Sync>> {
        let mut request = Request::builder()
            .method(method)
            .uri(format!("{}{suffix}", self.endpoint));
        if let Some(token) = &self.token {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        let response = self
            .client
            .request(
                request
                    .header("content-type", "application/json")
                    .body(Full::new(body))?,
            )
            .await?;
        let status = response.status();
        let body = Limited::new(response.into_body(), 65536)
            .collect()
            .await?
            .to_bytes();
        Ok((status, body))
    }

    async fn heartbeat(self, body: Bytes, period: Duration, initial: Duration) {
        let mut backoff = initial;
        let mut registered = false;
        loop {
            let result = timeout(
                Duration::from_secs(30),
                self.send(Method::POST, "", body.clone()),
            )
            .await;
            let transient = match result {
                Ok(Ok((status, bytes))) if status.is_success() => {
                    match serde_json::from_slice::<RegisterResponse>(&bytes) {
                        Ok(reply) if !registered => {
                            tracing::info!(core=%self.endpoint, %status, state=?reply.status, graphs_version=reply.graphs_version, "graph registered")
                        }
                        Ok(reply) => {
                            tracing::debug!(core=%self.endpoint, %status, state=?reply.status, graphs_version=reply.graphs_version, "graph heartbeat")
                        }
                        Err(error) => {
                            tracing::warn!(core=%self.endpoint, %status, %error, "invalid registration response")
                        }
                    }
                    registered = true;
                    false
                }
                Ok(Ok((status, bytes))) if status.is_client_error() => {
                    let message = serde_json::from_slice::<ErrorBody>(&bytes)
                        .map(|e| e.error.message)
                        .unwrap_or_else(|_| String::from_utf8_lossy(&bytes).into_owned());
                    tracing::error!(core=%self.endpoint, %status, %message, "registration rejected");
                    false
                }
                Ok(Ok((status, _))) => {
                    tracing::warn!(core=%self.endpoint, %status, "registration failed");
                    true
                }
                Ok(Err(error)) => {
                    tracing::warn!(core=%self.endpoint, %error, "registration request failed");
                    true
                }
                Err(_) => {
                    tracing::warn!(core=%self.endpoint, "registration timed out");
                    true
                }
            };
            if transient {
                sleep(backoff).await;
                backoff = (backoff * 2).min(period);
            } else {
                backoff = initial;
                sleep(period).await;
            }
        }
    }
}

pub struct Registration {
    tasks: JoinSet<()>,
    cores: Vec<Core>,
    suffix: String,
}

impl Registration {
    pub fn start(
        urls: Vec<String>,
        token: Option<String>,
        request: RegisterRequest,
        period: Duration,
        initial: Duration,
    ) -> Self {
        let client = Client::builder(TokioExecutor::new()).build_http();
        let body = Bytes::from(serde_json::to_vec(&request).expect("string fields serialize"));
        let mut tasks = JoinSet::new();
        let mut cores = Vec::new();
        for url in urls {
            let core = Core {
                client: client.clone(),
                endpoint: format!("{url}/admin/graphs"),
                token: token.clone(),
            };
            tasks.spawn(
                core.clone()
                    .heartbeat(body.clone(), period, initial.min(period)),
            );
            cores.push(core);
        }
        let mut suffix = String::from("/");
        for b in request.feed_id.bytes() {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                suffix.push(char::from(b));
            } else {
                use std::fmt::Write;
                write!(suffix, "%{b:02X}").unwrap();
            }
        }
        Self {
            tasks,
            cores,
            suffix,
        }
    }

    pub async fn shutdown(mut self) {
        self.tasks.shutdown().await;
        for core in self.cores {
            let suffix = self.suffix.clone();
            self.tasks.spawn(async move {
                match timeout(
                    Duration::from_secs(2),
                    core.send(Method::DELETE, &suffix, Bytes::new()),
                )
                .await
                {
                    Ok(Ok((status, _))) => {
                        tracing::info!(core=%core.endpoint, %status, "graph removal answered")
                    }
                    Ok(Err(error)) => {
                        tracing::warn!(core=%core.endpoint, %error, "graph removal failed")
                    }
                    Err(_) => tracing::warn!(core=%core.endpoint, "graph removal timed out"),
                }
            });
        }
        while self.tasks.join_next().await.is_some() {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{extract::Request as ServerRequest, Router};
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };
    use tokio::time::Instant;

    fn request() -> RegisterRequest {
        RegisterRequest {
            feed_id: "one/two".into(),
            feed_version: "v1".into(),
            url: "http://graph".into(),
        }
    }

    #[tokio::test]
    async fn empty_list_creates_no_workers() {
        let r = Registration::start(
            vec![],
            None,
            request(),
            Duration::from_secs(30),
            Duration::from_secs(1),
        );
        assert!(r.tasks.is_empty());
        r.shutdown().await;
    }

    #[tokio::test]
    async fn retries_heartbeats_and_deregisters() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let count = Arc::new(AtomicUsize::new(0));
        let router = Router::new().fallback(move |req: ServerRequest| {
            let tx = tx.clone();
            let n = count.fetch_add(1, Ordering::Relaxed);
            async move {
                let (parts, body) = req.into_parts();
                let body = body.collect().await.unwrap().to_bytes();
                tx.send((Instant::now(), parts, body)).unwrap();
                match n {
                    0 | 1 => (StatusCode::SERVICE_UNAVAILABLE, ""),
                    2 => (
                        StatusCode::UNAUTHORIZED,
                        r#"{"error":{"code":"unauthorized","message":"bad token"}}"#,
                    ),
                    3 => (
                        StatusCode::ACCEPTED,
                        r#"{"feed_id":"one/two","status":"pending","graphs_version":0}"#,
                    ),
                    _ => (
                        StatusCode::OK,
                        r#"{"feed_id":"one/two","status":"active","graphs_version":1}"#,
                    ),
                }
            }
        });
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let period = Duration::from_millis(250);
        let initial = Duration::from_millis(10);
        let registration = Registration::start(
            vec![format!("http://{addr}")],
            Some("abc".into()),
            request(),
            period,
            initial,
        );
        let mut times = Vec::new();
        for _ in 0..5 {
            let (time, parts, body) = timeout(Duration::from_secs(2), rx.recv())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(parts.method, Method::POST);
            assert_eq!(parts.uri.path(), "/admin/graphs");
            assert_eq!(parts.headers["authorization"], "Bearer abc");
            assert_eq!(
                serde_json::from_slice::<RegisterRequest>(&body).unwrap(),
                request()
            );
            times.push(time);
        }
        for (pair, expected) in times.windows(2).zip([initial, initial * 2, period, period]) {
            let elapsed = pair[1] - pair[0];
            assert!(elapsed >= expected);
            if expected < period {
                assert!(elapsed < period);
            }
        }
        registration.shutdown().await;
        let (_, parts, _) = rx.recv().await.unwrap();
        assert_eq!(parts.method, Method::DELETE);
        assert_eq!(parts.uri.path(), "/admin/graphs/one%2Ftwo");
        assert_eq!(parts.headers["authorization"], "Bearer abc");
    }
}
