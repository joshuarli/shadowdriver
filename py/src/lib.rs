//! Python bindings for shadowdriver (`shadowdriver._native`).
//!
//! The compiled extension is private. The public package is `shadowdriver`
//! (see `python/shadowdriver/__init__.py`), which re-exports the names
//! defined here. Exception and class `__module__` metadata intentionally
//! names the public `shadowdriver` package rather than this module.
//!
//! Async bridge: every `async fn` below uses PyO3's built-in
//! `experimental-async` support, which polls the Rust future from the calling
//! Python event loop while the underlying work runs on shadowdriver's own
//! `async-executor`/`async-io` threads (`crate::rt`). The
//! `pyo3-async-runtimes` generic adapter was investigated and deliberately
//! rejected: it would add a new dependency subtree and require rewriting
//! every method into a manual `future_into_py` wrapper with `'static` bounds,
//! while the built-in bridge already preserves asyncio semantics,
//! cancellation, contextvars-agnostic behavior, and error propagation (see
//! `py/tests/test_async_boundary.py`). Never introduce Tokio or async-std
//! merely for Python interop.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ::shadowdriver::{
    BlockPattern, ChromiumSessionOptions, ChromiumStartupOptions, CrawlerError, CrawlerSession,
    CrawlerTab, TabOptions, UBLOCK_ORIGIN_VERSION,
    chromium_startup_environment as chromium_startup_environment_impl,
    enable_extension_developer_mode, ensure_ublock_origin as ensure_ublock_origin_impl,
};
use miniserde::json;
use pyo3::exceptions::{PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyList};

pyo3::create_exception!(shadowdriver, ProtocolError, pyo3::exceptions::PyException);
// `shadowdriver` (not `shadowdriver._native`) keeps the public `__module__`
// stable across the mixed-layout migration; see the module docs above.
pyo3::create_exception!(
    shadowdriver,
    BrowserInUseError,
    pyo3::exceptions::PyException
);
pyo3::create_exception!(shadowdriver, BackendError, pyo3::exceptions::PyException);
pyo3::create_exception!(shadowdriver, UblockError, pyo3::exceptions::PyException);
pyo3::create_exception!(
    shadowdriver,
    BrowserCrashedError,
    pyo3::exceptions::PyException
);

#[pyclass(name = "Browser", module = "shadowdriver", skip_from_py_object)]
#[derive(Clone)]
struct PyBrowser {
    inner: CrawlerSession,
}

#[pyclass(name = "Tab", module = "shadowdriver")]
struct PyTab {
    inner: CrawlerTab,
    handlers: Mutex<Vec<::shadowdriver::CrawlerEventHandlerGuard>>,
}

#[pyclass(name = "BrowserSessionContext", module = "shadowdriver")]
struct PyBrowserSessionContext {
    options: PyOptions,
    state: Arc<Mutex<Option<(CrawlerSession, CrawlerTab)>>>,
}

#[derive(Clone)]
struct PyOptions {
    binary: PathBuf,
    profile_dir: PathBuf,
    headless: bool,
    persistent: bool,
    stealth: bool,
    terminate: bool,
    extensions: Vec<PathBuf>,
}

#[pymethods]
impl PyBrowser {
    #[getter]
    fn profile_dir(&self) -> PathBuf {
        self.inner.profile_dir().to_path_buf()
    }

    /// Immutable non-secret identity for the Chromium generation backing this
    /// async browser session. It is returned as plain Python data rather than
    /// a second binding-side object hierarchy.
    async fn provenance(&self) -> PyResult<Py<PyAny>> {
        let provenance = self.inner.provenance().await.map_err(to_py_err)?;
        with_gil(|py| provenance_to_py(py, &provenance))
    }

    #[pyo3(signature = (preload_script=None, apply_stealth=None))]
    async fn new_tab(
        &self,
        preload_script: Option<String>,
        apply_stealth: Option<bool>,
    ) -> PyResult<PyTab> {
        let apply_stealth = apply_stealth.unwrap_or(true);
        let tab = self
            .inner
            .new_tab(TabOptions {
                preload_script,
                apply_stealth,
                ..TabOptions::default()
            })
            .await
            .map_err(to_py_err)?;
        Ok(py_tab(tab))
    }

    #[pyo3(signature = (method, params=None, timeout=30.0))]
    async fn command(
        &self,
        method: String,
        params: Option<Py<PyAny>>,
        timeout: f64,
    ) -> PyResult<Py<PyAny>> {
        validate_timeout_secs(timeout, "timeout")?;
        let session = self.inner.clone();
        let params = match &params {
            Some(p) => with_gil(|py| py_to_json(py, &p.bind(py)))?,
            None => json::Value::Object(json::Object::new()),
        };
        let result = session.command(&method, params).await.map_err(to_py_err)?;
        with_gil(|py| json_to_py(py, &result))
    }

