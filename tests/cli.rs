//! End-to-end tests that run the real binary against real Node and Python.
//!
//! Both runtimes must be on PATH.

use serde_json::Value;
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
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
    _dir: TempDir,
}

impl Server {
    fn spawn(key: Option<&str>) -> Self {
        let dir = tempdir().unwrap();
        let port = TcpListener::bind("127.0.0.1:0")
            .and_then(|listener| listener.local_addr())
            .unwrap()
            .port();
        let address = format!("127.0.0.1:{port}");

        let mut command = Command::new(env!("CARGO_BIN_EXE_hsemulate"));
        command
            .args(["runtime", "--listen", &address])
            .current_dir(dir.path())
            .env_remove("HSEMULATE_API_KEY")
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        if let Some(key) = key {
            command.env("HSEMULATE_API_KEY", key);
        }

        Server {
            child: command.spawn().expect("binary runs"),
            address,
            _dir: dir,
        }
    }

    fn start(key: &str) -> Self {
        let server = Self::spawn(Some(key));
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
        let authorization = authorization
            .map(|value| format!("Authorization: {value}\r\n"))
            .unwrap_or_default();
        let request = format!(
            "POST {path} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n{authorization}\
             Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            self.address,
            body.len()
        );
        String::from_utf8(self.send(request.as_bytes())).unwrap()
    }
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
        let mut server = Server::spawn(key);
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
    let server = Server::start("test-key");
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
    let server = Server::start("test-key");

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
