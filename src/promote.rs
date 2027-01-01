// src/promote.rs

use crate::config::Config;
use crate::util::{read_to_string, strip_byte_order_mark, BYTE_ORDER_MARK};

use crate::types::PromoteSelector;
use anyhow::{bail, Context, Result};
use reqwest::header::{HeaderMap, HeaderValue, AUTHORIZATION, CONTENT_TYPE};
use serde::Deserialize;
use serde_json::json;
use serde_json::Value as JsonValue;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const HUBSPOT_BASE_URL: &str = "https://api.hubapi.com";

/// Fields HubSpot returns with a workflow but says to leave out of an update.
///
/// An update removes any other field that is missing, so send back everything
/// else, including fields hsemulator doesn't know about.
///
/// <https://developers.hubspot.com/docs/api-reference/automation-automation-v4-v4/guide#update-a-workflow>
const FIELDS_LEFT_OUT_OF_UPDATES: [&str; 3] = ["createdAt", "updatedAt", "dataSources"];

/// How many trailing line breaks `has_code` tries.
const MAX_TRAILING_LINE_BREAKS: usize = 20;

/// Entry point for `hsemulate promote <target> [--force]`.
pub async fn handle(target: String, force: bool, config_path: PathBuf) -> Result<()> {
    // 1) Load cicd.yaml first
    let cicd = load_cicd_config(Path::new(".hsemulator/cicd.yaml"))
        .context("Failed to load .hsemulator/cicd.yaml")?;

    if cicd.version != 1 {
        bail!(
            "Unsupported cicd.yaml version: {} (expected 1)",
            cicd.version
        );
    }

    // 2) Resolve HUBSPOT_TOKEN (env preferred; yaml allowed)
    let token_from_env = std::env::var("HUBSPOT_TOKEN").ok();

    let token = match token_from_env {
        Some(v) => v,
        None => {
            let t = cicd
                .hubspot
                .as_ref()
                .and_then(|h| h.token.as_ref())
                .map(|s| s.to_string())
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "No HubSpot token available.\n\
                        \n\
                        Promotion requires a HubSpot private app token.\n\
                        Provide it using ONE of the following:\n\
                        • Environment variable (recommended):\n\
                            export HUBSPOT_TOKEN=pat-...\n\
                        • cicd.yaml (local only):\n\
                            hubspot:\n\
                                token: pat-...\n"
                    )
                })?;

            eprintln!(
                "WARNING: Using HubSpot token from cicd.yaml. This is insecure and should only be used locally."
            );
            t
        }
    };

    // 3) Load target
    let t = cicd.targets.get(&target).with_context(|| {
        let available = cicd.targets.keys().cloned().collect::<Vec<_>>().join(", ");
        format!(
            "Target '{}' not found in cicd.yaml.\n\
                Available targets: {}",
            target, available
        )
    })?;

    // In force mode, only selector + workflow ID are required (plus HUBSPOT_TOKEN).
    // In non-force mode, we also enforce last-test.json + safety constraints (if present).
    validate_target_minimum(t, force)?;

    // 4) Load local action code to promote (from config.yaml -> action.entry)
    let (action_code, language) = load_action_source(&config_path).with_context(|| {
        format!(
            "Failed to load action source via config at {:?}",
            config_path
        )
    })?;

    // 5) Build hash + inject marker comment
    let canonical_source = canonical_source(&action_code);
    let hash = source_hash(&action_code);
    let marker = language.hash_marker(&hash);
    let promoted_source = format!("{marker}\n{canonical_source}");

    // Unless forced, enforce the test gate from .hsemulator/last-test.json
    if !force {
        let last = load_last_test(Path::new(".hsemulator/last-test.json")).with_context(|| {
            "Promotion is test-gated.\n\
            Missing .hsemulator/last-test.json.\n\
            \n\
            Run:\n\
            hsemulate test\n\
            \n\
            Or bypass the test gate explicitly:\n\
            hsemulate promote <target> --force"
                .to_string()
        })?;

        enforce_last_test(&last, t, &hash)?;
    }

    // 6) Fetch workflow (revision-safe)
    let client = reqwest::Client::new();
    let headers = hubspot_headers(&token)?;

    let flow = hubspot_get_flow(&client, &headers, &t.workflow_id).await?;

    // 7) Locate target action deterministically
    let action_index = find_target_action_index(&flow, &t.selector)?;

    // Before the drift guard, so it also shows when the action is up to date
    let deployed_runtime = flow["actions"][action_index]["runtime"].as_str();
    if let Some((runtime, date)) = t
        .runtime
        .as_deref()
        .or(deployed_runtime)
        .and_then(|r| Some((r, retirement_date(r)?)))
    {
        eprintln!(
            "WARNING: HubSpot doesn't accept changes to {runtime} actions from {date}.\n\
            Select a newer version for the action in HubSpot, and delete `runtime` from cicd.yaml if it is set."
        );
    }

    // 8) Drift guard — without --force, only replace code that hsemulator promoted
    {
        let existing_source = get_action_source_code(&flow, action_index)?;
        if let Some(existing_hash) = extract_hash_marker(&existing_source) {
            if has_marker_line(&existing_source, &marker)
                && has_code(&existing_source, &hash)
                && !runtime_changes(&flow, action_index, t.runtime.as_deref())
            {
                eprintln!(
                    "Action already up to date (hash {}). No changes required.",
                    hash
                );
                return Ok(());
            }

            if edited_in_hubspot(&existing_source, &existing_hash, &hash) {
                if !force {
                    bail!(
                        "Refusing to overwrite action.\n\
                        \n\
                        Reason: The action was edited in HubSpot since hsemulator last promoted it.\n\
                        Nothing was changed.\n\
                        \n\
                        To keep the edit, copy the code from HubSpot into your local file,\n\
                        then test and promote again.\n\
                        \n\
                        To overwrite the edit, re-run with:\n\
                        hsemulate promote <target> --force"
                    );
                }
                eprintln!(
                    "WARNING: The action was edited in HubSpot since the last promotion. Overwriting the edit due to --force."
                );
            }

            eprintln!("Updating action: {} → {}", existing_hash, hash);
        } else {
            // No marker = unknown origin
            if !force {
                bail!(
                    "Refusing to overwrite action.\n\
                    \n\
                    Reason: The target CUSTOM_CODE action does not appear to be managed by hsemulator\n\
                    (missing hsemulator-sha marker).\n\
                    \n\
                    This usually means the action was:\n\
                    • Created manually in HubSpot, or\n\
                    • Managed by another tool or user\n\
                    \n\
                    To take ownership anyway, re-run with:\n\
                    hsemulate promote <target> --force"
                );
            }
            eprintln!("WARNING: Overwriting action with no hash marker due to --force.");
        }
    }

    // 9) Apply mutation (sourceCode [+ runtime if specified]) and PUT with revision guard
    let dry_run = t.deploy.as_ref().and_then(|d| d.dry_run).unwrap_or(false);

    let runtime_to_set = t.runtime.clone(); // optional (force mode does not require runtime)

    let updated_flow = build_updated_flow_payload(
        &flow,
        action_index,
        &promoted_source,
        runtime_to_set.as_deref(),
    )?;

    if dry_run {
        eprintln!(
            "Dry-run enabled (cicd.yaml deploy.dry_run: true). No changes will be sent to HubSpot."
        );
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "ok": true,
                "dry_run": true,
                "target": target,
                "workflow_id": t.workflow_id,
                "selector": {
                    "type": t.selector.selector_type,
                    "value": t.selector.value,
                },
                "new_hash": hash,
                "action_index": action_index,
            }))?
        );
        return Ok(());
    }

    let put_result = hubspot_put_flow(&client, &headers, &t.workflow_id, &updated_flow).await?;

    // 10) Output success summary (machine readable)
    println!(
        "{}",
        serde_json::to_string_pretty(&serde_json::json!({
            "ok": true,
            "target": target,
            "workflow_id": t.workflow_id,
            "new_hash": hash,
            "revision_id_before": flow.get("revisionId").cloned().unwrap_or(JsonValue::Null),
            "revision_id_after": put_result.get("revisionId").cloned().unwrap_or(JsonValue::Null),
        }))?
    );

    Ok(())
}

