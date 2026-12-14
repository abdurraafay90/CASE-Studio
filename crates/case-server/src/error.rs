use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use case_core::CaseError;
use serde_json::json;

#[derive(Debug)]
pub struct ApiError {
    pub status: StatusCode,
    pub message: String,
    pub code: Option<&'static str>,
}

impl ApiError {
    pub fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
            code: None,
        }
    }

    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, message)
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, message)
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, message)
    }

    pub fn service_unavailable(message: impl Into<String>) -> Self {
        Self::new(StatusCode::SERVICE_UNAVAILABLE, message)
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.status.as_u16(), self.message)
    }
}

impl std::error::Error for ApiError {}

impl From<CaseError> for ApiError {
    fn from(err: CaseError) -> Self {
        let (status, code) = match &err {
            CaseError::NotFound(_) => (StatusCode::NOT_FOUND, None),
            CaseError::InvalidInput(_) | CaseError::Modelfile(_) | CaseError::Gguf(_) => {
                (StatusCode::BAD_REQUEST, None)
            }
            CaseError::Offline(_) => (StatusCode::FORBIDDEN, Some("offline_mode")),
            CaseError::Engine(_) => (StatusCode::SERVICE_UNAVAILABLE, None),
            CaseError::Cancelled => (StatusCode::BAD_REQUEST, None),
            CaseError::Config(_)
            | CaseError::Database(_)
            | CaseError::Io(_)
            | CaseError::Http(_)
            | CaseError::Download(_)
            | CaseError::Internal(_) => (StatusCode::INTERNAL_SERVER_ERROR, None),
        };
        Self {
            status,
            message: err.to_string(),
            code,
        }
    }
}

impl From<anyhow::Error> for ApiError {
    fn from(err: anyhow::Error) -> Self {
        Self::internal(err.to_string())
    }
}

impl From<reqwest::Error> for ApiError {
    fn from(err: reqwest::Error) -> Self {
        Self::service_unavailable(format!("Upstream inference engine error: {}", err))
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = match self.code {
            Some(code) => json!({ "error": self.message, "code": code }),
            None => json!({ "error": self.message }),
        };
        (self.status, Json(body)).into_response()
    }
}

pub type ApiResult<T> = std::result::Result<T, ApiError>;
