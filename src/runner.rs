// src/runner.rs

use crate::checks::{assert_json, check_budgets, BudgetsResolved};
use crate::cicd;
use crate::cli::{Cli, Command};
use crate::config::{Assertion, Budgets, Config, Mode, OutputMode};
use crate::engine;
use crate::engine::execute::spawn_action;
use crate::metrics::{InvocationMetrics, MemoryTracker};
use crate::promote;
use crate::shim::{action_failure, fail_if_crashed, strip_log_prefix, take_reported_rss_kb};
use crate::snapshot::{compare_snapshot, load_snapshot, snapshot_path, write_snapshot};
use crate::util::{canonical_path, ensure_dir, read_to_string, snapshot_key};

use anyhow::{bail, Context, Result};
use chrono::Utc;
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};
use tempfile::tempdir;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::ChildStderr;

#[derive(Debug)]
pub(crate) struct ExecSummary {
    pub ok: bool,
    pub failures: Vec<String>,
    pub runs: u64,
    pub max_duration_ms: Option<u128>,
    pub max_memory_kb: Option<u64>,
    pub snapshots_ok: bool,
}

#[derive(Debug, serde::Serialize)]
struct LastTestResult {
    ok: bool,
    snapshots_ok: bool,
    max_duration_ms: Option<u128>,
    max_memory_kb: Option<u64>,
    /// Hashes of the action sources that were tested, checked by `promote`.
    tested_sources: Vec<String>,
    run_at: String,
}

fn write_last_test_result(summary: &LastTestResult) -> Result<()> {
    let dir = Path::new(".hsemulator");
    ensure_dir(dir)?;

    let path = dir.join("last-test.json");
    let bytes = serde_json::to_vec_pretty(summary).context("Failed to serialize last-test.json")?;
    std::fs::write(&path, bytes).with_context(|| format!("Failed to write {:?}", path))?;

    Ok(())
}

/// Entry point from `main.rs`.
pub async fn run(cli: Cli) -> Result<()> {
    match cli.command {
        Command::Init { language } => init_scaffold(language),

        Command::Runtime { listen } => crate::runtime::serve(&listen).await,

        Command::Validate { config } => {
            let cfg = Config::load(&config)?;
            let result = engine::validate::validate_config(&cfg)?;

            if result.valid {
                println!("Config is valid");
                Ok(())
            } else {
                for err in result.errors {
                    eprintln!("✖ [{}] {}", err.code, err.message);
                }
                bail!("Validation failed");
            }
        }

        Command::Cicd { command } => cicd::handle(command),

        Command::Promote {
            target,
            force,
            config,
        } => promote::handle(target, force, config).await,

        Command::Test { config } => run_test_mode(config).await,

        Command::Run {
            config,
            action,
            fixture,
            assert,
            snapshot,
            watch,
            repeat,
            budget_time,
            budget_mem,
        } => {
            let load = || -> Result<Config> {
                let mut cfg = Config::load(&config)?;

                // CLI overrides
                if let (Some(path), Some(action)) = (&action, cfg.action.as_mut()) {
                    action.entry = path.to_string_lossy().to_string();
                }
                if !fixture.is_empty() {
                    cfg.fixtures = fixture
                        .iter()
                        .map(|p| p.to_string_lossy().to_string())
                        .collect();
                }
                cfg.snapshots.enabled |= snapshot;
                cfg.watch |= watch;
                if let Some(r) = repeat {
                    cfg.repeat = r;
                }
                if budget_time.is_some() || budget_mem.is_some() {
                    cfg.budgets = Some(resolve_budgets(
                        cfg.budgets.clone(),
                        budget_time,
                        budget_mem,
                    ));
                }
                Ok(cfg)
            };

            let cfg = load()?;
            if cfg.watch {
                return execute_with_watch(&config, cfg, load, assert).await;
            }

            if !execute_and_report(cfg, assert).await? {
                bail!("Run failed");
            }
            Ok(())
        }
    }
}

