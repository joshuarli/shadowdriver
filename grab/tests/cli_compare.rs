#[allow(dead_code)]
#[path = "support/cli_expected.rs"]
mod cli_expected;

use std::process::Command;

fn run(args: &[&str]) -> (i32, String, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_grab"))
        .args(args)
        .env("GRAB_HOME", "/tmp/grab-compare-home")
        .env_remove("RUST_LOG")
        .output()
        .expect("run grab");
    (
        output.status.code().unwrap_or(-1),
        String::from_utf8(output.stdout).expect("stdout utf-8"),
        String::from_utf8(output.stderr).expect("stderr utf-8"),
    )
}

#[test]
fn test_cli_matches_python_reference() {
    for (args, expected_stdout, expected_stderr, expected_code) in cli_expected::CASES {
        let (code, stdout, stderr) = run(args);
        assert_eq!(code, *expected_code, "exit code for {args:?}");
        assert_eq!(stdout, *expected_stdout, "stdout for {args:?}");
        assert_eq!(stderr, *expected_stderr, "stderr for {args:?}");
    }
}

#[test]
fn test_help_matches_python_reference() {
    for args in [&[][..], &["-h"][..], &["--help"][..]] {
        let (code, stdout, stderr) = run(args);
        assert_eq!(code, 0, "{args:?}");
        assert_eq!(stdout, cli_expected::HELP, "{args:?}");
        assert_eq!(stderr, "", "{args:?}");
    }
}

#[test]
fn test_subcommand_help_matches_python_reference() {
    for (name, expected) in cli_expected::COMMAND_HELP {
        for flag in ["-h", "--help"] {
            let (code, stdout, stderr) = run(&[name, flag]);
            assert_eq!(code, 0, "{name} {flag}");
            assert_eq!(stdout, *expected, "{name} {flag}");
            assert_eq!(stderr, "", "{name} {flag}");
        }
    }
}
