// src/cli.rs

use crate::config::DEFAULT_TIMEOUT_MS;
use clap::{Parser, Subcommand, ValueEnum};
use std::path::PathBuf;

/// Run and test HubSpot custom code actions on your own machine.
///
/// Start with `hsemulate init js` or `hsemulate init python`, then
/// `hsemulate run`. Settings live in config.yaml.
///
/// Guides: https://hsemulator.readthedocs.io
#[derive(Parser, Debug)]
#[command(
    name = "hsemulate",
    version,
    disable_help_subcommand = true,
    arg_required_else_help = true
)]
pub struct Cli {
    /// Command to execute
    #[command(subcommand)]
    pub command: Command,
}

/// All supported CLI commands.
///
/// Ordered by typical usage flow. `verbatim_doc_comment` keeps the line breaks
/// in lists and examples, which clap otherwise joins into one paragraph.
#[derive(Subcommand, Debug)]
pub enum Command {
    /// Create a new project in the current folder
    ///
    /// Creates these files, skipping any that already exist:
    ///   config.yaml
    ///   fixtures/event.json
    ///   assertions.json
    ///   actions/action.js or actions/action.py, if you choose a language
    ///
    /// Example:
    ///   hsemulate init js
    #[command(verbatim_doc_comment)]
    Init {
        /// Language of the example action
        #[arg(value_parser = ["js", "python"])]
        language: Option<String>,
    },

    /// Check config.yaml without running the action
    ///
    /// Checks required options, file types, that the action and fixtures exist,
    /// and that fixtures are valid JSON.
    ///
    /// Examples:
    ///   hsemulate validate
    ///   hsemulate validate --config path/to/config.yaml
    #[command(verbatim_doc_comment)]
    Validate {
        /// Path to the config file
        #[arg(short, long, default_value = "config.yaml")]
        config: PathBuf,
    },

    /// Run the action once for each fixture
    ///
    /// Flags replace the matching setting in config.yaml for this run.
    /// Paths are relative to the current folder.
    ///
    /// Examples:
    ///   hsemulate run
    ///   hsemulate run --watch
    ///   hsemulate run --repeat 25
    #[command(verbatim_doc_comment)]
    Run {
        /// Path to the config file
        #[arg(short, long, default_value = "config.yaml")]
        config: PathBuf,

        /// Action file to run instead of action.entry
        #[arg(long)]
        action: Option<PathBuf>,

        /// Event file to use instead of fixtures (repeat for several)
        #[arg(long)]
        fixture: Vec<PathBuf>,

        /// JSON assertions file to use instead of those in config.yaml
        #[arg(long)]
        assert: Option<PathBuf>,

        /// Turn snapshots on
        #[arg(long)]
        snapshot: bool,

        /// Run again whenever the config, action, fixtures or assertions change
        #[arg(long)]
        watch: bool,

        /// Run each fixture this many times, to find flaky actions
        #[arg(long)]
        repeat: Option<u32>,

        /// Stop runs that take longer than this (milliseconds, 0 for no limit)
        ///
        /// Replaces timeout_ms in config.yaml, which is 60000 if not set.
        #[arg(long, value_name = "MS")]
        timeout: Option<u64>,

        /// Fail runs that take longer than this, once they end (milliseconds)
        #[arg(long)]
        budget_time: Option<u64>,

        /// Fail runs that use more memory than this (MB)
        #[arg(long)]
        budget_mem: Option<u64>,
    },

    /// Test every project and print one line of JSON, for CI
    ///
    /// Tests each config.yaml in this folder and those below it, or only the one
    /// given with --config. Snapshots are always on, and each config stops at its
    /// first failing run.
    ///
    /// Saves the result to .hsemulator/last-test.json, which `promote` checks.
    ///
    /// Examples:
    ///   hsemulate test
    ///   hsemulate test --config path/to/config.yaml
    #[command(verbatim_doc_comment)]
    Test {
        /// Test only this config file
        ///
        /// Leave it out to test every config.yaml found.
        #[arg(short, long, default_value = "config.yaml", hide_default_value = true)]
        config: PathBuf,
    },

    /// Start an HTTP server that runs actions
    ///
    /// Endpoints: /health, /execute, /validate and /promote. All except /health
    /// need the key set in the HSEMULATE_API_KEY environment variable. The
    /// server doesn't start without one.
    ///
    /// Anyone with the key can run code on this machine, so don't expose the
    /// server to the public internet.
    ///
    /// Example:
    ///   hsemulate runtime --listen 127.0.0.1:9000
    #[command(verbatim_doc_comment)]
    Runtime {
        /// IP address and port to listen on
        #[arg(long, default_value = "127.0.0.1:8080")]
        listen: String,

        /// Stop runs that take longer than this (milliseconds, 0 for no limit)
        ///
        /// A request can set a lower limit with config.timeout_ms, but not a
        /// higher one.
        #[arg(long, value_name = "MS", default_value_t = DEFAULT_TIMEOUT_MS)]
        timeout: u64,
    },

    /// Set up deployment to HubSpot
    Cicd {
        #[command(subcommand)]
        command: CicdCommand,
    },

    /// Update an existing action in a HubSpot workflow with your tested code
    ///
    /// Needs .hsemulator/cicd.yaml (see `hsemulate cicd init`), a HubSpot token in
    /// the HUBSPOT_TOKEN environment variable, and a passing `hsemulate test`.
    ///
    /// The first promotion of an action needs --force, because hsemulate won't
    /// overwrite code it didn't write. It also stops if the action was edited in
    /// HubSpot since the last promotion.
    ///
    /// Example:
    ///   hsemulate promote production
    #[command(verbatim_doc_comment)]
    Promote {
        /// Name of a target in .hsemulator/cicd.yaml, such as "production"
        target: String,

        /// Skip the test gate and overwrite code hsemulate didn't write, including
        /// edits made in HubSpot
        #[arg(long)]
        force: bool,

        /// Path to the config file of the action to promote
        #[arg(short, long, default_value = "config.yaml")]
        config: PathBuf,
    },
}

/// CI/CD subcommands.
#[derive(Subcommand, Debug)]
pub enum CicdCommand {
    /// Create the deployment settings, and optionally a GitHub workflow
    ///
    /// Creates .hsemulator/cicd.yaml. With `action`, it also creates
    /// .github/workflows/hsemulator.yml.
    ///
    /// Examples:
    ///   hsemulate cicd init js
    ///   hsemulate cicd init js action --branch main
    #[command(verbatim_doc_comment)]
    Init {
        /// Language of the action
        #[arg(value_parser = ["js", "python"])]
        runtime: String,

        /// Also create a GitHub Actions workflow
        #[arg(value_enum)]
        kind: Option<CicdInitKind>,

        /// Branch that triggers the workflow [default: main]
        ///
        /// Only allowed together with `action`.
        #[arg(long)]
        branch: Option<String>,
    },
}

/// Supported CI/CD init types.
#[derive(ValueEnum, Debug, Clone)]
pub enum CicdInitKind {
    /// GitHub Actions workflow
    Action,
}
