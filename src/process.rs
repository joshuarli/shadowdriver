// Browser process lifecycle management.
//
// Handles port discovery, PID tracking, process-group termination,
// and deterministic cleanup of managed browser profiles.

use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rustix::process::{Pid, Signal};

#[cfg(unix)]
use rustix::fs::{Dir, Mode, OFlags, open};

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

// macOS libproc — enumerate children of a process without shelling out.
#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn proc_listchildpids(pid: i32, buffer: *mut i32, buffersize: i32) -> i32;
    fn proc_pidinfo(
        pid: i32,
        flavor: u32,
        arg: u64,
        buffer: *mut std::ffi::c_void,
        buffersize: i32,
    ) -> i32;
    fn proc_pid_rusage(pid: i32, flavor: i32, buffer: *mut std::ffi::c_void) -> i32;
}

#[cfg(target_os = "macos")]
#[repr(C)]
struct RusageInfoV2 {
    uuid: [u8; 16],
    user_time: u64,
    system_time: u64,
    _rest: [u64; 16],
}

#[cfg(target_os = "macos")]
#[repr(C)]
struct ProcTaskInfo {
    virtual_size: u64,
    resident_size: u64,
    total_user: u64,
    total_system: u64,
    threads_user: u64,
    threads_system: u64,
    policy: i32,
    faults: i32,
    pageins: i32,
    cow_faults: i32,
    messages_sent: i32,
    messages_received: i32,
    syscalls_mach: i32,
    syscalls_unix: i32,
    csw: i32,
    threadnum: i32,
    numrunning: i32,
    priority: i32,
}

#[cfg(target_os = "macos")]
const PROC_PIDTASKINFO: u32 = 4;

#[cfg(target_os = "macos")]
const RUSAGE_INFO_V2: i32 = 2;

/// Return cumulative user and system CPU time reported by macOS for a process.
#[cfg(target_os = "macos")]
pub fn process_cpu_time_seconds(pid: u32) -> Option<f64> {
    let pid = i32::try_from(pid).ok()?;
    let mut info = std::mem::MaybeUninit::<RusageInfoV2>::uninit();
    let result = unsafe { proc_pid_rusage(pid, RUSAGE_INFO_V2, info.as_mut_ptr().cast()) };
    if result != 0 {
        return None;
    }
    let info = unsafe { info.assume_init() };
    Some((info.user_time + info.system_time) as f64 / 1_000_000_000.0)
}

#[cfg(not(target_os = "macos"))]
pub fn process_cpu_time_seconds(_pid: u32) -> Option<f64> {
    None
}

/// Return the resident memory reported by macOS for a process.
#[cfg(target_os = "macos")]
pub fn process_rss_bytes(pid: u32) -> Option<u64> {
    let pid = i32::try_from(pid).ok()?;
    let mut info = std::mem::MaybeUninit::<ProcTaskInfo>::uninit();
    let size = i32::try_from(std::mem::size_of::<ProcTaskInfo>()).ok()?;
    let result = unsafe { proc_pidinfo(pid, PROC_PIDTASKINFO, 0, info.as_mut_ptr().cast(), size) };
    if result != size {
        return None;
    }
    Some(unsafe { info.assume_init() }.resident_size)
}

#[cfg(not(target_os = "macos"))]
pub fn process_rss_bytes(_pid: u32) -> Option<u64> {
    None
}

