use std::fmt;

pub type Result<T> = std::result::Result<T, HarnessError>;

#[derive(Debug)]
pub enum HarnessError {
    Store(String),
    Llm(String),
    Tool(String),
    Ptc(String),
    NotFound(String),
    Invalid(String),
    Json(serde_json::Error),
    Io(std::io::Error),
    Http(String),
}

impl fmt::Display for HarnessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HarnessError::Store(message) => write!(f, "store error: {message}"),
            HarnessError::Llm(message) => write!(f, "llm error: {message}"),
            HarnessError::Tool(message) => write!(f, "tool error: {message}"),
            HarnessError::Ptc(message) => write!(f, "ptc error: {message}"),
            HarnessError::NotFound(message) => write!(f, "not found: {message}"),
            HarnessError::Invalid(message) => write!(f, "invalid input: {message}"),
            HarnessError::Json(error) => write!(f, "json error: {error}"),
            HarnessError::Io(error) => write!(f, "io error: {error}"),
            HarnessError::Http(message) => write!(f, "http error: {message}"),
        }
    }
}

impl std::error::Error for HarnessError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            HarnessError::Json(error) => Some(error),
            HarnessError::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<sqlx::Error> for HarnessError {
    fn from(error: sqlx::Error) -> Self {
        HarnessError::Store(error.to_string())
    }
}

impl From<serde_json::Error> for HarnessError {
    fn from(error: serde_json::Error) -> Self {
        HarnessError::Json(error)
    }
}

impl From<std::io::Error> for HarnessError {
    fn from(error: std::io::Error) -> Self {
        HarnessError::Io(error)
    }
}

impl From<reqwest::Error> for HarnessError {
    fn from(error: reqwest::Error) -> Self {
        HarnessError::Http(error.to_string())
    }
}