/* ---------------- config models ---------------- */

#[derive(Debug, Deserialize)]
struct CicdConfig {
    version: u32,
    targets: BTreeMap<String, CicdTarget>,

    #[serde(default)]
    hubspot: Option<CicdHubSpot>,
}

#[derive(Debug, Deserialize)]
struct CicdTarget {
    // Optional in schema but required for promotion always (both modes).
    workflow_id: String,

    selector: CicdSelector,

    // Optional: in force mode user said "nothing else required"
    runtime: Option<String>,

    safety: Option<CicdSafety>,
    deploy: Option<CicdDeploy>,

    #[allow(dead_code)]
    portal: Option<String>,
}

#[derive(Debug, Deserialize)]
struct CicdSelector {
    #[serde(rename = "type")]
    selector_type: String,
    value: String,
    require_unique: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct CicdSafety {
    require_clean_tests: Option<bool>,
    require_snapshot_match: Option<bool>,
    max_duration_ms: Option<u64>,
    max_memory_mb: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct CicdDeploy {
    #[allow(dead_code)]
    mode: Option<String>,

    dry_run: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct LastTestResult {
    ok: bool,
    snapshots_ok: bool,
    max_duration_ms: Option<u128>,
    max_memory_kb: Option<u64>,
    /// Missing in files written by 0.4.1 and earlier, which counts as untested.
    #[serde(default)]
    tested_sources: Vec<String>,
    run_at: String,
}

#[derive(Debug, Deserialize)]
struct CicdHubSpot {
    token: Option<String>,
}

/* ---------------- file loading ---------------- */

fn load_cicd_config(path: &Path) -> Result<CicdConfig> {
    let raw = read_to_string(path)?;
    let cfg: CicdConfig = serde_yaml::from_str(&raw).context("Failed to parse cicd.yaml")?;
    Ok(cfg)
}

fn load_last_test(path: &Path) -> Result<LastTestResult> {
    let raw = std::fs::read_to_string(path)
        .with_context(|| format!("Failed to read last test result at {:?}", path))?;
    let parsed: LastTestResult =
        serde_json::from_str(&raw).context("Failed to parse last-test.json")?;
    Ok(parsed)
}

/// Loads action source via config.yaml's `action.entry`.
fn load_action_source(config_path: &Path) -> Result<(String, SourceLanguage)> {
    let cfg = Config::load(config_path)?;
    let action = cfg.action.as_ref().expect("config validated");
    let entry = PathBuf::from(&action.entry);
    let code = read_to_string(&entry)
        .with_context(|| format!("Failed to read action.entry at {:?}", entry))?;
    Ok((code, SourceLanguage::from_path(&entry)))
}

/* ---------------- validation ---------------- */

fn validate_target_minimum(t: &CicdTarget, force: bool) -> Result<()> {
    if t.workflow_id.trim().is_empty() {
        bail!("cicd.yaml target.workflow_id must be set");
    }

    // Selector requirements (always required)
    if t.selector.selector_type.trim().is_empty() || t.selector.value.trim().is_empty() {
        bail!("cicd.yaml target.selector.type and target.selector.value must be set");
    }
    if t.selector.selector_type != "secret" {
        bail!(
            "Unsupported selector type '{}'. Only 'secret' is supported currently.",
            t.selector.selector_type
        );
    }

    // In non-force mode, require safety gates to be consistent if set
    if !force {
        if let Some(s) = &t.safety {
            if let Some(true) = s.require_clean_tests {
                // enforced by last-test.json ok
            }
            if let Some(true) = s.require_snapshot_match {
                // enforced by last-test.json snapshots_ok
            }
        }
    }

    Ok(())
}

fn enforce_last_test(last: &LastTestResult, t: &CicdTarget, hash: &str) -> Result<()> {
    let safety = t.safety.as_ref();

    // Defaults: if safety is absent, we still require passing tests + snapshots for promotion.
    // This keeps the feature "test-gated" by default.
    let require_clean = safety.and_then(|s| s.require_clean_tests).unwrap_or(true);

    let require_snapshots = safety
        .and_then(|s| s.require_snapshot_match)
        .unwrap_or(true);

    if require_clean && !last.ok {
        bail!(
            "Promotion blocked by safety gate.\n\
 \n\
 Last test run FAILED.\n\
 Run time: {}\n\
 \n\
 Fix the failing tests and re-run:\n\
   hsemulate test\n\
 \n\
 Or bypass safety checks explicitly:\n\
   hsemulate promote <target> --force",
            last.run_at
        );
    }

    if require_clean && !last.tested_sources.iter().any(|tested| tested == hash) {
        bail!(
            "Refusing to promote: this version of the action has not been tested.\n\
             \n\
             Run `hsemulate test` again, with the same --config if you use one.\n\
             Only the most recent test run counts."
        );
    }

    if require_snapshots && !last.snapshots_ok {
        bail!(
            "Refusing to promote: snapshot mismatches detected (last-test.json snapshots_ok=false, run_at={})",
            last.run_at
        );
    }

    if let Some(max_ms) = safety.and_then(|s| s.max_duration_ms) {
        if let Some(actual) = last.max_duration_ms {
            if actual > (max_ms as u128) {
                bail!(
                    "Refusing to promote: duration {}ms exceeds safety max_duration_ms {}ms",
                    actual,
                    max_ms
                );
            }
        }
    }

    if let Some(max_mb) = safety.and_then(|s| s.max_memory_mb) {
        if let Some(actual_kb) = last.max_memory_kb {
            let max_kb = max_mb * 1024;
            if actual_kb > max_kb {
                bail!(
                    "Refusing to promote: memory {}MB exceeds safety max_memory_mb {}MB",
                    actual_kb / 1024,
                    max_mb
                );
            }
        }
    }

    Ok(())
}

/* ---------------- HubSpot HTTP ---------------- */

fn hubspot_flow_url(workflow_id: &str) -> String {
    // Lets the end-to-end tests stand in for HubSpot. Not in release builds.
    #[cfg(debug_assertions)]
    if let Ok(base_url) = std::env::var("HSEMULATE_TEST_HUBSPOT_URL") {
        return format!("{base_url}/automation/v4/flows/{workflow_id}");
    }

    format!("{HUBSPOT_BASE_URL}/automation/v4/flows/{workflow_id}")
}

fn hubspot_headers(token: &str) -> Result<HeaderMap> {
    let mut headers = HeaderMap::new();

    let auth_val = format!("Bearer {}", token);
    headers.insert(
        AUTHORIZATION,
        HeaderValue::from_str(&auth_val)
            .context("Invalid HUBSPOT_TOKEN for Authorization header")?,
    );
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    Ok(headers)
}

async fn hubspot_get_flow(
    client: &reqwest::Client,
    headers: &HeaderMap,
    workflow_id: &str,
) -> Result<JsonValue> {
    let url = hubspot_flow_url(workflow_id);
    let resp = client
        .get(url)
        .headers(headers.clone())
        .timeout(std::time::Duration::from_secs(30))
        .send()
        .await
        .context("Failed to call HubSpot GET flow")?;

    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();

    if !status.is_success() {
        bail!("HubSpot GET flow failed: {} {}", status, text);
    }

    let flow: JsonValue =
        serde_json::from_str(&text).context("HubSpot GET flow returned invalid JSON")?;
    Ok(flow)
}

async fn hubspot_put_flow(
    client: &reqwest::Client,
    headers: &HeaderMap,
    workflow_id: &str,
    payload: &JsonValue,
) -> Result<JsonValue> {
    let url = hubspot_flow_url(workflow_id);
    let resp = client
        .put(url)
        .headers(headers.clone())
        .json(payload)
        .timeout(std::time::Duration::from_secs(60))
        .send()
        .await
        .context("Failed to call HubSpot PUT flow")?;

    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();

    if !status.is_success() {
        bail!("HubSpot PUT flow failed: {} {}", status, text);
    }

    let out: JsonValue =
        serde_json::from_str(&text).context("HubSpot PUT flow returned invalid JSON")?;
    Ok(out)
}

/* ---------------- action selection ---------------- */

fn find_target_action_index(flow: &JsonValue, selector: &CicdSelector) -> Result<usize> {
    let actions = flow
        .get("actions")
        .and_then(|v| v.as_array())
        .ok_or_else(|| anyhow::anyhow!("Workflow JSON missing 'actions' array"))?;

    let mut matches: Vec<usize> = Vec::new();
    for (idx, a) in actions.iter().enumerate() {
        let typ_ok = a.get("type").and_then(|v| v.as_str()) == Some("CUSTOM_CODE");
        if !typ_ok {
            continue;
        }

        let empty: Vec<JsonValue> = Vec::new();

        let secret_names = a
            .get("secretNames")
            .and_then(|v| v.as_array())
            .unwrap_or(&empty)
            .iter()
            .filter_map(|v| v.as_str())
            .collect::<Vec<_>>();

        if secret_names.contains(&selector.value.as_str()) {
            matches.push(idx);
        }
    }

    if matches.is_empty() {
        bail!(
            "No CUSTOM_CODE action found with secretNames containing '{}'",
            selector.value
        );
    }

    let require_unique = selector.require_unique.unwrap_or(true);
    if require_unique && matches.len() != 1 {
        bail!(
            "Selector '{}' matched {} actions (require_unique=true). Refusing to proceed.",
            selector.value,
            matches.len()
        );
    }

    // If require_unique=false, we still refuse for now (safety-first).
    if matches.len() != 1 {
        bail!(
            "Selector '{}' matched {} actions. Refusing to proceed (must be exactly 1).",
            selector.value,
            matches.len()
        );
    }

    Ok(matches[0])
}

/// Whether promoting would switch the deployed action to another runtime.
fn runtime_changes(flow: &JsonValue, action_index: usize, wanted: Option<&str>) -> bool {
    let deployed = flow["actions"][action_index]["runtime"].as_str();
    matches!((deployed, wanted), (Some(d), Some(w)) if d != w)
}

/// When HubSpot stops accepting changes to actions on this runtime, if announced.
///
/// <https://developers.hubspot.com/docs/api-reference/latest/automation/workflow-actions/custom-code-actions>
fn retirement_date(runtime: &str) -> Option<&'static str> {
    let runtime = runtime.to_ascii_uppercase();
    if runtime == "PYTHON39" {
        return Some("5 January 2027");
    }
    let node: u32 = runtime
        .strip_prefix("NODE")?
        .trim_end_matches('X')
        .parse()
        .ok()?;
    (node <= 20).then_some("17 November 2026")
}

fn get_action_source_code(flow: &JsonValue, action_index: usize) -> Result<String> {
    let actions = flow
        .get("actions")
        .and_then(|v| v.as_array())
        .ok_or_else(|| anyhow::anyhow!("Workflow JSON missing 'actions' array"))?;

    let a = actions
        .get(action_index)
        .ok_or_else(|| anyhow::anyhow!("Action index {} out of bounds", action_index))?;

    let source = a
        .get("sourceCode")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("Target action missing 'sourceCode'"))?;

    Ok(source.to_string())
}

/* ---------------- payload build ---------------- */

fn build_updated_flow_payload(
    flow: &JsonValue,
    action_index: usize,
    new_source: &str,
    runtime_override: Option<&str>,
) -> Result<JsonValue> {
    let mut payload = flow.clone();
    let fields = payload
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("Workflow JSON is not an object"))?;

