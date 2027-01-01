// src/shim.rs

//! Runtime shims for executing HubSpot Custom Code Actions.
//!
//! The Rust CLI does NOT execute JavaScript or Python directly.
//! Instead, it spawns Node or Python and runs a tiny shim script.
//!
//! Responsibilities of a shim:
//! - Load the action file exactly as written (no modification)
//! - Call the correct HubSpot entrypoint
//! - Write the result as ONE JSON object to a file in the run's own temporary
//!   folder, before the process ends
//!
//! Everything written to STDOUT and STDERR is a log, including by child
//! processes and native libraries, so nothing that is printed can affect the
//! result. Shims send the action's own output to STDERR to keep it in order.

use serde_json::{json, Value};
use std::process::ExitStatus;

/// Tag for regular action output (`console.log`, `print`).
const LOG_PREFIX: &str = "__HSE_LOG__ ";

/// Tag for action error output (`console.error`, `console.warn`).
pub const ERR_PREFIX: &str = "__HSE_ERR__ ";

/// Remove the internal stream tag from a line of action output.
pub fn strip_log_prefix(line: &str) -> &str {
    line.strip_prefix(LOG_PREFIX)
        .or_else(|| line.strip_prefix(ERR_PREFIX))
        .unwrap_or(line)
}

/// Remove and return the memory usage a shim measured for its own process.
///
/// Polling from outside can miss short runs entirely, so this is combined with
/// the sampled value.
pub fn take_reported_rss_kb(output: &mut Value) -> Option<u64> {
    output.as_object_mut()?.remove("rssKb")?.as_u64()
}

/// Fail a run that reported success but then crashed, such as in a timer.
pub fn fail_if_crashed(output: &mut Value, status: ExitStatus) {
    if output["ok"] == true && !status.success() {
        output["ok"] = json!(false);
        output["error"] = json!({
            "type": "action",
            "message": format!("Action crashed after returning its result ({status}). See its logs"),
            "stack": null
        });
    }
}

/// Describe why the action itself failed, or `None` if it succeeded.
pub fn action_failure(output: &Value) -> Option<String> {
    if output["ok"].as_bool() == Some(true) {
        return None;
    }
    Some(match output["error"]["message"].as_str() {
        Some(message) => format!("Action returned ok=false: {message}"),
        None => "Action returned ok=false".to_string(),
    })
}

/// Node.js shim (ESM-compatible).
///
/// Usage (internal):
/// node hs_node_runner.mjs <actionFile> <event.json> <result.json>
///
/// Expected action shape:
/// exports.main = async (event, callback) => { ... }
pub fn node_shim() -> &'static str {
    r#"
import fs from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { format } from "node:util";

// Use one stream for everything the action writes, so that it stays in order
const writeLog = process.stderr.write.bind(process.stderr);
process.stdout.write = writeLog;

// Arguments passed by the Rust runner
const [, , actionFile, eventPath, resultArg] = process.argv;
if (!resultArg) {
  throw new Error("Usage: node hs_node_runner.mjs <actionFile> <event.json> <result.json>");
}

// Prepared before the action can change the current folder or replace `fs`
// functions. Synchronous, so that it also works while the process is exiting.
const resultPath = path.resolve(resultArg);
const { writeFileSync } = fs;
const writeResult = (json) => writeFileSync(resultPath, json);

let finished = false;

function fatal(message, error = null) {
  finished = true;
  if (error) message += ": " + (error.message || error);
  writeResult(JSON.stringify({
    ok: false,
    language: "node",
    callback: null,
    outputFields: null,
    error: {
      type: "runtime",
      message,
      stack: error?.stack || null
    }
  }));
  process.exit(1);
}

let event;
try {
  event = JSON.parse(fs.readFileSync(eventPath, "utf8"));
} catch (e) {
  fatal("Failed to read or parse event.json", e);
}

// Tag logs so the runner can tell the streams apart
const tagged = (tag) => (...args) => {
  const lines = format(...args).split("\n").map((line) => tag + " " + line);
  process.stderr.write(lines.join("\n") + "\n");
};

