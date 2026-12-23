//! HTTP client of the real-time sources: `http` and `https`, conditional
//! requests, redirects.

use http_body_util::{BodyExt, Empty, Limited};
use hyper::{
    body::Bytes,
    header::{self, HeaderValue},
    Request, StatusCode, Uri,
};
use hyper_rustls::{HttpsConnector, HttpsConnectorBuilder};
use hyper_util::{
    client::legacy::{connect::HttpConnector, Client},
    rt::TokioExecutor,
};

/// A decoded message can need many times the memory of its bytes. The timetable of
/// a region in SIRI is 10 to 20 MB.
const MAX_BODY_BYTES: usize = 64 * 1024 * 1024;
const MAX_REDIRECTS: usize = 5;

#[derive(Clone)]
pub struct Http(Client<HttpsConnector<HttpConnector>, Empty<Bytes>>);

/// A document with what a server needs to say later that it has not changed.
#[derive(Debug, Clone, Default)]
pub struct Document {
    pub body: Bytes,
    etag: Option<HeaderValue>,
    last_modified: Option<HeaderValue>,
}

impl Http {
    pub fn new() -> Http {
        let connector = HttpsConnectorBuilder::new()
            .with_webpki_roots()
            .https_or_http()
            .enable_http1()
            .build();
        Http(Client::builder(TokioExecutor::new()).build(connector))
    }

    /// The current document at `uri`: `known` itself when it still is.
    pub async fn get(&self, uri: &Uri, known: Document) -> Result<Document, String> {
        let mut uri = uri.clone();
        for _ in 0..=MAX_REDIRECTS {
            let mut request = Request::get(&uri);
            for (name, value) in [
                (header::IF_NONE_MATCH, &known.etag),
                (header::IF_MODIFIED_SINCE, &known.last_modified),
            ] {
                if let Some(value) = value {
                    request = request.header(name, value);
                }
            }
            let request = request.body(Empty::new()).map_err(|e| e.to_string())?;
            let response = self.0.request(request).await.map_err(|e| {
                // The outer error only says "client error (Connect)".
                let cause = std::error::Error::source(&e).map(|e| format!(": {e}"));
                format!("{e}{}", cause.unwrap_or_default())
            })?;
            let status = response.status();
            let headers = response.headers();
            if status == StatusCode::NOT_MODIFIED {
                return Ok(known);
            }
            if let (true, Some(location)) = (status.is_redirection(), headers.get(header::LOCATION))
            {
                uri = redirected(&uri, location)?;
                continue;
            }
            if status != StatusCode::OK {
                return Err(format!("HTTP {status}"));
            }
            let (etag, last_modified) = (
                headers.get(header::ETAG).cloned(),
                headers.get(header::LAST_MODIFIED).cloned(),
            );
            let body = Limited::new(response.into_body(), MAX_BODY_BYTES);
            return Ok(Document {
                body: body.collect().await.map_err(|e| e.to_string())?.to_bytes(),
                etag,
                last_modified,
            });
        }
        Err("too many redirects".into())
    }
}

/// The target of a `Location`: a whole URL, or a path on the same server.
fn redirected(from: &Uri, location: &HeaderValue) -> Result<Uri, String> {
    let invalid = |_| "invalid redirect".to_string();
    let target = Uri::try_from(location.as_bytes()).map_err(invalid)?;
    if target.authority().is_some() {
        return Ok(target);
    }
    let mut parts = from.clone().into_parts();
    parts.path_and_query = target.into_parts().path_and_query;
    Uri::from_parts(parts).map_err(|_| "invalid redirect".to_string())
}
