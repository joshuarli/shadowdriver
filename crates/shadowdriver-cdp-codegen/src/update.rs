//! Offline generation, drift checking, and snapshot refresh.
//!
//! Consistency model: one transaction stages and commits every output file
//! (both protocol snapshots and every generated Rust file) through
//! `output::replace_files_transactionally`, which writes each replacement to a
//! temporary file in the destination directory, backs up the previous content,
//! renames replacements into place one at a time, and rolls back already
//! committed files when a later rename fails. A crash between two renames can
//! still leave a mixed tree; the leftover `.shadowdriver-cdp-stage-*` /
//! `.shadowdriver-cdp-backup-*`
//! artifacts make that detectable, and the next run refuses to start until the
//! recovery artifacts are resolved. Stale generated files that are no longer
//! emitted are pruned only after a fully successful commit.

use crate::error::UpdateError;
use crate::{fetch, generator, output, parser};
use rustc_hash::FxHashMap;
use std::path::{Path, PathBuf};

/// Only `.rs` files are managed (and pruned) in the generated directory.
const GENERATED_SUFFIX: &str = "rs";

#[derive(Debug, Clone)]
pub struct CodegenPaths {
    browser_json: PathBuf,
    js_json: PathBuf,
    generated_directory: PathBuf,
}

impl CodegenPaths {
    pub fn new(protocol_directory: PathBuf, generated_directory: PathBuf) -> Self {
        Self {
            browser_json: protocol_directory.join("browser_protocol.json"),
            js_json: protocol_directory.join("js_protocol.json"),
            generated_directory,
        }
    }

    pub fn browser_json(&self) -> &Path {
        &self.browser_json
    }

    pub fn js_json(&self) -> &Path {
        &self.js_json
    }

    pub fn generated_directory(&self) -> &Path {
        &self.generated_directory
    }
}

/// Refresh the pinned snapshot from an immutable upstream revision and
/// regenerate. Maintainer-only: ordinary generation never downloads.
pub fn update_from_upstream(paths: &CodegenPaths, revision: &str) -> Result<(), UpdateError> {
    let snapshots = fetch::download_protocols_at(revision)?;
    apply_snapshots(paths, snapshots.browser, snapshots.js)
}

/// Regenerate from the checked-in snapshots.
pub fn generate_from_files(paths: &CodegenPaths) -> Result<(), UpdateError> {
    let (browser, js) = read_snapshots(paths)?;
    apply_snapshots(paths, browser, js)
}

/// Regenerate in memory without touching the working tree.
pub fn render(paths: &CodegenPaths) -> Result<FxHashMap<PathBuf, Vec<u8>>, UpdateError> {
    let (browser, js) = read_snapshots(paths)?;
    plan_outputs(paths, browser, js)
}

fn read_snapshots(paths: &CodegenPaths) -> Result<(String, String), UpdateError> {
    let read = |path: &Path| {
        std::fs::read_to_string(path).map_err(|source| output::OutputError::Prepare {
            path: path.to_path_buf(),
            operation: "read snapshot",
            source,
            cleanup_failures: Vec::new(),
            recovery_paths: Vec::new(),
        })
    };
    Ok((read(paths.browser_json())?, read(paths.js_json())?))
}

/// Regenerate and report whether the working tree already matches.
///
/// `check` never rewrites the working tree: it renders in memory, compares
/// each expected file byte-for-byte, and reports both drifted files and
/// unexpected leftover files in the generated directory.
pub fn check(paths: &CodegenPaths) -> Result<(), UpdateError> {
    let expected = render(paths)?;
    let mut drifted = Vec::new();
    // The expected file set is a hash map; sort it so the drift report lists
    // files in a stable path order.
    let mut expected_files = expected.iter().collect::<Vec<_>>();
    expected_files.sort_by(|left, right| left.0.cmp(right.0));
    for (path, contents) in expected_files {
        match std::fs::read(path) {
            Ok(actual) if actual == *contents => {}
            Ok(_) => drifted.push(format!("{} differs", path.display())),
            Err(source) if source.kind() == std::io::ErrorKind::NotFound => {
                drifted.push(format!("{} is missing", path.display()))
            }
            Err(source) => {
                return Err(output::OutputError::Prepare {
                    path: path.clone(),
                    operation: "read generated output",
                    source,
                    cleanup_failures: Vec::new(),
                    recovery_paths: Vec::new(),
                }
                .into());
            }
        }
    }
    for leftover in stale_files(paths, &expected)? {
        drifted.push(format!("{} is stale", leftover.display()));
    }
    if drifted.is_empty() {
        Ok(())
    } else {
        Err(UpdateError::Drift { files: drifted })
    }
}

