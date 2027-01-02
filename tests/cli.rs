//! End-to-end tests that run the real binary against real Node and Python.
//!
//! Both runtimes must be on PATH.

use serde_json::Value;
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::thread::sleep;
use std::time::Duration;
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

/// Like `hsemulate`, but fails the test if the command doesn't end by itself.
fn hsemulate_that_must_end(dir: &Path, args: &[&str]) -> Output {
    // Files, because a process that is left running could keep a pipe open
    let [out, err] = ["stdout.log", "stderr.log"].map(|name| dir.join(name));
    let mut child = Command::new(env!("CARGO_BIN_EXE_hsemulate"))
        .args(args)
        .current_dir(dir)
        .env("NO_COLOR", "1")
        .stdin(Stdio::null())
        .stdout(fs::File::create(&out).unwrap())
        .stderr(fs::File::create(&err).unwrap())
        .spawn()
        .expect("binary runs");

    let status = (0..400).find_map(|_| {
        sleep(Duration::from_millis(100));
        child.try_wait().unwrap()
    });
    if status.is_none() {
        let _ = child.kill();
        let _ = child.wait();
    }
    let [stdout, stderr] = [out, err].map(|file| fs::read(file).unwrap());
    let status = status.unwrap_or_else(|| {
        let logs = String::from_utf8_lossy(&stderr);
        panic!("{args:?} didn't end: {logs}")
    });
    Output {
        status,
        stdout,
        stderr,
    }
}

/// An action that never ends, and the files that it and a process it started
/// keep adding to while they run.
fn endless_action(dir: &Path) -> (String, [PathBuf; 2]) {
    let files = ["action", "child"].map(|name| dir.join(name));
    // Node stops its own children on Windows, unless they are detached. On
    // Linux and macOS, detached processes leave the process group.
    let source = r#"
        const { spawn } = require("node:child_process");
        const beat = (file) =>
          `setInterval(() => require("node:fs").appendFileSync(${JSON.stringify(file)}, "."), 50)`;
        exports.main = () => {
          const options = { stdio: ["ignore", "inherit", "inherit"], detached: process.platform === "win32" };
          spawn(process.execPath, ["-e", beat(CHILD)], options);
          new Function("require", beat(ACTION))(require);
          return new Promise(() => {});
        };
    "#
    .replace("ACTION", &serde_json::json!(files[0]).to_string())
    .replace("CHILD", &serde_json::json!(files[1]).to_string());
    (source, files)
}

/// Waits until an endless action and the process it started are both running.
fn wait_until_running(files: &[PathBuf]) {
    let running = (0..200).any(|_| {
        sleep(Duration::from_millis(100));
        files.iter().all(|file| file_size(file) > 0)
    });
    assert!(running, "the action didn't start");
}

/// Saves a file again as "UTF-8 with BOM", as some Windows tools do.
fn add_byte_order_mark(path: &Path) {
    let text = fs::read_to_string(path).unwrap();
    fs::write(path, format!("\u{feff}{text}")).unwrap();
}

