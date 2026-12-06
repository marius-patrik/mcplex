#![allow(unused_crate_dependencies)]

use anyhow::Context;
use mcp_ui::UiServer;
use rmcp::ServiceExt;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_max_level(tracing::Level::WARN)
        .init();

    let service = UiServer::new()
        .serve(rmcp::transport::stdio())
        .await
        .context("failed to start mcp-ui over stdio")?;

    service.waiting().await.context("mcp-ui transport failed")?;
    Ok(())
}
