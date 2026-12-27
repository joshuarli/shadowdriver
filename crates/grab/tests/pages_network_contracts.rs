use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

const ADBLOCK_TESTER: &str = "adblock-tester.com";

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "grab-network-{}-{}-{}",
            name,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&path).unwrap();
        TempDir(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run_grab_with_timeout(command: &mut Command, timeout: Duration) -> Output {
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn grab");
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(status) = child.try_wait().expect("poll grab") {
            let mut stdout = Vec::new();
            let mut stderr = Vec::new();
            if let Some(mut pipe) = child.stdout.take() {
                std::io::Read::read_to_end(&mut pipe, &mut stdout).unwrap();
            }
            if let Some(mut pipe) = child.stderr.take() {
                std::io::Read::read_to_end(&mut pipe, &mut stderr).unwrap();
            }
            return Output {
                status,
                stdout,
                stderr,
            };
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("grab timed out after {}s", timeout.as_secs());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn crawl_adblock_tester(temp_dir: &TempDir, ublock: bool) -> String {
    let mut args = vec![
        "--out",
        temp_dir.path().to_str().expect("temporary path is UTF-8"),
        "--force",
        "--single",
    ];
    if !ublock {
        args.push("--no-ublock");
    }
    args.push(ADBLOCK_TESTER);

    let mut command = Command::new(env!("CARGO_BIN_EXE_grab"));
    command.args(args);
    let result = run_grab_with_timeout(&mut command, Duration::from_secs(300));
    assert!(
        result.status.success(),
        "grab failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr),
    );

    let index = temp_dir.path().join(ADBLOCK_TESTER).join("index.html");
    assert!(
        index.is_file(),
        "expected a captured index at {}",
        index.display()
    );
    fs::read_to_string(&index).expect("read captured index")
}

#[test]
#[ignore = "requires Chromium, uBlock Origin, and network access"]
fn test_adblock_tester_completes_with_ublock() {
    let temp_dir = TempDir::new("ublock");
    let html = crawl_adblock_tester(&temp_dir, true);

    assert!(
        html.contains("AdBlock Tester"),
        "captured page is not the adblock tester"
    );
    assert!(
        html.matches("data-status=\"blocked\"").count() >= 10,
        "uBlock result markers are missing"
    );
    assert!(
        !html.contains("data-status=\"unblocked\""),
        "captured page contains unblocked results"
    );
    assert!(
        !html.contains("data-status=\"likelyUnblocked\""),
        "captured page contains likely-unblocked results"
    );
    assert!(
        html.contains("data-status=\"likelyBlocked\""),
        "the likely-blocked result is missing"
    );
}

#[test]
#[ignore = "requires Chromium, uBlock Origin, and network access"]
fn test_adblock_tester_without_ublock_shows_unblocked_results() {
    let temp_dir = TempDir::new("no-ublock");
    let html = crawl_adblock_tester(&temp_dir, false);

    assert!(
        html.contains("data-status=\"unblocked\"")
            || html.contains("data-status=\"likelyUnblocked\""),
        "disabling uBlock did not produce an unblocked result"
    );
}
