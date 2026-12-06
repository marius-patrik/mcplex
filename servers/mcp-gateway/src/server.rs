use std::sync::Arc;

use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::model::ErrorData;
use rmcp::{ServerHandler, tool, tool_handler, tool_router};

use crate::error::GatewayError;
use crate::types::{
    CompleteParams, CompleteResponse, EmbedParams, EmbedResponse, ModelsParams, ModelsResponse,
};
use crate::upstream::Upstream;

#[derive(Clone)]
pub struct Gateway {
    upstream: Arc<Upstream>,
}

impl Gateway {
    pub fn new(base_url: impl Into<String>, api_key: Option<String>) -> Self {
        Self {
            upstream: Arc::new(Upstream::new(base_url, api_key)),
        }
    }

    pub fn from_env() -> Self {
        Self {
            upstream: Arc::new(Upstream::from_env()),
        }
    }

    pub async fn models(&self) -> Result<ModelsResponse, GatewayError> {
        self.upstream.models().await
    }

    pub async fn complete(
        &self,
        params: &CompleteParams,
    ) -> Result<CompleteResponse, GatewayError> {
        self.upstream.complete(params).await
    }

    pub async fn embed(&self, params: &EmbedParams) -> Result<EmbedResponse, GatewayError> {
        self.upstream.embed(params).await
    }
}

#[tool_router]
impl Gateway {
    #[tool(
        name = "gateway.models",
        description = "List models exposed by the upstream LiteLLM gateway."
    )]
    async fn gateway_models(
        &self,
        Parameters(_params): Parameters<ModelsParams>,
    ) -> Result<Json<ModelsResponse>, ErrorData> {
        self.models().await.map(Json).map_err(ErrorData::from)
    }

    #[tool(
        name = "gateway.complete",
        description = "Create an OpenAI-compatible chat completion through the upstream gateway."
    )]
    async fn gateway_complete(
        &self,
        Parameters(params): Parameters<CompleteParams>,
    ) -> Result<Json<CompleteResponse>, ErrorData> {
        self.complete(&params)
            .await
            .map(Json)
            .map_err(ErrorData::from)
    }

    #[tool(
        name = "gateway.embed",
        description = "Create OpenAI-compatible embeddings through the upstream gateway."
    )]
    async fn gateway_embed(
        &self,
        Parameters(params): Parameters<EmbedParams>,
    ) -> Result<Json<EmbedResponse>, ErrorData> {
        self.embed(&params).await.map(Json).map_err(ErrorData::from)
    }
}

#[tool_handler(
    name = "mcp-gateway",
    instructions = "Proxies LiteLLM's OpenAI-compatible API as MCP tools."
)]
impl ServerHandler for Gateway {}