    #[pyo3(signature = (terminate=None))]
    async fn close(&self, terminate: Option<bool>) -> PyResult<()> {
        let terminate = terminate.unwrap_or(false);
        let session = self.inner.clone();
        session.close(terminate).await;
        Ok(())
    }
}

#[pymethods]
impl PyTab {
    #[getter]
    fn context(&self) -> String {
        self.inner.context().to_string()
    }

    #[pyo3(signature = (method, params=None, timeout=30.0))]
    async fn command(
        &self,
        method: String,
        params: Option<Py<PyAny>>,
        timeout: f64,
    ) -> PyResult<Py<PyAny>> {
        validate_timeout_secs(timeout, "timeout")?;
        let tab = self.inner.clone();
        let params = match &params {
            Some(p) => with_gil(|py| py_to_json(py, &p.bind(py)))?,
            None => json::Value::Object(json::Object::new()),
        };
        let result = tab.command(&method, params).await.map_err(to_py_err)?;
        with_gil(|py| json_to_py(py, &result))
    }

    #[pyo3(signature = (url, wait="none".to_string(), timeout=15.0))]
    async fn navigate(&self, url: String, wait: String, timeout: f64) -> PyResult<()> {
        let tab = self.inner.clone();
        let timeout = Duration::from_secs_f64(timeout.max(0.0));
        tab.navigate(&url, &wait, timeout).await.map_err(to_py_err)
    }

    #[pyo3(signature = (timeout=20.0))]
    async fn ready(&self, timeout: Option<f64>) -> PyResult<()> {
        let tab = self.inner.clone();
        let timeout = Duration::from_secs_f64(timeout.unwrap_or(20.0).max(0.0));
        tab.ready(timeout).await.map_err(to_py_err)
    }

    async fn evaluate(&self, js: String) -> PyResult<Py<PyAny>> {
        let tab = self.inner.clone();
        let result = tab.evaluate(&js).await.map_err(to_py_err)?;
        with_gil(|py| json_to_py(py, &result))
    }

    async fn activate(&self) -> PyResult<()> {
        let tab = self.inner.clone();
        tab.activate().await.map_err(to_py_err)
    }

    async fn close(&self) -> PyResult<()> {
        let tab = self.inner.clone();
        self.handlers.lock().unwrap().clear();
        tab.close().await.map_err(to_py_err)
    }

    async fn fetch_bytes(&self, url: String) -> PyResult<Py<PyBytes>> {
        let tab = self.inner.clone();
        let body = tab.fetch_bytes(&url).await.map_err(to_py_err)?;
        with_gil(|py| Ok(PyBytes::new(py, &body).unbind()))
    }

    async fn get_cookies(&self) -> PyResult<Py<PyAny>> {
        let tab = self.inner.clone();
        let result = tab.get_cookies().await.map_err(to_py_err)?;
        with_gil(|py| json_to_py(py, &result))
    }

    fn add_handler(&self, py: Python<'_>, method: String, callback: Py<PyAny>) -> PyResult<()> {
        let callback = callback.clone_ref(py);
        let event_loop = py
            .import("asyncio")
            .and_then(|asyncio| asyncio.call_method0("get_running_loop"))
            .map(|event_loop| event_loop.unbind())
            .ok();
        let guard = self.inner.add_handler(
            &method,
            Box::new(move |params| {
                Python::attach(|py| {
                    let Ok(arg) = json_to_py(py, &params) else {
                        return;
                    };
                    let Ok(result) = callback.call1(py, (arg,)) else {
                        return;
                    };
                    schedule_if_awaitable(py, result, event_loop.as_ref());
                });
            }),
        );
        self.handlers.lock().unwrap().push(guard);
        Ok(())
    }

    fn clear_handlers(&self) {
        self.handlers.lock().unwrap().clear();
    }

    async fn block_requests(&self, patterns: Py<PyAny>) -> PyResult<()> {
        let tab = self.inner.clone();
        let patterns = with_gil(|py| parse_block_patterns(&patterns.bind(py)))?;
        tab.block_requests(patterns).await.map_err(to_py_err)
    }

    async fn human_click(&self, x: f64, y: f64) -> PyResult<()> {
        let tab = self.inner.clone();
        tab.human_click(x, y).await.map_err(to_py_err)
    }

    async fn human_scroll(&self, target_y: f64) -> PyResult<()> {
        let tab = self.inner.clone();
        tab.human_scroll(target_y).await.map_err(to_py_err)
    }
}

#[pymethods]
impl PyBrowserSessionContext {
    async fn __aenter__(&self) -> PyResult<(PyBrowser, PyTab)> {
        let options = self.options.clone();
        let (browser, tab) = ensure_browser_inner(options).await?;
        *self.state.lock().unwrap() = Some((browser.clone(), tab.clone()));
        Ok((PyBrowser { inner: browser }, py_tab(tab)))
    }

