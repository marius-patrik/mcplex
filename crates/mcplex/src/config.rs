use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    pub database_url: Option<String>,
    pub data_dir: PathBuf,
    pub idle_ttl_secs: u64,
}

impl Config {
    pub fn from_env() -> Self {
        let data_dir = std::env::var("MCPLEX_DATA_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| default_data_dir());
        let database_url = std::env::var("MCPLEX_DATABASE_URL")
            .ok()
            .or_else(|| std::env::var("DATABASE_URL").ok());
        let idle_ttl_secs = std::env::var("MCPLEX_IDLE_TTL_SECS")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(300);
        Self {
            database_url,
            data_dir,
            idle_ttl_secs,
        }
    }
}

fn default_data_dir() -> PathBuf {
    std::env::var("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."))
        .join(".mcplex")
}
