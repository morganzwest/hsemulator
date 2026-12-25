//! End-to-end tests that run the real binary against real Node and Python.
//!
//! Both runtimes must be on PATH.

use serde_json::Value;
use std::fs;
use std::path::Path;
use std::process::{Command, Output};
use tempfile::{tempdir, TempDir};

fn hsemulate(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_hsemulate"))
        .args(args)
        .current_dir(dir)
        .env("NO_COLOR", "1")
        .output()
        .expect("binary runs")
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Everything the user sees in their terminal.
fn terminal(out: &Output) -> String {
    stdout(out) + &stderr(out)
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// A project created with `hsemulate init <language>`.
fn project(language: &str) -> TempDir {
    let dir = tempdir().unwrap();
    let out = hsemulate(dir.path(), &["init", language]);
    assert!(out.status.success(), "{}", stderr(&out));
    dir
}

fn project_with_action(language: &str, source: &str) -> TempDir {
    let dir = project(language);
    let file = if language == "python" {
        "action.py"
    } else {
        "action.js"
    };
    fs::write(dir.path().join("actions").join(file), source).unwrap();
    dir
}

#[test]
fn scaffolded_projects_run_and_test_cleanly() {
    for language in ["js", "python"] {
        let dir = project(language);

        for command in ["validate", "run", "test"] {
            let out = hsemulate(dir.path(), &[command]);
            assert!(
                out.status.success(),
                "{language} {command}: {}",
                stderr(&out)
            );
        }
    }
}

#[test]
fn scaffolded_assertions_match_the_scaffolded_action() {
    let failing = [
        (
            "js",
            "exports.main = async (e, cb) => cb({ outputFields: { success: false } });",
        ),
        (
            "python",
            "def main(event):\n    return {'outputFields': {'success': False}}\n",
        ),
    ];

    for (language, source) in failing {
        let args = ["run", "--assert", "assertions.json"];

        let out = hsemulate(project(language).path(), &args);
        assert!(out.status.success(), "{language}: {}", stderr(&out));

        let out = hsemulate(project_with_action(language, source).path(), &args);
        assert_eq!(out.status.code(), Some(1), "{language}");
        assert!(
            terminal(&out).contains("Assertion failed"),
            "{}",
            terminal(&out)
        );
    }
}

#[test]
fn output_hides_internal_details() {
    for language in ["js", "python"] {
        let dir = project(language);
        let out = hsemulate(dir.path(), &["run"]);
        let all = terminal(&out);

        assert!(all.contains("Event:"), "action logs are shown: {all}");
        assert!(!all.contains("__HSE_"), "{all}");
        assert!(!all.contains(r"\\?\"), "{all}");
    }
}

#[test]
fn every_way_of_logging_keeps_the_result_intact() {
    let js = r#"
exports.main = async (event, callback) => {
  console.log({ nested: { a: 1 } });
  console.info("info line");
  console.debug("debug line");
  console.warn("warn line");
  console.dir({ dir: 1 });
  process.stdout.write("raw line\n");
  callback({ outputFields: { success: true } });
};
"#;
    let dir = project_with_action("js", js);
    let out = hsemulate(dir.path(), &["run"]);
    assert!(out.status.success(), "{}", stderr(&out));
    for expected in [
        "{ nested: { a: 1 } }",
        "info line",
        "debug line",
        "warn line",
        "{ dir: 1 }",
        "raw line",
    ] {
        assert!(
            stderr(&out).contains(expected),
            "missing {expected}: {}",
            stderr(&out)
        );
    }

    let py = "print('at import')\ndef main(event):\n    print('caf\u{e9} \u{2713}')\n    return {'outputFields': {'success': True}}\n";
    let dir = project_with_action("python", py);
    let out = hsemulate(dir.path(), &["run"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stderr(&out).contains("at import"));
    assert!(
        stderr(&out).contains("caf\u{e9} \u{2713}"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn memory_budget_accepts_realistic_limits_and_rejects_tiny_ones() {
    let dir = project("js");

    let out = hsemulate(dir.path(), &["run", "--budget-mem", "512"]);
    assert!(out.status.success(), "{}", stderr(&out));

    let out = hsemulate(dir.path(), &["run", "--budget-mem", "1"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        terminal(&out).contains("Memory budget exceeded"),
        "{}",
        terminal(&out)
    );
}

#[test]
fn snapshot_regressions_fail_test_mode_with_json() {
    let dir = project("js");
    assert!(hsemulate(dir.path(), &["test"]).status.success());

    fs::write(
        dir.path().join("actions/action.js"),
        "exports.main = async (e, cb) => cb({ outputFields: { success: true, extra: 1 } });",
    )
    .unwrap();

    let out = hsemulate(dir.path(), &["test"]);
    assert_eq!(out.status.code(), Some(1));

    let result: Value = serde_json::from_str(&stdout(&out)).expect("test mode prints JSON only");
    assert_eq!(result["ok"], false);
    assert_eq!(result["results"][0]["snapshots_ok"], false);
}

#[test]
fn missing_runtime_is_explained() {
    let dir = project("js");
    let path = dir.path().join("config.yaml");
    let config = fs::read_to_string(&path).unwrap();
    fs::write(&path, config.replace("node: node", "node: no-such-node")).unwrap();

    let out = hsemulate(dir.path(), &["run"]);
    assert!(
        stderr(&out).contains("Failed to start 'no-such-node'"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn bundled_examples_pass() {
    for example in ["javascript", "python"] {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("examples")
            .join(example);
        let out = hsemulate(&dir, &["test"]);
        assert!(
            out.status.success(),
            "{example}: {}\n{}",
            stdout(&out),
            stderr(&out)
        );
    }
}
