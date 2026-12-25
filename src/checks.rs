// src/checks.rs

//! Assertions and budget enforcement.

use crate::config::Assertion;
use anyhow::{bail, Result};
use regex::Regex;
use serde_json::Value;
use std::collections::BTreeMap;

/// Resolved budget values after combining config.yaml and CLI overrides.
#[derive(Debug, Clone)]
pub struct BudgetsResolved {
    pub duration_ms: Option<u64>,
    pub memory_kb: Option<u64>,
}

/// Resolve a dotted / indexed path into a JSON value.
///
/// Supports:
/// - callback.outputFields.success
/// - items[0].id
/// - items.0.id
pub fn get_by_path<'a>(root: &'a Value, path: &str) -> Option<&'a Value> {
    let mut current = root;

    let normalized = path.replace('[', ".").replace(']', "");
    for segment in normalized.split('.') {
        if segment.is_empty() {
            continue;
        }

        if let Ok(idx) = segment.parse::<usize>() {
            current = current.get(idx)?;
        } else {
            current = current.get(segment)?;
        }
    }

    Some(current)
}

/// Apply assertions to an actual JSON output.
///
/// Fails on the first mismatch found.
pub fn assert_json(actual: &Value, assertions: &BTreeMap<String, Assertion>) -> Result<()> {
    for (path, assertion) in assertions {
        let found = get_by_path(actual, path);

        if let Assertion::Exists { exists: false } = assertion {
            if found.is_some_and(|v| !v.is_null()) {
                bail!("Assertion failed at '{}': value should not exist", path);
            }
            continue;
        }

        let actual_value =
            found.ok_or_else(|| anyhow::anyhow!("Assertion path not found: {}", path))?;

        match assertion {
            Assertion::Eq { eq } => {
                if actual_value != eq {
                    bail!(
                        "Assertion failed at '{}': expected {}, got {}",
                        path,
                        json(eq),
                        json(actual_value)
                    );
                }
            }

            Assertion::Gt { gt } => {
                let a = as_number(actual_value)?;
                let b = as_number(gt)?;
                if a <= b {
                    bail!("Assertion failed at '{}': {} <= {}", path, a, b);
                }
            }

            Assertion::Lt { lt } => {
                let a = as_number(actual_value)?;
                let b = as_number(lt)?;
                if a >= b {
                    bail!("Assertion failed at '{}': {} >= {}", path, a, b);
                }
            }

            Assertion::Exists { exists } => {
                if *exists && actual_value.is_null() {
                    bail!("Assertion failed at '{}': value does not exist", path);
                }
            }

            Assertion::Regex { regex } => {
                let s = actual_value
                    .as_str()
                    .ok_or_else(|| anyhow::anyhow!("Value at '{}' is not a string", path))?;

                let re = Regex::new(regex)
                    .map_err(|e| anyhow::anyhow!("Invalid regex '{}': {}", regex, e))?;

                if !re.is_match(s) {
                    bail!(
                        "Assertion failed at '{}': '{}' does not match /{}/",
                        path,
                        s,
                        regex
                    );
                }
            }
        }
    }

    Ok(())
}

/// Enforce duration and memory budgets.
pub fn check_budgets(
    duration_ms: u128,
    max_rss_kb: Option<u64>,
    budgets: &BudgetsResolved,
) -> Result<()> {
    if let Some(max_duration) = budgets.duration_ms {
        if duration_ms > u128::from(max_duration) {
            bail!(
                "Duration budget exceeded: {}ms (budget {}ms)",
                duration_ms,
                max_duration
            );
        }
    }

    if let Some(max_mem_kb) = budgets.memory_kb {
        let actual_kb = max_rss_kb.ok_or_else(|| {
            anyhow::anyhow!("Memory budget set but memory measurement unavailable")
        })?;

        if actual_kb > max_mem_kb {
            bail!(
                "Memory budget exceeded: {}MB (budget {}MB)",
                actual_kb / 1024,
                max_mem_kb / 1024
            );
        }
    }

    Ok(())
}

/* ---------------- helpers ---------------- */

fn as_number(v: &Value) -> Result<f64> {
    v.as_f64()
        .ok_or_else(|| anyhow::anyhow!("Expected numeric value, got {}", json(v)))
}

fn json(v: &Value) -> String {
    serde_json::to_string(v).unwrap_or_else(|_| "<json>".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn check(actual: Value, assertions: Value) -> Result<()> {
        assert_json(&actual, &serde_json::from_value(assertions).unwrap())
    }

    #[test]
    fn paths_support_dots_and_indexes() {
        let v = json!({ "items": [{ "id": 7 }] });
        assert_eq!(get_by_path(&v, "items[0].id"), Some(&json!(7)));
        assert_eq!(get_by_path(&v, "items.0.id"), Some(&json!(7)));
        assert_eq!(get_by_path(&v, "items[1].id"), None);
    }

    #[test]
    fn each_operator_passes_and_fails() {
        let cases = [
            (json!({ "eq": 5 }), json!({ "eq": 6 })),
            (json!({ "gt": 4 }), json!({ "gt": 5 })),
            (json!({ "lt": 6 }), json!({ "lt": 5 })),
        ];
        for (pass, fail) in cases {
            assert!(check(json!({ "n": 5 }), json!({ "n": pass })).is_ok());
            assert!(check(json!({ "n": 5 }), json!({ "n": fail })).is_err());
        }

        assert!(check(json!({ "s": "node" }), json!({ "s": { "regex": "^no" } })).is_ok());
        assert!(check(json!({ "s": "node" }), json!({ "s": { "regex": "^py" } })).is_err());
        assert!(check(json!({ "a": 1 }), json!({ "a": { "exists": true } })).is_ok());
        assert!(check(json!({ "a": null }), json!({ "a": { "exists": true } })).is_err());
        assert!(check(json!({}), json!({ "a": { "exists": false } })).is_ok());
        assert!(check(json!({ "a": 1 }), json!({ "a": { "exists": false } })).is_err());
    }

    #[test]
    fn missing_path_fails() {
        let err = check(json!({}), json!({ "nope": { "eq": 1 } })).unwrap_err();
        assert!(err.to_string().contains("path not found: nope"));
    }

    #[test]
    fn budgets_allow_the_limit_and_reject_above_it() {
        let budgets = BudgetsResolved {
            duration_ms: Some(100),
            memory_kb: Some(128 * 1024),
        };
        assert!(check_budgets(100, Some(128 * 1024), &budgets).is_ok());
        assert!(check_budgets(101, Some(1), &budgets).is_err());

        let err = check_budgets(1, Some(200 * 1024), &budgets).unwrap_err();
        assert_eq!(
            err.to_string(),
            "Memory budget exceeded: 200MB (budget 128MB)"
        );
    }

    #[test]
    fn memory_budget_fails_when_memory_is_unknown() {
        let budgets = BudgetsResolved {
            duration_ms: None,
            memory_kb: Some(1024),
        };
        assert!(check_budgets(1, None, &budgets).is_err());
    }
}
