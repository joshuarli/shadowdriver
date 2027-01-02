use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal};

#[cfg(unix)]
use rustix::fs::{Dir, Mode, OFlags, open};
#[cfg(unix)]
use std::os::unix::fs::MetadataExt as _;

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
    // SAFETY: `info` is a writable `rusage_info_v2`-sized buffer and `RUSAGE_INFO_V2` selects that struct.
    let result = unsafe { proc_pid_rusage(pid, RUSAGE_INFO_V2, info.as_mut_ptr().cast()) };
    if result != 0 {
        return None;
    }
    // SAFETY: `proc_pid_rusage` returned 0 after writing a `rusage_info_v2` into `info`.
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
    // SAFETY: `info` is a writable `proc_taskinfo` buffer and `size` is that buffer's byte length.
    let result = unsafe { proc_pidinfo(pid, PROC_PIDTASKINFO, 0, info.as_mut_ptr().cast(), size) };
    if result != size {
        return None;
    }
    // SAFETY: `proc_pidinfo` returned `size_of::<ProcTaskInfo>()`, so `info` is initialized.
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
            // SAFETY: `buf` holds 256 `i32`s and the size argument is that buffer's byte length.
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
    #[cfg(target_os = "linux")]
    {
        let mut stack = vec![root_pid];
        while let Some(parent) = stack.pop() {
            let Ok(entries) = fs::read_dir("/proc") else {
                break;
            };
            for entry in entries.flatten() {
                let Some(pid) = entry
                    .file_name()
                    .to_str()
                    .and_then(|name| name.parse::<u32>().ok())
                else {
                    continue;
                };
                let Ok(stat) = fs::read_to_string(entry.path().join("stat")) else {
                    continue;
                };
                let ppid = stat
                    .rsplit_once(')')
                    .and_then(|(_, fields)| fields.split_whitespace().nth(1))
                    .and_then(|value| value.parse::<u32>().ok());
                if ppid == Some(parent) && !all.contains(&pid) {
                    all.push(pid);
                    stack.push(pid);
                }
            }
        }
    }
    all
}

/// Return a browser process and every observable descendant PID.
///
/// macOS reads libproc and Linux reads /proc before the parent exits.
pub fn process_tree_pids(root_pid: u32) -> Vec<u32> {
    let mut pids = vec![root_pid];
    pids.extend(descendant_pids(root_pid));
    pids
}

// PID files are rendezvous hints, never authority to signal a process. Read
// kernel-provided executable and argv and require an exact browser/profile pair.
#[cfg(target_os = "macos")]
fn process_identity(pid: u32) -> Option<(PathBuf, Vec<Vec<u8>>)> {
    unsafe extern "C" {
        fn proc_pidpath(pid: i32, buffer: *mut std::ffi::c_void, size: u32) -> i32;
    }
    use std::os::unix::ffi::OsStringExt;
    let mut executable = vec![0u8; 4096];
    // SAFETY: `proc_pidpath` writes at most 4096 bytes into `executable`.
    let size = unsafe {
        proc_pidpath(
            i32::try_from(pid).ok()?,
            executable.as_mut_ptr().cast(),
            4096,
        )
    };
    if size <= 0 {
        return None;
    }
    executable.truncate(executable.iter().position(|b| *b == 0)?);
    Some((
        PathBuf::from(std::ffi::OsString::from_vec(executable)),
        process_args(pid)?,
    ))
}