console.log = console.info = console.debug = tagged("__HSE_LOG__");
console.error = console.warn = tagged("__HSE_ERR__");

let callbackPayload = null;
let actionResult = null;

function finish(ok, error = null) {
  if (finished) return;

  let result;
  try {
    result = JSON.stringify({
      ok,
      language: "node",
      callback: callbackPayload,
      outputFields: actionResult?.outputFields || null,
      error,
      rssKb: Math.round(process.memoryUsage().rss / 1024)
    });
  } catch (e) {
    // Circular objects, BigInt and similar
    callbackPayload = actionResult = null;
    return finish(false, actionError(new Error("Output is not valid JSON: " + e.message)));
  }

  finished = true;
  writeResult(result);
}

const actionError = (e) => ({
  type: "action",
  message: e?.message || String(e),
  stack: e?.stack || null
});

let calledBack;
const calledBackPromise = new Promise((resolve) => { calledBack = resolve; });
const callback = (payload) => { callbackPayload = payload; calledBack(); };

// Errors thrown after main() returned, such as in a promise it did not await
process.on("uncaughtException", (e) => {
  console.error(e);
  finish(false, actionError(e));
  // Exit once the logs are flushed. The exit code fails a run that had
  // already reported success.
  writeLog("", () => process.exit(1));
});

// Unlike process.exit(), running out of work fires "beforeExit" first
let ranOutOfWork = false;
process.once("beforeExit", () => { ranOutOfWork = true; });

// Node is exiting without a result
process.on("exit", () => {
  if (finished) return;
  finished = true;
  const message = ranOutOfWork
    ? "main() never finished: it is waiting for a promise that never resolves"
    : "Action called process.exit()";
  writeResult(JSON.stringify({
    ok: false,
    language: "node",
    callback: callbackPayload,
    outputFields: null,
    error: { type: "action", message, stack: null }
  }));
});

// Normalize path, then convert to file:// URL (Windows-safe)
const resolvedPath = path.resolve(actionFile);
const actionUrl = pathToFileURL(resolvedPath).href;

// IMPORTANT:
// - Do NOT fall back to `require()` here.
// - If the file has a syntax error, `import()` will throw a SyntaxError,
//   which is exactly what you want to see.
// - Falling back to require on Windows can introduce the EISDIR 'C:' issue
//   when paths include \\?\ prefixes.
let mod;
try {
  mod = await import(actionUrl);
} catch (e) {
  fatal("Failed to load action file", e);
}

// HubSpot expects `main` to be exported
const fn = mod?.main || mod?.default?.main;
if (typeof fn !== "function") {
  fatal("Action file must export main(event, callback)");
}

try {
  actionResult = await fn(event, callback);

  // Callback-style actions may still be working after main() returns. Wait for
  // the callback, or until nothing is left that could call it. The return value
  // may be unrelated, as in `(event, cb) => setTimeout(...)`.
  if (!actionResult?.outputFields && callbackPayload === null) {
    const idle = new Promise((resolve) => process.once("beforeExit", resolve));
    await Promise.race([calledBackPromise, idle]);
  }

  finish(true);
} catch (e) {
  finish(false, actionError(e));
}
"#
}

/// Python shim.
///
/// Usage (internal):
/// python hs_python_runner.py <actionFile.py> <event.json> <result.json>
///
/// Expected action shape:
/// def main(event): ...
pub fn python_shim() -> &'static str {
    r#"# hs_python_runner.py
#
# Runtime shim for executing HubSpot Custom Code Actions (Python).
#
# Contract:
# - User code may print/log freely: STDOUT and STDERR are both logs
# - The result file receives EXACTLY ONE JSON object at the end

import importlib.util
import json
import os
import sys
import traceback

MODULE_NAME = "hs_action_module"
SHIM_PID = os.getpid()
# Tells worker processes which action to import. They can't rely on sys.argv,
# which the action may change.
ACTION_PATH_FILE = os.path.join(os.path.dirname(os.path.abspath(__file__)), "action_path")