/// Execute once and list the failures, unless the output already shows them.
async fn execute_and_report(cfg: Config, assertion_file: Option<PathBuf>) -> Result<bool> {
    let already_shown =
        matches!(cfg.output.mode, OutputMode::Simple) && !matches!(cfg.mode, Mode::Ci);
    let summary = execute(cfg, assertion_file).await?;

    if !already_shown {
        for f in &summary.failures {
            eprintln!("✖ {}", f);
        }
    }
    Ok(summary.ok)
}

/* ---------------- test mode (CI-first) ---------------- */

async fn run_test_mode(config_arg: PathBuf) -> Result<()> {
    // Invalidate the previous result first, so an interrupted run cannot leave a
    // stale pass behind for `promote`.
    write_last_test_result(&LastTestResult {
        ok: false,
        snapshots_ok: false,
        max_duration_ms: None,
        max_memory_kb: None,
        tested_sources: Vec::new(),
        run_at: Utc::now().to_rfc3339(),
    })?;

    // If the user explicitly passed a non-default config path, just run that config.
    // If they left it as default `config.yaml`, discover all configs recursively.
    let mut any_fail = false;
    let mut results: Vec<Value> = Vec::new();

    let configs = if config_arg == Path::new("config.yaml") {
        discover_configs().unwrap_or_else(|e| {
            any_fail = true;
            results.push(config_error(&config_arg, &e));
            Vec::new()
        })
    } else {
        vec![config_arg]
    };

    let mut all_snapshots_ok = true;
    let mut max_duration_ms: Option<u128> = None;
    let mut max_memory_kb: Option<u64> = None;

    let mut tested_sources: Vec<String> = Vec::new();

    for cfg_path in configs {
        let (source_hash, summary) = match test_config(&cfg_path).await {
            Ok(tested) => tested,
            Err(e) => {
                any_fail = true;
                results.push(config_error(&cfg_path, &e));
                continue;
            }
        };
        tested_sources.push(source_hash);

        if !summary.ok {
            any_fail = true;
        }
        if !summary.snapshots_ok {
            all_snapshots_ok = false;
        }

        max_duration_ms = match (max_duration_ms, summary.max_duration_ms) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (None, Some(b)) => Some(b),
            (Some(a), None) => Some(a),
            (None, None) => None,
        };

        max_memory_kb = match (max_memory_kb, summary.max_memory_kb) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (None, Some(b)) => Some(b),
            (Some(a), None) => Some(a),
            (None, None) => None,
        };

        results.push(serde_json::json!({
            "config": cfg_path.to_string_lossy(),
            "ok": summary.ok,
            "snapshots_ok": summary.snapshots_ok,
            "max_duration_ms": summary.max_duration_ms,
            "max_memory_kb": summary.max_memory_kb,
            "runs": summary.runs,
            "failures": summary.failures,
        }));
    }

    // CI JSON emitter: always print one stable JSON blob in test mode.
    let out = serde_json::json!({
        "ok": !any_fail,
        "results": results
    });
    println!("{}", serde_json::to_string(&out)?);

    // Persist last test results for promotion gating.
    // Write this regardless of pass/fail so CI has an artifact for "why refused".
    let last = LastTestResult {
        ok: !any_fail,
        snapshots_ok: all_snapshots_ok,
        max_duration_ms,
        max_memory_kb,
        tested_sources,
        run_at: Utc::now().to_rfc3339(),
    };
    write_last_test_result(&last)?;

    if any_fail {
        bail!("One or more configs failed");
    }

    Ok(())
}

/// Test result for a config that could not be run.
fn config_error(path: &Path, error: &anyhow::Error) -> Value {
    serde_json::json!({
        "config": path.to_string_lossy(),
        "ok": false,
        "failures": [format!("{error:#}")],
    })
}

/// Test one config, returning the hash of the tested source with the result.
async fn test_config(path: &Path) -> Result<(String, ExecSummary)> {
    let mut cfg = Config::load(path)?;
    cfg.mode = Mode::Ci;
    cfg.snapshots.enabled = true;

    let action = cfg
        .action
        .as_ref()
        .context("Missing action configuration")?;
    let source = read_to_string(Path::new(&action.entry))?;

    Ok((promote::source_hash(&source), execute(cfg, None).await?))
}

/// Folders that never contain the user's own projects.
fn is_ignored_dir(entry: &walkdir::DirEntry) -> bool {
    let name = entry.file_name().to_string_lossy();
    entry.depth() > 0
        && entry.file_type().is_dir()
        && (name.starts_with('.') || name == "node_modules" || name == "target")
}

