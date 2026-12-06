use anyhow::Context;
use clap::Parser;
use mcp_gateway::Gateway;
use rmcp::ServiceExt;
use rmcp::transport::io::stdio;
use tracing_subscriber::EnvFilter;

#[derive(Debug, Parser)]
#[command(
    name = "mcp-gateway",
    version,
    about = "MCP server wrapping LiteLLM's OpenAI-compatible API"
)]
struct Args {
    /// Base URL of the OpenAI-compatible upstream.
    #[arg(
        long,
        env = "LITELLM_BASE_URL",
        default_value = "http://127.0.0.1:4000"
    )]
    base_url: String,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env())
        .with_writer(std::io::stderr)
        .init();

    let args = Args::parse();
    let api_key = std::env::var("LITELLM_API_KEY").ok();

    let service = Gateway::new(args.base_url, api_key)
        .serve(stdio())
        .await
        .context("failed to start mcp-gateway over stdio")?;
    service
        .waiting()
        .await
        .context("mcp-gateway stopped unexpectedly")?;
    Ok(())
}
