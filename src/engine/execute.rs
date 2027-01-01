use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::io::{self, ErrorKind};
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant, SystemTime};
use tempfile::tempdir;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, BufReader};
use tokio::process::Command as TokioCommand;

use crate::config::Config;
use crate::engine::events::{ExecutionEvent, ExecutionEventKind};
use crate::engine::sink::EventSink;
use crate::engine::ExecutionResult;
use crate::execution_id::ExecutionId;
use crate::metrics::{InvocationMetrics, MemoryTracker};
use crate::process::ActionProcess;
use crate::shim::{
    action_failure, fail_if_crashed, node_shim, python_shim, strip_log_prefix,
    take_reported_rss_kb, ERR_PREFIX,
};
use crate::util::canonical_path;

/* ============================================================
   Public entrypoint
============================================================ */

pub async fn execute_action(
    cfg: Config,
    execution_id: ExecutionId,
    sink: &mut dyn EventSink,
) -> Result<ExecutionResult> {
    sink.emit(event(
        execution_id.clone(),
        ExecutionEventKind::ExecutionStarted,
    ));

    let action = cfg
        .action
        .as_ref()
        .context("Missing action configuration")?;

    let action_file =
        canonical_path(Path::new(&action.entry)).context("Unable to resolve action entry")?;

    let mut runs: u64 = 0;
    let mut failures: Vec<String> = Vec::new();
    let mut max_duration_ms: Option<u128> = None;
    let mut max_memory_kb: Option<u64> = None;
    let mut output_fields: Option<serde_json::Map<String, Value>> = None;

    for fixture in &cfg.fixtures {
        let event: Value = serde_json::from_str(
            &std::fs::read_to_string(fixture)
                .with_context(|| format!("Failed to read fixture: {}", fixture))?,
        )
        .with_context(|| format!("Fixture is not valid JSON: {}", fixture))?;

        let repeat = cfg.repeat.max(1);

        for _ in 0..repeat {
            runs += 1;

            let (output, metrics) =
                invoke_once(&cfg, &execution_id, &action_file, &event, sink).await?;

            // Actions report through a return value or through callback()
            let fields = output["outputFields"]
                .as_object()
                .or_else(|| output["callback"]["outputFields"].as_object());
            if let Some(fields) = fields {
                output_fields = Some(fields.clone());
            }

            max_duration_ms = Some(
                max_duration_ms
                    .map(|d| d.max(metrics.duration_ms))
                    .unwrap_or(metrics.duration_ms),
            );

            if let Some(mem) = metrics.max_rss_kb {
                max_memory_kb = Some(max_memory_kb.map(|m| m.max(mem)).unwrap_or(mem));
            }

            failures.extend(action_failure(&output));
        }
    }

    sink.emit(event(
        execution_id.clone(),
        ExecutionEventKind::ExecutionFinished,
    ));

    Ok(ExecutionResult {
        ok: failures.is_empty(),
        runs,
        failures,
        max_duration_ms,
        max_memory_kb,
        snapshots_ok: true,
        output_fields,
    })
}

/* ============================================================
   Single invocation (NO tokio::spawn)
============================================================ */

