use std::time::Duration;

use reqwest::{Method, RequestBuilder, StatusCode};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::error::GatewayError;
use crate::types::{
    CompleteParams, CompleteResponse, EmbedParams, EmbedResponse, ModelInfo, ModelsResponse,
};

const DEFAULT_BASE_URL: &str = "http://127.0.0.1:4000";

#[derive(Debug, Clone)]
pub struct Upstream {
    client: reqwest::Client,
    base_url: String,
    api_key: Option<String>,
}

impl Upstream {
    pub fn new(base_url: impl Into<String>, api_key: Option<String>) -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(120))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            client,
            base_url: base_url.into(),
            api_key: api_key.filter(|key| !key.is_empty()),
        }
    }

    pub fn from_env() -> Self {
        let base_url =
            std::env::var("LITELLM_BASE_URL").unwrap_or_else(|_| DEFAULT_BASE_URL.to_string());
        let api_key = std::env::var("LITELLM_API_KEY").ok();
        Self::new(base_url, api_key)
    }

    fn request(&self, method: Method, path: &str) -> RequestBuilder {
        let url = format!("{}{}", self.base_url.trim_end_matches('/'), path);
        let builder = self.client.request(method, url);
        match &self.api_key {
            Some(key) => builder.bearer_auth(key),
            None => builder,
        }
    }

    async fn send(&self, builder: RequestBuilder) -> Result<(StatusCode, String), GatewayError> {
        let response = builder
            .send()
            .await
            .map_err(|error| GatewayError::transport(format!("request failed: {error}")))?;
        let status = response.status();
        let body = response.text().await.map_err(|error| {
            GatewayError::transport(format!(
                "failed to read upstream body after HTTP {}: {error}",
                status.as_u16()
            ))
        })?;
        if !status.is_success() {
            return Err(GatewayError::status(status.as_u16(), body));
        }
        Ok((status, body))
    }

    async fn post_json<T: DeserializeOwned>(
        &self,
        path: &str,
        body: &Value,
    ) -> Result<T, GatewayError> {
        let (status, text) = self
            .send(self.request(Method::POST, path).json(body))
            .await?;
        serde_json::from_str(&text)
            .map_err(|error| GatewayError::invalid_response(Some(status.as_u16()), &text, error))
    }

    pub async fn models(&self) -> Result<ModelsResponse, GatewayError> {
        let (status, text) = self.send(self.request(Method::GET, "/v1/models")).await?;
        let value: Value = serde_json::from_str(&text)
            .map_err(|error| GatewayError::invalid_response(Some(status.as_u16()), &text, error))?;
        let entries = value
            .get("data")
            .and_then(Value::as_array)
            .or_else(|| value.as_array())
            .ok_or_else(|| {
                GatewayError::invalid_shape(
                    Some(status.as_u16()),
                    "expected a `data` array in the /v1/models response",
                )
            })?;

        let mut models = Vec::with_capacity(entries.len());
        for entry in entries {
            let model: UpstreamModel = serde_json::from_value(entry.clone()).map_err(|error| {
                GatewayError::invalid_response(
                    Some(status.as_u16()),
                    &text,
                    format!("invalid model entry: {error}"),
                )
            })?;
            models.push(model.into_model_info());
        }
        Ok(ModelsResponse { models })
    }

    pub async fn complete(
        &self,
        params: &CompleteParams,
    ) -> Result<CompleteResponse, GatewayError> {
        let mut body = json!({
            "model": &params.model,
            "messages": &params.messages,
        });
        if let Some(tools) = &params.tools {
            body["tools"] = json!(tools);
        }
        if let Some(temperature) = params.temperature {
            body["temperature"] = json!(temperature);
        }
        if let Some(max_tokens) = params.max_tokens {
            body["max_tokens"] = json!(max_tokens);
        }

        let upstream: UpstreamCompletion = self.post_json("/v1/chat/completions", &body).await?;
        let choice = upstream.choices.into_iter().next().ok_or_else(|| {
            GatewayError::invalid_shape(
                Some(StatusCode::OK.as_u16()),
                "upstream completion response contained no choices",
            )
        })?;

        Ok(CompleteResponse {
            content: choice.message.content.unwrap_or_default(),
            tool_calls: choice.message.tool_calls,
            usage: upstream.usage.unwrap_or_else(|| json!({})),
        })
    }

    pub async fn embed(&self, params: &EmbedParams) -> Result<EmbedResponse, GatewayError> {
        let body = json!({
            "model": &params.model,
            "input": &params.input,
        });
        let upstream: UpstreamEmbeddings = self.post_json("/v1/embeddings", &body).await?;
        let mut data = upstream.data;
        data.sort_by_key(|entry| entry.index.unwrap_or(0));
        Ok(EmbedResponse {
            embeddings: data.into_iter().map(|entry| entry.embedding).collect(),
        })
    }
}

#[derive(Debug, Deserialize)]
struct UpstreamModel {
    id: String,
    #[serde(default)]
    provider: Option<String>,
    #[serde(default)]
    owned_by: Option<String>,
    #[serde(default)]
    context: Option<u64>,
    #[serde(default)]
    max_context_tokens: Option<u64>,
    #[serde(default)]
    model_info: Option<ModelInfoExtra>,
}

#[derive(Debug, Deserialize)]
struct ModelInfoExtra {
    #[serde(default)]
    max_input_tokens: Option<u64>,
    #[serde(default)]
    max_tokens: Option<u64>,
}

impl UpstreamModel {
    fn into_model_info(self) -> ModelInfo {
        let provider = self
            .provider
            .filter(|provider| !provider.is_empty())
            .or_else(|| {
                self.owned_by
                    .filter(|provider| !provider.is_empty() && provider != "system")
            })
            .or_else(|| {
                self.id
                    .split_once('/')
                    .map(|(prefix, _)| prefix.to_string())
                    .filter(|prefix| !prefix.is_empty())
            })
            .unwrap_or_else(|| "litellm".to_string());

        let context = self
            .context
            .or(self.max_context_tokens)
            .or_else(|| {
                self.model_info
                    .as_ref()
                    .and_then(|info| info.max_input_tokens.or(info.max_tokens))
            })
            .unwrap_or(0);

        ModelInfo {
            id: self.id,
            provider,
            context,
        }
    }
}

#[derive(Debug, Deserialize)]
struct UpstreamCompletion {
    #[serde(default)]
    choices: Vec<UpstreamChoice>,
    #[serde(default)]
    usage: Option<Value>,
}

#[derive(Debug, Deserialize)]
struct UpstreamChoice {
    message: UpstreamMessage,
}

#[derive(Debug, Deserialize)]
struct UpstreamMessage {
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    tool_calls: Option<Value>,
}

#[derive(Debug, Deserialize)]
struct UpstreamEmbeddings {
    data: Vec<UpstreamEmbedding>,
}

#[derive(Debug, Deserialize)]
struct UpstreamEmbedding {
    embedding: Vec<f64>,
    #[serde(default)]
    index: Option<usize>,
}