    for key in ["revisionId", "type", "isEnabled"] {
        if !fields.contains_key(key) {
            bail!("Workflow JSON missing required field '{}'", key);
        }
    }
    for key in FIELDS_LEFT_OUT_OF_UPDATES {
        fields.remove(key);
    }

    let action = fields
        .get_mut("actions")
        .and_then(|v| v.as_array_mut())
        .ok_or_else(|| anyhow::anyhow!("Workflow JSON missing 'actions' array"))?
        .get_mut(action_index)
        .ok_or_else(|| anyhow::anyhow!("Action index {} out of bounds", action_index))?
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("Target action is not an object"))?;

    action.insert("sourceCode".to_string(), json!(new_source));
    // Only set runtime if specified (optional in force mode)
    if let Some(runtime) = runtime_override {
        action.insert("runtime".to_string(), json!(runtime));
    }

    Ok(payload)
}

/* ---------------- hashing marker ---------------- */

/// The code to promote: without a marker from an earlier promotion, and without
/// a byte order mark, which Python only accepts at the very start of a file.
///
/// Code copied from HubSpot can have one after the marker, because 0.4.2 and
/// earlier promoted it.
fn canonical_source(source: &str) -> String {
    let code = strip_hash_marker(strip_byte_order_mark(source));
    strip_byte_order_mark(&code).to_owned()
}

