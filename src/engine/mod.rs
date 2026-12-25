use serde::{Deserialize, Serialize};
use serde_json::Value;

pub mod events;
pub mod execute;
pub mod mode;
pub mod response;
pub mod run;
pub mod sink;
pub mod summary;
pub mod validate;
pub mod validate_inline;

pub use execute::execute_action;
pub use mode::ExecutionMode;

// pub use validate::validate_config;

/* ---------------- execution output (existing) ---------------- */

#[derive(Debug, Serialize, Deserialize)]
pub struct ExecutionResult {
    pub ok: bool,
    pub runs: u64,
    pub failures: Vec<String>,
    pub max_duration_ms: Option<u128>,
    pub max_memory_kb: Option<u64>,
    pub snapshots_ok: bool,
    #[serde(rename = "outputFields")]
    pub output_fields: Option<serde_json::Map<String, Value>>,
}

/* ---------------- validation ---------------- */

#[derive(Debug, Serialize)]
pub struct ValidationResult {
    pub valid: bool,
    pub errors: Vec<ValidationError>,
}

#[derive(Debug, Serialize)]
pub struct ValidationError {
    pub code: &'static str,
    pub message: String,
}

impl ValidationResult {
    pub fn ok() -> Self {
        Self {
            valid: true,
            errors: Vec::new(),
        }
    }

    #[allow(dead_code)]
    pub fn error(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            valid: false,
            errors: vec![ValidationError {
                code,
                message: message.into(),
            }],
        }
    }

    pub fn push_error(&mut self, code: &'static str, message: impl Into<String>) {
        self.valid = false;
        self.errors.push(ValidationError {
            code,
            message: message.into(),
        });
    }

    pub fn is_valid(&self) -> bool {
        self.valid && self.errors.is_empty()
    }
}