pub fn apply_snapshots(
    paths: &CodegenPaths,
    browser: String,
    js: String,
) -> Result<(), UpdateError> {
    let entries = plan_outputs(paths, browser, js)?;
    let mut entries: Vec<(PathBuf, Vec<u8>)> = entries.into_iter().collect();
    // The output set is a hash map; sort it so staging (and any rollback)
    // visits the destinations in a stable path order.
    entries.sort_by(|left, right| left.0.cmp(&right.0));
    output::validate_distinct_destinations(entries.iter().map(|(path, _)| path))?;
    let expected: FxHashMap<PathBuf, Vec<u8>> = entries.iter().cloned().collect();
    let generated_directory = paths.generated_directory.clone();
    output::replace_files_transactionally(&entries)?;
    prune_stale_files(&generated_directory, &expected)
}

/// Build the complete output set for a pair of snapshots.
fn plan_outputs(
    paths: &CodegenPaths,
    browser: String,
    js: String,
) -> Result<FxHashMap<PathBuf, Vec<u8>>, UpdateError> {
    let browser = normalize_lf(browser);
    let js = normalize_lf(js);
    let browser_protocol: parser::Protocol =
        deser_json::from_str(&browser).map_err(|source| UpdateError::Parse {
            snapshot: "browser_protocol.json",
            source,
        })?;
    let js_protocol: parser::Protocol =
        deser_json::from_str(&js).map_err(|source| UpdateError::Parse {
            snapshot: "js_protocol.json",
            source,
        })?;
    let generated = generator::generate_files(&[browser_protocol, js_protocol])?;

    let mut entries = FxHashMap::default();
    entries.insert(paths.browser_json.clone(), browser.into_bytes());
    entries.insert(paths.js_json.clone(), js.into_bytes());
    for (name, contents) in generated {
        entries.insert(
            paths.generated_directory.join(name),
            output::format_rust_source(&contents)?,
        );
    }
    Ok(entries)
}

fn normalize_lf(value: String) -> String {
    value.replace("\r\n", "\n").replace('\r', "\n")
}

/// Generated files present on disk that the current generator no longer emits.
fn stale_files(
    paths: &CodegenPaths,
    expected: &FxHashMap<PathBuf, Vec<u8>>,
) -> Result<Vec<PathBuf>, UpdateError> {
    let directory = paths.generated_directory();
    let entries = match std::fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(source) if source.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(source) => {
            return Err(output::OutputError::Prepare {
                path: directory.to_path_buf(),
                operation: "scan generated output",
                source,
                cleanup_failures: Vec::new(),
                recovery_paths: Vec::new(),
            }
            .into());
        }
    };
    let mut stale = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|source| output::OutputError::Prepare {
            path: directory.to_path_buf(),
            operation: "scan generated output",
            source,
            cleanup_failures: Vec::new(),
            recovery_paths: Vec::new(),
        })?;
        let path = entry.path();
        if !path.is_file()
            || path.extension().and_then(std::ffi::OsStr::to_str) != Some(GENERATED_SUFFIX)
        {
            continue;
        }
        if !expected.contains_key(&path) {
            stale.push(path);
        }
    }
    stale.sort();
    Ok(stale)
}