fn discover_configs() -> Result<Vec<PathBuf>> {
    // Requires dependency: walkdir = "2.5"
    let mut configs = Vec::new();

    let entries = walkdir::WalkDir::new(".")
        .into_iter()
        .filter_entry(|e| !is_ignored_dir(e));

    for entry in entries {
        let entry = entry?;
        if entry.file_name() == "config.yaml" {
            configs.push(entry.path().to_path_buf());
        }
    }

    if configs.is_empty() {
        bail!("No config.yaml files found");
    }

    // Stable ordering is nice in CI
    configs.sort();
    Ok(configs)
}

/* ---------------- watch mode ---------------- */

async fn execute_with_watch(
    config_path: &Path,
    first: Config,
    load: impl Fn() -> Result<Config>,
    assertion_file: Option<PathBuf>,
) -> Result<()> {
    let (tx, rx) = channel();

    let mut watcher: RecommendedWatcher =
        Watcher::new(tx, notify::Config::default()).context("Failed to initialise file watcher")?;

    let mut watched_dirs = BTreeSet::new();
    let mut files = BTreeSet::new();
    let mut next = Ok(first);

    loop {
        // Folders are watched rather than files, because many editors save by
        // replacing the file, which ends a watch on the file itself.
        if let Ok(cfg) = &next {
            files = watched_files(config_path, cfg, assertion_file.as_deref());
            for dir in files.iter().filter_map(|f| f.parent()) {
                if watched_dirs.insert(dir.to_path_buf()) {
                    watcher.watch(dir, RecursiveMode::NonRecursive)?;
                }
            }
        }

        clear_screen();

        let outcome = match next {
            Ok(cfg) => execute_and_report(cfg, assertion_file.clone()).await,
            Err(e) => Err(e),
        };
        match outcome {
            Ok(true) => eprintln!("OK"),
            Ok(false) => eprintln!("FAILED"),
            Err(e) => eprintln!("Error: {e:#}"),
        }

        // Block until a relevant file changes, then let the save settle
        loop {
            let event = rx.recv().context("File watcher stopped")?;
            if event.is_ok_and(|e| is_change_to(&e, &files)) {
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(100));
        while rx.try_recv().is_ok() {}

        // Reload so edits to config.yaml apply, and keep going if it is invalid
        next = load();
    }
}

fn watched_files(
    config_path: &Path,
    cfg: &Config,
    assertion_file: Option<&Path>,
) -> BTreeSet<PathBuf> {
    let action = cfg.action.as_ref().map(|a| Path::new(&a.entry));
    let assertions = assertion_file.or(cfg.assertions_file.as_deref().map(Path::new));

    [Some(config_path), action, assertions]
        .into_iter()
        .flatten()
        .chain(cfg.fixtures.iter().map(Path::new))
        .filter_map(watch_path)
        .collect()
}

/// Resolve a path to watch. The file itself may not exist yet, so that creating
/// it triggers a run.
fn watch_path(file: &Path) -> Option<PathBuf> {
    let dir = file.parent().filter(|dir| !dir.as_os_str().is_empty());
    let dir = canonical_path(dir.unwrap_or(Path::new("."))).ok()?;
    Some(dir.join(file.file_name()?))
}

fn is_change_to(event: &notify::Event, files: &BTreeSet<PathBuf>) -> bool {
    // Reading a file also produces events, so only react to actual changes
    let changed = event.kind.is_modify() || event.kind.is_create() || event.kind.is_remove();
    changed && event.paths.iter().any(|p| files.contains(p))
}

fn clear_screen() {
    print!("\x1b[2J\x1b[H");
    let _ = std::io::stdout().flush();
}

/* ---------------- core execution ---------------- */

pub(crate) async fn execute(cfg: Config, assertion_file: Option<PathBuf>) -> Result<ExecSummary> {
    let action = cfg
        .action
        .as_ref()
        .context("Missing action configuration")?;

    let action_file =
        canonical_path(Path::new(&action.entry)).context("Unable to resolve action entry")?;

    let assertions_override = if let Some(path) = assertion_file {
        Some(load_external_assertions(&path)?)
    } else if let Some(path) = cfg.assertions_file.as_ref() {
        Some(load_external_assertions(Path::new(path))?)
    } else {
        None
    };

    let runs = cfg.repeat.max(1) as u64;
    let total_runs = runs * cfg.fixtures.len() as u64;
    let write_file = matches!(cfg.output.mode, OutputMode::File);
    let emit_stdout = !matches!(cfg.mode, Mode::Ci) && !write_file;
    let use_color = should_use_color();
    let output_file = if write_file {
        Some(PathBuf::from(cfg.output.file.as_ref().context(
            "output.file must be set when output.mode = file",
        )?))
    } else {
        None
    };

    let mut file_outputs: Vec<Value> = Vec::new();
    let mut failures_all: Vec<String> = Vec::new();

    // Aggregates across all fixtures/runs for CICD gating
    let mut max_duration_ms: Option<u128> = None;
    let mut max_memory_kb: Option<u64> = None;
    let mut snapshots_ok = true;

    for fixture in &cfg.fixtures {
        let event: Value = serde_json::from_str(&read_to_string(Path::new(fixture))?)
            .with_context(|| format!("Fixture is not valid JSON: {}", fixture))?;

        let snap_key = snapshot_key(&action_file, fixture);

        // Snapshots stored in ./snapshots by default
        let snap_path = snapshot_path(Path::new("snapshots"), &snap_key);

        let mut baseline = if cfg.snapshots.enabled && snap_path.exists() {
            Some(load_snapshot(&snap_path)?)
        } else {
            None
        };

        for run_idx in 0..runs {
            let (output, metrics) = invoke_once(&cfg, &action_file, &event).await?;

            // Aggregate max duration/memory for CICD gating
            max_duration_ms = Some(
                max_duration_ms
                    .map(|d| d.max(metrics.duration_ms))
                    .unwrap_or(metrics.duration_ms),
            );

            if let Some(mem) = metrics.max_rss_kb {
                max_memory_kb = Some(max_memory_kb.map(|m| m.max(mem)).unwrap_or(mem));
            }

            let mut failures = Vec::new();

            failures.extend(action_failure(&output));

            // Assertions: CLI override wins, else config assertions
            let assertion_source = assertions_override.as_ref().unwrap_or(&cfg.assertions);

            if !assertion_source.is_empty() {
                if let Err(e) = assert_json(&output, assertion_source) {
                    failures.push(format!("Assertion failed: {}", e));
                }
            }

            // Budgets
            if let Some(b) = &cfg.budgets {
                if let Err(e) = check_budgets(
                    metrics.duration_ms,
                    metrics.max_rss_kb,
                    &BudgetsResolved {
                        duration_ms: b.duration_ms,
                        memory_kb: b.memory_mb.map(|mb| mb * 1024),
                    },
                ) {
                    failures.push(format!("Budget failed: {}", e));
                }
            }

            // Snapshots
            if cfg.snapshots.enabled {
                if baseline.is_none() {
                    // A failed run is not worth comparing against
                    if failures.is_empty() {
                        ensure_dir(Path::new("snapshots"))?;
                        write_snapshot(&snap_path, &output)?;
                        baseline = Some(output.clone());
                    }
                } else if let Some(b) = &baseline {
                    if let Err(e) = compare_snapshot(b, &output) {
                        snapshots_ok = false;
                        failures.push(format!(
                            "Snapshot mismatch ({}):\n{}",
                            snap_path.display(),
                            e
                        ));
                    }
                }
            }

            let render_ctx = RenderContext {
                action_file: &action_file,
                fixture,
                run_idx,
                runs,
                output: &output,
                metrics: &metrics,
                failures: &failures,
            };
            let envelope = build_output_envelope(&render_ctx);

            if emit_stdout {
                let rendered = render_output(&cfg.output.mode, &render_ctx, &envelope, use_color)?;
                println!("{}", rendered);
            }

            if write_file {
                file_outputs.push(envelope);
            }

            if !failures.is_empty() {
                // Include fixture context for diagnostics
                for f in failures {
                    failures_all.push(format!("[{}] {}", fixture, f));
                }

                // Fail fast in CI
                if matches!(cfg.mode, Mode::Ci) {
                    return Ok(ExecSummary {
                        ok: false,
                        failures: failures_all,
                        runs,
                        max_duration_ms,
                        max_memory_kb,
                        snapshots_ok,
                    });
                }
            }
        }
    }

    if let Some(path) = output_file {
        let payload = if total_runs > 1 {
            Value::Array(file_outputs)
        } else {
            file_outputs.into_iter().next().unwrap_or(Value::Null)
        };
        write_output_file(&path, &payload)?;
    }

    Ok(ExecSummary {
        ok: failures_all.is_empty(),
        failures: failures_all,
        runs,
        max_duration_ms,
        max_memory_kb,
        snapshots_ok,
    })
}

/* ---------------- invocation ---------------- */

async fn invoke_once(
    cfg: &Config,
    action_file: &Path,
    event: &Value,
) -> Result<(Value, InvocationMetrics)> {
    let tmp = tempdir().context("Failed to create temp dir")?;

    let start = Instant::now();
    let mut child = spawn_action(cfg, action_file, event, tmp.path())?;

    let stderr = child.stderr.take().context("Failed to capture stderr")?;
    let logs = tokio::spawn(forward_logs(stderr));

    let pid = child.id().context("Failed to get child PID")?;
    let mem = MemoryTracker::start(pid, Duration::from_millis(20));

    let output = child
        .wait_with_output()
        .await
        .context("Failed while waiting for action to complete")?;

    let duration_ms = start.elapsed().as_millis();
    let max_rss_kb = mem.stop_and_take();
    let _ = logs.await;

    let stdout = String::from_utf8(output.stdout).context("stdout not valid UTF-8")?;
    let mut parsed: Value = serde_json::from_str(stdout.trim())
        .with_context(|| format!("Action ended without a result ({})", output.status))?;
    let max_rss_kb = max_rss_kb.max(take_reported_rss_kb(&mut parsed));
    fail_if_crashed(&mut parsed, output.status);

    Ok((
        parsed,
        InvocationMetrics {
            duration_ms,
            max_rss_kb,
        },
    ))
}

/// Stream action logs to the terminal as they arrive, without internal tags.
async fn forward_logs(stderr: ChildStderr) {
    let mut reader = BufReader::new(stderr);
    let mut buf = Vec::new();

    while matches!(reader.read_until(b'\n', &mut buf).await, Ok(n) if n > 0) {
        let line = String::from_utf8_lossy(&buf);
        eprintln!("{}", strip_log_prefix(line.trim_end_matches(['\r', '\n'])));
        buf.clear();
    }
}

/* ---------------- utilities ---------------- */

fn load_external_assertions(path: &Path) -> Result<BTreeMap<String, Assertion>> {
    let raw = std::fs::read_to_string(path)
        .with_context(|| format!("Failed to read assertions file: {:?}", path))?;
    let map = serde_json::from_str(&raw).context("Failed to parse assertions JSON")?;
    Ok(map)
}

fn resolve_budgets(base: Option<Budgets>, dur: Option<u64>, mem: Option<u64>) -> Budgets {
    let mut b = base.unwrap_or(Budgets {
        duration_ms: None,
        memory_mb: None,
    });

    if let Some(d) = dur {
        b.duration_ms = Some(d);
    }
    if let Some(m) = mem {
        b.memory_mb = Some(m);
    }

    b
}

struct RenderContext<'a> {
    action_file: &'a Path,
    fixture: &'a str,
    run_idx: u64,
    runs: u64,
    output: &'a Value,
    metrics: &'a InvocationMetrics,
    failures: &'a [String],
}

