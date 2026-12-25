// src/snapshot.rs

//! Snapshot storage and comparison.

use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Build the full snapshot file path for a given snapshot key.
///
/// snapshots/<key>.snapshot.json
pub fn snapshot_path(base_dir: &Path, key: &str) -> PathBuf {
    base_dir.join(format!("{}.snapshot.json", key))
}

/// Load a snapshot file from disk.
pub fn load_snapshot(path: &Path) -> Result<Value> {
    let raw = std::fs::read_to_string(path)
        .with_context(|| format!("Failed to read snapshot file {:?}", path))?;

    let parsed: Value = serde_json::from_str(&raw).context("Snapshot file is not valid JSON")?;

    Ok(normalize(parsed))
}

/// Write a snapshot file to disk.
pub fn write_snapshot(path: &Path, value: &Value) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("Failed to create snapshot directory {:?}", parent))?;
    }

    let normalized = normalize(value.clone());

    let bytes =
        serde_json::to_vec_pretty(&normalized).context("Failed to serialise snapshot JSON")?;

    std::fs::write(path, bytes)
        .with_context(|| format!("Failed to write snapshot file {:?}", path))?;

    Ok(())
}

/// Compare an expected snapshot with the actual output.
///
/// Fails with one line per value that differs.
pub fn compare_snapshot(expected: &Value, actual: &Value) -> Result<()> {
    let mut changes = Vec::new();
    collect_changes("", Some(expected), Some(actual), &mut changes);

    if changes.is_empty() {
        return Ok(());
    }

    bail!("{}", changes.join("\n"));
}

/* ---------------- helpers ---------------- */

/// Walk both values and describe each difference by its path.
fn collect_changes(
    path: &str,
    expected: Option<&Value>,
    actual: Option<&Value>,
    changes: &mut Vec<String>,
) {
    let child = |key: &str| match path {
        "" => key.to_string(),
        _ => format!("{path}.{key}"),
    };

    match (expected, actual) {
        (Some(Value::Object(e)), Some(Value::Object(a))) => {
            let keys: BTreeSet<&String> = e.keys().chain(a.keys()).collect();
            for key in keys {
                collect_changes(&child(key), e.get(key), a.get(key), changes);
            }
        }
        (Some(Value::Array(e)), Some(Value::Array(a))) => {
            for i in 0..e.len().max(a.len()) {
                collect_changes(&child(&i.to_string()), e.get(i), a.get(i), changes);
            }
        }
        (e, a) if e != a => {
            let show = |v: Option<&Value>| v.map_or("nothing".to_string(), Value::to_string);
            changes.push(format!("  {path}: expected {}, got {}", show(e), show(a)));
        }
        _ => {}
    }
}

/// Recursively normalise JSON values to ensure stable ordering.
fn normalize(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<_> = map.keys().cloned().collect();
            keys.sort();

            let mut normalized = serde_json::Map::new();
            for k in keys {
                if let Some(v) = map.get(&k) {
                    normalized.insert(k, normalize(v.clone()));
                }
            }

            Value::Object(normalized)
        }

        Value::Array(arr) => Value::Array(arr.into_iter().map(normalize).collect()),

        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn round_trips_through_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = snapshot_path(&dir.path().join("snapshots"), "action.event");
        let value = json!({ "b": 1, "a": [{ "d": 1, "c": 2 }] });

        write_snapshot(&path, &value).unwrap();

        assert!(path.ends_with("action.event.snapshot.json"));
        assert!(compare_snapshot(&load_snapshot(&path).unwrap(), &value).is_ok());
    }

    #[test]
    fn key_order_is_ignored_but_changes_are_not() {
        let a: Value = serde_json::from_str(r#"{"x":1,"y":2}"#).unwrap();
        let b: Value = serde_json::from_str(r#"{"y":2,"x":1}"#).unwrap();
        assert!(compare_snapshot(&a, &b).is_ok());
        assert!(compare_snapshot(&a, &json!({ "x": 1 })).is_err());
        assert!(compare_snapshot(&json!([1, 2]), &json!([2, 1])).is_err());
    }
    #[test]
    fn mismatch_lists_only_what_changed() {
        let expected = json!({ "same": 1, "out": { "a": true, "gone": 1 }, "list": [1] });
        let actual = json!({ "same": 1, "out": { "a": false }, "list": [1, 2] });

        let err = compare_snapshot(&expected, &actual).unwrap_err();
        assert_eq!(
            err.to_string(),
            "  list.1: expected nothing, got 2\n  \
             out.a: expected true, got false\n  \
             out.gone: expected 1, got nothing"
        );
    }
}
