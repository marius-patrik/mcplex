use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use rhai::{Dynamic, Engine, ImmutableString, Map};
use serde_json::Value;

use crate::error::{HarnessError, Result};
use crate::models::ToolCallRecord;
use crate::tools::{ToolBridge, ToolCatalog};

use super::{PtcOutcome, PtcRunner};

pub struct RhaiRunner {
    bridge: Arc<dyn ToolBridge>,
    timeout: Duration,
}

impl RhaiRunner {
    pub fn new(bridge: Arc<dyn ToolBridge>, timeout: Duration) -> Self {
        Self { bridge, timeout }
    }
}

fn sanitize(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    if out.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        out.insert(0, '_');
    }
    out
}

fn rhai_to_value(value: Dynamic) -> Value {
    if value.is_unit() {
        return Value::Null;
    }
    if let Some(v) = value.clone().try_cast::<bool>() {
        return Value::Bool(v);
    }
    if let Some(v) = value.clone().try_cast::<i64>() {
        return Value::from(v);
    }
    if let Some(v) = value.clone().try_cast::<f64>() {
        return Value::from(v);
    }
    if let Some(v) = value.clone().try_cast::<ImmutableString>() {
        return Value::String(v.to_string());
    }
    if let Some(array) = value.clone().try_cast::<rhai::Array>() {
        return Value::Array(array.into_iter().map(rhai_to_value).collect());
    }
    if let Some(map) = value.clone().try_cast::<Map>() {
        let mut object = serde_json::Map::new();
        for (key, value) in map {
            object.insert(key.to_string(), rhai_to_value(value));
        }
        return Value::Object(object);
    }
    Value::String(value.to_string())
}

fn map_to_value(map: &Map) -> Value {
    let mut object = serde_json::Map::new();
    for (key, value) in map {
        object.insert(key.to_string(), rhai_to_value(value.clone()));
    }
    Value::Object(object)
}

fn parse_json_string(value: Value) -> Value {
    if let Value::String(text) = &value
        && let Ok(parsed) = serde_json::from_str::<Value>(text)
    {
        return parsed;
    }
    value
}

fn dynamic_args_to_value(args: Dynamic) -> Value {
    if args.is_unit() {
        return Value::Null;
    }
    if let Some(text) = args.clone().try_cast::<ImmutableString>() {
        return serde_json::from_str::<Value>(&text)
            .unwrap_or_else(|_| Value::String(text.to_string()));
    }
    if let Some(map) = args.clone().try_cast::<Map>() {
        return map_to_value(&map);
    }
    rhai_to_value(args)
}

fn run_blocking(
    handle: tokio::runtime::Handle,
    bridge: Arc<dyn ToolBridge>,
    catalog: ToolCatalog,
    script: String,
) -> PtcOutcome {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let mut engine = Engine::new();
    engine.set_max_operations(200_000);
    engine.set_max_expr_depths(64, 64);
    engine.set_max_string_size(1_000_000);
    engine.set_max_array_size(10_000);
    engine.set_max_map_size(10_000);

    {
        let bridge = bridge.clone();
        let calls = calls.clone();
        let handle = handle.clone();
        engine.register_fn(
            "call_tool",
            move |name: ImmutableString, args: Dynamic| -> String {
                let args = dynamic_args_to_value(args);
                let name = name.to_string();
                match handle.block_on(bridge.call(&name, args.clone())) {
                    Ok(result) => {
                        calls.lock().expect("calls lock").push(ToolCallRecord {
                            name,
                            args,
                            result: result.clone(),
                            ok: true,
                        });
                        serde_json::to_string(&result).unwrap_or_else(|_| "null".to_string())
                    }
                    Err(error) => {
                        let result = serde_json::json!({"error": error.to_string()});
                        calls.lock().expect("calls lock").push(ToolCallRecord {
                            name,
                            args,
                            result: result.clone(),
                            ok: false,
                        });
                        result.to_string()
                    }
                }
            },
        );
    }

    for spec in &catalog.tools {
        let function_name = sanitize(&spec.name);
        if function_name == "call_tool" {
            continue;
        }
        let bridge = bridge.clone();
        let calls = calls.clone();
        let handle = handle.clone();
        let tool_name = spec.name.clone();
        engine.register_fn(function_name, move |args: Map| -> String {
            let args = map_to_value(&args);
            match handle.block_on(bridge.call(&tool_name, args.clone())) {
                Ok(result) => {
                    calls.lock().expect("calls lock").push(ToolCallRecord {
                        name: tool_name.clone(),
                        args,
                        result: result.clone(),
                        ok: true,
                    });
                    serde_json::to_string(&result).unwrap_or_else(|_| "null".to_string())
                }
                Err(error) => {
                    let result = serde_json::json!({"error": error.to_string()});
                    calls.lock().expect("calls lock").push(ToolCallRecord {
                        name: tool_name.clone(),
                        args,
                        result: result.clone(),
                        ok: false,
                    });
                    result.to_string()
                }
            }
        });
    }

    let result = engine.eval::<Dynamic>(&script);
    let tool_calls = calls.lock().expect("calls lock").clone();
    match result {
        Ok(value) => PtcOutcome {
            value: parse_json_string(rhai_to_value(value)),
            tool_calls,
            error: None,
        },
        Err(error) => PtcOutcome {
            value: Value::Null,
            tool_calls,
            error: Some(error.to_string()),
        },
    }
}

#[async_trait]
impl PtcRunner for RhaiRunner {
    async fn run(&self, script: &str, catalog: &ToolCatalog) -> Result<PtcOutcome> {
        super::ensure_rhai(script)?;
        let handle = tokio::runtime::Handle::current();
        let bridge = self.bridge.clone();
        let catalog = catalog.clone();
        let script = script.to_string();
        let join =
            tokio::task::spawn_blocking(move || run_blocking(handle, bridge, catalog, script));
        match tokio::time::timeout(self.timeout, join).await {
            Ok(Ok(outcome)) => Ok(outcome),
            Ok(Err(error)) => Err(HarnessError::Ptc(format!("rhai task failed: {error}"))),
            Err(_) => Err(HarnessError::Ptc("rhai execution timed out".to_string())),
        }
    }
}