    async fn __aexit__(
        &self,
        _exc_type: Py<PyAny>,
        _exc: Py<PyAny>,
        _tb: Py<PyAny>,
    ) -> PyResult<bool> {
        let terminate = self.options.terminate;
        let pair = self.state.lock().unwrap().take();
        if let Some((browser, tab)) = pair {
            let _ = tab.close().await;
            browser.close(terminate).await;
        }
        Ok(false)
    }
}

#[pyfunction]
#[pyo3(signature = (*, binary=None, profile_dir=None, headless=true, persistent=true, stealth=true, extensions=None))]
async fn ensure_browser(
    binary: Option<PathBuf>,
    profile_dir: Option<PathBuf>,
    headless: bool,
    persistent: bool,
    stealth: bool,
    extensions: Option<Vec<PathBuf>>,
) -> PyResult<(PyBrowser, PyTab)> {
    let options = options(
        binary,
        profile_dir,
        headless,
        persistent,
        stealth,
        true,
        extensions,
    )?;
    let (browser, tab) = ensure_browser_inner(options).await?;
    Ok((PyBrowser { inner: browser }, py_tab(tab)))
}

#[pyfunction]
#[pyo3(signature = (*, binary=None, profile_dir=None, headless=true, persistent=true, stealth=true, terminate=true, extensions=None))]
fn browser_session(
    binary: Option<PathBuf>,
    profile_dir: Option<PathBuf>,
    headless: bool,
    persistent: bool,
    stealth: bool,
    terminate: bool,
    extensions: Option<Vec<PathBuf>>,
) -> PyResult<PyBrowserSessionContext> {
    Ok(PyBrowserSessionContext {
        options: options(
            binary,
            profile_dir,
            headless,
            persistent,
            stealth,
            terminate,
            extensions,
        )?,
        state: Arc::new(Mutex::new(None)),
    })
}

#[pyfunction]
#[pyo3(signature = (tab, url, timeout=None))]
async fn navigate(tab: Py<PyTab>, url: String, timeout: Option<f64>) -> PyResult<()> {
    let inner = with_gil(|py| tab.borrow(py).inner.clone());
    let timeout = Duration::from_secs_f64(timeout.unwrap_or(15.0).max(0.0));
    inner
        .navigate(&url, "none", timeout)
        .await
        .map_err(to_py_err)
}

#[pyfunction]
async fn fetch_bytes(tab: Py<PyTab>, url: String) -> PyResult<Py<PyBytes>> {
    let inner = with_gil(|py| tab.borrow(py).inner.clone());
    let body = inner.fetch_bytes(&url).await.map_err(to_py_err)?;
    with_gil(|py| Ok(PyBytes::new(py, &body).unbind()))
}

#[pyfunction]
async fn human_click(tab: Py<PyTab>, x: f64, y: f64) -> PyResult<()> {
    let inner = with_gil(|py| tab.borrow(py).inner.clone());
    inner.human_click(x, y).await.map_err(to_py_err)
}

#[pyfunction]
async fn human_scroll(tab: Py<PyTab>, target_y: f64) -> PyResult<()> {
    let inner = with_gil(|py| tab.borrow(py).inner.clone());
    inner.human_scroll(target_y).await.map_err(to_py_err)
}

#[pyfunction]
#[pyo3(signature = (min_s=None, max_s=None))]
async fn think(min_s: Option<f64>, max_s: Option<f64>) -> PyResult<()> {
    let min_s = min_s.unwrap_or(1.5).max(0.0);
    let max_s = max_s.unwrap_or(5.0).max(min_s);
    let secs = min_s + (max_s - min_s) * fastrand::f64();
    thread_sleep(Duration::from_secs_f64(secs)).await;
    Ok(())
}

#[pyfunction]
async fn sleep(ms: f64) -> PyResult<()> {
    let duration = Duration::from_secs_f64((ms / 1000.0).max(0.0));
    thread_sleep(duration).await;
    Ok(())
}

#[pyfunction]
async fn ensure_ublock_origin() -> PyResult<PathBuf> {
    ensure_ublock_origin_impl()
        .await
        .map_err(|e| UblockError::new_err(e.to_string()))
}

