#[allow(dead_code)]
#[path = "support/cli_expected.rs"]
mod cli_expected;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::Connection;

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_dir(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "grab-cli-config-{name}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn run_with(home: Option<&Path>, args: &[&str]) -> (i32, String, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_grab"));
    command.args(args).env_remove("RUST_LOG");
    match home {
        Some(home) => {
            command.env("GRAB_HOME", home);
            command.env("HOME", home);
        }
        None => {
            command.env_remove("GRAB_HOME");
            command.env_remove("HOME");
        }
    }
    let output = command.output().expect("run grab");
    (
        output.status.code().unwrap_or(-1),
        String::from_utf8(output.stdout).expect("stdout utf-8"),
        String::from_utf8(output.stderr).expect("stderr utf-8"),
    )
}

fn create_state_db(dir: &Path, entries: &[(&str, &str, &str, &str)]) {
    let db_dir = dir.join("_grab");
    fs::create_dir_all(&db_dir).unwrap();
    let connection = Connection::open(db_dir.join("state.db")).unwrap();
    connection
        .execute_batch(
            "CREATE TABLE IF NOT EXISTS capture_manifest (
                kind TEXT NOT NULL,
                key TEXT NOT NULL,
                url TEXT NOT NULL DEFAULT '',
                final_url TEXT NOT NULL DEFAULT '',
                local_path TEXT NOT NULL DEFAULT '',
                status TEXT NOT NULL,
                referer TEXT NOT NULL DEFAULT '',
                content_hash TEXT NOT NULL DEFAULT '',
                PRIMARY KEY(kind, key)
            );",
        )
        .unwrap();
    for (kind, key, status, hash) in entries {
        connection
            .execute(
                "INSERT INTO capture_manifest(kind, key, status, content_hash) VALUES(?1, ?2, ?3, ?4)",
                rusqlite::params![kind, key, status, hash],
            )
            .unwrap();
    }
}

#[test]
fn test_main_prints_help_and_exits_zero() {
    let root = temp_dir("help");
    let (code, stdout, stderr) = run_with(Some(&root), &["--help"]);
    assert_eq!(code, 0);
    assert_eq!(stdout, cli_expected::HELP);
    assert_eq!(stderr, "");
}

#[test]
fn test_main_reports_parse_errors_and_exits_one() {
    let root = temp_dir("parse-error");
    let (code, stdout, stderr) = run_with(Some(&root), &["--quiet"]);
    assert_eq!(code, 1);
    assert_eq!(stdout, "");
    assert_eq!(
        stderr,
        "grab: at least one WEBSITE is required (try 'grab --help')\nTry 'grab --help' for usage.\n"
    );
    let (code, _, stderr) = run_with(Some(&root), &["--no-such-flag", "https://example.com"]);
    assert_eq!(code, 1);
    assert!(stderr.starts_with("grab: unexpected argument '--no-such-flag'\n"));
}

#[test]
fn test_main_with_no_arguments_prints_help_and_exits_zero() {
    let root = temp_dir("no-args");
    let (code, stdout, _) = run_with(Some(&root), &[]);
    assert_eq!(code, 0);
    assert_eq!(stdout, cli_expected::HELP);
}

#[test]
fn test_main_reports_output_root_errors_the_same_way() {
    let (code, stdout, stderr) =
        run_with(None, &["--full-update", "https://example.com"]);
    assert_eq!(code, 1);
    assert_eq!(stdout, "");
    assert_eq!(
        stderr,
        "grab: no output root: use --out, set GRAB_HOME, or set HOME\nTry 'grab --help' for usage.\n"
    );
}

#[test]
fn test_main_reads_sys_argv_by_default() {
    let root = temp_dir("argv");
    let (code, stdout, _) = run_with(Some(&root), &["--help"]);
    assert_eq!(code, 0);
    assert_eq!(stdout, cli_expected::HELP);
}