/// Hash of the code to promote.
pub(crate) fn source_hash(source: &str) -> String {
    sha256_hex(canonical_source(source).as_bytes())
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let out = hasher.finalize();
    hex::encode(out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SourceLanguage {
    JavaScript,
    Python,
}

impl SourceLanguage {
    fn from_path(path: &Path) -> Self {
        match path.extension().and_then(|e| e.to_str()) {
            Some(ext) if ext.eq_ignore_ascii_case("py") => Self::Python,
            _ => Self::JavaScript,
        }
    }

    /// Parse a HubSpot runtime name such as `NODE20X` or `PYTHON39`.
    fn from_runtime(runtime: &str) -> Option<Self> {
        let runtime = runtime.to_ascii_lowercase();
        if runtime.starts_with("python") {
            Some(Self::Python)
        } else if runtime.starts_with("node") {
            Some(Self::JavaScript)
        } else {
            None
        }
    }

    /// Last resort when no runtime is known. `import` is deliberately not a
    /// signal because it is valid in both languages.
    fn guess(source: &str) -> Self {
        if source.contains("def main(") {
            Self::Python
        } else {
            Self::JavaScript
        }
    }

    /// Comment identifying the promoted version. It has to be a valid comment in
    /// the action's own language, or the deployed action would not parse.
    fn hash_marker(self, hash: &str) -> String {
        let comment = match self {
            Self::Python => "#",
            Self::JavaScript => "//",
        };
        format!("{comment} hsemulator-sha: {hash}")
    }
}

/// Whether the deployed source already carries exactly this marker.
fn has_marker_line(source: &str, marker: &str) -> bool {
    source.lines().take(10).any(|line| line.trim() == marker)
}

/// Whether the deployed source is the code that `hash` was made from.
///
/// Hashing the deployed source again with `source_hash` isn't enough: it ignores
/// one trailing line break each time, so code ending in a blank line would look edited.
fn has_code(deployed: &str, hash: &str) -> bool {
    // As promoted: the marker on the first line, then exactly the text that was hashed
    if let Some((_, code)) = deployed.split_once('\n') {
        if sha256_hex(code.as_bytes()) == hash {
            return true;
        }
    }

    // Line endings and trailing line breaks don't count as edits. The hash includes
    // the trailing ones, so try a few in case HubSpot removed them.
    let mut code = strip_hash_marker(deployed);
    code.truncate(code.trim_end_matches('\n').len());
    (0..=MAX_TRAILING_LINE_BREAKS).any(|_| {
        let matches = sha256_hex(code.as_bytes()) == hash;
        code.push('\n');
        matches
    })
}

/// Whether promoting would lose an edit made in HubSpot since the last promotion.
/// An edit that is also in the local code isn't lost.
///
/// Adding or removing a byte order mark isn't an edit. 0.4.2 and earlier could
/// promote one and include it in the hash, so try the code with and without it.
fn edited_in_hubspot(deployed: &str, promoted_hash: &str, local_hash: &str) -> bool {
    let (marker, code) = deployed.split_once('\n').unwrap_or((deployed, ""));
    let code = strip_byte_order_mark(code);
    let without_mark = format!("{marker}\n{code}");
    let with_mark = format!("{marker}\n{BYTE_ORDER_MARK}{code}");

    ![without_mark, with_mark]
        .iter()
        .any(|code| has_code(code, promoted_hash) || has_code(code, local_hash))
}

fn extract_hash_marker(source: &str) -> Option<String> {
    for line in source.lines().take(10) {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("# hsemulator-sha: ") {
            return Some(rest.trim().to_string());
        }
        if let Some(rest) = line.strip_prefix("// hsemulator-sha: ") {
            return Some(rest.trim().to_string());
        }
    }
    None
}

fn strip_hash_marker(source: &str) -> String {
    source
        .lines()
        .filter(|line| {
            let t = line.trim();
            !t.starts_with("# hsemulator-sha: ") && !t.starts_with("// hsemulator-sha: ")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub async fn promote_inline(
    token: &str,
    workflow_id: &str,
    selector: &PromoteSelector,
    source_code: &str,
    runtime_override: Option<&str>,
    force: bool,
    dry_run: bool,
) -> Result<serde_json::Value> {
    let client = reqwest::Client::new();
    let headers = hubspot_headers(token)?;

    // Canonicalize + hash
    let canonical = canonical_source(source_code);
    let hash = source_hash(source_code);

    // Fetch workflow
    let flow = hubspot_get_flow(&client, &headers, workflow_id).await?;

    // Locate action
    let action_index = find_target_action_index(
        &flow,
        &CicdSelector {
            selector_type: selector.selector_type.clone(),
            value: selector.value.clone(),
            require_unique: Some(true),
        },
    )?;

    // Prefer the declared runtime, then the deployed one, then the source itself
    let language = runtime_override
        .or_else(|| flow["actions"][action_index]["runtime"].as_str())
        .and_then(SourceLanguage::from_runtime)
        .unwrap_or_else(|| SourceLanguage::guess(source_code));
    let marker = language.hash_marker(&hash);
    let promoted_source = format!("{marker}\n{canonical}");

    // Drift guard
    let existing = get_action_source_code(&flow, action_index)?;
    let mut warning = None;
    if let Some(existing_hash) = extract_hash_marker(&existing) {
        if has_marker_line(&existing, &marker)
            && has_code(&existing, &hash)
            && !runtime_changes(&flow, action_index, runtime_override)
        {
            return Ok(json!({
                "ok": true,
                "status": "noop",
                "hash": hash
            }));
        }

        if edited_in_hubspot(&existing, &existing_hash, &hash) {
            if !force {
                bail!(
                    "Target action was edited in HubSpot since the last promotion. Nothing was changed. \
                    To keep the edit, copy it into source_code. To overwrite it, set force to true."
                );
            }
            warning = Some("Overwriting an edit made in HubSpot since the last promotion");
        }
    } else {
        if !force {
            bail!("Target action missing hsemulator-sha marker");
        }
        warning = Some("Overwriting code that has no hsemulator-sha marker");
    }
    let with_warning = |mut reply: JsonValue| {
        if let Some(warning) = warning {
            reply["warning"] = json!(warning);
        }
        reply
    };

    // Build payload
    let updated_flow =
        build_updated_flow_payload(&flow, action_index, &promoted_source, runtime_override)?;

    if dry_run {
        return Ok(with_warning(json!({
            "ok": true,
            "dry_run": true,
            "workflow_id": workflow_id,
            "hash": hash,
            "action_index": action_index
        })));
    }

    let result = hubspot_put_flow(&client, &headers, workflow_id, &updated_flow).await?;

    Ok(with_warning(json!({
        "ok": true,
        "workflow_id": workflow_id,
        "hash": hash,
        "revision_id": result.get("revisionId")
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(yaml: &str) -> CicdTarget {
        serde_yaml::from_str(&format!(
            "workflow_id: '1'\nselector: {{ type: secret, value: S }}\n{yaml}"
        ))
        .unwrap()
    }

    fn last_test(ok: bool, memory_kb: u64) -> LastTestResult {
        LastTestResult {
            ok,
            snapshots_ok: true,
            max_duration_ms: Some(100),
            max_memory_kb: Some(memory_kb),
            tested_sources: vec!["tested".into()],
            run_at: "now".into(),
        }
    }

    fn flow() -> JsonValue {
        json!({
            "revisionId": "7", "type": "CONTACT_FLOW", "name": "n", "isEnabled": true,
            "startActionId": "1", "createdAt": "read-only",
            "actions": [
                { "type": "DELAY" },
                { "type": "CUSTOM_CODE", "secretNames": ["S"], "sourceCode": "old", "runtime": "NODE18X" }
            ]
        })
    }

    #[test]
    fn marker_comment_matches_the_language() {
        let js = SourceLanguage::from_path(Path::new("actions/a.mjs"));
        let py = SourceLanguage::from_path(Path::new("actions/a.py"));
        assert_eq!(js.hash_marker("abc"), "// hsemulator-sha: abc");
        assert_eq!(py.hash_marker("abc"), "# hsemulator-sha: abc");

        assert_eq!(
            SourceLanguage::from_runtime("NODE20X"),
            Some(SourceLanguage::JavaScript)
        );
        assert_eq!(
            SourceLanguage::from_runtime("PYTHON39"),
            Some(SourceLanguage::Python)
        );
        assert_eq!(SourceLanguage::from_runtime("other"), None);
    }

    #[test]
    fn javascript_with_imports_is_not_mistaken_for_python() {
        let source = "import axios from 'axios';\nexport const main = async () => {};";
        assert_eq!(SourceLanguage::guess(source), SourceLanguage::JavaScript);
        assert_eq!(
            SourceLanguage::guess("def main(event):"),
            SourceLanguage::Python
        );
    }

    #[test]
    fn stripping_the_marker_restores_the_original_source() {
        let source = "const a = 1;\nconst b = 2;";
        let marked = format!(
            "{}\n{source}",
            SourceLanguage::JavaScript.hash_marker("abc")
        );

        assert_eq!(extract_hash_marker(&marked).as_deref(), Some("abc"));
        assert_eq!(strip_hash_marker(&marked), source);
    }

    #[test]
    fn marker_in_the_wrong_comment_style_is_not_up_to_date() {
        let broken = "# hsemulator-sha: abc\nimport x from 'x';";
        assert!(!has_marker_line(broken, "// hsemulator-sha: abc"));
    }

    /// The hashes are fixed, because promoted actions in HubSpot already contain them.
    #[test]
    fn unedited_code_from_any_version_is_recognised() {
        for (source, hash) in [
            (
                "const a = 1;\n",
                "cefd0dd07bfa670f7e0b825b372e76a33017fb39beaae3a4db0a742196bb99df",
            ),
            // Ends in a blank line
            (
                "const a = 1;\n\n",
                "b79b14bd2584dd52b0f0ef042a2a4f104cda48330500e12237737cc51fbda43d",
            ),
            (
                "const a = 1;\r\nconst b = 2;\r\n",
                "0dac9242b9419b3d1b2df0c26701951dce5661e81c5c7f91075cb5bc5711d655",
            ),
            (
                "const a = 1;\r\r\nconst b = 2;\r\r\n",
                "dc611d49065d6470363e6a8da830e5c3f679d5f9340b14a8721b67340a89bae8",
            ),
            (
                "import os\n\ndef main(event):\n    return {}\n\n\n",
                "f01b821dac337ea4421ca2aa0797c087b32423d7eb46279ad23b60879eff487f",
            ),
        ] {
            assert_eq!(source_hash(source), hash, "{source:?}");

            // 0.4.1 and earlier could use the other language's comment
            for comment in ["//", "#"] {
                let code = strip_hash_marker(source);
                let deployed = format!("{comment} hsemulator-sha: {hash}\n{code}");
                assert!(has_code(&deployed, hash), "{deployed:?}");
                assert!(!edited_in_hubspot(&deployed, hash, "newer local code"));
            }
        }
    }

    #[test]
    fn line_endings_and_trailing_line_breaks_are_not_edits() {
        let source = "const a = 1;\nconst b = 2;\n\n\n";
        let hash = source_hash(source);
        let marker = SourceLanguage::JavaScript.hash_marker(&hash);

        for code in [
            "const a = 1;\nconst b = 2;",
            "const a = 1;\nconst b = 2;\n\n\n\n\n",
            "const a = 1;\r\nconst b = 2;\r\n\r\n",
        ] {
            assert!(has_code(&format!("{marker}\n{code}"), &hash), "{code:?}");
        }
    }

    #[test]
    fn edits_made_in_hubspot_are_recognised() {
        let hash = source_hash("const a = 1;\nconst b = 2;");
        let marker = SourceLanguage::JavaScript.hash_marker(&hash);

        for deployed in [
            format!("{marker}\nconst a = 1;\nconst b = 3;"),
            format!("{marker}\nconst a = 1;\n  const b = 2;"),
            format!("{marker}\n\nconst a = 1;\nconst b = 2;"),
            format!("// urgent fix\n{marker}\nconst a = 1;\nconst b = 2;"),
            marker.clone(),
        ] {
            assert!(edited_in_hubspot(&deployed, &hash, &hash), "{deployed:?}");
        }
    }

    #[test]
    fn an_edit_copied_into_the_local_file_is_not_lost() {
        let promoted = source_hash("const a = 1;");
        let deployed = format!("// hsemulator-sha: {promoted}\nconst a = 2;");

        assert!(!edited_in_hubspot(
            &deployed,
            &promoted,
            &source_hash(&deployed)
        ));
        assert!(edited_in_hubspot(
            &deployed,
            &promoted,
            &source_hash("const a = 3;")
        ));
    }

    #[test]
    fn a_byte_order_mark_is_not_promoted_or_hashed() {
        let code = "import os\n\ndef main(event):\n    return {}";
        for source in [
            format!("\u{feff}{code}\n"),
            format!("# hsemulator-sha: abc\n\u{feff}{code}\n"),
            format!("\u{feff}# hsemulator-sha: abc\n{code}\n"),
            format!("\u{feff}# hsemulator-sha: abc\n\u{feff}{code}\n"),
        ] {
            assert_eq!(canonical_source(&source), code, "{source:?}");
            assert_eq!(source_hash(&source), source_hash(code), "{source:?}");
        }
    }

    /// 0.4.2 and earlier kept the mark, and included it in the hash.
    #[test]
    fn code_promoted_with_a_byte_order_mark_is_recognised() {
        // The hash of "\u{feff}const a = 1;", fixed because HubSpot already contains it
        let promoted = "8965845a022a9878c51f47648f822a45eaf02a49f4c39254a9ead9144b5d2ae1";
        let marker = format!("// hsemulator-sha: {promoted}");
        let unedited = format!("{marker}\n\u{feff}const a = 1;");
        let newer = source_hash("const a = 2;");

        for deployed in [
            unedited.clone(),
            format!("{unedited}\r\n\r\n"),
            // The mark was removed in HubSpot, which repairs a Python action
            format!("{marker}\nconst a = 1;"),
        ] {
            assert!(
                !edited_in_hubspot(&deployed, promoted, &newer),
                "{deployed:?}"
            );
        }

        for edit in ["\u{feff}const a = 3;", "const a = 3;"] {
            let deployed = format!("{marker}\n{edit}");
            assert!(edited_in_hubspot(&deployed, promoted, &newer), "{edit:?}");
            // Not lost once it is in the local file
            let local = source_hash("const a = 3;");
            assert!(!edited_in_hubspot(&deployed, promoted, &local), "{edit:?}");
        }
    }

    #[test]
    fn failing_tests_block_promotion_by_default() {
        assert!(enforce_last_test(&last_test(true, 1024), &target(""), "tested").is_ok());
        assert!(enforce_last_test(&last_test(false, 1024), &target(""), "tested").is_err());
    }

    #[test]
    fn untested_source_blocks_promotion() {
        let last = last_test(true, 1024);
        assert!(enforce_last_test(&last, &target(""), "edited since").is_err());

        let opted_out = target("safety: { require_clean_tests: false }");
        assert!(enforce_last_test(&last, &opted_out, "edited since").is_ok());
    }

    #[test]
    fn runtime_change_alone_is_an_update() {
        assert!(runtime_changes(&flow(), 1, Some("NODE20X")));
        assert!(!runtime_changes(&flow(), 1, Some("NODE18X")));
        assert!(!runtime_changes(&flow(), 1, None));
    }

    #[test]
    fn retired_runtimes_are_recognised() {
        assert_eq!(retirement_date("NODE20X"), Some("17 November 2026"));
        assert_eq!(retirement_date("NODE18X"), Some("17 November 2026"));
        assert_eq!(retirement_date("PYTHON39"), Some("5 January 2027"));
        // Made-up names: HubSpot doesn't document the current ones
        for other in ["NODE99X", "PYTHON399", "other", ""] {
            assert_eq!(retirement_date(other), None, "{other}");
        }
    }

    #[test]
    fn memory_safety_limit_compares_like_units() {
        let t = target("safety: { max_memory_mb: 128 }");
        assert!(enforce_last_test(&last_test(true, 50 * 1024), &t, "tested").is_ok());
        assert!(enforce_last_test(&last_test(true, 200 * 1024), &t, "tested").is_err());
    }

    #[test]
    fn selector_requires_exactly_one_match() {
        let selector = |value: &str| CicdSelector {
            selector_type: "secret".into(),
            value: value.into(),
            require_unique: None,
        };
        assert_eq!(
            find_target_action_index(&flow(), &selector("S")).unwrap(),
            1
        );
        assert!(find_target_action_index(&flow(), &selector("missing")).is_err());

        let mut ambiguous = flow();
        let copy = ambiguous["actions"][1].clone();
        ambiguous["actions"].as_array_mut().unwrap().push(copy);
        assert!(find_target_action_index(&ambiguous, &selector("S")).is_err());
    }

    #[test]
    fn payload_updates_only_the_target_and_drops_read_only_fields() {
        let flow: JsonValue =
            serde_json::from_str(include_str!("../tests/data/workflow.json")).unwrap();

        for runtime in [None, Some("NODE99X")] {
            let payload = build_updated_flow_payload(&flow, 1, "new", runtime).unwrap();

            let mut expected = flow.clone();
            let fields = expected.as_object_mut().unwrap();
            for key in ["createdAt", "updatedAt", "dataSources"] {
                assert!(fields.remove(key).is_some(), "{key} isn't in the example");
            }
            expected["actions"][1]["sourceCode"] = json!("new");
            if let Some(runtime) = runtime {
                expected["actions"][1]["runtime"] = json!(runtime);
            }
            assert_eq!(payload, expected);
        }
    }

    #[test]
    fn payload_needs_the_fields_hubspot_requires() {
        for key in ["revisionId", "type", "isEnabled", "actions"] {
            let mut incomplete = flow();
            incomplete.as_object_mut().unwrap().remove(key);
            let error = build_updated_flow_payload(&incomplete, 1, "new", None).unwrap_err();
            assert!(error.to_string().contains(key), "{error}");
        }
    }
}
