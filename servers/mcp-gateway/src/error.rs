use std::fmt;

use rmcp::model::{ErrorCode, ErrorData};
use serde_json::json;

const BODY_EXCERPT_LIMIT: usize = 512;

/// A typed failure from the upstream OpenAI-compatible API.
///
/// `status` is present whenever the upstream answered with a non-2xx response.
/// `body_excerpt` is a short, human-readable slice of the upstream body so the
/// caller can diagnose the failure without the server swallowing it.
#[derive(Debug, Clone)]
pub struct GatewayError {
    pub status: Option<u16>,
    pub body_excerpt: Option<String>,
    pub message: String,
}

impl GatewayError {
    pub fn transport(message: impl Into<String>) -> Self {
        Self {
            status: None,
            body_excerpt: None,
            message: message.into(),
        }
    }

    pub fn status(status: u16, body: impl Into<String>) -> Self {
        let body = body.into();
        Self {
            status: Some(status),
            body_excerpt: Some(excerpt(&body)),
            message: format!("upstream returned HTTP {status}"),
        }
    }

    pub fn invalid_response(status: Option<u16>, body: &str, detail: impl fmt::Display) -> Self {
        Self {
            status,
            body_excerpt: Some(excerpt(body)),
            message: format!("invalid upstream response: {detail}"),
        }
    }

    pub fn invalid_shape(status: Option<u16>, detail: impl Into<String>) -> Self {
        Self {
            status,
            body_excerpt: None,
            message: detail.into(),
        }
    }
}

fn excerpt(body: &str) -> String {
    let trimmed = body.trim();
    let mut chars = trimmed.chars();
    let head: String = chars.by_ref().take(BODY_EXCERPT_LIMIT).collect();
    if chars.next().is_some() {
        format!("{head}...")
    } else {
        head
    }
}

impl fmt::Display for GatewayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)?;
        if let Some(body) = &self.body_excerpt
            && !body.is_empty()
        {
            write!(f, " (body: {body})")?;
        }
        Ok(())
    }
}

impl std::error::Error for GatewayError {}

impl From<GatewayError> for ErrorData {
    fn from(error: GatewayError) -> Self {
        let message = error.to_string();
        let data = json!({
            "status": error.status,
            "body_excerpt": error.body_excerpt,
        });
        ErrorData::new(ErrorCode::INTERNAL_ERROR, message, Some(data))
    }
}