def write_result(text):
    # A process that the action forked can also get here
    if os.getpid() == SHIM_PID:
        with open(result_path, "w", encoding="utf-8") as f:
            f.write(text)


def fatal(message, stack=None):
    write_result(
        json.dumps(
            {
                "ok": False,
                "language": "python",
                "result": None,
                "outputFields": None,
                "error": {
                    "type": "runtime",
                    "message": message,
                    "stack": stack,
                },
            }
        )
    )
    sys.exit(1)


def import_python_file(file_path: str):
    spec = importlib.util.spec_from_file_location(MODULE_NAME, file_path)
    if spec is None or spec.loader is None:
        raise RuntimeError(f"Unable to import file: {file_path}")

    module = importlib.util.module_from_spec(spec)
    # As a normal import does. Dataclasses and pickle look the module up here.
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


class ActionFinder:
    """Lets a worker process import the action, once it receives something from it."""

    @staticmethod
    def find_spec(name, path=None, target=None):
        if name != MODULE_NAME:
            return None
        with open(ACTION_PATH_FILE, "rb") as f:
            return importlib.util.spec_from_file_location(name, os.fsdecode(f.read()))


def set_up_logs():
    # Show each line right away, and keep non-ASCII logs intact on Windows
    for stream in (sys.stdout, sys.stderr):
        stream.reconfigure(encoding="utf-8", errors="backslashreplace", line_buffering=True)

    # Use one stream for everything the action writes, so that it stays in order
    sys.stdout = sys.stderr


def rss_kb():
    try:
        import resource
    except ImportError:  # Windows
        return None
    peak = resource.getrusage(resource.RUSAGE_SELF).ru_maxrss
    return peak // 1024 if sys.platform == "darwin" else peak


def main():
    global result_path

    if len(sys.argv) < 4:
        sys.exit("Usage: python hs_python_runner.py <actionFile.py> <event.json> <result.json>")

    action_file = sys.argv[1]
    event_path = sys.argv[2]
    # Resolved before the action can change the current folder
    result_path = os.path.abspath(sys.argv[3])

    set_up_logs()

    with open(ACTION_PATH_FILE, "wb") as f:
        f.write(os.fsencode(os.path.abspath(action_file)))

    # Load event
    try:
        with open(event_path, "r", encoding="utf-8") as f:
            event = json.load(f)
    except Exception:
        fatal("Failed to read or parse event.json", traceback.format_exc())

    # Import action module
    try:
        module = import_python_file(action_file)
    except (Exception, SystemExit) as e:
        reason = "it called sys.exit()" if isinstance(e, SystemExit) else e
        fatal(f"Failed to load action file: {reason}", traceback.format_exc())

    if not hasattr(module, "main") or not callable(module.main):
        fatal("Action file must define: def main(event)")

    ok = True
    result = None
    output_fields = None
    error = None

    try:
        result = module.main(event)
    except SystemExit:
        ok = False
        error = {"type": "action", "message": "Action called sys.exit()", "stack": None}
    except Exception as e:
        ok = False
        error = {
            "type": "action",
            "message": str(e),
            "stack": traceback.format_exc(),
        }

    # Extract outputFields from result if present
    if isinstance(result, dict):
        output_fields = result.get("outputFields")

    # NaN and infinity are not valid JSON, but Python allows them by default
    try:
        text = json.dumps(
            {
                "ok": ok,
                "language": "python",
                "result": result,
                "outputFields": output_fields,
                "error": error,
                "rssKb": rss_kb(),
            },
            allow_nan=False,
        )
    except (TypeError, ValueError) as e:
        fatal(f"Output is not valid JSON: {e}", traceback.format_exc())
    write_result(text)


if __name__ == "__main__":
    main()
elif __name__ == "__mp_main__":
    # A worker that multiprocessing started in a new interpreter
    set_up_logs()
    sys.meta_path.append(ActionFinder)

"#
}
