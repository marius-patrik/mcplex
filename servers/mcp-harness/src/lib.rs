#![allow(unused_crate_dependencies)]

pub mod a2a;
pub mod acp;
pub mod cancel;
pub mod ctm;
pub mod error;
pub mod event;
pub mod llm;
pub mod llm_fns;
pub mod mcp_server;
pub mod memory;
pub mod models;
pub mod ptc;
pub mod scheduler;
pub mod store;
pub mod tools;

pub use cancel::CancelToken;
pub use ctm::{Ctm, CtmConfig, SpawnRequest};
pub use error::{HarnessError, Result};
pub use event::EventHub;
pub use llm::{GatewayLlmClient, LlmClient, LlmRequest, LlmResponse, MockLlmClient};
pub use store::{HarnessStore, MemHarnessStore, PgHarnessStore, TaskRecord};
pub use tools::{MockToolBridge, ToolBridge, ToolCatalog};

pub fn init_tracing() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .try_init();
}
