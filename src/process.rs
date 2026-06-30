// Firefox process lifecycle management.
//
// Handles launch, port discovery, reuse detection, profile cleanup,
// and graceful termination.

use std::fs;
use std::io::Write;
use std::net::TcpListener;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use rustix::process::{Pid, Signal};

use crate::prefs;

pub const BROWSER_ARGS: &[&str] = &[
    "--accept-lang=en-US,en",
    "--crashreporter",
    "--height=1080",
    "--new-instance",
    "--width=1920",
];

/// Profile paths managed for the isolated browser profile.
pub struct ProfilePaths {
    pub root: PathBuf,
    pub port_file: PathBuf,
    pub log_file: PathBuf,
}

impl ProfilePaths {
    pub fn new(root: PathBuf) -> Self {
        ProfilePaths {
            port_file: root.join("bidi-port"),
            log_file: root.join("firefox.log"),
            root,
        }
    }
}

/// Bind an ephemeral port, release it, and return the port number.
pub fn free_port() -> Result<u16, String> {
    let listener =
        TcpListener::bind("127.0.0.1:0").map_err(|e| format!("bind ephemeral port: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("get port: {e}"))?
        .port();
    drop(listener);
    Ok(port)
}

/// Launch Firefox with the given profile and port.
pub fn launch_firefox(
    binary: &Path,
    profile_dir: &Path,
    port: u16,
    headless: bool,
    http_only: bool,
) -> Result<Child, String> {
    // Ensure profile directory exists.
    fs::create_dir_all(profile_dir).map_err(|e| format!("create profile dir: {e}"))?;

    // Clean stale locks and caches.
    cleanup_stale_locks(profile_dir);
    cleanup_caches(profile_dir);

    // Check no orphan process is running with this profile.
    if let Some(pid) = read_browser_pid(profile_dir)
        && browser_pid_alive(profile_dir)
        && read_port_file(profile_dir).is_none()
    {
        return Err(format!(
            "Firefox process already running with profile {} but no BiDi port. \
             Kill it first: kill {pid}",
            profile_dir.display(),
        ));
    }

    // Write preferences to the profile.
    prefs::write_prefs(profile_dir, http_only).map_err(|e| format!("write prefs: {e}"))?;

    // Open log file.
    let log = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(profile_dir.join("firefox.log"))
        .map_err(|e| format!("open log: {e}"))?;

    // Build args.
    let mut args: Vec<String> = Vec::new();
    if headless {
        args.push("--headless".into());
    }
    for a in BROWSER_ARGS {
        args.push(a.to_string());
    }
    args.push("--profile".into());
    args.push(profile_dir.to_string_lossy().to_string());
    args.push("--remote-debugging-port".into());
    args.push(port.to_string());
    args.push("--browser".into());

    let child = Command::new(binary)
        .process_group(0)
        .args(&args)
        .stdout(Stdio::from(
            log.try_clone().map_err(|e| format!("clone log: {e}"))?,
        ))
        .stderr(Stdio::from(log))
        .stdin(Stdio::null())
        .spawn()
        .map_err(|e| format!("spawn Firefox: {e} (tried {})", binary.display()))?;

    tracing::info!(
        "Launched Firefox with profile {}, port {port}",
        profile_dir.display()
    );
    Ok(child)
}

/// Poll the BiDi endpoint until it responds or deadline is exceeded.
pub async fn poll_bidi(port: u16, timeout: Duration) -> Result<(), String> {
    let deadline = tokio::time::Instant::now() + timeout;

    loop {
        if tokio::time::Instant::now() > deadline {
            return Err(format!(
                "timed out waiting for BiDi endpoint on port {port} after {:?}",
                timeout
            ));
        }

        // Try a WebSocket connection without starting a BiDi session.
        match crate::bidi::BidiConnection::connect_ws(port).await {
            Ok(_conn) => {
                return Ok(());
            }
            Err(e) => {
                tracing::debug!("BiDi poll on port {port}: {e}");
            }
        }

        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// Try to read an existing port from a previous run.
pub fn read_existing_port(profile_dir: &Path) -> Option<u16> {
    // Check process listing first for a port.
    if let Some(port) = read_bidi_port_from_processes(profile_dir) {
        return Some(port);
    }
    // Then check the port file.
    if let Some(port) = read_port_file(profile_dir)
        && port_owned_by_profile_process(port, profile_dir)
    {
        return Some(port);
    }
    None
}

pub fn read_port_file(profile_dir: &Path) -> Option<u16> {
    let path = profile_dir.join("bidi-port");
    let data = fs::read_to_string(&path).ok()?;
    data.trim().parse().ok()
}

fn read_bidi_port_from_processes(profile_dir: &Path) -> Option<u16> {
    let profile_str = profile_dir.to_string_lossy();
    // On macOS, we scan `ps ax` for processes with --remote-debugging-port in
    // their command line.
    if let Ok(output) = Command::new("ps")
        .args(["ax", "-o", "pid=,command="])
        .output()
    {
        let stdout = String::from_utf8_lossy(&output.stdout);
        for line in stdout.lines() {
            if line.contains(&*profile_str) {
                // Look for --remote-debugging-port <port> in the command line.
                if let Some(port) = extract_debug_port(line) {
                    return Some(port);
                }
            }
        }
    }
    None
}

fn extract_debug_port(cmdline: &str) -> Option<u16> {
    let parts: Vec<&str> = cmdline.split_whitespace().collect();
    for i in 0..parts.len().saturating_sub(1) {
        if parts[i] == "--remote-debugging-port" {
            return parts.get(i + 1)?.parse().ok();
        }
    }
    for part in parts {
        if let Some(port) = part.strip_prefix("--remote-debugging-port=") {
            return port.parse().ok();
        }
    }
    None
}

pub fn port_owned_by_profile_process(port: u16, profile_dir: &Path) -> bool {
    // Fast path: if the saved browser PID is alive, the port is valid.
    if browser_pid_alive(profile_dir) {
        return true;
    }
    // Fall back to `ps` for code paths that haven't saved the PID.
    let profile_str = profile_dir.to_string_lossy();
    if let Ok(output) = Command::new("ps")
        .args(["ax", "-o", "pid=,command="])
        .output()
    {
        let stdout = String::from_utf8_lossy(&output.stdout);
        for line in stdout.lines() {
            if line.contains(&*profile_str) && line.contains(&port.to_string()) {
                return true;
            }
        }
    }
    false
}

/// Get PIDs of processes whose command line contains the profile directory.
pub fn profile_process_pids(profile_dir: &Path) -> Vec<u32> {
    let profile_str = profile_dir.to_string_lossy();
    let mut pids = Vec::new();
    if let Ok(output) = Command::new("ps")
        .args(["ax", "-o", "pid=,command="])
        .output()
    {
        let stdout = String::from_utf8_lossy(&output.stdout);
        for line in stdout.lines() {
            if line.contains(&*profile_str)
                && let Some(pid_str) = line.split_whitespace().next()
                && let Ok(pid) = pid_str.parse()
            {
                pids.push(pid);
            }
        }
    }
    pids
}

/// Check whether the browser saved for this profile is still alive.
pub fn browser_pid_alive(profile_dir: &Path) -> bool {
    if let Some(pid) = read_browser_pid(profile_dir) {
        let Ok(pid) = i32::try_from(pid) else {
            return false;
        };
        let Some(pid) = Pid::from_raw(pid) else {
            return false;
        };
        return rustix::process::test_kill_process(pid).is_ok();
    }
    // Fall back to `ps` for code paths that haven't been updated to
    // save the browser PID yet.
    !profile_process_pids(profile_dir).is_empty()
}

/// Clean up stale lock files from a previous crashed session.
pub fn cleanup_stale_locks(profile_dir: &Path) {
    if !browser_pid_alive(profile_dir) {
        for lock in &[".parentlock", "lock"] {
            let path = profile_dir.join(lock);
            let _ = fs::remove_file(&path);
        }
    }
}

/// Clean profile caches to reduce startup time and avoid stale state.
pub fn cleanup_caches(profile_dir: &Path) {
    if browser_pid_alive(profile_dir) {
        return;
    }
    for dir in &["cache2", "startupCache", "sessionstore-backups"] {
        let path = profile_dir.join(dir);
        let _ = fs::remove_dir_all(&path);
    }
    // Remove sessionstore files.
    if let Ok(entries) = fs::read_dir(profile_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with("sessionstore") {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

/// Kill a process and every subprocess spawned by it by signalling the
/// entire process group. Requires the process to have been spawned with
/// `.process_group(0)` so it is the group leader (PGID == PID).
///
/// Sends SIGTERM to the group, waits 2 s for graceful shutdown, then
/// follows up with SIGKILL. The caller should `child.wait()` afterwards
/// to reap the zombie.
pub fn kill_process_group(leader_pid: u32) {
    let Ok(pid) = i32::try_from(leader_pid) else {
        return;
    };
    let Some(pgid) = Pid::from_raw(pid) else {
        return;
    };
    let _ = rustix::process::kill_process_group(pgid, Signal::TERM);
    std::thread::sleep(Duration::from_secs(2));
    let _ = rustix::process::kill_process_group(pgid, Signal::KILL);
}

/// Fallback kill for any browser processes that survived the process-group
/// kill. On macOS, Chromium subprocesses (GPU, renderer, network, utility)
/// can be in a different process group than the main browser, so they never
/// receive signals sent via killpg(). Scan `ps` for every process whose
/// command line references the profile directory and SIGKILL any survivors.
///
/// Graceful shutdown (SIGTERM + 2 s wait) was already attempted by the
/// caller, so this sends SIGKILL directly.
fn kill_profile_processes_ps_fallback(profile_dir: &Path) {
    let pids = profile_process_pids(profile_dir);
    for pid in pids {
        let Ok(pid) = i32::try_from(pid) else {
            continue;
        };
        let Some(pid) = Pid::from_raw(pid) else {
            continue;
        };
        let _ = rustix::process::kill_process(pid, Signal::KILL);
    }
}

/// Persist the browser PID so the next launch can kill a stale process
/// group without scanning `ps`.
pub fn save_browser_pid(profile_dir: &Path, pid: u32) {
    let _ = fs::write(profile_dir.join("browser-pid"), pid.to_string());
}

fn read_browser_pid(profile_dir: &Path) -> Option<u32> {
    fs::read_to_string(profile_dir.join("browser-pid"))
        .ok()?
        .trim()
        .parse()
        .ok()
}

fn clear_browser_pid(profile_dir: &Path) {
    let _ = fs::remove_file(profile_dir.join("browser-pid"));
}

/// Terminate all browser processes using this profile.
pub fn terminate_profile_processes(profile_dir: &Path) {
    if let Some(pid) = read_browser_pid(profile_dir) {
        kill_process_group(pid);
    }
    clear_browser_pid(profile_dir);

    // Fallback: individually kill any processes that survived the
    // process-group kill (e.g. Chromium subprocesses on macOS that
    // are in a different process group).
    kill_profile_processes_ps_fallback(profile_dir);

    // Clean up after termination.
    cleanup_stale_locks(profile_dir);
    cleanup_caches(profile_dir);
    clear_bidi_port(profile_dir);
}

/// Clear the BiDi port tracking files.
pub fn clear_bidi_port(profile_dir: &Path) {
    let _ = fs::remove_file(profile_dir.join("bidi-port"));
    let _ = fs::remove_file(profile_dir.join("WebDriverBiDiServer.json"));
}

/// Save the BiDi port to the tracking file.
pub fn save_bidi_port(profile_dir: &Path, port: u16) -> Result<(), String> {
    let path = profile_dir.join("bidi-port");
    let mut f = fs::File::create(&path).map_err(|e| format!("create port file: {e}"))?;
    write!(f, "{port}").map_err(|e| format!("write port: {e}"))?;
    Ok(())
}