#[pyfunction]
#[pyo3(signature = (profile_root=None, binary=None, headless=true, http_only=false, ublock=true, extensions=None))]
async fn chromium_startup_environment(
    profile_root: Option<PathBuf>,
    binary: Option<PathBuf>,
    headless: bool,
    http_only: bool,
    ublock: bool,
    extensions: Option<Vec<PathBuf>>,
) -> PyResult<Py<PyAny>> {
    let profile_root = profile_root.unwrap_or_else(managed_profile_dir);
    let mut options = ChromiumStartupOptions::new(profile_root);
    options.binary = binary.unwrap_or_else(default_binary);
    options.headless = headless;
    options.http_only = http_only;
    options.ublock = ublock;
    options.extensions = extensions.unwrap_or_default();
    let environment = chromium_startup_environment_impl(options)
        .await
        .map_err(PyRuntimeError::new_err)?;
    let args = json::Value::Array(
        environment
            .args
            .iter()
            .map(|arg| json::Value::String(arg.clone()))
            .collect(),
    );
    let extensions = json::Value::Array(
        environment
            .extensions
            .iter()
            .map(|path| json::Value::String(path.to_string_lossy().into_owned()))
            .collect(),
    );
    let result = json::Value::Object(json::Object::from_iter([
        (
            "binary".to_string(),
            json::Value::String(environment.binary.to_string_lossy().into_owned()),
        ),
        (
            "profile_dir".to_string(),
            json::Value::String(environment.profile_dir.to_string_lossy().into_owned()),
        ),
        (
            "port".to_string(),
            json::Value::Number(json::Number::U64(u64::from(environment.port))),
        ),
        (
            "control_url".to_string(),
            json::Value::String(environment.control_url()),
        ),
        ("args".to_string(), args),
        ("extensions".to_string(), extensions),
    ]));
    with_gil(|py| json_to_py(py, &result))
}

#[pyfunction]
async fn default_chromium_binary() -> PathBuf {
    PathBuf::from(::shadowdriver::DEFAULT_CHROMIUM_BINARY)
}

#[pyfunction]
async fn default_profile_dir() -> PyResult<PathBuf> {
    Ok(managed_profile_dir())
}

#[pyfunction]
#[pyo3(signature = (profile_dir=None))]
async fn profile_process_commands(profile_dir: Option<PathBuf>) -> PyResult<Vec<String>> {
    let profile_dir = profile_dir.unwrap_or_else(managed_profile_dir);
    spawn_blocking(move || profile_process_commands_for(&profile_dir)).await
}

#[pyfunction]
#[pyo3(signature = (lines=40, profile_dir=None))]
async fn browser_log_tail(lines: usize, profile_dir: Option<PathBuf>) -> PyResult<String> {
    let profile_dir = profile_dir.unwrap_or_else(managed_profile_dir);
    spawn_blocking(move || browser_log_tail_for(lines, profile_dir)).await
}

#[pyfunction]
#[pyo3(signature = (profile_dir=None))]
async fn kill(profile_dir: Option<PathBuf>) -> PyResult<()> {
    let profile_dir = profile_dir.unwrap_or_else(managed_profile_dir);
    spawn_blocking(move || {
        kill_profile(profile_dir);
        Ok(())
    })
    .await?
}

/// Name of the tracking file that records when an interactive browser
/// window was launched. `wait_browser_window_exit()` uses its mtime to
/// distinguish an instant crash from a manual window close.
const LAUNCH_MARKER_FILE: &str = "browser-launched";

#[pyfunction]
#[pyo3(signature = (profile_dir=None, binary=None, url="about:blank".to_string(), extra_args=None, activate=true))]
async fn launch_browser_window(
    profile_dir: Option<PathBuf>,
    binary: Option<PathBuf>,
    url: String,
    extra_args: Option<Vec<String>>,
    activate: bool,
) -> PyResult<()> {
    let profile_dir = profile_dir.unwrap_or_else(managed_profile_dir);
    let binary = binary.unwrap_or_else(default_binary);
    let extra_args = extra_args.unwrap_or_default();
    let result = spawn_blocking(move || {
        launch_browser_window_for(&profile_dir, &binary, &url, &extra_args, activate)
    })
    .await?;
    result.map_err(BackendError::new_err)
}

#[pyfunction]
#[pyo3(signature = (profile_dir=None, poll_interval=1.0, startup_timeout=20.0))]
async fn wait_browser_window_exit(
    profile_dir: Option<PathBuf>,
    poll_interval: f64,
    startup_timeout: f64,
) -> PyResult<()> {
    let profile_dir = profile_dir.unwrap_or_else(managed_profile_dir);
    let result = spawn_blocking(move || {
        wait_browser_window_exit_for(&profile_dir, poll_interval, startup_timeout)
    })
    .await?;
    result.map_err(BrowserCrashedError::new_err)
}