#[test]
fn test_diff_dispatch_exit_codes() {
    let root = temp_dir("diff-dispatch");
    let home = root.join("home");
    let first = root.join("a");
    let second = root.join("b");
    let entries = [("page", "https://ex.com/", "visited", "abc")];
    create_state_db(&first, &entries);
    create_state_db(&second, &entries);
    let first_arg = first.to_str().unwrap();
    let second_arg = second.to_str().unwrap();
    let (code, _, _) = run_with(Some(&home), &["diff", first_arg, second_arg]);
    assert_eq!(code, 0);
    let (code, _, _) = run_with(Some(&home), &["diff", "--check", first_arg, second_arg]);
    assert_eq!(code, 0, "an empty diff is a pass");

    fs::remove_dir_all(&second).unwrap();
    create_state_db(&second, &[("page", "https://ex.com/", "visited", "xyz")]);
    let (code, _, _) = run_with(Some(&home), &["diff", "--check", first_arg, second_arg]);
    assert_eq!(code, 1, "--check fails on any difference");
    let (code, _, _) = run_with(Some(&home), &["diff", first_arg, second_arg]);
    assert_eq!(code, 0, "plain diff reports differences but passes");
}

#[test]
fn test_subcommand_failure_exit_codes() {
    let root = temp_dir("subcommand-failure");
    let home = root.join("home");
    let site = root.join("site");
    fs::create_dir_all(site.join("_grab")).unwrap();
    let site_arg = site.to_str().unwrap();
    let (code, stdout, stderr) = run_with(Some(&home), &["status", site_arg]);
    assert_eq!(code, 1);
    assert_eq!(stdout, "");
    assert!(stderr.starts_with("grab status: "), "{stderr}");
    assert!(stderr.contains("state.db"), "{stderr}");
    let (code, stdout, stderr) = run_with(Some(&home), &["explain", site_arg, "key"]);
    assert_eq!(code, 1);
    assert_eq!(stdout, "");
    assert!(stderr.starts_with("grab explain: "), "{stderr}");
    assert!(stderr.contains("state.db"), "{stderr}");
}

#[test]
fn test_check_dispatch_findings_exit_one() {
    let root = temp_dir("check-dispatch");
    let home = root.join("home");
    let broken = root.join("broken");
    fs::create_dir_all(&broken).unwrap();
    fs::write(
        broken.join("index.html"),
        "<html><body><img src=\"missing.png\"></body></html>",
    )
    .unwrap();
    let clean = root.join("clean");
    fs::create_dir_all(&clean).unwrap();
    fs::write(clean.join("index.html"), "<html><body>ok</body></html>").unwrap();
    let broken_arg = broken.to_str().unwrap();
    let clean_arg = clean.to_str().unwrap();
    let (code, stdout, _) = run_with(Some(&home), &["check", "-v", broken_arg]);
    assert_eq!(code, 1);
    assert!(stdout.contains("missing.png"), "{stdout}");
    let (code, _, _) = run_with(Some(&home), &["check", clean_arg]);
    assert_eq!(code, 0);
}

#[test]
#[ignore = "requires local Chromium"]
fn test_verify_dispatch_is_awaited_and_reports_failed_pages() {
    let root = temp_dir("verify-dispatch");
    let home = root.join("home");
    let site = root.join("site");
    fs::create_dir_all(site.join("_grab")).unwrap();
    let site_arg = site.to_str().unwrap();
    let (code, stdout, stderr) = run_with(Some(&home), &["verify", site_arg]);
    assert_eq!(code, 1);
    assert_eq!(stdout, "");
    assert!(stderr.starts_with("grab verify: "), "{stderr}");
}

#[test]
#[ignore = "requires local Chromium"]
fn test_run_dispatch_builds_a_plan_and_runs_the_coordinator() {
    let root = temp_dir("run-dispatch");
    let home = root.join("home");
    let output = Command::new(env!("CARGO_BIN_EXE_grab"))
        .args(["-j", "2", "-q", "--no-ublock", "--single", "http://127.0.0.1:9/"])
        .env("HOME", &home)
        .env("GRAB_HOME", &home)
        .env_remove("RUST_LOG")
        .output()
        .expect("run grab");
    assert_eq!(output.status.code(), Some(0), "{output:?}");
}

#[test]
fn test_run_dispatch_reports_coordinator_errors() {
    let root = temp_dir("coordinator-error");
    let home = root.join("home");
    let (code, stdout, stderr) = run_with(
        Some(&home),
        &["https://example.com/", "https://example.com/about"],
    );
    assert_eq!(code, 1);
    assert_eq!(stdout, "");
    assert!(stderr.starts_with("grab: website arguments "), "{stderr}");
    assert!(stderr.contains("map to the same output directory"), "{stderr}");
}
