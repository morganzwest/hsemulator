use serde::Deserialize;
use std::collections::BTreeMap;

use std::path::Path;

use crate::config::{Action, ActionType, Config, Mode, OutputConfig, Runtime, SnapshotConfig};

impl InlineConfig {
    /// Convert an InlineConfig into a filesystem-backed Config
    /// after files have been materialised into `root`.
    pub fn into_config(self, root: &Path, server_timeout_ms: u64) -> Config {
        Config {
            timeout_ms: lower_timeout(server_timeout_ms, self.timeout_ms),

            action: Some(Action {
                action_type: match self.action.language {
                    InlineLanguage::Js => ActionType::Js,
                    InlineLanguage::Python => ActionType::Python,
                },
                entry: root.join(&self.action.entry).to_string_lossy().to_string(),
            }),

            fixtures: self
                .fixtures
                .into_iter()
                .map(|f| root.join(f.name).to_string_lossy().to_string())
                .collect(),

            env: self.env,

            runtime: Runtime {
                node: self.runtime.node,
                python: self.runtime.python,
            },

            snapshots: SnapshotConfig {
                enabled: self.snapshots.enabled,
                ignore: vec![],
            },

            output: OutputConfig::default(),

            budgets: None,
            assertions: Default::default(),
            assertions_file: None,

            watch: false,
            repeat: self.repeat,
            mode: Mode::Normal,
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct InlineConfig {
    #[allow(dead_code)]
    pub version: u32,

    pub action: InlineAction,

    #[serde(default)]
    pub fixtures: Vec<InlineFixture>,

    #[serde(default)]
    pub env: BTreeMap<String, String>,

    #[serde(default)]
    pub runtime: InlineRuntime,

    #[serde(default)]
    pub snapshots: InlineSnapshots,

    #[serde(default = "default_repeat")]
    pub repeat: u32,

    /// Can lower the server's time limit, but not raise it or turn it off.
    #[serde(default)]
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Deserialize)]
pub struct InlineAction {
    pub language: InlineLanguage,
    pub entry: String,
    pub source: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InlineLanguage {
    Js,
    Python,
}

#[derive(Debug, Deserialize)]
pub struct InlineFixture {
    pub name: String,
    pub source: String,
}

#[derive(Debug, Deserialize)]
pub struct InlineRuntime {
    #[serde(default = "default_node")]
    pub node: String,

    #[serde(default = "default_python")]
    pub python: String,
}

// Not derived: a derived Default would leave both names empty when `runtime` is
// omitted from the request, and the process could not be started.
impl Default for InlineRuntime {
    fn default() -> Self {
        Self {
            node: default_node(),
            python: default_python(),
        }
    }
}

#[derive(Debug, Deserialize, Default)]
pub struct InlineSnapshots {
    pub enabled: bool,
}

fn default_node() -> String {
    "node".into()
}

fn default_python() -> String {
    "python".into()
}

fn default_repeat() -> u32 {
    1
}

/// The lower of the two time limits, where 0 means no limit.
fn lower_timeout(server: u64, request: Option<u64>) -> u64 {
    match request {
        Some(request) if request > 0 && (server == 0 || request < server) => request,
        _ => server,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_can_only_lower_the_time_limit() {
        assert_eq!(lower_timeout(1000, None), 1000);
        assert_eq!(lower_timeout(1000, Some(10)), 10);
        assert_eq!(lower_timeout(1000, Some(5000)), 1000);
        assert_eq!(lower_timeout(1000, Some(0)), 1000);

        // The server has no limit
        assert_eq!(lower_timeout(0, None), 0);
        assert_eq!(lower_timeout(0, Some(10)), 10);
    }
}
