#[allow(dead_code)]
#[path = "support/cli_expected.rs"]
mod cli_expected;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_dir(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "grab-cli-help-{name}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&path);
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

const SUBCOMMANDS: [&str; 7] = [
    "diff", "check", "status", "explain", "verify", "export", "sitemap",
];
const MAINTAINER: &str = "Maintained by Joshua Li: https://github.com/joshuarli/shadowdriver";

fn build_mirror(root: &Path) -> PathBuf {
    let mirror = root.join("example.com");
    let assets = mirror.join("_grab").join("example.com");
    fs::create_dir_all(&assets).unwrap();
    fs::write(assets.join("base.css"), "body { color: #111; }\n").unwrap();
    fs::write(
        assets.join("logo.svg"),
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"8\" height=\"8\"><rect width=\"8\" height=\"8\"/></svg>\n",
    )
    .unwrap();
    fs::write(
        mirror.join("index.html"),
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>Fixture</title><link rel=\"stylesheet\" href=\"_grab/example.com/base.css\"></head><body><h1>Fixture</h1><img src=\"_grab/example.com/logo.svg\" alt=\"logo\"></body></html>",
    )
    .unwrap();
    mirror
}

fn command_help(name: &str) -> &'static str {
    let help = cli_expected::COMMAND_HELP
        .iter()
        .find(|(candidate, _)| *candidate == name)
        .map(|(_, help)| *help)
        .unwrap();
    help.strip_suffix('\n').unwrap_or(help)
}

fn run_ok(home: &Path, args: &[&str]) -> (String, String) {
    let (code, stdout, stderr) = run_grab(home, args);
    assert_eq!(code, 0, "{args:?}: {stderr}");
    (stdout, stderr)
}

#[test]
fn test_primary_help_prints_to_stdout() {
    for flag in ["-h", "--help"] {
        let root = temp_dir("primary");
        let home = root.join("home");
        let (stdout, stderr) = run_ok(&home, &[flag]);
        assert_eq!(stdout, cli_expected::HELP);
        assert_eq!(stderr, "");
        assert!(!home.exists(), "help must not create the mirror parent");
    }
}

#[test]
fn test_bare_invocation_prints_the_same_help_as_dash_h() {
    let root = temp_dir("bare");
    let home = root.join("home");
    let (bare_code, bare_stdout, bare_stderr) = run_grab(&home, &[]);
    let (flag_code, flag_stdout, _) = run_grab(&home, &["-h"]);
    assert_eq!(bare_code, 0);
    assert_eq!(flag_code, 0);
    assert_eq!(bare_stdout, flag_stdout);
    assert_eq!(bare_stderr, "");
}

#[test]
fn test_every_subcommand_help_works_without_arguments_state_or_browser() {
    for subcommand in SUBCOMMANDS {
        for flag in ["-h", "--help"] {
            let root = temp_dir("subcommand");
            let home = root.join("home");
            let (stdout, stderr) = run_ok(&home, &[subcommand, flag]);
            assert_eq!(stdout, format!("{}\n", command_help(subcommand)));
            assert!(stdout.starts_with(&format!("Usage: grab {subcommand}")));
            assert!(stdout.contains("Example:"));
            assert!(stdout.contains("grab --help"));
            assert!(stdout.contains("-h, --help"));
            assert!(!stdout.contains(MAINTAINER));
            assert_eq!(stderr, "");
            assert!(!home.exists());
        }
    }
}

#[test]
fn test_subcommand_help_wins_over_missing_and_extra_arguments() {
    for subcommand in SUBCOMMANDS {
        let root = temp_dir("subcommand-extra");
        let home = root.join("home");
        let (stdout, _) = run_ok(&home, &[subcommand, "-h", "extra", "more", "operands"]);
        assert!(stdout.starts_with(&format!("Usage: grab {subcommand}")));
    }
}

#[test]
fn test_help_after_a_website_still_prints_help() {
    let root = temp_dir("after-website");
    let home = root.join("home");
    let (stdout, _) = run_ok(&home, &["https://example.com", "--help"]);
    assert_eq!(stdout, cli_expected::HELP);
}

#[test]
fn test_footer_appears_only_in_primary_help() {
    let root = temp_dir("footer");
    let home = root.join("home");
    let mirror = build_mirror(&root);
    let mirror_text = mirror.to_str().unwrap();
    let (check_code, check_stdout, check_stderr) = run_grab(&home, &["check", mirror_text]);
    let (_, error_stdout, error_stderr) = run_grab(&home, &["--no-such-option"]);
    assert_eq!(check_code, 0);
    assert!(!check_stdout.contains(MAINTAINER));
    assert!(!check_stderr.contains(MAINTAINER));
    assert!(!error_stdout.contains(MAINTAINER));
    assert!(!error_stderr.contains(MAINTAINER));
    for subcommand in SUBCOMMANDS {
        assert!(!command_help(subcommand).contains(MAINTAINER));
    }
}

#[test]
fn test_usage_errors_name_the_argument_suggest_help_and_exit_one() {
    let cases: [(&[&str], &str); 6] = [
        (&["--no-such-option", "https://example.com"], "--no-such-option"),
        (&["--jobs", "zero", "https://example.com"], "--jobs"),
        (&["--quiet"], "WEBSITE"),
        (&["diff", "only-one-root"], "diff"),
        (&["check"], "check"),
        (&["status", "root", "--bogus"], "status"),
    ];
    for (args, needle) in cases {
        let root = temp_dir("usage");
        let home = root.join("home");
        let (code, stdout, stderr) = run_grab(&home, args);
        assert_eq!(code, 1, "{args:?}");
        assert_eq!(stdout, "", "{args:?}");
        assert!(stderr.contains(needle), "{args:?}: {stderr}");
        assert!(stderr.contains("grab --help"), "{args:?}: {stderr}");
        assert!(!stderr.contains("Traceback"), "{args:?}: {stderr}");
    }
}
