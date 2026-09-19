//! plan.md's non-negotiable constraint: no Tokio anywhere in the workspace's
//! dependency closure — direct, transitive, normal, build, or dev; any
//! workspace member; the default feature set. This audits the actual
//! resolved graph (`cargo metadata`) rather than grepping source text, so a
//! new dependency that pulls Tokio in transitively is caught even if nothing
//! in this repository ever writes the word "tokio".
//!
//! A disabled-by-default feature that would add Tokio is exactly what "Do not
//! hide unwanted dependencies behind disabled defaults" forbids, so this
//! intentionally audits the default resolve rather than every feature
//! combination: there must be no default-off escape hatch to begin with.

use std::process::Command;

/// Package names that would mean a second async runtime (or a bridge to one)
/// entered the graph. `tokio` itself is covered by the substring check below;
/// these are named explicitly because they can appear without a package
/// literally named `tokio*` (an async-std bridge, for example).
const DISALLOWED_EXACT: &[&str] = &["async-std", "async-global-executor-tokio"];

#[test]
fn the_resolved_workspace_graph_contains_no_tokio_or_alternate_runtime() {
    let output = Command::new(env!("CARGO"))
        .args(["metadata", "--format-version", "1", "--locked"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("run `cargo metadata`");
    assert!(
        output.status.success(),
        "cargo metadata failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let metadata: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("cargo metadata prints JSON");
    let packages = metadata["packages"]
        .as_array()
        .expect("metadata has a packages array");

    let mut tokio_like = Vec::new();
    let mut disallowed = Vec::new();
    for package in packages {
        let name = package["name"].as_str().expect("package has a name");
        let lower = name.to_ascii_lowercase();
        if lower.contains("tokio") {
            let version = package["version"].as_str().unwrap_or("?");
            tokio_like.push(format!("{name} {version}"));
        }
        if DISALLOWED_EXACT.contains(&name) {
            disallowed.push(name.to_string());
        }
    }

    assert!(
        tokio_like.is_empty(),
        "found Tokio-family package(s) in the resolved workspace graph, violating \
         plan.md's no-Tokio constraint: {tokio_like:?}. This includes generator \
         tooling, build/dev dependencies, and every workspace member — a new \
         dependency (direct or transitive) reintroduced Tokio.",
    );
    assert!(
        disallowed.is_empty(),
        "found a disallowed alternate-runtime package in the resolved workspace \
         graph: {disallowed:?}",
    );
}

/// Named runtime crates the workspace's `src/rt.rs` boundary is built on.
/// This is a positive check: the audit above proves Tokio's absence, but a
/// clean graph is not by itself evidence that *this* is the crate a caller
/// still thinks it is using.
#[test]
fn the_declared_async_foundation_is_still_the_futures_lite_stack() {
    let output = Command::new(env!("CARGO"))
        .args(["metadata", "--format-version", "1", "--locked", "--no-deps"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("run `cargo metadata`");
    assert!(output.status.success());
    let metadata: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("cargo metadata prints JSON");
    let root_package = metadata["packages"]
        .as_array()
        .expect("metadata has a packages array")
        .iter()
        .find(|package| package["name"] == "shadowdriver")
        .expect("the root shadowdriver package is in --no-deps metadata");
    let dependency_names: Vec<&str> = root_package["dependencies"]
        .as_array()
        .expect("package has a dependencies array")
        .iter()
        .map(|dependency| dependency["name"].as_str().expect("dependency has a name"))
        .collect();

    for expected in [
        "async-executor",
        "async-io",
        "futures-lite",
        "async-channel",
        "async-lock",
        "event-listener",
    ] {
        assert!(
            dependency_names.contains(&expected),
            "expected the root package to depend directly on `{expected}` \
             (the src/rt.rs runtime boundary); found {dependency_names:?}",
        );
    }
}
