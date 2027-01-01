// src/cicd.rs

use crate::cli::{CicdCommand, CicdInitKind};
use crate::util::{ensure_dir, read_to_string};

use anyhow::{bail, Context, Result};
use std::fs;
use std::path::{Path, PathBuf};

const CICD_CONFIG: &str = ".hsemulator/cicd.yaml";

/// Entry point for CI/CD commands.
pub fn handle(command: CicdCommand) -> Result<()> {
    match command {
        CicdCommand::Init {
            kind,
            runtime,
            branch,
        } => init(kind, runtime, branch),
    }
}

/* ---------------- cicd init ---------------- */

fn init(kind: Option<CicdInitKind>, runtime: String, branch: Option<String>) -> Result<()> {
    // Validate branch usage
    if branch.is_some() && !matches!(kind, Some(CicdInitKind::Action)) {
        bail!("--branch can only be used with `cicd init action`");
    }

    // How HubSpot's runtime names start for this language
    let language = match runtime.as_str() {
        "js" => "NODE",
        "python" => "PYTHON",
        _ => bail!("Unsupported runtime: {}", runtime),
    };

    // Adding the workflow to a project that already has cicd.yaml is fine
    let adding_workflow = matches!(kind, Some(CicdInitKind::Action));
    if adding_workflow && Path::new(CICD_CONFIG).exists() {
        eprintln!("{CICD_CONFIG} already exists (skipping)");
        let existing = read_to_string(Path::new(CICD_CONFIG)).unwrap_or_default();
        if only_targets_other_languages(&existing, language) {
            eprintln!("Warning: it has no {language} target. Update `runtime` before promoting.");
        }
    } else {
        create_cicd_yaml()?;
    }

    // Optionally create GitHub Actions workflow
    if let Some(CicdInitKind::Action) = kind {
        let branch = branch.unwrap_or_else(|| "main".to_string());
        create_github_action(&branch)?;
    }

    Ok(())
}

/// Whether every target sets a `runtime` for another language. A target without
/// one keeps the version selected in HubSpot, so it suits any language.
fn only_targets_other_languages(cicd_yaml: &str, language: &str) -> bool {
    let config: serde_yaml::Value = serde_yaml::from_str(cicd_yaml).unwrap_or_default();
    config["targets"].as_mapping().is_some_and(|targets| {
        !targets.is_empty()
            && targets.values().all(|target| {
                target["runtime"]
                    .as_str()
                    .is_some_and(|r| !r.to_ascii_uppercase().starts_with(language))
            })
    })
}

/* ---------------- file creators ---------------- */

fn create_cicd_yaml() -> Result<()> {
    ensure_dir(Path::new(".hsemulator"))?;

    let path = Path::new(CICD_CONFIG);
    if path.exists() {
        bail!("{:?} already exists (refusing to overwrite)", path);
    }

    fs::write(path, default_cicd_yaml()).with_context(|| format!("Failed to write {:?}", path))?;

    eprintln!("Created {:?}", path);
    Ok(())
}

fn create_github_action(branch: &str) -> Result<()> {
    let workflow_dir = PathBuf::from(".github/workflows");
    ensure_dir(&workflow_dir)?;

    let path = workflow_dir.join("hsemulator.yml");
    if path.exists() {
        bail!("{:?} already exists (refusing to overwrite)", path);
    }

    let content = default_github_action(branch);
    fs::write(&path, content).with_context(|| format!("Failed to write {:?}", path))?;

    eprintln!("Created {:?}", path);
    Ok(())
}

/* ---------------- templates ---------------- */

fn default_cicd_yaml() -> &'static str {
    r#"
version: 1

hubspot:
  # Leave blank for local testing only.
  token: 'REPLACE_ME'

targets:
  production:
    portal: eu1
    workflow_id: "REPLACE_ME"

    selector:
      type: secret
      value: HS_ACTION__REPLACE_ME
      require_unique: true

    # Promoting keeps the Node or Python version selected in HubSpot. To set it
    # from here instead, use HubSpot's API name for the version:
    # runtime: "REPLACE_ME"

    safety:
      require_clean_tests: true
      require_snapshot_match: true

      # Recommended: 4000ms for local testing and deployment, 20000ms/50000ms for CI/CD
      max_duration_ms: 4000

    deploy:
      mode: full-flow-replace
      dry_run: false
"#
}

fn default_github_action(branch: &str) -> String {
    format!(
        r#"
name: hsemulator

on:
  push:
    branches: ["{branch}"]

jobs:
  test-and-promote:
    runs-on: ubuntu-latest

    steps:
      - uses: actions/checkout@v4

      - name: Install hsemulator (latest Linux)
        shell: bash
        run: |
          set -e

          echo "Fetching latest hsemulator Linux release…"

          DOWNLOAD_URL=$(curl -s https://api.github.com/repos/morganzwest/hsemulator/releases/latest \
            | jq -r '.assets[] | select(.name | test("linux-x64")) | .browser_download_url')

          if [ -z "$DOWNLOAD_URL" ]; then
            echo "❌ Linux x64 asset not found in latest release"
            exit 1
          fi

          curl -L "$DOWNLOAD_URL" -o hsemulator
          chmod +x hsemulator

      - name: Verify binary
        shell: bash
        run: |
          ls -lh hsemulator
          ./hsemulator --version || true

      - name: Run tests
        shell: bash
        run: ./hsemulator test
        env:
          HUBSPOT_TOKEN: ${{{{ secrets.HUBSPOT_TOKEN }}}}

      - name: Promote
        shell: bash
        run: ./hsemulator promote production
        env:
          HUBSPOT_TOKEN: ${{{{ secrets.HUBSPOT_TOKEN }}}}

"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn github_action_uses_requested_branch_and_valid_secret_syntax() {
        let yaml = default_github_action("release");
        let parsed: serde_yaml::Value = serde_yaml::from_str(&yaml).expect("valid YAML");

        assert_eq!(parsed["on"]["push"]["branches"][0], "release");
        assert_eq!(yaml.matches("${{ secrets.HUBSPOT_TOKEN }}").count(), 2);
    }

    #[test]
    fn cicd_yaml_is_valid_and_keeps_the_runtime_selected_in_hubspot() {
        let parsed: serde_yaml::Value =
            serde_yaml::from_str(default_cicd_yaml()).expect("valid YAML");

        let target = &parsed["targets"]["production"];
        assert_eq!(target["workflow_id"], "REPLACE_ME");
        assert!(target.get("runtime").is_none());
    }

    #[test]
    fn language_warning_needs_every_target_to_set_another_runtime() {
        let warns = |yaml: &str| only_targets_other_languages(yaml, "NODE");

        assert!(!warns(default_cicd_yaml()));
        assert!(!warns("targets: { a: { runtime: NODE20X } }"));
        assert!(!warns("targets: { a: { runtime: PYTHON39 }, b: {} }"));
        assert!(warns("targets: { a: { runtime: PYTHON39 } }"));
        assert!(!warns("not: [valid"));
    }
}