fn launch_browser_window_for(
    profile_dir: &Path,
    binary: &Path,
    url: &str,
    extra_args: &[String],
    activate: bool,
) -> Result<(), String> {
    kill_profile(profile_dir.to_path_buf());
    std::fs::create_dir_all(profile_dir).map_err(|e| format!("create profile dir: {e}"))?;
    if extra_args
        .iter()
        .any(|arg| arg == "--load-extension" || arg.starts_with("--load-extension="))
    {
        enable_extension_developer_mode(profile_dir);
    }
    let args = interactive_browser_args(profile_dir, extra_args, url);
    match (activate, derive_app_bundle(binary)) {
        // LaunchServices hands off to the browser and exits immediately,
        // so `open` becomes the foreground application and receives
        // keyboard input.
        (true, Some(app)) => {
            let status = Command::new("open")
                .arg("-a")
                .arg(&app)
                .arg("--args")
                .args(&args)
                .status()
                .map_err(|e| format!("launch {} via LaunchServices: {e}", app.display()))?;
            if !status.success() {
                return Err(format!(
                    "launch {} via LaunchServices failed: {status}",
                    app.display()
                ));
            }
        }
        _ => spawn_interactive(binary, profile_dir, &args)?,
    }
    let marker = profile_dir.join(LAUNCH_MARKER_FILE);
    std::fs::write(&marker, now_seconds().to_string())
        .map_err(|e| format!("write launch marker: {e}"))?;
    Ok(())
}

fn spawn_interactive(binary: &Path, profile_dir: &Path, args: &[String]) -> Result<(), String> {
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(profile_dir.join("chromium.log"))
        .map_err(|e| format!("open browser log: {e}"))?;
    let _child = Command::new(binary)
        .args(args)
        .stdout(Stdio::from(
            log.try_clone().map_err(|e| format!("clone log: {e}"))?,
        ))
        .stderr(Stdio::from(log))
        .stdin(Stdio::null())
        .spawn()
        .map_err(|e| format!("spawn {}: {e}", binary.display()))?;
    Ok(())
}

fn derive_app_bundle(binary: &Path) -> Option<PathBuf> {
    // /Applications/Chromium.app/Contents/MacOS/Chromium → /Applications/Chromium.app
    let app = binary.ancestors().nth(2)?;
    if app.is_dir() && app.extension().is_some_and(|ext| ext == "app") {
        Some(app.to_path_buf())
    } else {
        None
    }
}

fn interactive_browser_args(profile_dir: &Path, extra_args: &[String], url: &str) -> Vec<String> {
    let mut args = Vec::new();
    args.push(format!("--user-data-dir={}", profile_dir.display()));
    args.extend([
        "--no-first-run".to_string(),
        "--no-default-browser-check".to_string(),
        "--use-mock-keychain".to_string(),
        "--disable-hang-monitor".to_string(),
        "--disable-prompt-on-repost".to_string(),
    ]);
    args.extend(extra_args.iter().cloned());
    args.push(url.to_string());
    args
}

fn wait_browser_window_exit_for(
    profile_dir: &Path,
    poll_interval: f64,
    startup_timeout: f64,
) -> Result<(), String> {
    let marker = profile_dir.join(LAUNCH_MARKER_FILE);
    let launched_at = read_marker_seconds(&marker);
    let poll = Duration::from_secs_f64(poll_interval.max(0.05));
    let startup_budget = Duration::from_secs_f64(startup_timeout.max(0.0));
    let marker_fresh =
        launched_at.is_some_and(|t| (now_seconds().saturating_sub(t) as f64) < startup_timeout);

    // Single poll loop that tracks whether the browser was ever seen
    // running. A freshly launched browser may not appear in the process
    // table yet (LaunchServices handoff), so keep polling for it up to
    // the startup budget. Chromium writes its singleton lock files on
    // startup; if they exist but no process is alive, the browser
    // started and then died without a clean shutdown.
    let mut appeared = false;
    let deadline = Instant::now() + startup_budget;
    loop {
        let running = !profile_process_commands_for(profile_dir).is_empty();
        if running {
            appeared = true;
            std::thread::sleep(poll);
            continue;
        }
        let artifact_crash = browser_crash_artifacts_present(profile_dir);
        if artifact_crash {
            let marker_age = launched_at.and_then(|t| now_seconds().checked_sub(t));
            let msg = crash_message(profile_dir, marker_age, artifact_crash);
            let _ = std::fs::remove_file(&marker);
            return Err(msg);
        }
        if appeared {
            break;
        }
        if !marker_fresh || Instant::now() > deadline {
            if marker_fresh && Instant::now() > deadline {
                let _ = std::fs::remove_file(&marker);
                return Err(never_started_message(profile_dir, startup_timeout));
            }
            break;
        }
        std::thread::sleep(poll);
    }

    let _ = std::fs::remove_file(&marker);
    Ok(())
}

fn browser_crash_artifacts_present(profile_dir: &Path) -> bool {
    // Chromium removes its SingletonLock/SingletonSocket files on a
    // clean exit; a crash leaves them behind.
    ["SingletonLock", "SingletonSocket", "SingletonCookie"]
        .iter()
        .any(|name| profile_dir.join(name).exists())
}