/// Count this process's open file descriptors without invoking an external
/// process. `/dev/fd` is available on macOS and Linux.
#[cfg(unix)]
pub fn open_fd_count() -> Option<usize> {
    let fd_dir = open(
        rustix::cstr!("/dev/fd"),
        OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .ok()?;
    let mut dir = Dir::new(fd_dir).ok()?;
    let mut count = 0;
    while let Some(entry) = dir.read() {
        entry.ok()?;
        count += 1;
    }
    Some(count)
}

#[cfg(not(unix))]
pub fn open_fd_count() -> Option<usize> {
    None
}

/// Return every descendant PID of `root_pid` (children, grandchildren, …).
fn descendant_pids(root_pid: u32) -> Vec<u32> {
    let mut all = Vec::new();
    #[cfg(target_os = "macos")]
    {
        let mut stack = vec![root_pid as i32];
        let mut buf = vec![0i32; 256];
        while let Some(pid) = stack.pop() {
            let n = unsafe { proc_listchildpids(pid, buf.as_mut_ptr(), buf.len() as i32 * 4) };
            let count = if n <= 0 { 0 } else { n as usize };
            for &child in &buf[..count.min(buf.len())] {
                if child != 0 {
                    stack.push(child);
                    all.push(child as u32);
                }
            }
        }
    }
    all
}

/// Return a browser process and every observable descendant PID.
///
/// macOS exposes Chromium's process tree through libproc. Other platforms
/// currently return only the supplied root, which keeps callers portable
/// while making the reporting limitation explicit.
pub fn process_tree_pids(root_pid: u32) -> Vec<u32> {
    let mut pids = vec![root_pid];
    pids.extend(descendant_pids(root_pid));
    pids
}

/// Check whether the tracked browser PID is still alive (signal-0 probe).
pub fn browser_pid_alive(profile_dir: &Path) -> bool {
    if let Some(pid) = read_browser_pid(profile_dir) {
        return process_alive(pid);
    }
    false
}

fn process_alive(pid: u32) -> bool {
    let Ok(pid) = i32::try_from(pid) else {
        return false;
    };
    let Some(pid) = Pid::from_raw(pid) else {
        return false;
    };
    rustix::process::test_kill_process(pid).is_ok()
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

/// Kill every descendant of `root_pid` that survived the process-group
/// kill. On macOS, Chromium subprocesses (GPU, renderer, network) can be
/// in a different process group, so killpg() misses them.  Walk the
/// process tree deterministically via `proc_listchildpids` — no `ps`.
///
/// Graceful shutdown (SIGTERM + 2 s wait) was already attempted by the
/// caller, so this sends SIGKILL directly.
fn kill_stragglers(root_pid: u32) {
    for pid in descendant_pids(root_pid) {
        kill_process(pid);
    }
}

fn kill_process(pid: u32) {
    let Ok(pid_i32) = i32::try_from(pid) else {
        return;
    };
    let Some(pid_obj) = Pid::from_raw(pid_i32) else {
        return;
    };
    let _ = rustix::process::kill_process(pid_obj, Signal::KILL);
}

/// Force-terminate a managed browser when the caller cannot run async
/// teardown (for example, the Ctrl-C handler exits the process immediately).
///
/// The emergency PID is captured at pool creation, while the profile marker is
/// the durable source of truth used by normal startup cleanup. Use both when
/// available: a signal can arrive before `browser-pid` is written, or a stale
/// marker can refer to an older process. Descendants are captured before the
/// group kill because macOS can reap the root before `proc_listchildpids` can
/// walk its tree.
pub(crate) fn force_terminate_profile_processes(profile_dir: &Path, emergency_pid: u32) {
    let tracked_pid = read_browser_pid(profile_dir);
    let mut roots = Vec::with_capacity(2);
    if let Some(pid) = tracked_pid {
        roots.push(pid);
    }
    if emergency_pid != 0 && !roots.contains(&emergency_pid) {
        roots.push(emergency_pid);
    }

    for root_pid in roots.iter().copied() {
        let descendants = descendant_pids(root_pid);
        kill_process_group(root_pid);
        for pid in descendants {
            kill_process(pid);
        }
        // Catch children created while the TERM grace period elapsed.
        kill_stragglers(root_pid);
    }

    // This path is only used for a browser process that this pool owns and is
    // about to exit for. A signal-0 probe can report a just-killed macOS root
    // as alive while it is a zombie (there is no Child handle here to reap it),
    // so retaining markers would make every subsequent launch look stale.
    // The group/tree kill above is the authoritative termination attempt;
    // clear the files synchronously before the caller exits.
    clear_browser_pid(profile_dir);
    let _ = fs::remove_file(profile_dir.join("devtools-port"));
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

/// Terminate all browser processes for this profile.
///
/// Kills the process group, then walks the process tree (children,
/// grandchildren, …) via `proc_listchildpids` and kills every straggler
/// that escaped the process group.  Only clears the tracking files after
/// confirming the tracked PID is dead, so a subsequent run can retry if
/// termination fails.
pub fn terminate_profile_processes(profile_dir: &Path) {
    if let Some(pid) = read_browser_pid(profile_dir) {
        kill_process_group(pid);
        kill_stragglers(pid);
    }

    if browser_pid_alive(profile_dir) {
        return;
    }
    clear_browser_pid(profile_dir);
    let _ = fs::remove_file(profile_dir.join("devtools-port"));
}

/// Terminate every shadowdriver-managed browser process that left
/// tracking files behind. Walks the cache directories for profile dirs
/// containing `browser-pid` or `devtools-port` files, then calls
/// `terminate_profile_processes` on each one.
///
/// This is deterministic: every browser shadowdriver launches writes
/// a tracking file. If no tracking file exists, no shadowdriver browser
/// is — or was — running. No `ps` heuristic scanning needed.
pub fn kill_all_managed_browsers() {
    for dir in find_managed_profile_dirs() {
        terminate_profile_processes(&dir);
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    #[test]
    fn process_rss_is_available_for_self() {
        assert!(super::process_rss_bytes(std::process::id()).is_some());
    }
}

/// Walk known cache directories looking for directories that contain
/// tracking files written by a managed browser session (`browser-pid`
/// or `devtools-port`).
///
/// When `SHADOWDRIVER_CACHE_DIR` is set, only that directory is scanned.
/// Test harnesses use this to scope cleanup to their disposable cache.
fn find_managed_profile_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(root) = std::env::var("SHADOWDRIVER_CACHE_DIR") {
        walk_for_tracking_files(&PathBuf::from(root), 3, &mut dirs);
        return dirs;
    }
    let home = std::env::var("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."));
    for root in [
        home.join(".cache").join("shadowdriver"),
        home.join(".cache").join("grab"),
    ] {
        walk_for_tracking_files(&root, 3, &mut dirs);
    }
    dirs
}

fn walk_for_tracking_files(root: &Path, max_depth: usize, out: &mut Vec<PathBuf>) {
    if max_depth == 0 || !root.is_dir() {
        return;
    }
    // If this directory contains a tracking file, it's a profile dir.
    if root.join("browser-pid").exists() || root.join("devtools-port").exists() {
        out.push(root.to_path_buf());
        return;
    }
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.filter_map(|e| e.ok()) {
        let path = entry.path();
        if path.is_dir() && !path.file_name().is_some_and(|n| n == "." || n == "..") {
            walk_for_tracking_files(&path, max_depth - 1, out);
        }
    }
}
