use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{HarnessError, Result};
use crate::models::{PtcLanguage, ToolCallRecord};
use crate::tools::{ToolBridge, ToolCatalog};

pub mod rhai_runner;
pub mod subprocess;

pub use rhai_runner::RhaiRunner;
pub use subprocess::SubprocessRunner;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PtcOutcome {
    pub value: Value,
    pub tool_calls: Vec<ToolCallRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[async_trait]
pub trait PtcRunner: Send + Sync {
    async fn run(&self, script: &str, catalog: &ToolCatalog) -> Result<PtcOutcome>;
}

/// Runtime dispatch: Rhai is always in-process, TS/Python fall back to their
/// subprocess runtimes.
pub struct PtcSet {
    pub rhai: RhaiRunner,
    pub typescript: SubprocessRunner,
    pub python: SubprocessRunner,
}

impl PtcSet {
    pub fn new(bridge: Arc<dyn ToolBridge>, timeout: Duration) -> Self {
        Self {
            rhai: RhaiRunner::new(bridge, timeout),
            typescript: SubprocessRunner::new(PtcLanguage::TypeScript, timeout),
            python: SubprocessRunner::new(PtcLanguage::Python, timeout),
        }
    }

    pub async fn run_for(
        &self,
        runtime: PtcLanguage,
        script: &str,
        catalog: &ToolCatalog,
    ) -> Result<PtcOutcome> {
        match runtime {
            PtcLanguage::Rhai => self.rhai.run(script, catalog).await,
            PtcLanguage::TypeScript => self.typescript.run(script, catalog).await,
            PtcLanguage::Python => self.python.run(script, catalog).await,
        }
    }
}

impl Default for PtcSet {
    fn default() -> Self {
        let bridge: Arc<dyn ToolBridge> = Arc::new(crate::tools::MockToolBridge::new());
        Self::new(bridge, Duration::from_secs(5))
    }
}

pub fn runtime_name(runtime: PtcLanguage) -> &'static str {
    match runtime {
        PtcLanguage::TypeScript => "typescript",
        PtcLanguage::Python => "python",
        PtcLanguage::Rhai => "rhai",
    }
}

pub fn ensure_rhai(script: &str) -> Result<()> {
    if script.trim().is_empty() {
        return Err(HarnessError::Ptc("script is empty".to_string()));
    }
    Ok(())
}