async fn invoke_once(
    cfg: &Config,
    execution_id: &ExecutionId,
    action_file: &Path,
    event: &Value,
    sink: &mut dyn EventSink,
) -> Result<(Value, InvocationMetrics)> {
    // Declared before the process, so that it is removed after the process stops
    let tmp = tempdir().context("Failed to create temp dir")?;

    let start = Instant::now();
    let mut process = spawn_action(cfg, action_file, event, tmp.path(), |command| {
        // There is nobody to type input. Reading from the server's terminal
        // would pause the action, because it runs in its own process group.
        ActionProcess::spawn(command.stdin(Stdio::null()))
    })?;

    let pid = process.id().context("Failed to get child PID")?;
    let mem = MemoryTracker::start(pid, Duration::from_millis(20));

    let mut stdout = process.take_stdout().context("Failed to capture stdout")?;
    let stderr = process.take_stderr().context("Failed to capture stderr")?;

    // Drain both streams fully: stdout can close while logs are still buffered.
    let mut result = Vec::new();
    tokio::try_join!(
        stdout.read_to_end(&mut result),
        for_each_line(stderr, |line| sink.emit(log_event(execution_id, line))),
    )
    .context("Failed to read the action's output")?;

    let status = process.wait().await?;
    let duration_ms = start.elapsed().as_millis();
    let max_rss_kb = mem.stop_and_take();

    let mut parsed: Value = serde_json::from_slice(&result)
        .with_context(|| format!("Action ended without a result ({status})"))?;
    let max_rss_kb = max_rss_kb.max(take_reported_rss_kb(&mut parsed));
    fail_if_crashed(&mut parsed, status);

    Ok((
        parsed,
        InvocationMetrics {
            duration_ms,
            max_rss_kb,
        },
    ))
}

/// Pass on each line as it arrives, replacing bytes that aren't valid UTF-8.
pub(crate) async fn for_each_line(
    stream: impl AsyncRead + Unpin,
    mut handle: impl FnMut(&str),
) -> io::Result<()> {
    let mut reader = BufReader::new(stream);
    let mut buf = Vec::new();

    while reader.read_until(b'\n', &mut buf).await? > 0 {
        handle(String::from_utf8_lossy(&buf).trim_end_matches(['\r', '\n']));
        buf.clear();
    }
    Ok(())
}

/// Start the shim for an action, with stdout and stderr captured.
///
/// `workdir` receives the event and shim files and must outlive the process.
/// `start` starts the finished command.
pub(crate) fn spawn_action<P>(
    cfg: &Config,
    action_file: &Path,
    event: &Value,
    workdir: &Path,
    start: impl Fn(&mut TokioCommand) -> io::Result<P>,
) -> Result<P> {
    let event_path = workdir.join("event.json");
    std::fs::write(&event_path, serde_json::to_vec_pretty(event)?)
        .context("Failed to write event.json")?;

    let ext = action_file
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_lowercase();

    let (runtime, shim_name, shim_code) = match ext.as_str() {
        "py" => (&cfg.runtime.python, "hs_python_runner.py", python_shim()),
        "js" | "mjs" | "cjs" => (&cfg.runtime.node, "hs_node_runner.mjs", node_shim()),
        _ => bail!("Unsupported action file extension: {}", ext),
    };

    let shim_path = workdir.join(shim_name);
    std::fs::write(&shim_path, shim_code).context("Failed to write runner shim")?;

    let spawn = |program: &str| {
        let mut command = TokioCommand::new(program);
        command
            .arg(&shim_path)
            .arg(action_file)
            .arg(&event_path)
            .envs(&cfg.env)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        start(&mut command)
    };

    let started = match spawn(runtime) {
        // Many Linux and macOS systems only provide `python3`
        Err(e) if e.kind() == ErrorKind::NotFound && runtime == "python" => spawn("python3"),
        other => other,
    };

    started.with_context(|| format!("Failed to start '{runtime}'. Is it installed and on PATH?"))
}

/* ============================================================
   Helpers
============================================================ */

fn event(id: ExecutionId, kind: ExecutionEventKind) -> ExecutionEvent {
    ExecutionEvent {
        execution_id: id,
        kind,
        timestamp: SystemTime::now(),
        message: None,
    }
}

/// Turn a line of action output into an event. Untagged lines count as stdout.
fn log_event(id: &ExecutionId, line: &str) -> ExecutionEvent {
    let kind = if line.starts_with(ERR_PREFIX) {
        ExecutionEventKind::Stderr
    } else {
        ExecutionEventKind::Stdout
    };

    ExecutionEvent {
        execution_id: id.clone(),
        kind,
        timestamp: SystemTime::now(),
        message: Some(strip_log_prefix(line).to_string()),
    }
}