/// Arguments of a running process; `None` once it has exited.
#[cfg(target_os = "macos")]
fn process_args(pid: u32) -> Option<Vec<Vec<u8>>> {
    unsafe extern "C" {
        fn sysctl(
            name: *mut i32,
            len: u32,
            old: *mut std::ffi::c_void,
            old_len: *mut usize,
            new: *mut std::ffi::c_void,
            new_len: usize,
        ) -> i32;
    }
    let pid = i32::try_from(pid).ok()?;
    let mut name = [1, 49, pid]; // CTL_KERN, KERN_PROCARGS2
    let mut data = vec![0u8; 1024 * 1024];
    let mut len = data.len();
    // SAFETY: `sysctl` writes at most `data.len()` bytes through `old` and updates `len`.
    let status = unsafe {
        sysctl(
            name.as_mut_ptr(),
            3,
            data.as_mut_ptr().cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    if status != 0 || len < 4 {
        return None;
    }
    data.truncate(len);
    let argc = i32::from_ne_bytes(data[..4].try_into().ok()?);
    let mut offset = 4 + data[4..].iter().position(|b| *b == 0)?;
    while data.get(offset) == Some(&0) {
        offset += 1;
    }
    Some(
        data[offset..]
            .split(|b| *b == 0)
            .take(usize::try_from(argc).ok()?)
            .map(|arg| arg.to_vec())
            .collect(),
    )
}

#[cfg(target_os = "linux")]
fn process_identity(pid: u32) -> Option<(PathBuf, Vec<Vec<u8>>)> {
    let executable = fs::read_link(format!("/proc/{pid}/exe")).ok()?;
    Some((executable, process_args(pid)?))
}

/// Arguments of a running process; empty or `None` once it has exited.
#[cfg(target_os = "linux")]
fn process_args(pid: u32) -> Option<Vec<Vec<u8>>> {
    let args = fs::read(format!("/proc/{pid}/cmdline"))
        .ok()?
        .split(|b| *b == 0)
        .filter(|arg| !arg.is_empty())
        .map(|arg| arg.to_vec())
        .collect();
    Some(args)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn process_identity(_pid: u32) -> Option<(PathBuf, Vec<Vec<u8>>)> {
    None
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn process_args(_pid: u32) -> Option<Vec<Vec<u8>>> {
    None
}

fn owns_profile(executable: &Path, args: &[Vec<u8>], profile: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let browser = executable.file_name().is_some_and(|name| {
        matches!(
            name.as_bytes(),
            b"Chromium"
                | b"Google Chrome"
                | b"Google Chrome for Testing"
                | b"Google Chrome Canary"
                | b"Microsoft Edge"
                | b"Helium"
                | b"chrome"
                | b"chromium"
                | b"chromium-browser"
                | b"google-chrome"
                | b"google-chrome-stable"
                | b"microsoft-edge"
                | b"helium"
        )
    });
    let profile = profile.as_os_str().as_bytes();
    let profiles: Vec<_> = args
        .iter()
        .enumerate()
        .filter_map(|(index, arg)| {
            if let Some(value) = arg.strip_prefix(b"--user-data-dir=") {
                Some(value)
            } else if arg == b"--user-data-dir" {
                Some(args.get(index + 1).map(Vec::as_slice).unwrap_or_default())
            } else {
                None
            }
        })
        .collect();
    browser
        && !args
            .iter()
            .any(|arg| arg == b"--type" || arg.starts_with(b"--type="))
        && profiles.len() == 1
        && profiles[0] == profile
}

pub(crate) fn validate_browser_launch(
    profile: &Path,
    binary: &Path,
    expected_args: &[String],
) -> Result<(), String> {
    let pid = read_browser_pid(profile).ok_or("managed browser PID is missing")?;
    let (executable, args) =
        process_identity(pid).ok_or("managed browser process identity is unavailable")?;
    if !owns_profile(&executable, &args, profile) {
        return Err("managed browser PID no longer owns the profile".into());
    }
    let copied = app_copy(binary, expected_args)?.is_some_and(|copy| {
        executable.canonicalize().is_ok_and(|executable| copy.contains(&executable))
    });
    let binary = if copied { &executable } else { binary };
    validate_launch_identity(&executable, &args, binary, expected_args)
}

/// The copy of a macOS app that headless browsers run, one per app version.
///
/// macOS sends "open this app" (a Dock click, a link) to any process running
/// from the app, headless ones included, and a headless browser activated this
/// way keeps taking the user's focus. To macOS, a copy at another path is a
/// different app. On APFS the copy shares its blocks with the original.
struct AppCopy {
    app: PathBuf,
    /// Holds one directory per version.
    versions: PathBuf,
    /// `NAME.app/Contents/MacOS/NAME`
    executable: PathBuf,
}

impl AppCopy {
    /// `None` for a binary outside an app.
    fn new(binary: &Path, cache: &Path) -> Option<Self> {
        let binary = binary.canonicalize().ok()?;
        let app = binary.ancestors().nth(3)?;
        if app.extension()? != "app" {
            return None;
        }
        Some(Self {
            app: app.to_path_buf(),
            versions: cache.join("apps").join(app.file_stem()?),
            executable: binary.strip_prefix(app.parent()?).ok()?.to_path_buf(),
        })
    }

    /// Whether `executable` is this app's copy, of any version: an update must
    /// not disown a warm browser.
    fn contains(&self, executable: &Path) -> bool {
        let by_path = self.versions.canonicalize().is_ok_and(|versions| {
            executable.strip_prefix(versions).is_ok_and(|path| {
                path.components().skip(1).eq(self.executable.components())
            })
        });
        by_path
            || fs::read_dir(&self.versions).is_ok_and(|versions| {
                versions.filter_map(Result::ok).any(|version| {
                    same_file(executable, &version.path().join(&self.executable)).unwrap_or(false)
                })
            })
    }

    /// Returns the executable of the installed version's copy, making it first
    /// and dropping other versions when it is missing.
    fn prepare(&self) -> std::io::Result<PathBuf> {
        let version = crate::provenance::sha256_hex(&fs::read(self.app.join("Contents/Info.plist"))?);
        let current = self.versions.join(&version);
        if !current.exists() {
            let stale: Vec<_> = fs::read_dir(&self.versions)
                .map(|entries| entries.filter_map(Result::ok).map(|entry| entry.path()).collect())
                .unwrap_or_default();
            // Staged outside `versions`, where another process would drop it.
            let staged = self.versions.with_extension(format!("{}.new", std::process::id()));
            fs::create_dir_all(&self.versions)?;
            fs::create_dir_all(&staged)?;
            let output = std::process::Command::new("/bin/cp")
                .arg("-cR")
                .args([&self.app, &staged])
                .output()?;
            let placed = if output.status.success() {
                fs::rename(&staged, &current)
            } else {
                Err(std::io::Error::other(
                    String::from_utf8_lossy(&output.stderr).trim().to_owned(),
                ))
            };
            if let Err(error) = placed {
                fs::remove_dir_all(&staged)?;
                // Another process may have placed the same version first.
                if !current.exists() {
                    return Err(error);
                }
            }
            for path in stale.iter().filter(|path| **path != current) {
                fs::remove_dir_all(path)?;
            }
        }
        Ok(current.join(&self.executable))
    }
}

/// The copy to run with `args`, if they call for one.
fn app_copy(binary: &Path, args: &[String]) -> Result<Option<AppCopy>, String> {
    if !cfg!(target_os = "macos") || !args.iter().any(|arg| arg == "--headless=new") {
        return Ok(None);
    }
    let cache = crate::ublock::cache_dir().map_err(|error| error.to_string())?;
    Ok(AppCopy::new(binary, &cache))
}

/// The executable to start for `binary`.
pub(crate) fn launch_executable(binary: &Path, args: &[String]) -> Result<PathBuf, String> {
    let Some(copy) = app_copy(binary, args)? else {
        return Ok(binary.to_path_buf());
    };
    copy.prepare()
        .map_err(|error| format!("copy {} for headless use: {error}", copy.app.display()))
}

/// Whether two paths name one file. Chromium on macOS hard-links its executable
/// into a code-signing clone, and the system may report the running process
/// under either path.
fn same_file(left: &Path, right: &Path) -> std::io::Result<bool> {
    let (left, right) = (fs::metadata(left)?, fs::metadata(right)?);
    Ok((left.dev(), left.ino()) == (right.dev(), right.ino()))
}

fn validate_launch_identity(
    executable: &Path,
    args: &[Vec<u8>],
    binary: &Path,
    expected_args: &[String],
) -> Result<(), String> {
    let same = same_file(executable, binary)
        .map_err(|error| format!("identify the running Chromium executable: {error}"))?;
    if !same {
        return Err(format!(
            "managed browser runs {}, not the requested {}",
            executable.display(),
            binary.display()
        ));
    }
    let expected: Vec<Vec<u8>> = expected_args
        .iter()
        .map(|arg| arg.as_bytes().to_vec())
        .collect();
    if args.get(1..) != Some(expected.as_slice()) {
        return Err("managed browser launch policy differs from the requested policy; close the warm browser explicitly before changing policy".into());
    }
    Ok(())
}

fn profile_pid_owned(pid: u32, profile: &Path) -> bool {
    process_identity(pid)
        .is_some_and(|(executable, args)| owns_profile(&executable, &args, profile))
}

fn kill_profile_group(pid: u32, profile: &Path) {
    if !profile_pid_owned(pid, profile) {
        return;
    }
    let Some(group) = i32::try_from(pid).ok().and_then(Pid::from_raw) else {
        return;
    };
    let tree = process_tree(pid);
    let _ = rustix::process::kill_process_group(group, Signal::TERM);
    wait_for_exit(&tree);
    if profile_pid_owned(pid, profile) {
        let _ = rustix::process::kill_process_group(group, Signal::KILL);
    }
}

/// Enumerate only Chromium browser roots using the exact profile argument.
pub fn profile_process_commands(profile: &Path) -> Vec<String> {
    let output = match std::process::Command::new("ps")
        .args(["ax", "-o", "pid="])
        .output()
    {
        Ok(output) if output.status.success() => output,
        Ok(output) => {
            tracing::error!(status = %output.status, "enumerate Chromium processes failed");
            return Vec::new();
        }
        Err(error) => {
            tracing::error!(%error, "enumerate Chromium processes failed");
            return Vec::new();
        }
    };
    String::from_utf8_lossy(&output.stdout)
        .split_whitespace()
        .filter_map(|pid| {
            let pid = pid.parse::<u32>().ok()?;
            let (executable, args) = process_identity(pid)?;
            if !owns_profile(&executable, &args, profile) {
                return None;
            }
            Some(format!(
                "{pid} {}",
                args.iter()
                    .map(|arg| String::from_utf8_lossy(arg))
                    .collect::<Vec<_>>()
                    .join(" ")
            ))
        })
        .collect()
}

/// Check whether the tracked browser PID is still alive (signal-0 probe).
pub fn browser_pid_alive(profile_dir: &Path) -> bool {
    if let Some(pid) = read_browser_pid(profile_dir) {
        return process_alive(pid) && profile_pid_owned(pid, profile_dir);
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
/// Sends SIGTERM to the group, waits up to 2 s for graceful shutdown, then
/// follows up with SIGKILL. The caller should `child.wait()` afterwards
/// to reap the zombie.
pub fn kill_process_group(leader_pid: u32) {
    let Ok(pid) = i32::try_from(leader_pid) else {
        return;
    };
    let Some(pgid) = Pid::from_raw(pid) else {
        return;
    };
    let tree = process_tree(leader_pid);
    let _ = rustix::process::kill_process_group(pgid, Signal::TERM);
    wait_for_exit(&tree);
    let _ = rustix::process::kill_process_group(pgid, Signal::KILL);
}

/// Kill every descendant of `root_pid` that survived the process-group
/// kill. On macOS, Chromium subprocesses (GPU, renderer, network) can be
/// in a different process group, so killpg() misses them.  Walk the
/// process tree deterministically via `proc_listchildpids` — no `ps`.
///
/// Graceful shutdown (SIGTERM and a bounded wait) was already attempted by the
/// caller, so this sends SIGKILL directly.
fn kill_stragglers(root_pid: u32) {
    for descendant in descendant_processes(root_pid) {
        kill_descendant_process(&descendant);
    }
}

struct DescendantProcess {
    pid: u32,
    identity: Option<(PathBuf, Vec<Vec<u8>>)>,
}

fn descendant_processes(root_pid: u32) -> Vec<DescendantProcess> {
    descendant_pids(root_pid)
        .into_iter()
        .map(|pid| DescendantProcess {
            pid,
            identity: process_identity(pid),
        })
        .collect()
}

/// Arguments of a process and its descendants, to recognise them after a signal.
/// The executable path is left out: it can change or become unreadable while a
/// browser shuts down, because Chromium deletes the code-signing clone the
/// system may report.
fn process_tree(root_pid: u32) -> Vec<(u32, Vec<Vec<u8>>)> {
    std::iter::once(root_pid)
        .chain(descendant_pids(root_pid))
        .filter_map(|pid| Some((pid, process_args(pid)?)))
        .collect()
}

/// Wait until every process in `tree` has exited, for at most 2 s. An exited
/// process can remain as a zombie until its parent reaps it.
fn wait_for_exit(tree: &[(u32, Vec<Vec<u8>>)]) {
    wait_while(|| {
        tree.iter()
            .any(|(pid, args)| process_args(*pid).as_ref() == Some(args))
    });
}

/// Poll until `pending` is false, for at most 2 s.
fn wait_while(pending: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline && pending() {
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn kill_descendant_process(descendant: &DescendantProcess) {
    let Some(expected) = descendant.identity.as_ref() else {
        return;
    };
    if process_identity(descendant.pid).as_ref() != Some(expected) {
        return;
    }
    kill_process(descendant.pid);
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
/// Both the pool's captured PID and the profile marker are checked against
/// the kernel's current executable and exact profile argument before signals.
/// A stale marker alone cannot authorize terminating a reused PID. Descendants are captured before the
/// group kill because macOS can reap the root before `proc_listchildpids` can
/// walk its tree.
pub(crate) fn force_terminate_profile_processes(profile_dir: &Path, emergency_pid: u32) {
    let tracked_pid = read_browser_pid(profile_dir);
    let mut roots = Vec::with_capacity(2);
    if let Some(pid) = tracked_pid.filter(|pid| profile_pid_owned(*pid, profile_dir)) {
        roots.push(pid);
    }
    if emergency_pid != 0
        && profile_pid_owned(emergency_pid, profile_dir)
        && !roots.contains(&emergency_pid)
    {
        roots.push(emergency_pid);
    }

    for root_pid in roots.iter().copied() {
        let descendants = descendant_processes(root_pid);
        kill_profile_group(root_pid, profile_dir);
        for descendant in &descendants {
            kill_descendant_process(descendant);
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
/// group after verifying its current executable and profile argument.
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
/// Captures descendants before killing the browser root, then terminates
/// those descendants even when they escaped the root's process group.  Only clears the tracking files after
/// confirming the tracked PID is dead, so a subsequent run can retry if
/// termination fails.
pub fn terminate_profile_processes(profile_dir: &Path) {
    let mut roots: Vec<u32> = profile_process_commands(profile_dir)
        .iter()
        .filter_map(|command| command.split_whitespace().next()?.parse().ok())
        .collect();
    if let Some(pid) =
        read_browser_pid(profile_dir).filter(|pid| profile_pid_owned(*pid, profile_dir))
        && !roots.contains(&pid)
    {
        roots.push(pid);
    }
    for pid in roots.iter().copied() {
        if !profile_pid_owned(pid, profile_dir) {
            continue;
        }
        let descendants = descendant_processes(pid);
        // Interactive LaunchServices browsers may not lead a process group.
        if rustix::process::getpgid(Pid::from_raw(pid as i32))
            .ok()
            .map(|p| p.as_raw_pid())
            == Some(pid as i32)
        {
            kill_profile_group(pid, profile_dir);
        } else {
            let tree = process_tree(pid);
            if let Some(pid) = Pid::from_raw(pid as i32) {
                let _ = rustix::process::kill_process(pid, Signal::TERM);
            }
            wait_for_exit(&tree);
            if profile_pid_owned(pid, profile_dir) {
                kill_process(pid);
            }
        }
        for descendant in &descendants {
            kill_descendant_process(descendant);
        }
        // Callers expect the PID to be gone, so let its parent reap it.
        wait_while(|| process_alive(pid));
    }

    if browser_pid_alive(profile_dir)
        || roots.iter().any(|pid| profile_pid_owned(*pid, profile_dir))
    {
        tracing::error!(profile = %profile_dir.display(), "Chromium survived profile termination");
        return;
    }
    clear_browser_pid(profile_dir);
    let _ = fs::remove_file(profile_dir.join("devtools-port"));
    let _ = fs::remove_file(profile_dir.join("DevToolsActivePort"));
}

/// Terminate every shadowdriver-managed browser process that left
/// tracking files behind. Walks the cache directories for profile dirs
/// containing `browser-pid` or `devtools-port` files, then calls
/// `terminate_profile_processes` on each one.
///
/// Tracking files select managed profile directories. Current executable
/// and argv ownership is checked before any PID from those files is signalled.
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

type CleanupJob = std::sync::Arc<
    crate::rt::sync::AsyncMutex<Option<std::pin::Pin<Box<crate::rt::BlockingJoinHandle<()>>>>>,
>;
static CLEANUP_JOBS: std::sync::Mutex<Vec<(PathBuf, std::sync::Arc<()>, CleanupJob)>> =
    std::sync::Mutex::new(Vec::new());

pub(crate) async fn wait_for_browser_cleanup(profile: &Path) {
    let jobs: Vec<_> = CLEANUP_JOBS
        .lock()
        .unwrap()
        .iter()
        .filter(|(path, _, _)| path == profile)
        .map(|(_, _, job)| job.clone())
        .collect();
    for job in jobs {
        // Keep the lock through completion: concurrent acquirers of this
        // profile must all observe the same cleanup before launching again.
        let mut handle = job.lock().await;
        if let Some(pending) = handle.as_mut()
            && let Err(error) = pending.as_mut().await
        {
            tracing::error!(%error, "browser cleanup worker failed");
        }
        *handle = None;
        CLEANUP_JOBS
            .lock()
            .unwrap()
            .retain(|(_, _, queued)| !std::sync::Arc::ptr_eq(queued, &job));
    }
}

pub(crate) struct BrowserChild {
    child: Option<std::process::Child>,
    profile: PathBuf,
}

impl BrowserChild {
    pub(crate) fn new(child: std::process::Child, profile: PathBuf) -> Self {
        Self {
            child: Some(child),
            profile,
        }
    }
    pub(crate) fn id(&self) -> u32 {
        self.child.as_ref().unwrap().id()
    }
    pub(crate) fn try_wait(&mut self) -> std::io::Result<Option<std::process::ExitStatus>> {
        self.child.as_mut().unwrap().try_wait()
    }
    pub(crate) fn into_child(mut self) -> std::process::Child {
        self.child.take().unwrap()
    }
    pub(crate) async fn terminate(self) {
        let profile = self.profile.clone();
        drop(self);
        wait_for_browser_cleanup(&profile).await;
    }
}

pub(crate) fn cleanup_chromium_profile(profile_dir: &Path) {
    for file in &[
        "SingletonLock",
        "SingletonSocket",
        "SingletonCookie",
        "DevToolsActivePort",
        "devtools-port",
        "browser-pid",
    ] {
        let path = profile_dir.join(file);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir_all(&path);
    }
}

fn reap_browser(mut child: std::process::Child, profile: PathBuf) {
    let pid = child.id();
    let descendants = descendant_processes(pid);
    kill_process_group(pid);
    for descendant in &descendants {
        kill_descendant_process(descendant);
    }
    if let Err(error) = child.wait() {
        tracing::error!(%error, "reap Chromium child failed");
        return;
    }
    if read_browser_pid(&profile) == Some(pid) {
        // Finish profile cleanup inside the registered reaper so a new
        // launch cannot race old cleanup after acquiring the same profile.
        cleanup_chromium_profile(&profile);
    }
}

impl Drop for BrowserChild {
    fn drop(&mut self) {
        if let Some(child) = self.child.take() {
            let profile = self.profile.clone();
            let cleanup_profile = profile.clone();
            let token = std::sync::Arc::new(());
            let completion_token = token.clone();
            // Hold the registry lock through insertion so a fast worker cannot finish first.
            let mut jobs = CLEANUP_JOBS.lock().unwrap();
            let job = crate::rt::spawn_blocking(move || {
                let _completion = std::mem::DropGuard::new(completion_token, |token| {
                    CLEANUP_JOBS
                        .lock()
                        .unwrap()
                        .retain(|(_, entry, _)| !std::sync::Arc::ptr_eq(entry, &token));
                });
                reap_browser(child, cleanup_profile);
            });
            jobs.push((
                profile,
                token,
                std::sync::Arc::new(crate::rt::sync::AsyncMutex::new(Some(Box::pin(job)))),
            ));
        }
    }
}

#[cfg(test)]
mod ownership_tests {
    #[test]
    fn stale_marker_does_not_own_unrelated_process() {
        let dir = std::env::temp_dir().join(format!("shadowdriver-stale-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        super::save_browser_pid(&dir, std::process::id());
        let alive = super::browser_pid_alive(&dir);
        std::fs::remove_dir_all(dir).unwrap();
        assert!(!alive, "a PID marker cannot authorize an unrelated process");
    }
    #[test]
    fn browser_match_requires_identity_and_exact_argument() {
        use super::owns_profile;
        use std::path::Path;
        let profile = Path::new("/owned profile");
        assert!(owns_profile(
            Path::new("/Applications/Chromium.app/Contents/MacOS/Chromium"),
            &[
                b"Chromium".to_vec(),
                b"--user-data-dir=/owned profile".to_vec()
            ],
            profile
        ));
        assert!(!owns_profile(
            Path::new("/usr/bin/python3"),
            &[b"--user-data-dir=/owned profile".to_vec()],
            profile
        ));
        assert!(!owns_profile(
            Path::new("/usr/bin/chromium"),
            &[b"--user-data-dir=/owned profile-personal".to_vec()],
            profile
        ));
        assert!(!owns_profile(
            Path::new("/usr/bin/chromium"),
            &[b"https://example.test/?profile=/owned profile".to_vec()],
            profile
        ));
    }

    #[test]
    fn cancelled_blocking_launch_reaps_child_and_clears_marker() {
        use std::os::unix::process::CommandExt;
        let dir = std::env::temp_dir().join(format!("shadowdriver-cancel-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let profile = dir.clone();
        let launch = crate::rt::spawn_blocking(move || {
            let child = std::process::Command::new("sleep")
                .arg("60")
                .process_group(0)
                .spawn()
                .unwrap();
            let child = super::BrowserChild::new(child, profile.clone());
            super::save_browser_pid(&profile, child.id());
            started_tx.send(child.id()).unwrap();
            release_rx.recv().unwrap();
            child
        });
        let pid = started_rx.recv().unwrap();
        drop(launch);
        release_tx.send(()).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !super::CLEANUP_JOBS
            .lock()
            .unwrap()
            .iter()
            .any(|(profile, _, _)| profile == &dir)
        {
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        }
        async_io::block_on(super::wait_for_browser_cleanup(&dir));
        assert!(!super::process_alive(pid), "owned child must be reaped");
        assert!(!dir.join("browser-pid").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn kernel_identity_matches_space_containing_profile_exactly() {
        use std::os::unix::process::CommandExt;
        let root =
            std::env::temp_dir().join(format!("shadowdriver-identity-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let binary = root.join("Chromium");
        let source = root.join("browser.c");
        std::fs::write(
            &source,
            "#include <unistd.h>\nint main(void) { char byte; return read(0, &byte, 1) < 0; }\n",
        )
        .unwrap();
        assert!(
            std::process::Command::new("cc")
                .arg(&source)
                .arg("-o")
                .arg(&binary)
                .status()
                .unwrap()
                .success()
        );
        let profile = root.join("owned profile");
        std::fs::create_dir_all(&profile).unwrap();
        let child = std::process::Command::new(&binary)
            .args(["-c", "read value"])
            .arg(format!("--user-data-dir={}", profile.display()))
            .stdin(std::process::Stdio::piped())
            .process_group(0)
            .spawn()
            .unwrap();
        let pid = child.id();
        let child = super::BrowserChild::new(child, profile.clone());
        super::save_browser_pid(&profile, pid);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !super::browser_pid_alive(&profile) {
            assert!(
                std::time::Instant::now() < deadline,
                "kernel did not expose the browser identity"
            );
            std::thread::yield_now();
        }
        assert!(!super::profile_pid_owned(pid, &root.join("owned")));
        assert!(
            super::profile_process_commands(&profile)
                .iter()
                .any(|line| line.starts_with(&format!("{pid} ")))
        );
        async_io::block_on(child.terminate());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn headless_browsers_run_a_copy_of_the_installed_app_version() {
        let root =
            std::env::temp_dir().join(format!("shadowdriver-app-copy-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let contents = root.join("Helium.app/Contents");
        let binary = contents.join("MacOS/Helium");
        std::fs::create_dir_all(contents.join("MacOS")).unwrap();
        std::fs::write(contents.join("Info.plist"), "version 1").unwrap();
        std::fs::write(&binary, "first").unwrap();
        let cache = root.join("cache");
        let visible = ["--start-maximized".to_owned()];
        assert_eq!(super::launch_executable(&binary, &visible).unwrap(), binary);
        assert!(super::AppCopy::new(std::path::Path::new("/bin/sh"), &cache).is_none());
        let app = super::AppCopy::new(&binary, &cache).unwrap();

        let first = app.prepare().unwrap();
        assert!(first.ends_with("Helium.app/Contents/MacOS/Helium"));
        assert!(app.contains(&first) && !app.contains(&binary));
        let clone = root.join("code_sign_clone");
        std::fs::hard_link(&first, &clone).unwrap();
        assert!(app.contains(&clone), "the copy's code-signing clone");
        let arguments = [b"Helium".to_vec()];
        super::validate_launch_identity(&clone, &arguments, &first, &[]).unwrap();
        super::validate_launch_identity(&clone, &arguments, &binary, &[]).unwrap_err();
        std::fs::write(&binary, "second").unwrap();
        assert_eq!(app.prepare().unwrap(), first);
        assert_eq!(std::fs::read(&first).unwrap(), b"first", "one copy per version");

        std::fs::write(contents.join("Info.plist"), "version 2").unwrap();
        let second = app.prepare().unwrap();
        assert_eq!(std::fs::read(&second).unwrap(), b"second");
        assert!(!first.exists(), "the old version is dropped");
        assert!(app.contains(&first), "a browser still running it stays owned");
        assert_eq!(std::fs::read_dir(cache.join("apps")).unwrap().count(), 1);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn cancelled_teardown_keeps_waiter_until_child_is_reaped() {
        use std::os::unix::process::CommandExt;
        let profile =
            std::env::temp_dir().join(format!("shadowdriver-close-{}", std::process::id()));
        std::fs::create_dir_all(&profile).unwrap();
        let child = std::process::Command::new("sleep")
            .arg("60")
            .process_group(0)
            .spawn()
            .unwrap();
        let pid = child.id();
        let child = super::BrowserChild::new(child, profile.clone());
        super::save_browser_pid(&profile, pid);
        async_io::block_on(async {
            let mut closing = Box::pin(child.terminate());
            assert!(
                futures_lite::future::poll_once(&mut closing)
                    .await
                    .is_none(),
                "teardown must yield while the process worker runs"
            );
            drop(closing);
            super::wait_for_browser_cleanup(&profile).await;
        });
        assert!(
            !super::process_alive(pid),
            "cancelled teardown lost its reaper"
        );
        assert!(!profile.join("browser-pid").exists());
        std::fs::remove_dir_all(profile).unwrap();
    }

    #[test]
    fn stale_profile_marker_never_signals_unrelated_child() {
        use std::os::unix::process::CommandExt;
        let profile =
            std::env::temp_dir().join(format!("shadowdriver-unrelated-{}", std::process::id()));
        std::fs::create_dir_all(&profile).unwrap();
        let mut child = std::process::Command::new("/bin/sh")
            .args(["-c", "read value"])
            .arg(format!("{}-personal", profile.display()))
            .stdin(std::process::Stdio::piped())
            .process_group(0)
            .spawn()
            .unwrap();
        super::save_browser_pid(&profile, child.id());
        super::terminate_profile_processes(&profile);
        let survived = child.try_wait().unwrap().is_none();
        async_io::block_on(super::BrowserChild::new(child, profile.clone()).terminate());
        assert!(survived, "a stale marker killed an unrelated process");
        std::fs::remove_dir_all(profile).unwrap();
    }

    #[test]
    fn supported_browser_executable_names_preserve_profile_ownership() {
        let profile = std::path::Path::new("/managed");
        for name in [
            "Chromium",
            "Google Chrome",
            "Google Chrome Canary",
            "Microsoft Edge",
            "Helium",
            "chrome",
            "chromium",
            "chromium-browser",
            "google-chrome",
            "google-chrome-stable",
            "microsoft-edge",
            "helium",
        ] {
            assert!(
                super::owns_profile(
                    std::path::Path::new(name),
                    &[b"--user-data-dir=/managed".to_vec()],
                    profile
                ),
                "{name}"
            );
        }
        assert!(!super::owns_profile(
            std::path::Path::new("Helium Helper"),
            &[b"--user-data-dir=/managed".to_vec()],
            profile
        ));
    }

    fn spawn_group_ready(script: &str) -> std::process::Child {
        use std::io::Read;
        use std::os::unix::process::CommandExt;
        let mut child = std::process::Command::new("/bin/sh")
            .args(["-c", script])
            .stdout(std::process::Stdio::piped())
            .process_group(0)
            .spawn()
            .unwrap();
        let mut ready = [0];
        child.stdout.as_mut().unwrap().read_exact(&mut ready).unwrap();
        child
    }

    #[test]
    fn group_kill_returns_once_a_graceful_shutdown_finishes() {
        use std::os::unix::process::ExitStatusExt;
        let mut child = spawn_group_ready(
            "trap 'trap \"\" TERM; sleep 0.3; exit 7' TERM; printf x; while :; do sleep 0.05; done",
        );
        let started = std::time::Instant::now();
        super::kill_process_group(child.id());
        let elapsed = started.elapsed();
        let status = child.wait().unwrap();
        assert_eq!(
            (status.code(), status.signal()),
            (Some(7), None),
            "shutdown was cut short"
        );
        assert!(
            elapsed < std::time::Duration::from_millis(1500),
            "waited {elapsed:?} for a process that had exited"
        );
    }

    #[test]
    fn group_kill_ends_a_process_that_ignores_termination() {
        use std::os::unix::process::ExitStatusExt;
        let mut child =
            spawn_group_ready("trap '' TERM; printf x; while :; do sleep 0.05; done");
        super::kill_process_group(child.id());
        assert_eq!(child.wait().unwrap().signal(), Some(9));
    }

    #[test]
    fn verified_descendant_kill_terminates_matching_process() {
        use std::io::Read;
        let mut child = std::process::Command::new("sh")
            .args(["-c", "printf x; read line"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut ready = [0];
        child.stdout.take().unwrap().read_exact(&mut ready).unwrap();
        assert_eq!(ready, [b'x']);
        let pid = child.id();
        let descendant = super::DescendantProcess {
            pid,
            identity: super::process_identity(pid),
        };
        assert!(descendant.identity.is_some());
        super::kill_descendant_process(&descendant);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            if child.try_wait().unwrap().is_some() {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "verified descendant survived SIGKILL"
            );
            std::thread::yield_now();
        }
    }

    #[test]
    fn verified_descendant_kill_skips_reused_pid() {
        let mut child = std::process::Command::new("sleep")
            .arg("60")
            .spawn()
            .unwrap();
        let pid = child.id();
        let forged = super::DescendantProcess {
            pid,
            identity: Some((
                std::path::PathBuf::from("/reused"),
                vec![b"reused".to_vec()],
            )),
        };
        super::kill_descendant_process(&forged);
        let unidentified = super::DescendantProcess {
            pid,
            identity: None,
        };
        super::kill_descendant_process(&unidentified);
        assert!(
            child.try_wait().unwrap().is_none(),
            "a mismatched or missing identity authorized SIGKILL"
        );
        child.kill().unwrap();
        child.wait().unwrap();
    }

    #[test]
    fn dropped_child_retires_cleanup_tracking_without_a_waiter() {
        use std::os::unix::process::CommandExt;
        let profile =
            std::env::temp_dir().join(format!("shadowdriver-retire-{}", std::process::id()));
        std::fs::create_dir_all(&profile).unwrap();
        let child = std::process::Command::new("sleep")
            .arg("60")
            .process_group(0)
            .spawn()
            .unwrap();
        super::save_browser_pid(&profile, child.id());
        drop(super::BrowserChild::new(child, profile.clone()));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            if !super::CLEANUP_JOBS
                .lock()
                .unwrap()
                .iter()
                .any(|(path, _, _)| path == &profile)
            {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "completed cleanup was retained"
            );
            std::thread::yield_now();
        }
        assert!(!profile.join("browser-pid").exists());
        std::fs::remove_dir_all(profile).unwrap();
    }
}