fn build_output_envelope(ctx: &RenderContext<'_>) -> Value {
    let mut meta = serde_json::Map::new();
    meta.insert(
        "action".to_string(),
        Value::String(ctx.action_file.display().to_string()),
    );
    meta.insert(
        "fixture".to_string(),
        Value::String(ctx.fixture.to_string()),
    );
    if ctx.runs > 1 {
        meta.insert("run".to_string(), Value::Number((ctx.run_idx + 1).into()));
        meta.insert("runs".to_string(), Value::Number(ctx.runs.into()));
    }

    let duration_value = u64::try_from(ctx.metrics.duration_ms)
        .map(Value::from)
        .unwrap_or_else(|_| Value::String(ctx.metrics.duration_ms.to_string()));
    meta.insert("duration_ms".to_string(), duration_value);

    let mem_value = ctx
        .metrics
        .max_rss_kb
        .map(Value::from)
        .unwrap_or(Value::Null);
    meta.insert("max_rss_kb".to_string(), mem_value);

    let mut envelope = serde_json::Map::new();
    envelope.insert("ok".to_string(), Value::Bool(ctx.failures.is_empty()));
    envelope.insert("meta".to_string(), Value::Object(meta));
    envelope.insert("output".to_string(), ctx.output.clone());
    if !ctx.failures.is_empty() {
        let failures = ctx
            .failures
            .iter()
            .cloned()
            .map(Value::String)
            .collect::<Vec<_>>();
        envelope.insert("failures".to_string(), Value::Array(failures));
    }

    Value::Object(envelope)
}

