//! Facade-level guarantees of the codegen crate's public surface.
//!
//! These tests drive the exact entry points the CLI uses
//! ([`CodegenPaths`], [`apply_snapshots`], [`generate`], [`check`]) against a
//! real filesystem, so lock contention, recovery-artifact detection, and
//! transaction cleanup are exercised across processes and directories.

use fs2::FileExt;
use shadowdriver_cdp_codegen::{
    CodegenPaths, OutputError, UpdateError, apply_snapshots, check, generate,
};
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

fn protocol(domain: &str) -> String {
    format!(
        "{{\r\n  \"version\": {{ \"major\": \"1\", \"minor\": \"3\" }},\r\n  \"domains\": [{{ \"domain\": \"{domain}\" }}]\r\n}}\r\n"
    )
}

struct Seeded {
    paths: CodegenPaths,
    generated: PathBuf,
}

fn seeded_paths(root: &Path) -> Seeded {
    let protocol_directory = root.join("protocol");
    let generated = root.join("generated");
    fs::create_dir_all(&protocol_directory).unwrap();
    fs::create_dir_all(&generated).unwrap();
    fs::write(
        protocol_directory.join("browser_protocol.json"),
        b"old browser\r\n",
    )
    .unwrap();
    fs::write(
        protocol_directory.join("js_protocol.json"),
        b"old javascript\r\n",
    )
    .unwrap();
    fs::write(generated.join("mod.rs"), b"old generated\r\n").unwrap();
    Seeded {
        paths: CodegenPaths::new(protocol_directory, generated.clone()),
        generated,
    }
}

fn transaction_artifacts(directory: &Path) -> Vec<PathBuf> {
    let mut paths = fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            let name = path.file_name().unwrap().to_string_lossy();
            name.starts_with(".shadowdriver-cdp-stage-")
                || name.starts_with(".shadowdriver-cdp-backup-")
        })
        .collect::<Vec<_>>();
    paths.sort();
    paths
}

#[test]
fn facade_updates_every_destination_directory_and_cleans_artifacts() {
    let directory = tempfile::tempdir().unwrap();
    let seeded = seeded_paths(directory.path());

    apply_snapshots(&seeded.paths, protocol("Browser"), protocol("Runtime")).unwrap();

    assert!(
        fs::read_to_string(seeded.paths.browser_json())
            .unwrap()
            .contains("\"domain\": \"Browser\"")
    );
    assert!(
        fs::read_to_string(seeded.paths.js_json())
            .unwrap()
            .contains("\"domain\": \"Runtime\"")
    );
    let module_root = fs::read_to_string(seeded.generated.join("mod.rs")).unwrap();
    assert!(module_root.starts_with("// Auto-generated from Chrome DevTools Protocol"));
    assert!(seeded.generated.join("browser.rs").is_file());
    assert!(transaction_artifacts(seeded.paths.browser_json().parent().unwrap()).is_empty());
    assert!(transaction_artifacts(&seeded.generated).is_empty());
    check(&seeded.paths).expect("the freshly written tree must be consistent");
}

#[test]
fn offline_generation_is_reproducible_and_drift_free() {
    let directory = tempfile::tempdir().unwrap();
    let seeded = seeded_paths(directory.path());
    apply_snapshots(&seeded.paths, protocol("Browser"), protocol("Runtime")).unwrap();
    let before: Vec<(PathBuf, Vec<u8>)> = generated_snapshot(&seeded.generated);

    generate(&seeded.paths).unwrap();

    assert_eq!(before, generated_snapshot(&seeded.generated));
    check(&seeded.paths).expect("regeneration from the same snapshot must not drift");
}

#[test]
fn generation_refuses_to_run_while_recovery_artifacts_remain() {
    let directory = tempfile::tempdir().unwrap();
    let seeded = seeded_paths(directory.path());
    apply_snapshots(&seeded.paths, protocol("Browser"), protocol("Runtime")).unwrap();
    let before = generated_snapshot(&seeded.generated);
    // A leftover stage file means an earlier transaction was interrupted and
    // the tree may be mixed; the next run must stop rather than build on it.
    // Artifacts are attributed to a destination by name, so this one is
    // recognizably `mod.rs`'s.
    let artifact = seeded
        .generated
        .join(".shadowdriver-cdp-stage-mod.rs-abandoned");
    fs::write(&artifact, b"half written").unwrap();

    let error = generate(&seeded.paths).expect_err("unresolved artifacts must stop generation");

    let message = error.to_string();
    assert!(
        message.contains(".shadowdriver-cdp-stage-mod.rs-abandoned"),
        "{message}"
    );
    assert_eq!(fs::read(&artifact).unwrap(), b"half written");
    for (path, contents) in before {
        assert_eq!(
            fs::read(&path).unwrap(),
            contents,
            "{} was rewritten",
            path.display()
        );
    }
}