fn crash_message(profile_dir: &Path, marker_age: Option<u64>, artifact_crash: bool) -> String {
    let mut lines = vec![
        "Chromium exited unexpectedly — this looks like a crash rather than a manual window close."
            .to_string(),
        format!("Profile: {}", profile_dir.display()),
        String::new(),
        "Evidence:".to_string(),
    ];
    if let Some(age) = marker_age {
        lines.push(format!("- exited {age}s after launch"));
    }
    if artifact_crash {
        lines.push("- leftover singleton lock files (a clean exit removes these)".to_string());
    }
    lines.push(String::new());
    lines.push(
        "A corrupted browser profile or incompatible browser build can cause instant crashes."
            .to_string(),
    );
    lines.push(format!(
        "If this recurs, remove {} and log in again.",
        profile_dir.display()
    ));
    lines.push(String::new());
    lines.push(browser_log_tail_for(40, profile_dir.to_path_buf()));
    lines.join("\n")
}

fn never_started_message(profile_dir: &Path, startup_timeout: f64) -> String {
    format!(
        "Chromium never came up after launch (waited {startup_timeout:.0}s).\n\
         Profile: {profile}\n\n\
         The binary may be missing, the profile may be corrupted, or the app failed to activate.\n\
         If this recurs, remove {profile} and log in again.\n\n\
         {tail}",
        profile = profile_dir.display(),
        tail = browser_log_tail_for(40, profile_dir.to_path_buf()),
    )
}

fn now_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn read_marker_seconds(marker: &Path) -> Option<u64> {
    std::fs::read_to_string(marker).ok()?.trim().parse().ok()
}

#[pymodule]
#[pyo3(name = "_native")]
fn shadowdriver(_py: Python<'_>, m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("__version__", env!("CARGO_PKG_VERSION"))?;
    m.add("ProtocolError", _py.get_type::<ProtocolError>())?;
    m.add("BrowserInUseError", _py.get_type::<BrowserInUseError>())?;
    m.add("BackendError", _py.get_type::<BackendError>())?;
    m.add("UblockError", _py.get_type::<UblockError>())?;
    m.add("BrowserCrashedError", _py.get_type::<BrowserCrashedError>())?;
    m.add("UBLOCK_ORIGIN_VERSION", UBLOCK_ORIGIN_VERSION)?;
    m.add_class::<PyBrowser>()?;
    m.add_class::<PyTab>()?;
    m.add_class::<PyBrowserSessionContext>()?;
    m.add_function(wrap_pyfunction!(ensure_browser, m)?)?;
    m.add_function(wrap_pyfunction!(browser_session, m)?)?;
    m.add_function(wrap_pyfunction!(ensure_ublock_origin, m)?)?;
    m.add_function(wrap_pyfunction!(chromium_startup_environment, m)?)?;
    m.add_function(wrap_pyfunction!(navigate, m)?)?;
    m.add_function(wrap_pyfunction!(fetch_bytes, m)?)?;
    m.add_function(wrap_pyfunction!(human_click, m)?)?;
    m.add_function(wrap_pyfunction!(human_scroll, m)?)?;
    m.add_function(wrap_pyfunction!(think, m)?)?;
    m.add_function(wrap_pyfunction!(sleep, m)?)?;
    m.add_function(wrap_pyfunction!(default_chromium_binary, m)?)?;
    m.add_function(wrap_pyfunction!(default_profile_dir, m)?)?;
    m.add_function(wrap_pyfunction!(profile_process_commands, m)?)?;
    m.add_function(wrap_pyfunction!(browser_log_tail, m)?)?;
    m.add_function(wrap_pyfunction!(kill, m)?)?;
    m.add_function(wrap_pyfunction!(launch_browser_window, m)?)?;
    m.add_function(wrap_pyfunction!(wait_browser_window_exit, m)?)?;
    Ok(())
}

async fn thread_sleep(duration: Duration) {
    ::shadowdriver::rt::sleep(duration).await;
}

async fn spawn_blocking<F, T>(f: F) -> PyResult<T>
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    ::shadowdriver::rt::spawn_blocking(f)
        .await
        .map_err(|_| PyRuntimeError::new_err("background task failed"))
}

async fn ensure_browser_inner(options: PyOptions) -> PyResult<(CrawlerSession, CrawlerTab)> {
    let mut opts = ChromiumSessionOptions::new(options.binary, options.profile_dir);
    opts.headless = options.headless;
    opts.persistent = options.persistent;
    opts.stealth = options.stealth;
    opts.extensions = options.extensions.clone();
    let browser = CrawlerSession::ensure_chromium(opts)
        .await
        .map_err(to_py_err)?;
    let tab = browser
        .new_tab(TabOptions {
            apply_stealth: options.stealth,
            ..TabOptions::default()
        })
        .await
        .map_err(to_py_err)?;
    Ok((browser, tab))
}

fn py_tab(tab: CrawlerTab) -> PyTab {
    PyTab {
        inner: tab,
        handlers: Mutex::new(Vec::new()),
    }
}