fn select_simple_output(output: &Value) -> &Value {
    if output.get("ok").and_then(|v| v.as_bool()) == Some(false) {
        if let Some(err) = output.get("error") {
            if !err.is_null() {
                return err;
            }
        }
    }

    if let Some(callback) = output.get("callback") {
        if !callback.is_null() {
            return callback;
        }
    }

    if let Some(result) = output.get("result") {
        if !result.is_null() {
            return result;
        }
    }

    output
}

fn render_output(
    mode: &OutputMode,
    ctx: &RenderContext<'_>,
    envelope: &Value,
    use_color: bool,
) -> Result<String> {
    match mode {
        OutputMode::Stdout => {
            serde_json::to_string(envelope).context("Failed to format output as JSON")
        }
        OutputMode::Pretty => {
            serde_json::to_string_pretty(envelope).context("Failed to format output as pretty JSON")
        }
        OutputMode::Simple => format_simple_output(ctx, use_color),
        OutputMode::File => bail!("output.mode = file should be handled separately"),
    }
}

fn format_simple_output(ctx: &RenderContext<'_>, use_color: bool) -> Result<String> {
    let ok = ctx.failures.is_empty();
    let status = if ok { "OK" } else { "FAIL" };
    let status = paint(status, if ok { "32" } else { "31" }, use_color);

    let mut out = String::new();
    out.push_str(&format!("{} {}\n", status, ctx.action_file.display()));
    out.push_str(&format!("fixture: {}\n", ctx.fixture));
    if ctx.runs > 1 {
        out.push_str(&format!("run: {}/{}\n", ctx.run_idx + 1, ctx.runs));
    }

    let duration_ms = u64::try_from(ctx.metrics.duration_ms)
        .map(|v| v.to_string())
        .unwrap_or_else(|_| ctx.metrics.duration_ms.to_string());
    out.push_str(&format!("time: {}ms\n", duration_ms));

    let mem = ctx
        .metrics
        .max_rss_kb
        .map(|kb| format!("{:.1}MB", kb as f64 / 1024.0))
        .unwrap_or_else(|| "n/a".to_string());
    out.push_str(&format!("memory: {}\n", mem));

    if !ctx.failures.is_empty() {
        out.push_str("failures:\n");
        for failure in ctx.failures {
            out.push_str(&format!("- {}\n", failure));
        }
    }

    let simple = select_simple_output(ctx.output);
    if simple != &Value::Null {
        out.push_str("output:\n");
        let rendered =
            serde_json::to_string_pretty(simple).context("Failed to format simple output")?;
        out.push_str(&rendered);
        out.push('\n');
    }

    Ok(out.trim_end().to_string())
}

