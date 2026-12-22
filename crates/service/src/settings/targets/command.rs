//! Command - Command target
//!
//! This target is used to run a command to process a file
//!
//! # Example
//!
//! ```yml
//! targets:
//!   list:
//!     type: command
//!     raw: "echo $FILE_PATH >> list.log"
//! ```
//!
//! or
//!
//! ```yml
//! targets:
//!   list:
//!     type: command
//!     path: "/path/to/script.sh"
//! ```
//!
//! See [`Command`] for all options

use crate::settings::options::TargetOptions;
use crate::settings::targets::TargetProcess;
use autopulse_database::models::ScanEvent;
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tracing::{debug, error};

/// Command target
///
/// Note: Either `path` or `raw` must be set but not both
#[derive(Serialize, Clone, Deserialize)]
pub struct Command {
    /// What to run, set through either `path` or `raw`
    #[serde(flatten)]
    pub program: Program,
    /// Timeout for the command in seconds (default: 10)
    ///
    /// Example: `5`
    pub timeout: Option<u64>,
    /// Options every target accepts, set next to the ones above
    #[serde(flatten)]
    pub options: TargetOptions,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(try_from = "ProgramConfig", rename_all = "lowercase")]
pub enum Program {
    /// Path to the command to run, which gets the file path as its argument
    ///
    /// Example: `/path/to/script.sh`
    Path(String),
    /// Raw command to run
    ///
    /// Example: `echo $FILE_PATH >> list.log`
    Raw(String),
}

/// Both keys as configured, because a flattened enum would silently ignore the second one.
#[derive(Deserialize)]
struct ProgramConfig {
    path: Option<String>,
    raw: Option<String>,
}

impl TryFrom<ProgramConfig> for Program {
    type Error = anyhow::Error;

    fn try_from(config: ProgramConfig) -> Result<Self, Self::Error> {
        match (config.path, config.raw) {
            (Some(path), None) => Ok(Self::Path(path)),
            (None, Some(raw)) => Ok(Self::Raw(raw)),
            (Some(_), Some(_)) => Err(anyhow::anyhow!("command cannot have both path and raw")),
            (None, None) => Err(anyhow::anyhow!("command requires either path or raw")),
        }
    }
}

impl Command {
    /// Default timeout in seconds
    pub const DEFAULT_TIMEOUT: u64 = 10;

    pub async fn run(&self, ev: &ScanEvent) -> anyhow::Result<()> {
        let ev_path = ev.get_path(&self.options.rewrite);

        let mut command = match &self.program {
            Program::Path(path) => {
                let mut command = tokio::process::Command::new(path);
                command.arg(&ev_path);
                command
            }
            Program::Raw(raw) => {
                let mut command = tokio::process::Command::new("sh");
                command.env("FILE_PATH", &ev_path).arg("-c").arg(raw);
                command
            }
        };

        let timeout = Duration::from_secs(self.timeout.unwrap_or(Self::DEFAULT_TIMEOUT));
        let output = tokio::time::timeout(timeout, command.output())
            .await
            .map_err(|_| anyhow::anyhow!("command timed out"))??;

        debug!("command output: {:?}", output);

        if !output.status.success() {
            return Err(anyhow::anyhow!(
                "command failed with status: {}",
                output.status
            ));
        }

        Ok(())
    }
}

impl TargetProcess for Command {
    async fn process(&self, evs: &[&ScanEvent]) -> anyhow::Result<Vec<String>> {
        let mut succeeded = Vec::new();

        for ev in evs {
            if let Err(e) = self.run(ev).await {
                error!(
                    "failed to process '{}': {}",
                    ev.get_path(&self.options.rewrite),
                    e
                );
            } else {
                succeeded.push(ev.id.clone());
            }
        }

        Ok(succeeded)
    }
}

#[cfg(test)]
mod tests {
    use super::Command;
    use serde_json::json;

    #[test]
    fn config_takes_exactly_one_of_path_and_raw() {
        for config in [json!({ "path": "/run.sh" }), json!({ "raw": "echo hi" })] {
            let command: Command = serde_json::from_value(config.clone()).unwrap();
            let saved = serde_json::to_value(command).unwrap();
            let (key, value) = config.as_object().unwrap().iter().next().unwrap();
            assert_eq!(&saved[key], value);
        }

        for (config, expected) in [
            (json!({}), "command requires either path or raw"),
            (
                json!({ "path": "/run.sh", "raw": "echo hi" }),
                "command cannot have both path and raw",
            ),
        ] {
            let error = serde_json::from_value::<Command>(config).err().unwrap();
            assert!(error.to_string().contains(expected), "{error}");
        }
    }
}
