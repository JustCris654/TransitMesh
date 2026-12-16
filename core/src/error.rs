use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use tm_contract::{ErrorBody, ErrorCode};

use crate::graph_client::GraphError;

/// An error answered with the contract error body (`docs/contracts.md` 1.1).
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
        tracing::warn!(error = %e, "graph call failed");
        ApiError::new(ErrorCode::GraphUnavailable, e.to_string())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = StatusCode::from_u16(self.code.http_status())
            .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        (status, Json(ErrorBody::new(self.code, self.message))).into_response()
    }
}