fn should_use_color() -> bool {
    if std::env::var_os("NO_COLOR").is_some() {
        return false;
    }
    std::io::stdout().is_terminal()
}

fn paint(text: &str, color: &str, use_color: bool) -> String {
    if use_color {
        format!("\x1b[{}m{}\x1b[0m", color, text)
    } else {
        text.to_string()
    }
}

fn write_output_file(path: &Path, payload: &Value) -> Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            ensure_dir(parent)?;
        }
    }

    let bytes = serde_json::to_vec_pretty(payload).context("Failed to serialize output JSON")?;

    std::fs::write(path, bytes)
        .with_context(|| format!("Failed to write output file {:?}", path))?;

    Ok(())
}

/* -------------------------------------------------
   init_scaffold + defaults (kept from your file)
-------------------------------------------------- */

fn init_scaffold(language: Option<String>) -> Result<()> {
    if !Path::new("config.yaml").exists() {
        std::fs::write("config.yaml", default_config_yaml(language.as_deref()))?;

        eprintln!("Created config.yaml");
    } else {
        eprintln!("config.yaml already exists (skipping)");
    }

    if !Path::new("fixtures").exists() {
        ensure_dir(Path::new("fixtures"))?;
    }
    if !Path::new("fixtures/event.json").exists() {
        std::fs::write("fixtures/event.json", default_fixture_json())?;
        eprintln!("Created fixtures/event.json");
    } else {
        eprintln!("fixtures/event.json already exists (skipping)");
    }

    if !Path::new("assertions.json").exists() {
        std::fs::write(
            "assertions.json",
            default_assertions_json(language.as_deref()),
        )?;
        eprintln!("Created assertions.json");
    } else {
        eprintln!("assertions.json already exists (skipping)");
    }

    if let Some(lang) = language {
        let lang = lang.to_lowercase();
        ensure_dir(Path::new("actions"))?;
        match lang.as_str() {
            "js" | "javascript" => {
                let p = Path::new("actions/action.js");
                if !p.exists() {
                    std::fs::write(p, default_action_js())?;
                    eprintln!("Created actions/action.js");
                }
            }
            "python" | "py" => {
                let p = Path::new("actions/action.py");
                if !p.exists() {
                    std::fs::write(p, default_action_py())?;
                    eprintln!("Created actions/action.py");
                }
            }
            _ => eprintln!("Unknown language {:?} (skipping action scaffold)", lang),
        }
    }

    Ok(())
}