#[test]
fn files_with_a_byte_order_mark_work_and_do_not_count_as_changed() {
    for (language, action) in [("js", "action.js"), ("python", "action.py")] {
        let dir = project(language);
        let tested_sources = || {
            let out = hsemulate(dir.path(), &["test"]);
            assert!(out.status.success(), "{language}: {}", terminal(&out));
            let last = fs::read_to_string(dir.path().join(".hsemulator/last-test.json")).unwrap();
            let last: Value = serde_json::from_str(&last).unwrap();
            last["tested_sources"].clone()
        };
        let before = tested_sources();

        for file in [
            "config.yaml",
            "fixtures/event.json",
            "assertions.json",
            "snapshots/action.event.snapshot.json",
            &format!("actions/{action}"),
        ] {
            add_byte_order_mark(&dir.path().join(file));
        }

        assert_eq!(tested_sources(), before, "{language}");
        for args in [
            &["validate"][..],
            &["run", "--assert", "assertions.json"][..],
        ] {
            let out = hsemulate(dir.path(), args);
            assert!(out.status.success(), "{language}: {}", terminal(&out));
        }
    }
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

/// HubSpot's Node.js 24 doesn't support `callback()`.
#[test]
fn scaffolded_js_action_returns_its_result() {
    let dir = project("js");
    let action = fs::read_to_string(dir.path().join("actions/action.js")).unwrap();
    assert!(!action.contains("callback"), "{action}");

    assert!(hsemulate(dir.path(), &["test"]).status.success());
    let snapshot =
        fs::read_to_string(dir.path().join("snapshots/action.event.snapshot.json")).unwrap();
    let snapshot: Value = serde_json::from_str(&snapshot).unwrap();
    assert_eq!(snapshot["outputFields"]["success"], true, "{snapshot}");
}

#[test]
fn scaffolded_assertions_match_the_scaffolded_action() {
    let failing = [
        (
            "js",
            "exports.main = async () => ({ outputFields: { success: false } });",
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

/// The child process and the direct write print something that looks like a result.
#[test]
fn output_from_child_processes_is_only_logged() {
    let js = r#"
const fs = require("node:fs");
const { spawnSync } = require("node:child_process");
exports.main = async () => {
  spawnSync(process.execPath, ["-e", `console.log('{"ok": false}')`], { stdio: "inherit" });
  fs.writeSync(1, '{"direct": 1}\n');
  return { outputFields: { success: true } };
};
"#;
    // A process forked by the action returns its own result, which doesn't count
    let py = r#"
import os, subprocess, sys

def main(event):
    subprocess.run([sys.executable, "-c", "print('{\"ok\": false}')"])
    os.write(1, b'{"direct": 1}\n')
    if hasattr(os, "fork"):
        pid = os.fork()
        if pid == 0:
            print("from the fork")
            return {"outputFields": {"success": False}}
        os.waitpid(pid, 0)
    return {"outputFields": {"success": True}}
"#;

    for (language, source) in [("js", js), ("python", py)] {
        let dir = project_with_action(language, source);
        let args = ["run", "--assert", "assertions.json"];
        let out = hsemulate(dir.path(), &args);
        assert!(out.status.success(), "{language}: {}", terminal(&out));
        for expected in [r#"{"ok": false}"#, r#"{"direct": 1}"#] {
            assert!(
                stderr(&out).contains(expected),
                "{language}: missing {expected}: {}",
                stderr(&out)
            );
        }
        if language == "python" && cfg!(unix) {
            assert!(stderr(&out).contains("from the fork"), "{}", stderr(&out));
        }

        let out = hsemulate(dir.path(), &["test"]);
        let result: Value = serde_json::from_str(&stdout(&out)).expect("test prints JSON only");
        assert_eq!(result["ok"], true, "{language}: {result}");
    }
}

#[test]
fn logs_keep_their_order() {
    let js = r#"
exports.main = async () => {
  console.log("one");
  process.stderr.write("two\n");
  process.stdout.write("three\n");
  console.error("four");
  return { outputFields: { success: true } };
};
"#;
    let py = r#"
import sys

def main(event):
    print("one")
    print("two", file=sys.stderr)
    sys.stdout.buffer.write(b"three\n")
    sys.stdout.flush()
    print("four", file=sys.stderr)
    return {"outputFields": {"success": True}}
"#;

    for (language, source) in [("js", js), ("python", py)] {
        let out = hsemulate(project_with_action(language, source).path(), &["run"]);
        assert!(out.status.success(), "{language}: {}", terminal(&out));
        let logs = stderr(&out);
        let lines: Vec<_> = logs.lines().take(4).collect();
        assert_eq!(lines, ["one", "two", "three", "four"], "{language}");
    }
}

#[test]
fn python_modules_can_look_themselves_up() {
    let source = r#"
from __future__ import annotations
import pickle
from dataclasses import dataclass

@dataclass
class A:
    x: bool = True

def main(event):
    return {"outputFields": {"success": pickle.loads(pickle.dumps(A())).x}}
"#;
    let dir = project_with_action("python", source);
    let out = hsemulate(dir.path(), &["run", "--assert", "assertions.json"]);
    assert!(out.status.success(), "{}", terminal(&out));
}

/// Workers started in a new interpreter have to find the action themselves.
#[test]
fn python_workers_can_import_the_action() {
    // If they can't, the pool waits forever, so the action ends itself
    let source = r#"
import faulthandler, multiprocessing, os, sys

def double(x):
    print("worker \u2713", x)
    return x * 2

def main(event):
    faulthandler.dump_traceback_later(60, exit=True)
    sys.argv = ["changed"]
    os.chdir("/")
    for method in ("spawn", "forkserver"):
        if method in multiprocessing.get_all_start_methods():
            with multiprocessing.get_context(method).Pool(1) as pool:
                assert pool.map(double, [1, 2]) == [2, 4], method
    return {"outputFields": {"success": True}}
"#;
    let dir = project_with_action("python", source);
    let out = hsemulate(dir.path(), &["run", "--assert", "assertions.json"]);
    assert!(out.status.success(), "{}", terminal(&out));
    assert!(
        stderr(&out).contains("worker \u{2713} 1"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn later_fixtures_run_after_an_action_ends_without_a_result() {
    let cases = [
        (
            "js",
            "exports.main = async (e) => { console.log('ran', e.id); process.kill(process.pid, 'SIGKILL'); await new Promise(() => setInterval(() => {}, 50)); };",
        ),
        (
            "python",
            "import os\ndef main(event):\n    print('ran', event['id'])\n    os._exit(0)\n",
        ),
    ];

    for (language, source) in cases {
        let dir = project_with_action(language, source);
        for id in ["1", "2"] {
            let event = format!(r#"{{ "id": {id} }}"#);
            fs::write(dir.path().join(format!("fixtures/{id}.json")), event).unwrap();
        }
        let fixtures = [
            "--fixture",
            "fixtures/1.json",
            "--fixture",
            "fixtures/2.json",
        ];
        let out = hsemulate(dir.path(), &[&["run"], &fixtures[..]].concat());

        assert_eq!(out.status.code(), Some(1), "{language}");
        for id in ["1", "2"] {
            assert!(
                stderr(&out).contains(&format!("ran {id}")),
                "{language}: {}",
                stderr(&out)
            );
            assert!(
                stdout(&out).contains(&format!("fixture: fixtures/{id}.json")),
                "{language}: {}",
                stdout(&out)
            );
        }
        assert!(
            stdout(&out).contains("Action ended without a result"),
            "{language}: {}",
            stdout(&out)
        );
    }
}

#[test]
fn runs_are_stopped_at_the_time_limit() {
    let cases = [
        (
            "js",
            "exports.main = async () => { console.log('so far'); setInterval(() => {}, 1000); return { outputFields: { a: 1 } }; };",
            "had returned its result",
        ),
        (
            "js",
            "exports.main = async () => { setInterval(() => {}, 1000); console.log('so far'); throw new Error('boom'); };",
            "had already failed: boom",
        ),
        (
            "js",
            "exports.main = async () => { require('node:fs').writeSync(2, 'so far'); while (true) {} };",
            "before the action returned a result",
        ),
        (
            "python",
            "def main(event):\n    print('so far')\n    while True:\n        pass\n",
            "before the action returned a result",
        ),
    ];

    std::thread::scope(|scope| {
        for (language, source, expected) in cases {
            scope.spawn(move || {
                let dir = project_with_action(language, source);
                let out = hsemulate_that_must_end(dir.path(), &["run", "--timeout", "5000"]);

                assert_eq!(out.status.code(), Some(1), "{source}");
                for text in ["Stopped after 5000 ms", expected, "so far"] {
                    assert!(
                        terminal(&out).contains(text),
                        "{source}: missing {text}: {}",
                        terminal(&out)
                    );
                }
                assert!(!dir.path().join("snapshots").exists(), "{source}");
            });
        }
    });
}

/// The child process shares the action's output, which must not delay the end.
#[test]
fn a_stopped_run_leaves_no_processes_behind() {
    let dir = project("js");
    let (source, files) = endless_action(dir.path());
    fs::write(dir.path().join("actions/action.js"), source).unwrap();

    let out = hsemulate_that_must_end(dir.path(), &["run", "--timeout", "5000"]);
    assert_eq!(out.status.code(), Some(1), "{}", terminal(&out));
    assert!(
        terminal(&out).contains("Stopped after 5000 ms"),
        "{}",
        terminal(&out)
    );
    assert!(
        files.iter().all(|file| file_size(file) > 0),
        "the action didn't start: {}",
        terminal(&out)
    );
    assert!(stop_growing(&files), "a process was left running");
}

#[test]
fn processes_left_running_do_not_count_as_the_actions_time() {
    let source = r#"
        const { spawn } = require("node:child_process");
        exports.main = async () => {
          spawn(process.execPath, ["-e", "setTimeout(() => console.log('late'), 8000)"], {
            stdio: ["ignore", "inherit", "inherit"],
            detached: true,
          }).unref();
          return { outputFields: { a: 1 } };
        };
    "#;
    let dir = project_with_action("js", source);
    let out = hsemulate_that_must_end(dir.path(), &["run", "--budget-time", "7000"]);
    assert!(out.status.success(), "{}", terminal(&out));
    assert!(stderr(&out).contains("late"), "{}", terminal(&out));
}

/// Actions don't get the terminal's Ctrl+C, so hsemulate has to stop them.
#[cfg(unix)]
#[test]
fn stopping_a_run_stops_the_action() {
    let dir = project("js");
    let (source, files) = endless_action(dir.path());
    fs::write(dir.path().join("actions/action.js"), source).unwrap();

    let mut child = Command::new(env!("CARGO_BIN_EXE_hsemulate"))
        .arg("run")
        .current_dir(dir.path())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    wait_until_running(&files);

    let sent = Command::new("kill")
        .args(["-s", "INT", &child.id().to_string()])
        .status()
        .unwrap();
    assert!(sent.success());

    let ended = (0..100).any(|_| {
        sleep(Duration::from_millis(100));
        child.try_wait().unwrap().is_some()
    });
    if !ended {
        let _ = child.kill();
        let _ = child.wait();
    }
    assert!(ended, "SIGINT didn't stop hsemulate");
    assert!(stop_growing(&files), "a process was left running");
}

#[test]
fn the_time_limit_can_be_turned_off() {
    let source = "exports.main = async () => { await new Promise((done) => setTimeout(done, 3000)); return { outputFields: { a: 1 } }; };";
    let dir = project_with_action("js", source);
    let config = dir.path().join("config.yaml");
    let text = fs::read_to_string(&config).unwrap();
    fs::write(&config, format!("{text}\ntimeout_ms: 1000\n")).unwrap();

    let out = hsemulate_that_must_end(dir.path(), &["run"]);
    assert_eq!(out.status.code(), Some(1), "{}", terminal(&out));
    assert!(
        terminal(&out).contains("Stopped after 1000 ms"),
        "{}",
        terminal(&out)
    );

    let out = hsemulate_that_must_end(dir.path(), &["run", "--timeout", "0"]);
    assert!(out.status.success(), "{}", terminal(&out));
}

#[test]
fn test_mode_goes_on_after_a_run_is_stopped() {
    let dir = tempdir().unwrap();
    let projects = [
        ("a-stuck", "while (true) {}"),
        ("b-fine", "return { outputFields: { a: 1 } };"),
    ];
    for (name, body) in projects {
        let folder = dir.path().join(name);
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("event.json"), "{}").unwrap();
        fs::write(
            folder.join("action.js"),
            format!("exports.main = async () => {{ {body} }};"),
        )
        .unwrap();
        fs::write(
            folder.join("config.yaml"),
            format!(
                "version: 1\naction: {{ type: js, entry: {name}/action.js }}\n\
                 fixtures: [{name}/event.json]\ntimeout_ms: 5000\n"
            ),
        )
        .unwrap();
    }

    let out = hsemulate_that_must_end(dir.path(), &["test"]);
    assert_eq!(out.status.code(), Some(1), "{}", terminal(&out));
    let result: Value = serde_json::from_str(&stdout(&out)).expect("test prints JSON only");
    assert_eq!(result["ok"], false, "{result}");

    let failure = result["results"][0]["failures"][0].as_str().unwrap();
    assert!(failure.contains("Stopped after 5000 ms"), "{result}");
    assert_eq!(result["results"][1]["ok"], true, "{result}");
}

#[test]
fn memory_budget_accepts_realistic_limits_and_rejects_tiny_ones() {
    let dir = project("js");

    let out = hsemulate(dir.path(), &["run", "--budget-mem", "512"]);
    assert!(out.status.success(), "{}", stderr(&out));

    let out = hsemulate(dir.path(), &["run", "--budget-mem", "1"]);
    assert_eq!(out.status.code(), Some(1), "{}", terminal(&out));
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
        "exports.main = async () => ({ outputFields: { success: true, extra: 1 } });",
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

#[test]
fn callback_after_main_returns_is_awaited() {
    let dir = project_with_action(
        "js",
        r#"exports.main = (event, callback) => {
  setTimeout(() => callback({ outputFields: { late: true } }), 50);
};"#,
    );
    let out = hsemulate(dir.path(), &["run"]);
    assert!(out.status.success(), "{}", terminal(&out));
    assert!(stdout(&out).contains("\"late\": true"), "{}", stdout(&out));
}

#[test]
fn callback_is_awaited_when_main_returns_something_else() {
    let dir = project_with_action(
        "js",
        "exports.main = (e, cb) => setTimeout(() => cb({ outputFields: { late: true } }), 50);",
    );
    let out = hsemulate(dir.path(), &["run"]);
    assert!(
        stdout(&out).contains("\"late\": true"),
        "{}",
        terminal(&out)
    );
}

#[test]
fn test_mode_prints_json_without_any_config() {
    let dir = tempdir().unwrap();
    let out = hsemulate(dir.path(), &["test"]);
    assert_eq!(out.status.code(), Some(1));
    let result: Value = serde_json::from_str(&stdout(&out)).expect("JSON without any config");
    assert_eq!(result["ok"], false);
}

#[test]
fn action_that_never_calls_back_still_finishes() {
    let dir = project_with_action("js", "exports.main = () => {};");
    let out = hsemulate(dir.path(), &["run"]);
    assert!(out.status.success(), "{}", terminal(&out));
}

#[test]
fn abrupt_endings_are_explained() {
    let cases = [
        (
            "js",
            "exports.main = async () => { process.exit(0); };",
            "process.exit()",
        ),
        (
            "js",
            "exports.main = () => { setTimeout(() => { throw new Error('late boom'); }, 20); };",
            "late boom",
        ),
        (
            "js",
            "exports.main = async () => { throw new Error('boom'); };",
            "boom",
        ),
        ("js", "exports.main = (e, cb) => { cb({ a: 1 }); setTimeout(() => { throw new Error('after result'); }, 20); };", "after result"),
        ("js", "exports.main = (e, cb) => { cb({ a: 1 }); setInterval(() => { throw new Error('tick'); }, 20); };", "tick"),
        ("js", "exports.main = async (e, cb) => { const a = {}; a.a = a; cb(a); };", "circular"),
        ("js", "exports.main = async () => { await new Promise(() => {}); };", "never finished"),
        ("js", "require('not-installed');", "Failed to load action file: Cannot find module 'not-installed'"),
        ("js", "this is not javascript", "Failed to load action file"),
        ("python", "import not_installed", "Failed to load action file: No module named 'not_installed'"),
        ("python", "import sys\nsys.exit()", "it called sys.exit()"),
        ("python", "def main(event):\n    return {'a': object()}\n", "not valid JSON"),
        ("python", "def main(event):\n    return {'a': float('nan')}\n", "Output is not valid JSON"),
        ("python", "def main(event):\n    return {'a': float('inf')}\n", "Output is not valid JSON"),
        (
            "python",
            "import sys\ndef main(event):\n    print('before')\n    sys.exit(3)\n",
            "sys.exit()",
        ),
    ];

    for (language, source, expected) in cases {
        let dir = project_with_action(language, source);
        let out = hsemulate(dir.path(), &["run"]);
        assert_eq!(out.status.code(), Some(1), "{source}");
        assert!(
            terminal(&out).contains(expected),
            "{source}: {}",
            terminal(&out)
        );
        assert!(
            !dir.path().join("snapshots").exists(),
            "failed run became a baseline: {source}"
        );
    }
}

#[test]
fn test_mode_reports_broken_projects_as_json_and_skips_dependencies() {
    let dir = project("js");
    let dependency = dir.path().join("node_modules/pkg");
    fs::create_dir_all(&dependency).unwrap();
    fs::write(dependency.join("config.yaml"), "not: ours").unwrap();
    assert!(hsemulate(dir.path(), &["test"]).status.success());

    fs::remove_file(dir.path().join("fixtures/event.json")).unwrap();
    let out = hsemulate(dir.path(), &["test"]);
    let result: Value = serde_json::from_str(&stdout(&out)).expect("JSON even when loading fails");
    assert_eq!(result["ok"], false);

    let last = fs::read_to_string(dir.path().join(".hsemulator/last-test.json")).unwrap();
    let last: Value = serde_json::from_str(&last).unwrap();
    assert_eq!(last["ok"], false, "promote must not see the earlier pass");
}

#[test]
fn github_workflow_can_be_added_after_cicd_init() {
    let dir = tempdir().unwrap();
    assert!(hsemulate(dir.path(), &["cicd", "init", "js"])
        .status
        .success());

    let out = hsemulate(dir.path(), &["cicd", "init", "js", "action"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(!stderr(&out).contains("Warning"), "{}", stderr(&out));
    assert!(dir.path().join(".github/workflows/hsemulator.yml").exists());
}

#[test]
fn watch_survives_editors_that_replace_files_and_invalid_saves() {
    let dir = project("js");
    let log = dir.path().join("watch.log");
    let mut child = Command::new(env!("CARGO_BIN_EXE_hsemulate"))
        .args(["run", "--watch"])
        .current_dir(dir.path())
        .stdout(fs::File::create(dir.path().join("out.log")).unwrap())
        .stderr(fs::File::create(&log).unwrap())
        .spawn()
        .unwrap();

    let saw = |text: &str| {
        (0..200).any(|_| {
            sleep(Duration::from_millis(100));
            fs::read_to_string(&log).unwrap_or_default().contains(text)
        })
    };
    // Save the way many editors do: write a new file, then rename it into place
    let save = |file: &str, contents: &str| {
        let temp = dir.path().join("save.tmp");
        fs::write(&temp, contents).unwrap();
        fs::rename(&temp, dir.path().join(file)).unwrap();
    };
    let action = |text: &str| {
        format!("exports.main = async () => {{ console.log('{text}'); return {{ outputFields: {{ success: true }} }}; }};")
    };

    let mut steps = vec![("first run", saw("OK"))];
    save("actions/action.js", &action("second"));
    steps.push(("first save", saw("second")));
    save("fixtures/event.json", "{ half typed");
    steps.push(("invalid save", saw("not valid JSON")));
    save("fixtures/event.json", "{}");
    let config = fs::read_to_string(dir.path().join("config.yaml")).unwrap();
    save(
        "config.yaml",
        &format!("{config}\nassertions_file: missing.json\n"),
    );
    steps.push(("missing assertions", saw("missing.json")));
    save("config.yaml", &config);
    save("actions/action.js", &action("third"));
    steps.push(("save after error", saw("third")));

    child.kill().unwrap();
    child.wait().unwrap();
    assert!(
        steps.iter().all(|(_, ok)| *ok),
        "{steps:?}\n{}",
        fs::read_to_string(&log).unwrap()
    );
}

/// A running `hsemulate runtime`, stopped when dropped.
struct Server {
    child: Child,
    address: String,
    dir: TempDir,
}

impl Server {
    fn spawn(key: Option<&str>, hubspot_url: Option<&str>, args: &[&str]) -> Self {
        let dir = tempdir().unwrap();
        let temp = dir.path().join("temp");
        fs::create_dir(&temp).unwrap();
        let port = TcpListener::bind("127.0.0.1:0")
            .and_then(|listener| listener.local_addr())
            .unwrap()
            .port();
        let address = format!("127.0.0.1:{port}");

        let mut command = Command::new(env!("CARGO_BIN_EXE_hsemulate"));
        command
            .args(["runtime", "--listen", &address])
            .args(args)
            .current_dir(dir.path())
            .env_remove("HSEMULATE_API_KEY")
            .envs(["TMPDIR", "TEMP", "TMP"].map(|name| (name, &temp)))
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        if let Some(key) = key {
            command.env("HSEMULATE_API_KEY", key);
        }
        if let Some(url) = hubspot_url {
            command.env("HSEMULATE_TEST_HUBSPOT_URL", url);
        }

        Server {
            child: command.spawn().expect("binary runs"),
            address,
            dir,
        }
    }

    fn start(key: &str, hubspot_url: Option<&str>) -> Self {
        Self::start_with(key, hubspot_url, &[])
    }

    fn start_with(key: &str, hubspot_url: Option<&str>, args: &[&str]) -> Self {
        let server = Self::spawn(Some(key), hubspot_url, args);
        let ready = (0..100).any(|_| {
            sleep(Duration::from_millis(100));
            TcpStream::connect(&server.address).is_ok()
        });
        assert!(ready, "server didn't start");
        server
    }

    /// Sends raw bytes and returns everything received until the server closes the connection.
    fn send(&self, request: &[u8]) -> Vec<u8> {
        let mut stream = TcpStream::connect(&self.address).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        stream.write_all(request).unwrap();

        let mut reply = Vec::new();
        if let Err(e) = stream.read_to_end(&mut reply) {
            assert!(
                matches!(
                    e.kind(),
                    ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted
                ),
                "{e}: {reply:?}"
            );
        }
        reply
    }

    fn post(&self, path: &str, authorization: Option<&str>, body: &str) -> String {
        let request = self.post_request(path, authorization, body);
        String::from_utf8(self.send(request.as_bytes())).unwrap()
    }

    fn post_request(&self, path: &str, authorization: Option<&str>, body: &str) -> String {
        let authorization = authorization
            .map(|value| format!("Authorization: {value}\r\n"))
            .unwrap_or_default();
        format!(
            "POST {path} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n{authorization}\
             Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            self.address,
            body.len()
        )
    }

    fn execute_request(&self, source: &str) -> String {
        self.execute_request_with(source, serde_json::json!({}))
    }

    /// `options` are added to the request's `config`.
    fn execute_request_with(&self, source: &str, options: Value) -> String {
        let mut body = serde_json::json!({
            "config": {
                "version": 1,
                "action": { "language": "js", "entry": "a.js", "source": source },
                "fixtures": [{ "name": "f.json", "source": "{}" }]
            }
        });
        let config = body["config"].as_object_mut().unwrap();
        config.extend(options.as_object().unwrap().clone());
        self.post_request("/execute", Some("Bearer test-key"), &body.to_string())
    }

    /// Runs a JavaScript action and returns the JSON response.
    fn execute(&self, source: &str) -> Value {
        self.execute_with(source, serde_json::json!({}))
    }

    fn execute_with(&self, source: &str, options: Value) -> Value {
        let reply = self.send(self.execute_request_with(source, options).as_bytes());
        let reply = String::from_utf8(reply).unwrap();
        assert!(reply.starts_with("HTTP/1.1 200"), "{reply}");
        let (_, body) = reply.split_once("\r\n\r\n").unwrap();
        serde_json::from_str(body).unwrap()
    }

    /// Starts an action that never ends, and returns once it and a process it
    /// started are both running. Each one keeps adding to its own file.
    fn start_endless_action(&self) -> (TcpStream, [PathBuf; 2]) {
        let (source, files) = endless_action(self.dir.path());
        let mut stream = TcpStream::connect(&self.address).unwrap();
        stream
            .write_all(self.execute_request(&source).as_bytes())
            .unwrap();
        wait_until_running(&files);
        (stream, files)
    }
}

/// What the action logged, from an `/execute` response.
fn log_lines(reply: &Value) -> Vec<&str> {
    let events = reply["events"].as_array().unwrap();
    events
        .iter()
        .filter_map(|event| event["message"].as_str())
        .collect()
}

fn file_size(path: &Path) -> u64 {
    fs::metadata(path).map(|file| file.len()).unwrap_or(0)
}

/// Whether the files stop growing within a few seconds.
fn stop_growing(files: &[PathBuf]) -> bool {
    let sizes = || files.iter().map(|file| file_size(file)).collect::<Vec<_>>();
    (0..10).any(|_| {
        let before = sizes();
        sleep(Duration::from_secs(1));
        sizes() == before
    })
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn runtime_needs_a_key_to_start() {
    for key in [None, Some(""), Some("  ")] {
        let mut server = Server::spawn(key, None, &[]);
        let status = (0..100).find_map(|_| {
            sleep(Duration::from_millis(100));
            server.child.try_wait().unwrap()
        });
        let status = status.unwrap_or_else(|| panic!("server started with key {key:?}"));
        assert_eq!(status.code(), Some(1), "{key:?}");

        let mut error = String::new();
        let stderr = server.child.stderr.as_mut().unwrap();
        stderr.read_to_string(&mut error).unwrap();
        assert!(error.contains("HSEMULATE_API_KEY"), "{key:?}: {error}");
    }
}

#[test]
fn runtime_checks_the_key_on_every_protected_endpoint() {
    let server = Server::start("test-key", None);
    let body = r#"{
        "mode": "validate",
        "config": {
            "version": 1,
            "action": { "language": "js", "entry": "a.js", "source": "1" },
            "fixtures": [{ "name": "f.json", "source": "{}" }]
        }
    }"#;

    for path in ["/execute", "/validate", "/promote"] {
        for authorization in [None, Some("Bearer"), Some("Bearer "), Some("Bearer wrong")] {
            let reply = server.post(path, authorization, body);
            assert!(
                reply.starts_with("HTTP/1.1 401"),
                "{path} {authorization:?}: {reply}"
            );
        }
    }

    let reply = server.post("/execute", Some("Bearer test-key"), body);
    assert!(reply.starts_with("HTTP/1.1 200"), "{reply}");
}

#[test]
fn runtime_accepts_http1_only() {
    let server = Server::start("test-key", None);

    let reply =
        server.send(b"GET /health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
    assert!(reply.starts_with(b"HTTP/1.1 200"), "{reply:?}");

    // The HTTP/2 preface and an empty SETTINGS frame, which an HTTP/2 server would answer
    let reply = server.send(b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n\0\0\0\x04\0\0\0\0\0");
    assert!(
        reply.is_empty() || reply.starts_with(b"HTTP/1.1 4"),
        "{reply:?}"
    );
}

#[test]
fn runtime_stops_the_action_when_the_client_disconnects() {
    let server = Server::start("test-key", None);
    let (client, files) = server.start_endless_action();

    let temp = server.dir.path().join("temp");
    assert!(fs::read_dir(&temp).unwrap().count() > 0);

    drop(client);
    assert!(stop_growing(&files), "a process was left running");

    let left: Vec<_> = fs::read_dir(&temp).unwrap().collect();
    assert!(left.is_empty(), "{left:?}");

    let reply = server.execute("exports.main = async () => ({ outputFields: { a: 1 } });");
    assert_eq!(reply["summary"]["result"]["ok"], true, "{reply}");
}

/// Actions don't get the terminal's Ctrl+C, so the server has to stop them.
#[cfg(unix)]
#[test]
fn runtime_stops_actions_when_it_is_stopped() {
    use std::os::unix::process::ExitStatusExt;

    for (name, number) in [("INT", 2), ("TERM", 15)] {
        let mut server = Server::start("test-key", None);
        let (_client, files) = server.start_endless_action();

        let sent = Command::new("kill")
            .args(["-s", name, &server.child.id().to_string()])
            .status()
            .unwrap();
        assert!(sent.success());

        let status = (0..100).find_map(|_| {
            sleep(Duration::from_millis(100));
            server.child.try_wait().unwrap()
        });
        let status = status.unwrap_or_else(|| panic!("SIG{name} didn't stop the server"));
        assert_eq!(status.signal(), Some(number));
        assert!(stop_growing(&files), "SIG{name} left a process running");
    }
}

#[test]
fn runtime_keeps_the_result_and_every_log_line() {
    let server = Server::start("test-key", None);

    // The child process logs after the action itself has ended
    let reply = server.execute(
        r#"
        const { spawn } = require("node:child_process");
        exports.main = async () => {
          process.stderr.write(Buffer.from([0x61, 0xff, 0x62, 0x0a]));
          console.log("valid");
          const late = `setTimeout(() => console.error("late"), 1000)`;
          spawn(process.execPath, ["-e", late], {
            stdio: ["ignore", "ignore", "inherit"],
            detached: true,
          }).unref();
          return { outputFields: { a: 1 } };
        };
        "#,
    );

    let result = &reply["summary"]["result"];
    assert_eq!(result["ok"], true, "{reply}");
    assert_eq!(result["outputFields"]["a"], 1, "{reply}");

    assert_eq!(log_lines(&reply), ["a\u{fffd}b", "valid", "late"]);
}

#[test]
fn runtime_keeps_results_of_simultaneous_runs_apart() {
    let server = Server::start("test-key", None);

    // Each one leaves a process behind that prints something like a result
    let run = |id: usize| {
        let source = r#"
            const { spawn, spawnSync } = require("node:child_process");
            const print = (text) => `console.log(JSON.stringify({ ok: false, ${text}: ID }))`;
            exports.main = async () => {
              spawnSync(process.execPath, ["-e", print("child")], { stdio: "inherit" });
              const late = `setTimeout(() => ${print("late")}, 1000)`;
              spawn(process.execPath, ["-e", late], {
                stdio: ["ignore", "inherit", "ignore"],
                detached: true,
              }).unref();
              return { outputFields: { id: ID } };
            };
        "#;
        server.execute(&source.replace("ID", &id.to_string()))
    };
    let replies: Vec<Value> = std::thread::scope(|scope| {
        let runs: Vec<_> = (0..3).map(|id| scope.spawn(move || run(id))).collect();
        runs.into_iter().map(|run| run.join().unwrap()).collect()
    });

    for (id, reply) in replies.iter().enumerate() {
        let result = &reply["summary"]["result"];
        assert_eq!(result["ok"], true, "{reply}");
        assert_eq!(result["outputFields"]["id"], id, "{reply}");
        let expected = ["child", "late"].map(|text| format!(r#"{{"ok":false,"{text}":{id}}}"#));
        assert_eq!(log_lines(reply), expected);
    }
}

#[test]
fn runtime_reports_an_action_that_ends_without_a_result() {
    let server = Server::start("test-key", None);
    let reply = server.execute(
        r#"
        exports.main = () => {
          console.log("before");
          process.kill(process.pid, "SIGKILL");
          return new Promise(() => setInterval(() => {}, 50));
        };
        "#,
    );

    let result = &reply["summary"]["result"];
    assert_eq!(result["ok"], false, "{reply}");
    let failure = result["failures"][0].as_str().unwrap();
    assert!(failure.contains("ended without a result"), "{failure}");
    assert_eq!(log_lines(&reply), ["before"]);
}

#[test]
fn runtime_stops_runs_at_the_lower_time_limit() {
    let server = Server::start_with("test-key", None, &["--timeout", "5000"]);
    let source = r#"
        exports.main = async () => {
          console.log("so far");
          process.stderr.write("unfinished line");
          await new Promise(() => setInterval(() => {}, 50));
        };
    "#;

    // A request can't raise the limit or turn it off
    for (timeout_ms, expected) in [(600_000, 5000), (0, 5000), (1000, 1000)] {
        let options = serde_json::json!({ "timeout_ms": timeout_ms });
        let reply = server.execute_with(source, options);

        let result = &reply["summary"]["result"];
        assert_eq!(result["ok"], false, "{reply}");
        let failure = result["failures"][0].as_str().unwrap();
        let expected_text = format!("Stopped after {expected} ms");
        assert!(failure.contains(&expected_text), "{failure}");

        // Node may not have started yet at the lowest limit
        if expected == 5000 {
            assert_eq!(log_lines(&reply), ["so far", "unfinished line"]);
        }
    }
}

/// Promotion against a local stand-in for HubSpot. Release builds can't be
/// pointed at one, so these tests only exist in debug builds.
#[cfg(debug_assertions)]
mod promotion {
    use super::*;
    use serde_json::json;
    use std::io::{BufRead, BufReader};
    use std::sync::{Arc, Mutex, MutexGuard};

    const SOURCE: &str = "exports.main = async () => ({ outputFields: { success: true } });";

    /// A full workflow with the documented fields of every workflow type, and
    /// some made-up `future…` ones.
    fn workflow() -> Value {
        serde_json::from_str(include_str!("data/workflow.json")).unwrap()
    }

    /// Serves one workflow and keeps every update it accepts.
    struct HubSpot {
        url: String,
        state: Arc<Mutex<State>>,
    }

    struct State {
        workflow: Value,
        updates: Vec<Value>,
        /// Code that someone saves in HubSpot just before the next update arrives.
        edit_before_update: Option<String>,
    }

    impl State {
        fn save(&mut self, mut workflow: Value) {
            let revision: u32 = self.workflow["revisionId"]
                .as_str()
                .unwrap()
                .parse()
                .unwrap();
            workflow["revisionId"] = json!((revision + 1).to_string());
            self.workflow = workflow;
        }

        /// Changes the action's code as HubSpot's editor would.
        fn edit(&mut self, code: &str) {
            let mut workflow = self.workflow.clone();
            workflow["actions"][1]["sourceCode"] = json!(code);
            self.save(workflow);
        }
    }

    impl HubSpot {
        fn start() -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}", listener.local_addr().unwrap());
            let state = Arc::new(Mutex::new(State {
                workflow: workflow(),
                updates: Vec::new(),
                edit_before_update: None,
            }));

            let shared = Arc::clone(&state);
            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    Self::answer(stream.unwrap(), &shared);
                }
            });
            HubSpot { url, state }
        }

        fn state(&self) -> MutexGuard<'_, State> {
            self.state.lock().unwrap()
        }

        fn code(&self) -> String {
            let code = &self.state().workflow["actions"][1]["sourceCode"];
            code.as_str().unwrap().to_owned()
        }

        /// Edits the promoted code below its marker, and returns the result.
        fn edit_promoted_code(&self) -> String {
            let edited = self
                .code()
                .replace("success: true", "success: 'urgent fix'");
            assert_ne!(edited, self.code());
            self.state().edit(&edited);
            edited
        }

        fn answer(mut stream: TcpStream, state: &Mutex<State>) {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request = String::new();
            reader.read_line(&mut request).unwrap();

            let mut length = 0;
            loop {
                let mut header = String::new();
                reader.read_line(&mut header).unwrap();
                let Some((name, value)) = header.split_once(':') else {
                    break;
                };
                if name.eq_ignore_ascii_case("content-length") {
                    length = value.trim().parse().unwrap();
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();

            let mut state = state.lock().unwrap();
            let (status, reply) = match request.trim_end() {
                "GET /automation/v4/flows/3549922549 HTTP/1.1" => {
                    ("200 OK", state.workflow.clone())
                }
                "PUT /automation/v4/flows/3549922549 HTTP/1.1" => {
                    if let Some(code) = state.edit_before_update.take() {
                        state.edit(&code);
                    }
                    let update: Value = serde_json::from_slice(&body).unwrap();
                    // HubSpot only documents that the revision must be the current
                    // one. The status and message here are made up.
                    if update["revisionId"] == state.workflow["revisionId"] {
                        state.updates.push(update.clone());
                        state.save(update);
                        ("200 OK", state.workflow.clone())
                    } else {
                        ("409 Conflict", json!({ "message": "stale revisionId" }))
                    }
                }
                _ => ("404 Not Found", json!({})),
            };
            let reply = reply.to_string();
            write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\n\
                 Content-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                reply.len()
            )
            .unwrap();
        }

        /// Checks that there was one update, which changed only the action's code.
        fn assert_only_the_code_changed(&self) {
            let updates = &self.state().updates;
            assert_eq!(updates.len(), 1);

            let code = updates[0]["actions"][1]["sourceCode"].as_str().unwrap();
            let (marker, source) = code.split_once('\n').unwrap();
            assert!(marker.starts_with("// hsemulator-sha: "), "{marker}");
            assert_eq!(source, SOURCE);

            let mut expected = workflow();
            expected["actions"][1]["sourceCode"] = json!(code);
            for key in ["createdAt", "updatedAt", "dataSources"] {
                expected.as_object_mut().unwrap().remove(key);
            }
            assert_eq!(updates[0], expected);
        }
    }

    fn promotable_project() -> TempDir {
        promotable_project_with_action("js", SOURCE)
    }

    fn promotable_project_with_action(language: &str, source: &str) -> TempDir {
        let dir = project_with_action(language, source);
        fs::create_dir_all(dir.path().join(".hsemulator")).unwrap();
        fs::write(
            dir.path().join(".hsemulator/cicd.yaml"),
            "version: 1\n\
             targets:\n  \
               production:\n    \
                 workflow_id: '3549922549'\n    \
                 selector: { type: secret, value: HS_ACTION__RENAME_CONTACT }\n",
        )
        .unwrap();
        dir
    }

    fn try_promote(dir: &TempDir, hubspot: &HubSpot, flags: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_hsemulate"))
            .args(["promote", "production"])
            .args(flags)
            .current_dir(dir.path())
            .env("HUBSPOT_TOKEN", "test-token")
            .env("HSEMULATE_TEST_HUBSPOT_URL", &hubspot.url)
            .output()
            .expect("binary runs")
    }

    fn promote(dir: &TempDir, hubspot: &HubSpot) -> Output {
        let out = try_promote(dir, hubspot, &["--force"]);
        assert!(out.status.success(), "{}", terminal(&out));
        out
    }

    /// Saves the local action and tests it, so it can be promoted without --force.
    fn save_and_test(dir: &TempDir, source: &str) {
        fs::write(dir.path().join("actions/action.js"), source).unwrap();
        let out = hsemulate(dir.path(), &["test"]);
        assert!(out.status.success(), "{}", terminal(&out));
    }

    fn promote_over_http(server: &Server, options: Value) -> (bool, Value) {
        let mut body = json!({
            "hubspot_token": "test-token",
            "workflow_id": "3549922549",
            "selector": { "type": "secret", "value": "HS_ACTION__RENAME_CONTACT" },
            "source_code": SOURCE
        });
        for (key, value) in options.as_object().unwrap() {
            body[key] = value.clone();
        }

        let reply = server.post("/promote", Some("Bearer test-key"), &body.to_string());
        let (head, body) = reply.split_once("\r\n\r\n").unwrap();
        let ok = head.starts_with("HTTP/1.1 200");
        assert!(ok || head.starts_with("HTTP/1.1 400"), "{reply}");
        (ok, serde_json::from_str(body).unwrap())
    }

    #[test]
    fn promote_sends_back_the_whole_workflow() {
        let hubspot = HubSpot::start();
        promote(&promotable_project(), &hubspot);
        hubspot.assert_only_the_code_changed();
    }

    #[test]
    fn runtime_promote_sends_back_the_whole_workflow() {
        let hubspot = HubSpot::start();
        let server = Server::start("test-key", Some(&hubspot.url));
        let (ok, reply) = promote_over_http(&server, json!({ "force": true }));
        assert!(ok, "{reply}");
        hubspot.assert_only_the_code_changed();
    }

    #[test]
    fn promoted_python_has_no_byte_order_mark() {
        let hubspot = HubSpot::start();
        let source = "def main(event):\n    return {'outputFields': {}}";
        let dir = promotable_project_with_action("python", source);
        for file in ["actions/action.py", ".hsemulator/cicd.yaml"] {
            add_byte_order_mark(&dir.path().join(file));
        }
        promote(&dir, &hubspot);

        let code = hubspot.code();
        let (marker, promoted) = code.split_once('\n').unwrap();
        assert!(marker.starts_with("# hsemulator-sha: "), "{marker}");
        assert_eq!(promoted, source);
    }

    /// As 0.4.2 left it: the mark is below the marker, and in the hash.
    #[test]
    fn promote_removes_a_byte_order_mark_that_an_earlier_version_promoted() {
        let hubspot = HubSpot::start();
        let marker =
            "// hsemulator-sha: 26554f82f65219d4e80a4f7ae69d5d46d960afa2a767eaff68bee5692b1426cf";
        let earlier = format!("{marker}\n\u{feff}{SOURCE}");
        hubspot.state().edit(&earlier);

        let dir = promotable_project();
        save_and_test(&dir, &format!("\u{feff}{SOURCE}"));
        for expected in ["Updating action", "already up to date"] {
            let out = try_promote(&dir, &hubspot, &[]);
            assert!(out.status.success(), "{}", terminal(&out));
            assert!(stderr(&out).contains(expected), "{}", stderr(&out));
        }
        assert_eq!(hubspot.state().updates.len(), 1);
        assert!(hubspot.code().ends_with(&format!("\n{SOURCE}")));

        // An edit to that code is still found
        let edited = earlier.replace("success: true", "success: 'urgent fix'");
        hubspot.state().edit(&edited);
        let out = try_promote(&dir, &hubspot, &[]);
        assert!(!out.status.success(), "{}", terminal(&out));
        assert!(
            stderr(&out).contains("edited in HubSpot"),
            "{}",
            stderr(&out)
        );
        assert_eq!(hubspot.code(), edited);
    }

    #[test]
    fn runtime_promote_removes_a_byte_order_mark() {
        let hubspot = HubSpot::start();
        let server = Server::start("test-key", Some(&hubspot.url));
        let options = json!({ "force": true, "source_code": format!("\u{feff}{SOURCE}") });
        let (ok, reply) = promote_over_http(&server, options);
        assert!(ok, "{reply}");
        hubspot.assert_only_the_code_changed();

        let (ok, reply) = promote_over_http(&server, json!({}));
        assert!(ok, "{reply}");
        assert_eq!(reply["status"], "noop");
    }

    #[test]
    fn promote_warns_about_a_retired_version_even_when_up_to_date() {
        let hubspot = HubSpot::start();
        let dir = promotable_project();
        promote(&dir, &hubspot);

        let out = stderr(&promote(&dir, &hubspot));
        assert!(out.contains("already up to date"), "{out}");
        assert!(
            out.contains("doesn't accept changes to NODE20X actions"),
            "{out}"
        );
        assert_eq!(hubspot.state().updates.len(), 1);
    }

    #[test]
    fn promote_refuses_to_overwrite_an_edit_made_in_hubspot() {
        let hubspot = HubSpot::start();
        let dir = promotable_project();
        promote(&dir, &hubspot);
        let edited = hubspot.edit_promoted_code();

        // With the same local code, which used to count as up to date, and with newer code
        for source in [SOURCE.to_owned(), format!("// v2\n{SOURCE}")] {
            save_and_test(&dir, &source);
            let out = try_promote(&dir, &hubspot, &[]);
            assert!(!out.status.success(), "{}", terminal(&out));
            assert!(
                stderr(&out).contains("edited in HubSpot"),
                "{}",
                stderr(&out)
            );
            assert_eq!(hubspot.code(), edited);
        }

        let out = stderr(&promote(&dir, &hubspot));
        assert!(out.contains("WARNING: The action was edited"), "{out}");
        assert!(hubspot.code().ends_with(&format!("\n// v2\n{SOURCE}")));
    }

    #[test]
    fn promote_replaces_unedited_code_without_force() {
        let hubspot = HubSpot::start();
        let dir = promotable_project();
        // Ends in a blank line, which the marker's hash covers
        fs::write(
            dir.path().join("actions/action.js"),
            format!("{SOURCE}\n\n"),
        )
        .unwrap();
        promote(&dir, &hubspot);

        save_and_test(&dir, &format!("{SOURCE}\n\n"));
        let out = try_promote(&dir, &hubspot, &[]);
        assert!(out.status.success(), "{}", terminal(&out));
        assert!(
            stderr(&out).contains("already up to date"),
            "{}",
            stderr(&out)
        );

        save_and_test(&dir, &format!("// v2\n{SOURCE}\n"));
        let out = try_promote(&dir, &hubspot, &[]);
        assert!(out.status.success(), "{}", terminal(&out));
        assert!(!stderr(&out).contains("edited"), "{}", stderr(&out));
        assert_eq!(hubspot.state().updates.len(), 2);
    }

    #[test]
    fn promote_continues_once_the_edit_is_in_the_local_file() {
        let hubspot = HubSpot::start();
        let dir = promotable_project();
        promote(&dir, &hubspot);

        let edited = hubspot.code().replace("exports", "// urgent fix\nexports");
        hubspot.state().edit(&edited);
        save_and_test(&dir, &edited);

        // The first one updates the marker, so that the second finds nothing to do
        for expected in ["Updating action", "already up to date"] {
            let out = try_promote(&dir, &hubspot, &[]);
            assert!(out.status.success(), "{}", terminal(&out));
            assert!(stderr(&out).contains(expected), "{}", stderr(&out));
        }
        assert_eq!(hubspot.state().updates.len(), 2);
    }

    #[test]
    fn dry_run_reports_an_edit_and_changes_nothing() {
        let hubspot = HubSpot::start();
        let dir = promotable_project();
        promote(&dir, &hubspot);
        let edited = hubspot.edit_promoted_code();

        let settings = dir.path().join(".hsemulator/cicd.yaml");
        let yaml = fs::read_to_string(&settings).unwrap();
        fs::write(
            &settings,
            format!("{yaml}    deploy: {{ dry_run: true }}\n"),
        )
        .unwrap();
        save_and_test(&dir, SOURCE);

        let out = try_promote(&dir, &hubspot, &[]);
        assert!(!out.status.success(), "{}", terminal(&out));
        for out in [out, promote(&dir, &hubspot)] {
            assert!(
                stderr(&out).contains("edited in HubSpot"),
                "{}",
                stderr(&out)
            );
        }
        assert_eq!(hubspot.code(), edited);
    }

    #[test]
    fn promote_does_not_overwrite_an_edit_made_while_it_runs() {
        let hubspot = HubSpot::start();
        let dir = promotable_project();
        promote(&dir, &hubspot);

        let edited = hubspot.code().replace("success: true", "success: 'urgent'");
        hubspot.state().edit_before_update = Some(edited.clone());
        save_and_test(&dir, &format!("// v2\n{SOURCE}"));

        // HubSpot refuses the old revision, then the edit is found
        for expected in ["HubSpot PUT flow failed", "edited in HubSpot"] {
            let out = try_promote(&dir, &hubspot, &[]);
            assert!(!out.status.success(), "{}", terminal(&out));
            assert!(stderr(&out).contains(expected), "{}", stderr(&out));
            assert_eq!(hubspot.code(), edited);
        }
    }

    #[test]
    fn runtime_promote_refuses_to_overwrite_an_edit_made_in_hubspot() {
        let hubspot = HubSpot::start();
        let server = Server::start("test-key", Some(&hubspot.url));

        // The code in HubSpot wasn't promoted by hsemulator yet
        let (ok, reply) = promote_over_http(&server, json!({ "force": true }));
        assert!(ok, "{reply}");
        assert!(reply["warning"].is_string(), "{reply}");

        let (ok, reply) = promote_over_http(&server, json!({}));
        assert!(ok, "{reply}");
        assert_eq!(reply["status"], "noop");

        let edited = hubspot.edit_promoted_code();
        for options in [
            json!({}),
            json!({ "dry_run": true }),
            json!({ "source_code": format!("// v2\n{SOURCE}") }),
        ] {
            let (ok, reply) = promote_over_http(&server, options);
            assert!(!ok, "{reply}");
            let error = reply["error"].as_str().unwrap();
            assert!(error.contains("edited in HubSpot"), "{error}");
        }

        for dry_run in [true, false] {
            assert_eq!(hubspot.code(), edited);
            let options = json!({ "force": true, "dry_run": dry_run });
            let (ok, reply) = promote_over_http(&server, options);
            assert!(ok, "{reply}");
            assert!(reply["warning"].is_string(), "{reply}");
        }
        assert!(hubspot.code().ends_with(&format!("\n{SOURCE}")));

        // Nothing unusual is replaced, so there is no warning
        let options = json!({ "source_code": format!("// v2\n{SOURCE}") });
        let (ok, reply) = promote_over_http(&server, options);
        assert!(ok, "{reply}");
        assert_eq!(reply.get("warning"), None, "{reply}");
    }
}