fn provenance_to_py(
    py: Python<'_>,
    provenance: &::shadowdriver::BrowserSessionProvenance,
) -> PyResult<Py<PyAny>> {
    let value = PyDict::new(py);
    value.set_item("generation", provenance.generation)?;
    value.set_item("product", &provenance.product)?;
    value.set_item("revision", &provenance.revision)?;
    value.set_item("protocol_version", &provenance.protocol_version)?;
    value.set_item("user_agent", &provenance.user_agent)?;
    value.set_item("js_version", &provenance.js_version)?;
    value.set_item("headless", provenance.headless)?;
    value.set_item("viewport_width", provenance.viewport_width)?;
    value.set_item("viewport_height", provenance.viewport_height)?;
    value.set_item("locale", &provenance.locale)?;
    value.set_item("timezone", &provenance.timezone)?;
    value.set_item("launch_policy_hash", &provenance.launch_policy_hash)?;
    value.set_item("capture_build_hash", &provenance.capture_build_hash)?;
    value.set_item("observed_extension_ids", &provenance.observed_extension_ids)?;

    let extensions = PyList::empty(py);
    for extension in &provenance.extensions {
        let item = PyDict::new(py);
        item.set_item("name", &extension.name)?;
        item.set_item("version", &extension.version)?;
        item.set_item("manifest_version", extension.manifest_version)?;
        item.set_item("content_hash", &extension.content_hash)?;
        extensions.append(item)?;
    }
    value.set_item("extensions", extensions)?;

    let components = PyList::empty(py);
    for component in &provenance.capture_components {
        let item = PyDict::new(py);
        item.set_item("name", &component.name)?;
        item.set_item("content_hash", &component.content_hash)?;
        components.append(item)?;
    }
    value.set_item("capture_components", components)?;
    Ok(value.into_any().unbind())
}

fn options(
    binary: Option<PathBuf>,
    profile_dir: Option<PathBuf>,
    headless: bool,
    persistent: bool,
    stealth: bool,
    terminate: bool,
    extensions: Option<Vec<PathBuf>>,
) -> PyResult<PyOptions> {
    Ok(PyOptions {
        binary: binary.unwrap_or_else(default_binary),
        profile_dir: profile_dir.unwrap_or_else(managed_profile_dir),
        headless,
        persistent,
        stealth,
        terminate,
        extensions: extensions.unwrap_or_default(),
    })
}

fn default_binary() -> PathBuf {
    std::env::var("SHADOWDRIVER_CHROMIUM_BINARY")
        .map(PathBuf::from)
        .unwrap_or_else(|_| first_existing_chromium_binary())
}

fn first_existing_chromium_binary() -> PathBuf {
    // macOS bundle locations first: this preserves the long-standing macOS
    // discovery order. PATH lookup follows so a user-installed `chromium`
    // (e.g. Homebrew) is honored, then Linux executable names on any
    // platform, then the default constant as a last resort.
    #[cfg(target_os = "macos")]
    for path in [
        ::shadowdriver::DEFAULT_CHROMIUM_BINARY,
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        "/Applications/Google Chrome Canary.app/Contents/MacOS/Google Chrome Canary",
        "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
    ] {
        let path = PathBuf::from(path);
        if path.exists() {
            return path;
        }
    }
    for name in [
        "chromium",
        "chromium-browser",
        "google-chrome",
        "google-chrome-stable",
        "chrome",
        "microsoft-edge",
    ] {
        if let Some(path) = find_on_path(name) {
            return path;
        }
    }
    PathBuf::from(::shadowdriver::DEFAULT_CHROMIUM_BINARY)
}

/// Minimal `PATH` search for an executable file. This intentionally avoids a
/// `which` dependency for a few lines of standard-library code.
fn find_on_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        let candidate = dir.join(name);
        if is_executable_file(&candidate) {
            return Some(candidate);
        }
    }
    None
}

