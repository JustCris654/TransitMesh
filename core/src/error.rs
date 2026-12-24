use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use tm_contract::{ErrorBody, ErrorCode};
use tonic::{Code, Status};

use crate::graph_client::GraphError;
use crate::limit::RETRY_AFTER_S;

/// An error answered with the contract error body (`docs/contracts.md` 1.1). The
/// response has the code as an extension too, for [`crate::metrics`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiError {
    pub code: ErrorCode,
    pub message: String,
}

impl ApiError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> ApiError {
        ApiError {
            code,
            message: message.into(),
        }
    }

    pub fn invalid_request(message: impl Into<String>) -> ApiError {
        ApiError::new(ErrorCode::InvalidRequest, message)
    }

    pub fn internal(message: impl Into<String>) -> ApiError {
        ApiError::new(ErrorCode::Internal, message)
    }
}

impl From<GraphError> for ApiError {
    fn from(e: GraphError) -> ApiError {
        tracing::warn!(error = e.for_log(), "graph call failed");
        ApiError::new(ErrorCode::GraphUnavailable, e.to_string())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = StatusCode::from_u16(self.code.http_status())
            .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        let is_busy = self.code == ErrorCode::TooManyRequests;
        let retry = is_busy.then(|| [(header::RETRY_AFTER, RETRY_AFTER_S.to_string())]);
        (status, retry, Extension(self.code), Json(ErrorBody::new(self.code, self.message))).into_response()
    }
}

/// The gRPC form of the error. The contract code goes in the `tm-error-code`
/// metadata, because several codes share one gRPC status. The message is cut:
/// it can quote the request, and clients refuse headers of more than 8 to 16 KB.
impl From<ApiError> for Status {
    fn from(mut e: ApiError) -> Status {
        let code = match e.code {
            ErrorCode::InvalidRequest => Code::InvalidArgument,
            ErrorCode::NotFound => Code::NotFound,
            ErrorCode::Unauthorized => Code::Unauthenticated,
            ErrorCode::Conflict => Code::AlreadyExists,
            ErrorCode::PayloadTooLarge | ErrorCode::TooManyRequests => Code::ResourceExhausted,
            ErrorCode::Timeout => Code::DeadlineExceeded,
            ErrorCode::OutsideCoverage | ErrorCode::DateOutOfRange => Code::FailedPrecondition,
            ErrorCode::NotReady | ErrorCode::GraphUnavailable => Code::Unavailable,
            ErrorCode::Internal => Code::Internal,
        };
        if let Some((end, _)) = e.message.char_indices().nth(500) {
            e.message.truncate(end);
        }
        let mut status = Status::new(code, e.message);
        if let Ok(name) = e.code.to_string().parse() {
            status.metadata_mut().insert("tm-error-code", name);
        }
        if e.code == ErrorCode::TooManyRequests {
            status.metadata_mut().insert("retry-after", RETRY_AFTER_S.into());
        }
        status
    }
}
