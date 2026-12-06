use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{HarnessError, Result};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmRequest {
    pub function: String,
    pub input: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmResponse {
    pub content: String,
}

#[async_trait]
pub trait LlmClient: Send + Sync {
    async fn complete(&self, req: LlmRequest) -> Result<LlmResponse>;
}

fn default_response(function: &str) -> Value {
    match function {
        "reason_tick" => serde_json::json!({"intent": "check_done"}),
        "compose_message" => serde_json::json!({"text": ""}),
        "audit_and_eval" => serde_json::json!({"pass": true, "score": 1.0, "gaps": []}),
        "plan_subtasks" => serde_json::json!({"subtasks": []}),
        "summarize_stm" => serde_json::json!({"mtm": [], "salient": []}),
        "distill_memory" => serde_json::json!({"drafts": []}),
        "analyze_failure" => serde_json::json!({
            "why_failed": "unspecified",
            "anti_pattern": "unspecified",
            "new_approach": "retry"
        }),
        _ => serde_json::json!({}),
    }
}

/// Scripted client: each call pops the next response queued for that function.
#[derive(Default)]
pub struct MockLlmClient {
    responses: Mutex<HashMap<String, VecDeque<String>>>,
    calls: Mutex<Vec<LlmRequest>>,
}

impl MockLlmClient {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn scripted<I>(items: I) -> Self
    where
        I: IntoIterator<Item = (&'static str, Value)>,
    {
        let client = Self::new();
        for (function, value) in items {
            client.push(function, value);
        }
        client
    }

    pub fn push(&self, function: &str, value: Value) {
        self.responses
            .lock()
            .expect("responses lock")
            .entry(function.to_string())
            .or_default()
            .push_back(value.to_string());
    }

    pub fn calls(&self) -> Vec<LlmRequest> {
        self.calls.lock().expect("calls lock").clone()
    }
}

#[async_trait]
impl LlmClient for MockLlmClient {
    async fn complete(&self, req: LlmRequest) -> Result<LlmResponse> {
        self.calls.lock().expect("calls lock").push(req.clone());
        let queued = self
            .responses
            .lock()
            .expect("responses lock")
            .get_mut(&req.function)
            .and_then(|queue| queue.pop_front());
        let content = match queued {
            Some(content) => content,
            None => default_response(&req.function).to_string(),
        };
        Ok(LlmResponse { content })
    }
}

/// OpenAI-compatible client pointed at LiteLLM.
pub struct GatewayLlmClient {
    client: reqwest::Client,
    base_url: String,
    api_key: Option<String>,
    model: String,
}

impl GatewayLlmClient {
    pub fn from_env() -> Self {
        let base_url = std::env::var("LITELLM_BASE_URL")
            .unwrap_or_else(|_| "http://127.0.0.1:4000".to_string());
        let api_key = std::env::var("LITELLM_API_KEY").ok();
        let model = std::env::var("LITELLM_MODEL").unwrap_or_else(|_| "gpt-4o-mini".to_string());
        Self {
            client: reqwest::Client::new(),
            base_url,
            api_key,
            model,
        }
    }

    pub fn new(
        base_url: impl Into<String>,
        api_key: Option<String>,
        model: impl Into<String>,
    ) -> Self {
        Self {
            client: reqwest::Client::new(),
            base_url: base_url.into(),
            api_key,
            model: model.into(),
        }
    }
}

#[async_trait]
impl LlmClient for GatewayLlmClient {
    async fn complete(&self, req: LlmRequest) -> Result<LlmResponse> {
        let system = req.system.unwrap_or_else(|| {
            "You are a stateless function. Reply with exactly one JSON value matching the \
             requested output schema and no prose."
                .to_string()
        });
        let body = serde_json::json!({
            "model": self.model,
            "messages": [
                {"role": "system", "content": system},
                {"role": "user", "content": req.input.to_string()},
            ],
            "temperature": 0,
            "response_format": {"type": "json_object"},
        });
        let url = format!(
            "{}/v1/chat/completions",
            self.base_url.trim_end_matches('/')
        );
        let mut builder = self.client.post(url).json(&body);
        if let Some(key) = &self.api_key {
            builder = builder.bearer_auth(key);
        }
        let response = builder.send().await?;
        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().await.unwrap_or_default();
            return Err(HarnessError::Llm(format!("gateway {status}: {text}")));
        }
        let value: Value = response.json().await?;
        let content = value
            .pointer("/choices/0/message/content")
            .and_then(|c| c.as_str())
            .ok_or_else(|| HarnessError::Llm("gateway response had no content".to_string()))?;
        Ok(LlmResponse {
            content: content.to_string(),
        })
    }
}