#[cfg(unix)]
fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt as _;
    path.is_file()
        && path
            .metadata()
            .is_ok_and(|metadata| metadata.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable_file(path: &Path) -> bool {
    path.is_file()
}

/// CDP `command()` timeouts are enforced inside the Rust transport; the
/// Python-side value is validated here so non-finite or negative durations
/// fail fast with a Python-native error instead of being silently accepted.
fn validate_timeout_secs(timeout: f64, what: &str) -> PyResult<()> {
    if !timeout.is_finite() || timeout < 0.0 {
        return Err(PyValueError::new_err(format!(
            "{what} must be a finite duration in seconds >= 0"
        )));
    }
    Ok(())
}

fn managed_profile_dir() -> PathBuf {
    std::env::var("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
        .join(".cache")
        .join("shadowdriver")
        .join("chromium-profile")
}

fn profile_process_commands_for(profile_dir: &Path) -> Vec<String> {
    let data_dir = profile_dir.to_string_lossy();
    let Ok(output) = Command::new("ps")
        .args(["ax", "-o", "pid=,command="])
        .output()
    else {
        return Vec::new();
    };
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter(|line| line.contains(&*data_dir))
        .map(|line| line.trim().to_string())
        .collect()
}

fn browser_log_tail_for(lines: usize, profile_dir: PathBuf) -> String {
    let log_file = profile_dir.join("chromium.log");
    let text = match std::fs::read_to_string(&log_file) {
        Ok(text) => text,
        Err(err) => return format!("Browser log unavailable at {}: {err}", log_file.display()),
    };
    let recent = text.lines().rev().take(lines).collect::<Vec<_>>();
    let mut body = recent
        .into_iter()
        .rev()
        .map(clip_log_line)
        .collect::<Vec<_>>()
        .join("\n");
    if body.is_empty() {
        body = "(empty log)".to_string();
    }
    format!(
        "Browser log tail ({log_file}):\n{body}",
        log_file = log_file.display()
    )
}

fn kill_profile(profile_dir: PathBuf) {
    for command in profile_process_commands_for(&profile_dir) {
        if let Some(pid) = command.split_whitespace().next() {
            let _ = Command::new("kill").arg("-TERM").arg(pid).output();
        }
    }
    for lock in [".parentlock", "lock"] {
        let path = profile_dir.join(lock);
        for _ in 0..20 {
            if !path.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        if path.exists() {
            let _ = std::fs::remove_file(&path);
        }
    }
    let _ = std::fs::remove_file(profile_dir.join("browser-pid"));
    let _ = std::fs::remove_file(profile_dir.join("devtools-port"));
    let _ = std::fs::remove_file(profile_dir.join("DevToolsActivePort"));
}

fn clip_log_line(line: &str) -> String {
    if line.len() <= 1000 {
        line.to_string()
    } else {
        format!(
            "{} ... {}",
            &line[..700],
            &line[line.len().saturating_sub(250)..]
        )
    }
}

fn with_gil<T>(f: impl for<'py> FnOnce(Python<'py>) -> T) -> T {
    Python::try_attach(f).expect("GIL must be held when called from Python event loop")
}

fn py_to_json(py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<json::Value> {
    let json_mod = py.import("json")?;
    let text: String = json_mod.call_method1("dumps", (value,))?.extract()?;
    json::from_str(&text).map_err(|_| PyValueError::new_err("value is not JSON-serializable"))
}

fn json_to_py(py: Python<'_>, value: &json::Value) -> PyResult<Py<PyAny>> {
    let json_mod = py.import("json")?;
    let text = json::to_string(value);
    Ok(json_mod.call_method1("loads", (text,))?.unbind())
}

fn parse_block_patterns(patterns: &Bound<'_, PyAny>) -> PyResult<Vec<BlockPattern>> {
    let mut out = Vec::new();
    for item in patterns.try_iter()? {
        let item = item?;
        let dict = item.cast::<pyo3::types::PyDict>()?;
        out.push(BlockPattern {
            protocol: dict
                .get_item("protocol")?
                .ok_or_else(|| PyValueError::new_err("block pattern missing protocol"))?
                .extract()?,
            hostname: dict
                .get_item("hostname")?
                .ok_or_else(|| PyValueError::new_err("block pattern missing hostname"))?
                .extract()?,
            pathname: dict
                .get_item("pathname")?
                .ok_or_else(|| PyValueError::new_err("block pattern missing pathname"))?
                .extract()?,
        });
    }
    Ok(out)
}

fn schedule_if_awaitable(py: Python<'_>, result: Py<PyAny>, event_loop: Option<&Py<PyAny>>) {
    let Ok(inspect) = py.import("inspect") else {
        return;
    };
    let Ok(awaitable) = inspect
        .call_method1("isawaitable", (result.bind(py),))
        .and_then(|value| value.extract::<bool>())
    else {
        return;
    };
    if !awaitable {
        return;
    }

    if let Some(event_loop) = event_loop {
        let event_loop = event_loop.bind(py);
        if let Ok(create_task) = event_loop.getattr("create_task") {
            let scheduled = event_loop
                .call_method1("call_soon_threadsafe", (create_task, result.clone_ref(py)))
                .is_ok();
            if scheduled {
                return;
            }
        }
    }

    if let Ok(asyncio) = py.import("asyncio") {
        if asyncio
            .call_method1("create_task", (result.clone_ref(py),))
            .is_ok()
        {
            return;
        }
    }

    close_awaitable(py, result);
}

fn close_awaitable(py: Python<'_>, result: Py<PyAny>) {
    let _ = result.call_method0(py, "close");
}

fn to_py_err(err: CrawlerError) -> PyErr {
    match err {
        CrawlerError::BrowserInUse(err) => BrowserInUseError::new_err(err.to_string()),
        CrawlerError::Protocol(err) => ProtocolError::new_err(err.message),
        CrawlerError::Backend(err) => BackendError::new_err(err.message),
    }
}
