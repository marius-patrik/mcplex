#![allow(unused_crate_dependencies)]

use std::sync::Arc;

use clap::Parser;
use mcp_harness::a2a;
use mcp_harness::ctm::{Ctm, CtmConfig};
use mcp_harness::event::EventHub;
use mcp_harness::llm::{GatewayLlmClient, LlmClient, MockLlmClient};
use mcp_harness::mcp_server;
use mcp_harness::store::{HarnessStore, MemHarnessStore, PgHarnessStore};
use mcp_harness::tools::{MockToolBridge, ToolBridge};
use serde_json::Value;

#[derive(Debug, Parser)]
#[command(
    name = "mcp-harness",
    version,
    about = "Fractal CTM + A2A agent harness"
)]
struct Cli {
    /// Mode: mcp, acp or a2a. Defaults to mcp.
    #[arg(value_name = "MODE")]
    mode: Option<String>,

    #[arg(long)]
    mcp: bool,

    #[arg(long)]
    acp: bool,

    #[arg(long)]
    a2a: bool,

    /// A2A bind port.
    #[arg(long, env = "MCPLEX_A2A_PORT", default_value_t = 8787)]
    port: u16,
}

async fn build_store() -> anyhow::Result<Arc<dyn HarnessStore>> {
    let url = std::env::var("MCPLEX_DATABASE_URL")
        .or_else(|_| std::env::var("DATABASE_URL"))
        .ok();
    if let Some(url) = url {
        let store = PgHarnessStore::connect(&url).await?;
        Ok(Arc::new(store))
    } else {
        let store = MemHarnessStore::new();
        store.migrate().await?;
        Ok(Arc::new(store))
    }
}

fn build_llm() -> Arc<dyn LlmClient> {
    // Deterministic test hook: `MCPLEX_LLM_SCRIPT` is a JSON array of
    // `[function, response]` pairs consumed by the mock before its defaults.
    if let Ok(script) = std::env::var("MCPLEX_LLM_SCRIPT") {
        match serde_json::from_str::<Vec<(String, Value)>>(&script) {
            Ok(items) => {
                let llm = MockLlmClient::new();
                for (function, value) in items {
                    llm.push(&function, value);
                }
                return Arc::new(llm);
            }
            Err(error) => tracing::warn!(%error, "ignoring malformed MCPLEX_LLM_SCRIPT"),
        }
    }
    if std::env::var("LITELLM_BASE_URL").is_ok() {
        Arc::new(GatewayLlmClient::from_env())
    } else {
        Arc::new(MockLlmClient::new())
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    mcp_harness::init_tracing();
    let cli = Cli::parse();
    let mode = if cli.mcp {
        "mcp".to_string()
    } else if cli.acp {
        "acp".to_string()
    } else if cli.a2a {
        "a2a".to_string()
    } else {
        cli.mode.unwrap_or_else(|| "mcp".to_string()).to_lowercase()
    };

    let store = build_store().await?;
    let hub = EventHub::new();
    let llm = build_llm();
    let tools: Arc<dyn ToolBridge> = Arc::new(MockToolBridge::new());
    let ctm = Ctm::new(store, hub, llm, tools, CtmConfig::default());

    match mode.as_str() {
        "mcp" => mcp_server::serve_stdio(ctm).await?,
        "acp" => mcp_harness::acp::serve_stdio(ctm).await?,
        "a2a" => {
            let address = std::net::SocketAddr::from(([127, 0, 0, 1], cli.port));
            a2a::serve(ctm, address).await?;
        }
        other => anyhow::bail!("unknown mode {other}; expected mcp, acp or a2a"),
    }
    Ok(())
}