fn generated_snapshot(directory: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut files: Vec<(PathBuf, Vec<u8>)> = fs::read_dir(directory)
        .unwrap()
        .map(|entry| {
            let path = entry.unwrap().path();
            (path.clone(), fs::read(&path).unwrap())
        })
        .collect();
    files.sort();
    files
}

#[test]
fn concurrent_process_lock_refuses_the_facade_update() {
    let directory = tempfile::tempdir().unwrap();
    let seeded = seeded_paths(directory.path());
    let lock_path = seeded
        .paths
        .browser_json()
        .parent()
        .unwrap()
        .join(".shadowdriver-cdp-codegen.lock");
    let reported_lock_path = fs::canonicalize(seeded.paths.browser_json().parent().unwrap())
        .unwrap()
        .join(".shadowdriver-cdp-codegen.lock");
    let ready_path = directory.path().join("lock-ready");
    let release_path = directory.path().join("lock-release");
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--ignored", "--exact", "hold_codegen_lock_for_parent"])
        .env("SHADOWDRIVER_CODEGEN_TEST_LOCK_PATH", &lock_path)
        .env("SHADOWDRIVER_CODEGEN_TEST_READY_PATH", &ready_path)
        .env("SHADOWDRIVER_CODEGEN_TEST_RELEASE_PATH", &release_path)
        .spawn()
        .unwrap();

    wait_for_path(&ready_path);
    let error = apply_snapshots(&seeded.paths, protocol("Browser"), protocol("Runtime"))
        .expect_err("a held cross-process lock must refuse a concurrent update");
    fs::write(&release_path, b"release").unwrap();
    let status = child.wait().unwrap();

    assert!(status.success(), "lock holder failed with {status}");
    assert!(
        matches!(
            error,
            UpdateError::Output(OutputError::TransactionLocked { ref path }) if path == &reported_lock_path
        ),
        "{error:?}"
    );
}

#[test]
fn shared_generated_directory_lock_refuses_update_across_protocol_directories() {
    let directory = tempfile::tempdir().unwrap();
    let seeded = seeded_paths(directory.path());
    let lock_path = seeded.generated.join(".shadowdriver-cdp-codegen.lock");
    let reported_lock_path = fs::canonicalize(&seeded.generated)
        .unwrap()
        .join(".shadowdriver-cdp-codegen.lock");
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&lock_path)
        .unwrap();
    lock.try_lock_exclusive().unwrap();

    let error = apply_snapshots(&seeded.paths, protocol("Browser"), protocol("Runtime"))
        .expect_err("every destination directory must participate in locking");

    assert!(
        matches!(
            error,
            UpdateError::Output(OutputError::TransactionLocked { ref path }) if path == &reported_lock_path
        ),
        "{error:?}"
    );
    lock.unlock().unwrap();
}

#[test]
#[ignore = "subprocess helper"]
fn hold_codegen_lock_for_parent() {
    let lock_path = PathBuf::from(std::env::var_os("SHADOWDRIVER_CODEGEN_TEST_LOCK_PATH").unwrap());
    let ready_path =
        PathBuf::from(std::env::var_os("SHADOWDRIVER_CODEGEN_TEST_READY_PATH").unwrap());
    let release_path =
        PathBuf::from(std::env::var_os("SHADOWDRIVER_CODEGEN_TEST_RELEASE_PATH").unwrap());
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(lock_path)
        .unwrap();
    lock.try_lock_exclusive().unwrap();
    fs::write(ready_path, b"ready").unwrap();
    wait_for_path(&release_path);
    lock.unlock().unwrap();
}

#[test]
fn codegen_exposes_only_the_root_facade() {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let library = fs::read_to_string(manifest.join("src/lib.rs")).unwrap();
    let binary = fs::read_to_string(manifest.join("src/bin/generate.rs")).unwrap();

    for internal in [
        "fetch",
        "generator",
        "ident",
        "output",
        "parser",
        "semantic",
        "snapshot",
        "update",
    ] {
        assert!(
            !library.contains(&format!("pub mod {internal}")),
            "{internal} must not be a public module"
        );
    }
    assert!(!binary.contains("generator::"));
    assert!(!binary.contains("output::"));
    assert!(!binary.contains("parser::"));
}

fn wait_for_path(path: &Path) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !path.exists() {
        assert!(Instant::now() < deadline, "timed out waiting for {path:?}");
        thread::sleep(Duration::from_millis(10));
    }
}
