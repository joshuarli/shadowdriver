use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_dir(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "grab-cli-subcommands-{name}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn run_grab(home: &Path, args: &[&str]) -> (i32, String, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_grab"))
        .args(args)
        .env("GRAB_HOME", home)
        .env_remove("RUST_LOG")
        .output()
        .expect("run grab");
    (
        output.status.code().unwrap_or(-1),
        String::from_utf8(output.stdout).expect("stdout utf-8"),
        String::from_utf8(output.stderr).expect("stderr utf-8"),
    )
}

fn build_mirror(root: &Path, broken: bool, remote: bool) -> PathBuf {
    let mirror = root.join("example.com");
    let assets = mirror.join("_grab").join("example.com");
    fs::create_dir_all(&assets).unwrap();
    fs::write(assets.join("base.css"), "body { color: #111; }\n").unwrap();
    fs::write(
        assets.join("logo.svg"),
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"8\" height=\"8\"><rect width=\"8\" height=\"8\"/></svg>\n",
    )
    .unwrap();
    let mut link_markup = String::new();
    if broken {
        link_markup.push_str("<img src=\"_grab/example.com/missing.png\" alt=\"gone\">");
    }
    if remote {
        link_markup.push_str("<img src=\"https://cdn.example.net/tracker.png\" alt=\"remote\">");
        link_markup.push_str("<a href=\"https://elsewhere.example/page\">outbound</a>");
    }
    fs::write(
        mirror.join("index.html"),
        format!(
            "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>Fixture</title><link rel=\"stylesheet\" href=\"_grab/example.com/base.css\"></head><body><h1>Fixture</h1><img src=\"_grab/example.com/logo.svg\" alt=\"logo\">{link_markup}</body></html>"
        ),
    )
    .unwrap();
    mirror
}

#[test]
fn test_check_accepts_a_clean_mirror() {
    let root = temp_dir("clean");
    let home = root.join("home");
    let mirror = build_mirror(&root, false, false);
    let mirror_arg = mirror.to_str().unwrap();
    let (code, stdout, stderr) = run_grab(&home, &["check", mirror_arg]);
    assert_eq!(code, 0, "{stdout}{stderr}");
}

#[test]
fn test_check_fails_on_a_broken_local_reference() {
    let root = temp_dir("broken");
    let home = root.join("home");
    let mirror = build_mirror(&root, true, false);
    let mirror_arg = mirror.to_str().unwrap();
    let (code, stdout, _) = run_grab(&home, &["check", mirror_arg]);
    assert_eq!(code, 1);
    assert!(stdout.contains("1 broken local reference"), "{stdout}");
}

#[test]
fn test_check_ignores_remote_references_by_default() {
    let root = temp_dir("remote-default");
    let home = root.join("home");
    let mirror = build_mirror(&root, false, true);
    let mirror_arg = mirror.to_str().unwrap();
    let (code, stdout, stderr) = run_grab(&home, &["check", mirror_arg]);
    assert_eq!(code, 0, "{stdout}{stderr}");
}

#[test]
fn test_check_reports_remote_references_when_asked() {
    let root = temp_dir("remote-asked");
    let home = root.join("home");
    let mirror = build_mirror(&root, false, true);
    let mirror_arg = mirror.to_str().unwrap();
    let (code, stdout, _) = run_grab(&home, &["check", "--include-remote-links", mirror_arg]);
    assert_eq!(code, 1);
    assert!(stdout.contains("1 remote resource dependency"), "{stdout}");
    assert!(stdout.contains("0 remote navigation links"), "{stdout}");
}

#[test]
fn test_check_verbose_lists_findings() {
    let root = temp_dir("verbose");
    let home = root.join("home");
    let mirror = build_mirror(&root, true, false);
    let mirror_arg = mirror.to_str().unwrap();
    let (quiet_code, quiet_stdout, _) = run_grab(&home, &["check", mirror_arg]);
    let (verbose_code, verbose_stdout, _) = run_grab(&home, &["check", "--verbose", mirror_arg]);
    assert_eq!(quiet_code, 1);
    assert_eq!(verbose_code, 1);
    assert!(!quiet_stdout.contains("missing.png"), "{quiet_stdout}");
    assert!(verbose_stdout.contains("missing.png"), "{verbose_stdout}");
}

#[test]
fn test_status_requires_a_state_database() {
    let root = temp_dir("status");
    let home = root.join("home");
    let mirror = build_mirror(&root, false, false);
    let mirror_arg = mirror.to_str().unwrap();
    let (code, _, stderr) = run_grab(&home, &["status", mirror_arg]);
    assert_eq!(code, 1);
    assert!(!stderr.trim().is_empty());
}

#[test]
fn test_help_lists_the_subcommands() {
    let root = temp_dir("help");
    let home = root.join("home");
    let (code, stdout, _) = run_grab(&home, &["--help"]);
    assert_eq!(code, 0);
    for subcommand in ["diff", "status", "check", "explain", "verify"] {
        assert!(stdout.contains(subcommand), "{subcommand}");
    }
}

#[test]
fn test_subcommands_reject_missing_arguments() {
    for subcommand in ["diff", "check", "status", "explain", "verify"] {
        let root = temp_dir("missing-argument");
        let home = root.join("home");
        let (code, _, stderr) = run_grab(&home, &[subcommand]);
        assert_eq!(code, 1, "{subcommand}");
        assert!(stderr.contains("grab"), "{subcommand}: {stderr}");
    }
}