fn is_python(language: Option<&str>) -> bool {
    language.is_some_and(|l| matches!(l.to_lowercase().as_str(), "python" | "py"))
}

fn default_assertions_json(language: Option<&str>) -> &'static str {
    // JS actions report through callback(), Python actions through their return value
    if is_python(language) {
        r#"{
  "outputFields.success": { "eq": true },
  "language": { "eq": "python" }
}
"#
    } else {
        r#"{
  "callback.outputFields.success": { "eq": true },
  "language": { "eq": "node" }
}
"#
    }
}

fn default_config_yaml(language: Option<&str>) -> String {
    let action = match language {
        None => {
            "\
# Choose a language, then uncomment:
# action:
#   type: js # js | python
#   entry: actions/action.js"
        }
        lang if is_python(lang) => {
            "\
action:
  type: python
  entry: actions/action.py"
        }
        _ => {
            "\
action:
  type: js
  entry: actions/action.js"
        }
    };

    format!(
        r#"version: 1

{action}

fixtures:
  - fixtures/event.json

# Uncomment once assertions.json describes your own action's output:
# assertions_file: assertions.json

# Passed to the action. Values here replace variables of the same name in your
# shell, so keep real tokens out of version control.
env:
  HUBSPOT_BASE_URL: "https://api.hubapi.com"
  # HUBSPOT_TOKEN: "pat-your-token-here"

runtime:
  node: node
  python: python

output:
  mode: simple # simple | pretty | stdout | file

snapshots:
  enabled: true
"#
    )
}

fn default_fixture_json() -> &'static str {
    r#"
{
  "object": {
    "objectType": "CONTACT",
    "objectId": 123456
  },
  "inputFields": {},
  "fields": {},
  "portalId": 12345678
}
"#
}

fn default_action_js() -> &'static str {
    r##"
exports.main = async (event, callback) => {
  try {
    console.log("Event:", JSON.stringify(event, null, 2));
    callback({ outputFields: { success: true } });
  } catch (err) {
    console.error(err);
    throw err;
  }
};
"##
}

fn default_action_py() -> &'static str {
    r#"
import json

def main(event):
    try:
        print("Event:", json.dumps(event, indent=2))
        return { "outputFields": { "success": True } }
    except Exception as e:
        print(e)
        raise
"#
}
