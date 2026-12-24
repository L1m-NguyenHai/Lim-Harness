//! Errors as clients see them. Messages are English; clients translate by `code`.
use axum::{
    http::{header, StatusCode},
    response::{IntoResponse, Response},
};
use serde_json::{json, Value};

#[derive(Clone, Debug)]
pub struct ApiError {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: String,
    /// Seconds, sent as `Retry-After`.
    pub retry: Option<u64>,
}

pub type ApiResult<T> = Result<T, ApiError>;

impl ApiError {
    fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self { status, code, message: message.into(), retry: None }
    }
    pub fn bad(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "bad_request", message)
    }
    pub fn signed_out() -> Self {
        Self::new(StatusCode::UNAUTHORIZED, "signed_out", "Sign in first.")
    }
    pub fn wrong_login(message: &str) -> Self {
        Self::new(StatusCode::UNAUTHORIZED, "wrong_login", message)
    }
    pub fn forbidden(message: &str) -> Self {
        Self::new(StatusCode::FORBIDDEN, "forbidden", message)
    }
    pub fn not_found() -> Self {
        Self::new(StatusCode::NOT_FOUND, "not_found", "Not found.")
    }
    pub fn busy() -> Self {
        Self::new(StatusCode::CONFLICT, "busy", "This chat is already answering.")
    }
    pub fn too_large(message: impl Into<String>) -> Self {
        Self::new(StatusCode::PAYLOAD_TOO_LARGE, "too_large", message)
    }
    pub fn too_many(message: &str, retry: u64) -> Self {
        Self { retry: Some(retry.max(1)), ..Self::new(StatusCode::TOO_MANY_REQUESTS, "too_many", message) }
    }
    pub fn upstream(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_GATEWAY, "upstream", message)
    }
    pub fn internal() -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, "internal", "The server could not do this.")
    }

    pub fn body(&self) -> Value {
        json!({"code": self.code, "message": self.message})
    }

    fn respond(&self, body: Value) -> Response {
        let mut response = json_response(self.status, &body);
        if let Some(seconds) = self.retry {
            response.headers_mut().insert(header::RETRY_AFTER, seconds.into());
        }
        response
    }

    /// The same error in OpenAI's shape, for `/v1`.
    pub fn openai(&self) -> Response {
        let kind = match self.status.as_u16() {
            401 => "authentication_error",
            429 => "rate_limit_error",
            400..=499 => "invalid_request_error",
            _ => "server_error",
        };
        self.respond(json!({"error": {"message": self.message, "type": kind, "param": null, "code": self.code}}))
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        self.respond(json!({"error": self.body()}))
    }
}

/// A storage error. SQLite's messages name tables and columns, never values, so they may be
/// printed; the client only learns that something failed.
impl From<harness_store::rusqlite::Error> for ApiError {
    fn from(error: harness_store::rusqlite::Error) -> Self {
        eprintln!("storage error: {error}");
        Self::internal()
    }
}

pub fn json_response(status: StatusCode, body: &Value) -> Response {
    (status, [(header::CONTENT_TYPE, "application/json; charset=utf-8")], body.to_string()).into_response()
}
