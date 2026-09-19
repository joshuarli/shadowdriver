//! Drift guard between the checked-in bindings and the pinned snapshot.
//!
//! The generated bindings are committed so ordinary builds never run the
//! generator. These tests are what keeps that honest: the committed tree must
//! be exactly what the emitter produces from the checked-in snapshots, the
//! provenance constants must match, and rendering must be deterministic.

use shadowdriver_cdp_codegen::{CodegenPaths, PROTOCOL_REVISION, check, render};
use std::fs;
use std::path::PathBuf;

/// Name of the transaction lock the generator creates in each destination
/// directory. Kept in lockstep with `.gitignore`.
const LOCK_FILE_NAME: &str = ".shadowdriver-cdp-codegen.lock";

fn workspace_paths() -> CodegenPaths {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let protocol_directory = manifest.join("protocol");
    let generated_directory = manifest
        .parent()
        .expect("the codegen crate lives inside the crates directory")
        .join("shadowdriver-cdp-protocol")
        .join("src")
        .join("generated");
    CodegenPaths::new(protocol_directory, generated_directory)
}

#[test]
fn checked_in_bindings_match_the_pinned_snapshot() {
    check(&workspace_paths()).expect(
        "checked-in bindings drifted from the pinned protocol snapshot; run \
         `cargo run -p shadowdriver-cdp-codegen -- generate` and review the diff",
    );
}

#[test]
fn rendering_is_deterministic_and_matches_the_committed_tree() {
    let paths = workspace_paths();
    let first = render(&paths).expect("the pinned snapshot must render");
    let second = render(&paths).expect("the pinned snapshot must render twice");

    assert_eq!(
        first, second,
        "rendering must be byte-identical across runs"
    );
    assert!(!first.is_empty());
    for (path, contents) in &first {
        assert_eq!(
            fs::read(path).expect("every rendered output must be committed"),
            *contents,
            "{} differs from the committed bytes",
            path.display()
        );
    }
}

#[test]
fn snapshots_are_pinned_to_an_immutable_revision_with_recorded_hashes() {
    let paths = workspace_paths();
    let sums = fs::read_to_string(
        paths
            .browser_json()
            .parent()
            .expect("snapshots live in a directory")
            .join("SHA256SUMS"),
    )
    .expect("the pinned snapshots must record their digests");

    assert_eq!(
        PROTOCOL_REVISION.len(),
        40,
        "pinned revision must be a full commit"
    );
    for name in ["browser_protocol.json", "js_protocol.json"] {
        let line = sums
            .lines()
            .find(|line| line.ends_with(name))
            .unwrap_or_else(|| panic!("SHA256SUMS must cover {name}"));
        let digest = line.split_whitespace().next().unwrap();
        assert_eq!(digest.len(), 64, "{name} digest must be a full SHA-256");
        assert!(
            digest.bytes().all(|byte| byte.is_ascii_hexdigit()),
            "{name} digest must be hexadecimal"
        );
    }
}

#[test]
fn generated_bindings_carry_the_pinned_revision() {
    let paths = workspace_paths();
    let module_root = fs::read_to_string(paths.generated_directory().join("mod.rs"))
        .expect("the generated module root must be committed");
    let protocol_crate_root = paths
        .generated_directory()
        .parent()
        .expect("the generated directory lives inside the protocol crate");

    assert!(module_root.contains(&format!(
        "pub const CDP_PROTOCOL_REVISION: &str = \"{PROTOCOL_REVISION}\";"
    )));
    assert!(protocol_crate_root.join("lib.rs").is_file());
}

#[test]
fn generated_directory_contains_only_managed_files() {
    let paths = workspace_paths();
    let mut entries: Vec<PathBuf> = fs::read_dir(paths.generated_directory())
        .expect("the generated directory must exist")
        .map(|entry| entry.unwrap().path())
        .collect();
    entries.sort();

    assert!(
        entries.iter().any(|path| path.ends_with("mod.rs")),
        "the module root must be present"
    );
    for entry in entries {
        let name = entry.file_name().unwrap().to_string_lossy();
        // The transaction lock is an operational artifact of the generator,
        // created on first publication and ignored by version control.
        assert!(
            name.ends_with(".rs") || name.ends_with(".md") || name == LOCK_FILE_NAME,
            "unexpected file in the generated directory: {name}"
        );
    }
}
