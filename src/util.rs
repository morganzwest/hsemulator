// src/util.rs

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

/// Resolve a directory path relative to the location of `config.yaml`.
///
/// This is used for:
/// - fixtures directory
/// - any other config-relative paths
///
/// Example:
/// config.yaml at `/project/config.yaml`
/// fixtures.dir = "fixtures"
/// → resolves to `/project/fixtures`
#[allow(dead_code)]
pub fn resolve_dir_relative_to_config(config_path: &Path, rel_dir: &str) -> Result<PathBuf> {
    let base = config_path
        .parent()
        .context("Config path has no parent directory")?;
    Ok(base.join(rel_dir))
}

/// The byte order mark that some Windows tools put at the start of UTF-8 files.
pub const BYTE_ORDER_MARK: char = '\u{feff}';

/// Remove a byte order mark from the start of a text.
pub fn strip_byte_order_mark(text: &str) -> &str {
    text.strip_prefix(BYTE_ORDER_MARK).unwrap_or(text)
}

/// Read a UTF-8 file into a String with a clear error message, without its
/// byte order mark.
///
/// Use this for every file that the user may have written.
pub fn read_to_string(path: &Path) -> Result<String> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("Failed to read file {:?}", path))?;
    Ok(strip_byte_order_mark(&text).to_owned())
}

/// Canonicalise a path without the Windows `\\?\` prefix.
///
/// `std::fs::canonicalize` returns verbatim paths on Windows, which are noisy in
/// output and stack traces. The prefix is kept where it is actually required
/// (UNC shares and paths beyond the legacy length limit).
pub fn canonical_path(path: &Path) -> Result<PathBuf> {
    let full = path
        .canonicalize()
        .with_context(|| format!("Unable to resolve path {:?}", path))?;
    Ok(strip_verbatim_prefix(full))
}

fn strip_verbatim_prefix(path: PathBuf) -> PathBuf {
    const MAX_LEGACY_PATH: usize = 260;

    match path.to_str().and_then(|s| s.strip_prefix(r"\\?\")) {
        Some(rest) if !rest.starts_with("UNC") && rest.len() < MAX_LEGACY_PATH => {
            PathBuf::from(rest)
        }
        _ => path,
    }
}

/// Ensure a directory exists (create it if missing).
///
/// This is used when:
/// - creating fixtures
/// - creating snapshots
/// - initialising project scaffolding
pub fn ensure_dir(path: &Path) -> Result<()> {
    std::fs::create_dir_all(path).with_context(|| format!("Failed to create directory {:?}", path))
}

/// Build a stable snapshot key from the action filename and fixture name.
///
/// This ensures snapshots are:
/// - deterministic
/// - readable
/// - unique per action + fixture combination
///
/// Example:
/// action_file = actions/my_action.js
/// fixture_name = booking_created.json
///
/// → my_action.booking_created
pub fn snapshot_key(action_file: &Path, fixture_name: &str) -> String {
    let action_stem = action_file
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("action");

    let fixture_stem = Path::new(fixture_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("fixture");

    format!("{}.{}", action_stem, fixture_stem)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verbatim_prefix_is_removed_from_drive_paths_only() {
        let strip = |s: &str| strip_verbatim_prefix(PathBuf::from(s));

        assert_eq!(strip(r"\\?\C:\a\b.js"), PathBuf::from(r"C:\a\b.js"));
        assert_eq!(strip("/home/me/b.js"), PathBuf::from("/home/me/b.js"));

        let unc = r"\\?\UNC\server\share\b.js";
        assert_eq!(strip(unc), PathBuf::from(unc));

        let long = format!(r"\\?\C:\{}", "x".repeat(300));
        assert_eq!(strip(&long), PathBuf::from(&long));
    }

    #[test]
    fn files_are_read_without_their_byte_order_mark() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("event.json");

        // Only the one at the start is a byte order mark
        for (content, expected) in [
            ("\u{feff}{}\n", "{}\n"),
            ("{}\n", "{}\n"),
            ("{}\u{feff}", "{}\u{feff}"),
            ("\u{feff}", ""),
        ] {
            std::fs::write(&path, content).unwrap();
            assert_eq!(read_to_string(&path).unwrap(), expected, "{content:?}");
        }
    }

    #[test]
    fn snapshot_key_combines_action_and_fixture_names() {
        let key = snapshot_key(Path::new("actions/my_action.js"), "fixtures/created.json");
        assert_eq!(key, "my_action.created");
    }
}
