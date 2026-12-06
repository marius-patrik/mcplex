use thiserror::Error;

pub type Result<T> = std::result::Result<T, McplexError>;

#[derive(Debug, Error)]
pub enum McplexError {
    #[error("database error: {0}")]
    Db(#[from] sqlx::Error),

    #[error("migration error: {0}")]
    Migrate(#[from] sqlx::migrate::MigrateError),

    #[cfg(feature = "embedded-db")]
    #[error("embedded postgres error: {0}")]
    Embedded(#[from] postgresql_embedded::Error),

    #[error("mcp error: {0}")]
    Mcp(String),

    #[error("json patch error: {0}")]
    Patch(#[from] json_patch::PatchError),

    #[error("serialization error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    #[error("config error: {0}")]
    Config(String),

    #[error("{0}")]
    Other(String),
}
