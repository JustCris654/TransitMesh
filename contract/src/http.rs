//! Content negotiation of the graph API (`docs/contracts.md` 1.3): JSON by
//! default, rkyv for a client that asks for it and has the same schema. The
//! extractors and the response work for any [`WireType`], in every server
//! that speaks the API.

use std::convert::Infallible;

use axum::body::Bytes;
use axum::extract::{FromRequest, FromRequestParts, Request};
use axum::http::{header, request::Parts, HeaderMap, HeaderName, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;

use crate::wire::{encode, AlignedVec, ValidatedArchive, WireType, RKYV_SCHEMA};
use crate::{ErrorBody, ErrorCode};

pub const RKYV_MEDIA_TYPE: &str = "application/x-rkyv";
/// Carries [`RKYV_SCHEMA`] next to every rkyv body and every request for one.
pub const SCHEMA_HEADER: HeaderName = HeaderName::from_static("x-tm-rkyv-schema");

/// Encoding of a body. As an extractor: the one to answer in, rkyv only for
/// a client whose `Accept` and schema headers both ask for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WireFormat {
    Json,
    Rkyv,
}

impl WireFormat {
    /// The encoding that `Content-Type` states, JSON when it is absent.
    pub fn of_body(headers: &HeaderMap) -> WireFormat {
        if names_rkyv(headers, header::CONTENT_TYPE) {
            WireFormat::Rkyv
        } else {
            WireFormat::Json
        }
    }
}

fn names_rkyv(headers: &HeaderMap, name: HeaderName) -> bool {
    headers
        .get_all(name)
        .iter()
        .any(|v| v.to_str().is_ok_and(|v| v.contains(RKYV_MEDIA_TYPE)))
}

fn has_our_schema(headers: &HeaderMap) -> bool {
    headers.get(SCHEMA_HEADER).is_some_and(|v| v == RKYV_SCHEMA)
}

impl<S: Sync> FromRequestParts<S> for WireFormat {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<WireFormat, Infallible> {
        let headers = &parts.headers;
        Ok(
            if names_rkyv(headers, header::ACCEPT) && has_our_schema(headers) {
                WireFormat::Rkyv
            } else {
                WireFormat::Json
            },
        )
    }
}

/// A request body: rkyv when `Content-Type` says so, else JSON whatever
/// `Content-Type` says. Oversized bodies are 413, anything else unreadable
/// (an rkyv body of another schema too) is 400.
#[derive(Debug)]
pub struct WireBody<T>(pub T);

impl<S: Send + Sync, T: WireType> FromRequest<S> for WireBody<T> {
    type Rejection = ErrorBody;

    async fn from_request(request: Request, state: &S) -> Result<WireBody<T>, ErrorBody> {
        let invalid = |message| ErrorBody::new(ErrorCode::InvalidRequest, message);
        let format = WireFormat::of_body(request.headers());
        let other_schema = format == WireFormat::Rkyv && !has_our_schema(request.headers());
        let bytes = Bytes::from_request(request, state).await.map_err(|e| {
            if e.status() == StatusCode::PAYLOAD_TOO_LARGE {
                ErrorBody::new(ErrorCode::PayloadTooLarge, e.body_text())
            } else {
                invalid(e.body_text())
            }
        })?;
        // Only now: an answer to a body half sent can end as a broken connection.
        if other_schema {
            return Err(invalid(format!(
                "an rkyv body needs {SCHEMA_HEADER}: {RKYV_SCHEMA}"
            )));
        }
        match format {
            WireFormat::Json => serde_json::from_slice(&bytes)
                .map_err(|e| invalid(format!("invalid JSON body: {e}"))),
            WireFormat::Rkyv => {
                let mut aligned = AlignedVec::with_capacity(bytes.len());
                aligned.extend_from_slice(&bytes);
                ValidatedArchive::<T>::new(aligned)
                    .and_then(|archive| archive.to_value())
                    .map_err(|e| invalid(format!("invalid rkyv body: {e}")))
            }
        }
        .map(WireBody)
    }
}

/// A 200 answer in the negotiated encoding.
#[derive(Debug)]
pub struct WireResponse<T>(pub WireFormat, pub T);

impl<T: WireType> IntoResponse for WireResponse<T> {
    fn into_response(self) -> Response {
        let WireResponse(format, value) = self;
        if format == WireFormat::Json {
            return Json(value).into_response();
        }
        match encode(&value) {
            Ok(bytes) => (
                [
                    (header::CONTENT_TYPE, RKYV_MEDIA_TYPE),
                    (header::VARY, "accept, x-tm-rkyv-schema"),
                    (SCHEMA_HEADER, RKYV_SCHEMA),
                ],
                Bytes::from_owner(bytes),
            )
                .into_response(),
            Err(e) => ErrorBody::new(ErrorCode::Internal, e.to_string()).into_response(),
        }
    }
}

/// Errors are JSON whatever the client accepts.
impl IntoResponse for ErrorBody {
    fn into_response(self) -> Response {
        let status = StatusCode::from_u16(self.error.code.http_status())
            .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        (status, Json(self)).into_response()
    }
}
