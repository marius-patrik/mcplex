use std::time::Duration;

use async_trait::async_trait;
use serde_json::Value;

use crate::error::{HarnessError, Result};
use crate::models::PtcLanguage;
use crate::tools::ToolCatalog;

use super::{PtcOutcome, PtcRunner};

/// Fallback runner for the embedded-off runtimes. It shells out to `node` or
/// `python3` and fails with a clear error when the binary is absent.
pub struct SubprocessRunner {
    language: PtcLanguage,
    timeout: Duration,
}

impl SubprocessRunner {
    pub fn new(language: PtcLanguage, timeout: Duration) -> Self {
        Self { language, timeout }
    }

    fn binary(&self) -> Result<&'static str> {
        match self.language {
            PtcLanguage::TypeScript => Ok("node"),
            PtcLanguage::Python => Ok("python3"),
            PtcLanguage::Rhai => Err(HarnessError::Ptc(
                "rhai runs in-process and has no subprocess fallback".to_string(),
            )),
        }
    }
}

async fn ensure_present(binary: &str) -> Result<()> {
    match tokio::process::Command::new(binary)
        .arg("--version")
        .output()
        .await
    {
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Err(HarnessError::Ptc(format!(
                "{binary} is not installed; install it or use the rhai runtime (embedded \
                 runtimes are not enabled in this build)"
            )))
        }
        Err(error) => Err(HarnessError::Ptc(format!(
            "could not run {binary}: {error}"
        ))),
    }
}

#[async_trait]
impl PtcRunner for SubprocessRunner {
    async fn run(&self, script: &str, _catalog: &ToolCatalog) -> Result<PtcOutcome> {
        let binary = self.binary()?;
        ensure_present(binary).await?;

        let flag = match self.language {
            PtcLanguage::TypeScript => "-e",
            PtcLanguage::Python => "-c",
            PtcLanguage::Rhai => unreachable!("rhai has no subprocess runtime"),
        };
        let mut command = tokio::process::Command::new(binary);
        command.arg(flag).arg(script);
        let output = tokio::time::timeout(self.timeout, command.output())
            .await
            .map_err(|_| HarnessError::Ptc(format!("{binary} execution timed out")))?
            .map_err(|error| HarnessError::Ptc(format!("{binary}: {error}")))?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(HarnessError::Ptc(format!(
                "{binary} exited with {}: {}",
                output.status,
                stderr.trim()
            )));
        }

        let stdout = String::from_utf8_lossy(&output.stdout);
        let trimmed = stdout.trim();
        let value = if trimmed.is_empty() {
            Value::Null
        } else {
            serde_json::from_str(trimmed).unwrap_or_else(|_| Value::String(trimmed.to_string()))
        };
        Ok(PtcOutcome {
            value,
            tool_calls: Vec::new(),
            error: None,
        })
    }
}