fn prune_stale_files(
    directory: &Path,
    expected: &FxHashMap<PathBuf, Vec<u8>>,
) -> Result<(), UpdateError> {
    let paths = CodegenPaths {
        browser_json: PathBuf::new(),
        js_json: PathBuf::new(),
        generated_directory: directory.to_path_buf(),
    };
    for stale in stale_files(&paths, expected)? {
        std::fs::remove_file(&stale).map_err(|source| output::OutputError::Prepare {
            path: stale,
            operation: "prune stale generated output",
            source,
            cleanup_failures: Vec::new(),
            recovery_paths: Vec::new(),
        })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output::OutputError;
    use std::cell::Cell;
    use std::fs;

    fn protocol(domain: &str, minor: &str) -> String {
        format!(
            "{{\r\n  \"version\": {{ \"major\": \"1\", \"minor\": \"{minor}\" }},\r\n  \"domains\": [{{ \"domain\": \"{domain}\" }}]\r\n}}\r\n"
        )
    }

    fn seeded_paths(root: &Path) -> CodegenPaths {
        let protocol_dir = root.join("protocol");
        let generated = root.join("src").join("generated");
        fs::create_dir_all(&protocol_dir).unwrap();
        fs::create_dir_all(&generated).unwrap();
        fs::write(
            protocol_dir.join("browser_protocol.json"),
            b"old browser\r\n",
        )
        .unwrap();
        fs::write(protocol_dir.join("js_protocol.json"), b"old js\r\n").unwrap();
        fs::write(generated.join("mod.rs"), b"old generated\r\n").unwrap();
        CodegenPaths::new(protocol_dir, generated)
    }

    fn assert_original_bytes(paths: &CodegenPaths) {
        assert_eq!(fs::read(paths.browser_json()).unwrap(), b"old browser\r\n");
        assert_eq!(fs::read(paths.js_json()).unwrap(), b"old js\r\n");
        assert_eq!(
            fs::read(paths.generated_directory().join("mod.rs")).unwrap(),
            b"old generated\r\n"
        );
    }

    fn apply_snapshots_with<Format, Transaction>(
        paths: &CodegenPaths,
        browser: String,
        js: String,
        format: Format,
        transaction: Transaction,
    ) -> Result<(), UpdateError>
    where
        Format:
            FnOnce(FxHashMap<PathBuf, Vec<u8>>) -> Result<FxHashMap<PathBuf, Vec<u8>>, OutputError>,
        Transaction: FnOnce(&[(PathBuf, Vec<u8>)]) -> Result<(), OutputError>,
    {
        let entries: Vec<(PathBuf, Vec<u8>)> = format(plan_outputs(paths, browser, js)?)?
            .into_iter()
            .collect();
        transaction(&entries)?;
        Ok(())
    }

    #[test]
    fn parse_failure_happens_before_transaction() {
        let directory = tempfile::tempdir().unwrap();
        let paths = seeded_paths(directory.path());
        let transaction_called = Cell::new(false);

        apply_snapshots_with(
            &paths,
            "not json".to_string(),
            protocol("Runtime", "3"),
            Ok,
            |_| {
                transaction_called.set(true);
                Ok(())
            },
        )
        .expect_err("invalid JSON must fail");

        assert!(!transaction_called.get());
        assert_original_bytes(&paths);
    }

    #[test]
    fn semantic_generation_failure_happens_before_transaction() {
        let directory = tempfile::tempdir().unwrap();
        let paths = seeded_paths(directory.path());
        let formatter_called = Cell::new(false);
        let transaction_called = Cell::new(false);

        apply_snapshots_with(
            &paths,
            protocol("Browser", "3"),
            protocol("Runtime", "4"),
            |generated| {
                formatter_called.set(true);
                Ok(generated)
            },
            |_| {
                transaction_called.set(true);
                Ok(())
            },
        )
        .expect_err("version mismatch must fail generation");

        assert!(!formatter_called.get());
        assert!(!transaction_called.get());
        assert_original_bytes(&paths);
    }

    #[test]
    fn successful_generation_rewrites_snapshots_and_generated_files() {
        let directory = tempfile::tempdir().unwrap();
        let paths = seeded_paths(directory.path());

        apply_snapshots(&paths, protocol("Browser", "3"), protocol("Runtime", "3")).unwrap();

        assert!(
            fs::read_to_string(paths.browser_json())
                .unwrap()
                .contains("\"domain\": \"Browser\"")
        );
        assert!(
            fs::read_to_string(paths.generated_directory().join("mod.rs"))
                .unwrap()
                .contains("pub mod browser;")
        );
        assert!(paths.generated_directory().join("browser.rs").is_file());
    }

    #[test]
    fn check_reports_drift_without_rewriting() {
        let directory = tempfile::tempdir().unwrap();
        let paths = seeded_paths(directory.path());
        apply_snapshots(&paths, protocol("Browser", "3"), protocol("Runtime", "3")).unwrap();

        check(&paths).expect("freshly generated output must match");

        fs::write(paths.generated_directory().join("browser.rs"), b"drift\n").unwrap();
        let error = check(&paths).expect_err("drift must be reported");
        assert!(error.to_string().contains("differs"));
        // check must not repair the tree.
        assert_eq!(
            fs::read(paths.generated_directory().join("browser.rs")).unwrap(),
            b"drift\n"
        );
    }

    #[test]
    fn stale_generated_files_are_reported_and_pruned() {
        let directory = tempfile::tempdir().unwrap();
        let paths = seeded_paths(directory.path());
        let leftover = paths.generated_directory().join("ghost.rs");
        // `check` compares against a rendered snapshot, so the tree must first
        // be consistent; the leftover is then the only difference.
        apply_snapshots(&paths, protocol("Browser", "3"), protocol("Runtime", "3")).unwrap();
        fs::write(&leftover, b"stale\n").unwrap();

        let error = check(&paths).expect_err("stale output must be reported");
        assert!(error.to_string().contains("ghost.rs"));

        apply_snapshots(&paths, protocol("Browser", "3"), protocol("Runtime", "3")).unwrap();
        assert!(!leftover.exists());
        check(&paths).expect("pruned output must match");
    }

    #[test]
    fn crlf_snapshots_are_normalized_to_lf() {
        let directory = tempfile::tempdir().unwrap();
        let paths = seeded_paths(directory.path());
        apply_snapshots(&paths, protocol("Browser", "3"), protocol("Runtime", "3")).unwrap();
        let browser = fs::read(paths.browser_json()).unwrap();
        assert!(!browser.windows(2).any(|window| window == b"\r\n"));
    }
}
