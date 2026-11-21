use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

mod pool;
mod wake;

use wake::relay_wakes;

use ::shadowdriver::{
    BlockPattern, BrowserIdentityMode, ChromiumSessionOptions, ChromiumStartupOptions,
    CrawlerError, CrawlerSession, CrawlerTab, TabOptions, UBLOCK_ORIGIN_VERSION,
    chromium_startup_environment as chromium_startup_environment_impl,
    enable_extension_developer_mode, ensure_ublock_origin as ensure_ublock_origin_impl,
};
use miniserde::json;
use pyo3::exceptions::{PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyList};

pyo3::create_exception!(shadowdriver, ProtocolError, pyo3::exceptions::PyException);
pyo3::create_exception!(
    shadowdriver,
    BrowserInUseError,
    pyo3::exceptions::PyException
);

#[pyclass(
    name = "BrowserIdentityMode",
    module = "shadowdriver",
    eq,
    from_py_object
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PyBrowserIdentityMode {
    #[pyo3(name = "EMULATED")]
    Emulated,
    #[pyo3(name = "BROWSER_NATIVE")]
    BrowserNative,
}

impl PyBrowserIdentityMode {
    const fn from_rust(mode: BrowserIdentityMode) -> Self {
        match mode {
            BrowserIdentityMode::Emulated => Self::Emulated,
            BrowserIdentityMode::BrowserNative => Self::BrowserNative,
        }
    }

    const fn to_rust(self) -> BrowserIdentityMode {
        match self {
            Self::Emulated => BrowserIdentityMode::Emulated,
            Self::BrowserNative => BrowserIdentityMode::BrowserNative,
        }
    }
}
#[pyclass(
    name = "BrowserInstrumentation",
    module = "shadowdriver",
    eq,
    from_py_object
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PyBrowserInstrumentation {
    #[pyo3(name = "INSTRUMENTED_CAPTURE")]
    InstrumentedCapture,
    #[pyo3(name = "PASSIVE")]
    Passive,
}

impl PyBrowserInstrumentation {
    const fn to_rust(self) -> ::shadowdriver::BrowserInstrumentation {
        match self {
            Self::InstrumentedCapture => {
                ::shadowdriver::BrowserInstrumentation::InstrumentedCapture
            }
            Self::Passive => ::shadowdriver::BrowserInstrumentation::Passive,
        }
    }
}

#[pyclass(
    name = "NativeCompatibilityMode",
    module = "shadowdriver",
    eq,
    from_py_object
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PyNativeCompatibilityMode {
    #[pyo3(name = "DISABLED")]
    Disabled,
    #[pyo3(name = "ENABLED")]
    Enabled,
}

impl PyNativeCompatibilityMode {
    const fn to_rust(self) -> ::shadowdriver::NativeCompatibilityMode {
        match self {
            Self::Disabled => ::shadowdriver::NativeCompatibilityMode::Disabled,
            Self::Enabled => ::shadowdriver::NativeCompatibilityMode::Enabled,
        }
    }
    const fn from_rust(value: ::shadowdriver::NativeCompatibilityMode) -> Self {
        match value {
            ::shadowdriver::NativeCompatibilityMode::Disabled => Self::Disabled,
            ::shadowdriver::NativeCompatibilityMode::Enabled => Self::Enabled,
        }
    }
}

pyo3::create_exception!(shadowdriver, BackendError, pyo3::exceptions::PyException);
pyo3::create_exception!(shadowdriver, UblockError, pyo3::exceptions::PyException);
pyo3::create_exception!(
    shadowdriver,
    BrowserCrashedError,
    pyo3::exceptions::PyException
);

#[pyclass(name = "Browser", module = "shadowdriver")]
#[derive(Clone)]
struct PyBrowser {
    inner: CrawlerSession,
    external: bool,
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
    backend: ::shadowdriver::BrowserBackend,
    binary: PathBuf,
    profile_dir: PathBuf,
    headless: bool,
    persistent: bool,
    stealth: bool,
    identity_mode: PyBrowserIdentityMode,
    instrumentation: PyBrowserInstrumentation,
    native_compatibility: PyNativeCompatibilityMode,
    terminate: bool,
    extensions: Vec<PathBuf>,
}

#[pymethods]
impl PyBrowser {
    #[getter]
    fn profile_dir(&self) -> PyResult<PathBuf> {
        if self.external {
            return Err(PyRuntimeError::new_err("external browser has no local profile directory"));
        }
        Ok(self.inner.profile_dir().to_path_buf())
    }

    /// Immutable non-secret identity for the Chromium generation backing this
    /// async browser session. It is returned as plain Python data rather than
    /// a second binding-side object hierarchy.
    async fn provenance(&self) -> PyResult<Py<PyAny>> {
        relay_wakes(async move {
            let provenance = self.inner.provenance().await.map_err(to_py_err)?;
            with_gil(|py| provenance_to_py(py, &provenance))
        })
        .await
    }

    #[pyo3(signature = (preload_script=None, apply_stealth=None))]
    async fn new_tab(
        &self,
        preload_script: Option<String>,
        apply_stealth: Option<bool>,
    ) -> PyResult<PyTab> {
        relay_wakes(async move {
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
        })
        .await
    }

    #[pyo3(signature = (method, params=None, timeout=30.0))]
    async fn command(
        &self,
        method: String,
        params: Option<Py<PyAny>>,
        timeout: f64,
    ) -> PyResult<Py<PyAny>> {
        relay_wakes(async move {
            let timeout = duration_secs(timeout, "timeout")?;
            let session = self.inner.clone();
            let params = match &params {
                Some(p) => with_gil(|py| py_to_json(py, &p.bind(py)))?,
                None => json::Value::Object(json::Object::new()),
            };
            let result = session.command_with_timeout(&method, params, timeout).await.map_err(to_py_err)?;
            with_gil(|py| json_to_py(py, &result))
        })
        .await
    }

    #[pyo3(signature = (terminate=None))]
    async fn close(&self, terminate: Option<bool>) -> PyResult<()> {
        relay_wakes(async move {
            let terminate = terminate.unwrap_or(false);
            let session = self.inner.clone();
            session.close(terminate).await;
            Ok(())
        })
        .await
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
        relay_wakes(async move {
            let timeout = duration_secs(timeout, "timeout")?;
            let tab = self.inner.clone();
            let params = match &params {
                Some(p) => with_gil(|py| py_to_json(py, &p.bind(py)))?,
                None => json::Value::Object(json::Object::new()),
            };
            let result = tab.command_with_timeout(&method, params, timeout).await.map_err(to_py_err)?;
            with_gil(|py| json_to_py(py, &result))
        })
        .await
    }

    #[pyo3(signature = (url, wait="none".to_string(), timeout=15.0))]
    async fn navigate(&self, url: String, wait: String, timeout: f64) -> PyResult<()> {
        relay_wakes(async move {
            let tab = self.inner.clone();
            let timeout = duration_secs(timeout, "timeout")?;
            tab.navigate(&url, &wait, timeout).await.map_err(to_py_err)
        })
        .await
    }

    #[pyo3(signature = (timeout=20.0))]
    async fn ready(&self, timeout: Option<f64>) -> PyResult<()> {
        relay_wakes(async move {
            let tab = self.inner.clone();
            let timeout = duration_secs(timeout.unwrap_or(20.0), "timeout")?;
            tab.ready(timeout).await.map_err(to_py_err)
        })
        .await
    }

    #[pyo3(signature = (timeout=None))]
    async fn document_ready(&self, timeout: Option<f64>) -> PyResult<()> {
        relay_wakes(async move {
            let timeout = duration_secs(timeout.unwrap_or(20.0), "timeout")?;
            self.inner.document_ready(timeout).await.map_err(to_py_err)
        })
        .await
    }

    async fn evaluate(&self, js: String) -> PyResult<Py<PyAny>> {
        relay_wakes(async move {
            let tab = self.inner.clone();
            let result = tab.evaluate(&js).await.map_err(to_py_err)?;
            with_gil(|py| json_to_py(py, &result))
        })
        .await
    }

    async fn activate(&self) -> PyResult<()> {
        relay_wakes(async move {
            let tab = self.inner.clone();
            tab.activate().await.map_err(to_py_err)
        })
        .await
    }

    async fn close(&self) -> PyResult<()> {
        relay_wakes(async move {
            let tab = self.inner.clone();
            self.handlers.lock().unwrap().clear();
            tab.close().await.map_err(to_py_err)
        })
        .await
    }

    async fn fetch_bytes(&self, url: String) -> PyResult<Py<PyBytes>> {
        relay_wakes(async move {
            let tab = self.inner.clone();
            let body = tab.fetch_bytes(&url).await.map_err(to_py_err)?;
            with_gil(|py| Ok(PyBytes::new(py, &body).unbind()))
        })
        .await
    }

    #[pyo3(signature = (request_id, *, max_bytes))]
    async fn response_body(&self, request_id: String, max_bytes: usize) -> PyResult<Py<PyBytes>> {
        relay_wakes(async move {
            if max_bytes == 0 {
                return Err(PyValueError::new_err("max_bytes must be positive"));
            }
            let tab = self.inner.clone();
            let body = tab
                .response_body(&request_id, max_bytes)
                .await
                .map_err(to_py_err)?;
            with_gil(|py| Ok(PyBytes::new(py, &body).unbind()))
        })
        .await
    }

    async fn get_cookies(&self) -> PyResult<Py<PyAny>> {
        relay_wakes(async move {
            let tab = self.inner.clone();
            let result = tab.get_cookies().await.map_err(to_py_err)?;
            with_gil(|py| json_to_py(py, &result))
        })
        .await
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
        relay_wakes(async move {
            let tab = self.inner.clone();
            let patterns = with_gil(|py| parse_block_patterns(&patterns.bind(py)))?;
            tab.block_requests(patterns).await.map_err(to_py_err)
        })
        .await
    }

    async fn human_click(&self, x: f64, y: f64) -> PyResult<()> {
        relay_wakes(async move {
            let tab = self.inner.clone();
            tab.human_click(x, y).await.map_err(to_py_err)
        })
        .await
    }

    async fn human_scroll(&self, target_y: f64) -> PyResult<()> {
        relay_wakes(async move {
            let tab = self.inner.clone();
            tab.human_scroll(target_y).await.map_err(to_py_err)
        })
        .await
    }
}

#[pymethods]
impl PyBrowserSessionContext {
    async fn __aenter__(&self) -> PyResult<(PyBrowser, PyTab)> {
        relay_wakes(async move {
            let options = self.options.clone();
            let external = options.backend == ::shadowdriver::BrowserBackend::Bctl;
            let (browser, tab) = ensure_browser_inner(options).await?;
            *self.state.lock().unwrap() = Some((browser.clone(), tab.clone()));
            Ok((PyBrowser { inner: browser, external }, py_tab(tab)))
        })
        .await
    }

    async fn __aexit__(
        &self,
        _exc_type: Py<PyAny>,
        _exc: Py<PyAny>,
        _tb: Py<PyAny>,
    ) -> PyResult<bool> {
        relay_wakes(async move {
            let terminate = self.options.terminate;
            let pair = self.state.lock().unwrap().take();
            if let Some((browser, tab)) = pair {
                let _ = tab.close().await;
                browser.close(terminate).await;
            }
            Ok(false)
        })
        .await
    }
}

struct PendingExternalBrowser(Option<(CrawlerSession, CrawlerTab)>);

impl Drop for PendingExternalBrowser {
    fn drop(&mut self) {
        if let Some((browser, _tab)) = self.0.take() {
            ::shadowdriver::rt::spawn(async move { browser.close(false).await; });
        }
    }
}

#[pyfunction]
#[pyo3(signature = (control_url, *, stealth=true))]
async fn connect_browser(control_url: String, stealth: bool) -> PyResult<(PyBrowser, PyTab)> {
    relay_wakes(async move {
        let (sender, receiver) = ::shadowdriver::rt::sync::oneshot::channel();
        ::shadowdriver::rt::spawn(async move {
            let result = async {
                let browser = CrawlerSession::connect_external(control_url, stealth).await?;
                let tab = match browser.new_tab(TabOptions {
                    apply_stealth: stealth,
                    ..TabOptions::default()
                }).await {
                    Ok(tab) => tab,
                    Err(error) => {
                        browser.close(false).await;
                        return Err(error);
                    }
                };
                Ok::<_, CrawlerError>(PendingExternalBrowser(Some((browser, tab))))
            }.await;
            let _ = sender.send(result);
        });
        let mut pending = receiver.await.map_err(|_| BackendError::new_err("external browser connection failed"))?
            .map_err(|_| BackendError::new_err("external browser connection failed"))?;
        let (browser, tab) = pending.0.take().expect("attachment result is present");
        Ok((PyBrowser { inner: browser, external: true }, py_tab(tab)))
    }).await
}

#[pyfunction]
#[pyo3(signature = (*, binary=None, profile_dir=None, headless=true, persistent=true, stealth=true, extensions=None, identity_mode=None, instrumentation=None, native_compatibility=None, backend=None))]
async fn ensure_browser(
    binary: Option<PathBuf>,
    profile_dir: Option<PathBuf>,
    headless: bool,
    persistent: bool,
    stealth: bool,
    extensions: Option<Vec<PathBuf>>,
    identity_mode: Option<PyBrowserIdentityMode>,
    instrumentation: Option<PyBrowserInstrumentation>,
    native_compatibility: Option<PyNativeCompatibilityMode>,
    backend: Option<String>,
) -> PyResult<(PyBrowser, PyTab)> {
    relay_wakes(async move {
        let options = options(
            binary,
            profile_dir,
            headless,
            persistent,
            stealth,
            true,
            extensions,
            identity_mode,
            instrumentation,
            native_compatibility,
            backend,
        )?;
        let external = options.backend == ::shadowdriver::BrowserBackend::Bctl;
        let (browser, tab) = ensure_browser_inner(options).await?;
        Ok((PyBrowser { inner: browser, external }, py_tab(tab)))
    })
    .await
}

#[pyfunction]
#[pyo3(signature = (*, binary=None, profile_dir=None, headless=true, persistent=true, stealth=true, terminate=true, extensions=None, identity_mode=None, instrumentation=None, native_compatibility=None, backend=None))]
fn browser_session(
    binary: Option<PathBuf>,
    profile_dir: Option<PathBuf>,
    headless: bool,
    persistent: bool,
    stealth: bool,
    terminate: bool,
    extensions: Option<Vec<PathBuf>>,
    identity_mode: Option<PyBrowserIdentityMode>,
    instrumentation: Option<PyBrowserInstrumentation>,
    native_compatibility: Option<PyNativeCompatibilityMode>,
    backend: Option<String>,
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
            identity_mode,
            instrumentation,
            native_compatibility,
            backend,
        )?,
        state: Arc::new(Mutex::new(None)),
    })
}

#[pyfunction]
#[pyo3(signature = (tab, url, timeout=None))]
async fn navigate(tab: Py<PyTab>, url: String, timeout: Option<f64>) -> PyResult<()> {
    relay_wakes(async move {
        let inner = with_gil(|py| tab.borrow(py).inner.clone());
        let timeout = duration_secs(timeout.unwrap_or(15.0), "timeout")?;
        inner
            .navigate(&url, "none", timeout)
            .await
            .map_err(to_py_err)
    })
    .await
}

#[pyfunction]
async fn fetch_bytes(tab: Py<PyTab>, url: String) -> PyResult<Py<PyBytes>> {
    relay_wakes(async move {
        let inner = with_gil(|py| tab.borrow(py).inner.clone());
        let body = inner.fetch_bytes(&url).await.map_err(to_py_err)?;
        with_gil(|py| Ok(PyBytes::new(py, &body).unbind()))
    })
    .await
}

#[pyfunction]
async fn human_click(tab: Py<PyTab>, x: f64, y: f64) -> PyResult<()> {
    relay_wakes(async move {
        let inner = with_gil(|py| tab.borrow(py).inner.clone());
        inner.human_click(x, y).await.map_err(to_py_err)
    })
    .await
}

#[pyfunction]
async fn human_scroll(tab: Py<PyTab>, target_y: f64) -> PyResult<()> {
    relay_wakes(async move {
        let inner = with_gil(|py| tab.borrow(py).inner.clone());
        inner.human_scroll(target_y).await.map_err(to_py_err)
    })
    .await
}

#[pyfunction]
#[pyo3(signature = (min_s=None, max_s=None))]
async fn think(min_s: Option<f64>, max_s: Option<f64>) -> PyResult<()> {
    relay_wakes(async move {
        let min_s = min_s.unwrap_or(1.5);
        let max_s = max_s.unwrap_or(5.0);
        validate_duration_secs(min_s, "min_s")?;
        validate_duration_secs(max_s, "max_s")?;
        let max_s = max_s.max(min_s);
        let secs = min_s + (max_s - min_s) * fastrand::f64();
        thread_sleep(duration_secs(secs, "duration")?).await;
        Ok(())
    })
    .await
}

#[pyfunction]
async fn sleep(ms: f64) -> PyResult<()> {
    relay_wakes(async move {
        let duration = duration_millis(ms, "ms")?;
        thread_sleep(duration).await;
        Ok(())
    })
    .await
}

#[pyfunction]
async fn ensure_ublock_origin() -> PyResult<PathBuf> {
    relay_wakes(async move {
        ensure_ublock_origin_impl()
            .await
            .map_err(|e| UblockError::new_err(e.to_string()))
    })
    .await
}

#[pyfunction]
#[pyo3(signature = (profile_root=None, binary=None, headless=true, http_only=false, ublock=true, keep_browser_extensions=false, extensions=None, identity_mode=None, native_compatibility=None))]
/// Resolve the Chromium launch environment shadowdriver would use.
///
/// The returned `ChromiumStartupEnvironment` is the same object type
/// `ChromiumBackendOptions.startup_environment` accepts, so a caller that
/// launches the browser itself can hand the pool the environment it used.
/// Field names (`binary`, `profile_dir`, `port`, `extensions`, `args`) match
/// the dictionaries this function returned before the pool API existed;
/// `control_url` is now a derived property and `headless`/`http_only` are
/// carried on the object as well.
async fn chromium_startup_environment(
    profile_root: Option<PathBuf>,
    binary: Option<PathBuf>,
    headless: bool,
    http_only: bool,
    ublock: bool,
    keep_browser_extensions: bool,
    extensions: Option<Vec<PathBuf>>,
    identity_mode: Option<PyBrowserIdentityMode>,
    native_compatibility: Option<PyNativeCompatibilityMode>,
) -> PyResult<Py<pool::PyChromiumStartupEnvironment>> {
    relay_wakes(async move {
        let profile_root = profile_root.unwrap_or_else(managed_profile_dir);
        let mut options = ChromiumStartupOptions::new(profile_root);
        options.binary = binary.unwrap_or_else(default_binary);
        options.native_compatibility = native_compatibility
            .unwrap_or(PyNativeCompatibilityMode::Disabled)
            .to_rust();
        options.headless = headless;
        options.http_only = http_only;
        options.ublock = ublock;
        options.keep_browser_extensions = keep_browser_extensions;
        options.extensions = extensions.unwrap_or_default();
        options.identity_mode = identity_mode
            .unwrap_or(PyBrowserIdentityMode::Emulated)
            .to_rust();
        let environment = chromium_startup_environment_impl(options)
            .await
            .map_err(BackendError::new_err)?;
        with_gil(|py| {
            Py::new(
                py,
                pool::PyChromiumStartupEnvironment::from_rust(environment),
            )
        })
    })
    .await
}

#[pyfunction]
async fn default_chromium_binary() -> PathBuf {
    relay_wakes(async move {
        ::shadowdriver::default_chromium_binary()
    })
    .await
}

#[pyfunction]
async fn default_profile_dir() -> PyResult<PathBuf> {
    relay_wakes(async move {
        Ok(managed_profile_dir())
    })
    .await
}

#[pyfunction]
#[pyo3(signature = (profile_dir=None))]
async fn profile_process_commands(profile_dir: Option<PathBuf>) -> PyResult<Vec<String>> {
    relay_wakes(async move {
        let profile_dir = profile_dir.unwrap_or_else(managed_profile_dir);
        spawn_blocking(move || profile_process_commands_for(&profile_dir)).await
    })
    .await
}

#[pyfunction]
#[pyo3(signature = (lines=40, profile_dir=None))]
async fn browser_log_tail(lines: usize, profile_dir: Option<PathBuf>) -> PyResult<String> {
    relay_wakes(async move {
        let profile_dir = profile_dir.unwrap_or_else(managed_profile_dir);
        spawn_blocking(move || browser_log_tail_for(lines, profile_dir)).await
    })
    .await
}

#[pyfunction]
#[pyo3(signature = (profile_dir=None))]
async fn kill(profile_dir: Option<PathBuf>) -> PyResult<()> {
    relay_wakes(async move {
        let profile_dir = profile_dir.unwrap_or_else(managed_profile_dir);
        spawn_blocking(move || {
            kill_profile(profile_dir);
            Ok(())
        })
        .await?
    })
    .await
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
    relay_wakes(async move {
        let profile_dir = profile_dir.unwrap_or_else(managed_profile_dir);
        let binary = binary.unwrap_or_else(default_binary);
        let extra_args = extra_args.unwrap_or_default();
        let result = spawn_blocking(move || {
            launch_browser_window_for(&profile_dir, &binary, &url, &extra_args, activate)
        })
        .await?;
        result.map_err(BackendError::new_err)
    })
    .await
}

#[pyfunction]
#[pyo3(signature = (profile_dir=None, poll_interval=1.0, startup_timeout=20.0))]
async fn wait_browser_window_exit(
    profile_dir: Option<PathBuf>,
    poll_interval: f64,
    startup_timeout: f64,
) -> PyResult<()> {
    relay_wakes(async move {
        validate_duration_secs(poll_interval, "poll_interval")?;
        validate_duration_secs(startup_timeout, "startup_timeout")?;
        let profile_dir = profile_dir.unwrap_or_else(managed_profile_dir);
        let result = spawn_blocking(move || {
            wait_browser_window_exit_for(&profile_dir, poll_interval, startup_timeout)
        })
        .await?;
        result.map_err(BrowserCrashedError::new_err)
    })
    .await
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
    use std::os::unix::process::CommandExt;
    let mut child = Command::new(binary)
        .process_group(0)
        .args(args)
        .stdout(Stdio::from(
            log.try_clone().map_err(|e| format!("clone log: {e}"))?,
        ))
        .stderr(Stdio::from(log))
        .stdin(Stdio::null())
        .spawn()
        .map_err(|e| format!("spawn {}: {e}", binary.display()))?;
    ::shadowdriver::process::save_browser_pid(profile_dir, child.id());
    std::thread::spawn(move || {
        if let Err(error) = child.wait() {
            eprintln!("reap interactive Chromium: {error}");
        }
    });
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
    ]);
    if cfg!(target_os = "macos") {
        args.push("--use-mock-keychain".to_string());
    }
    args.extend([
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
    m.add_class::<PyBrowserIdentityMode>()?;
    m.add_class::<PyBrowserInstrumentation>()?;
    m.add_class::<PyNativeCompatibilityMode>()?;
    m.add_class::<PyTab>()?;
    m.add_class::<PyBrowserSessionContext>()?;
    m.add_function(wrap_pyfunction!(connect_browser, m)?)?;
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
    pool::register(m)?;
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
    opts.backend = options.backend;
    opts.headless = options.headless;
    opts.persistent = options.persistent;
    opts.stealth = options.stealth;
    opts.identity_mode = options.identity_mode.to_rust();
    opts.instrumentation = options.instrumentation.to_rust();
    opts.native_compatibility = options.native_compatibility.to_rust();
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

pub(crate) fn provenance_to_py(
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
    let identity_mode = match provenance.identity_mode {
        BrowserIdentityMode::Emulated => "emulated",
        BrowserIdentityMode::BrowserNative => "browser_native",
    };
    value.set_item("identity_mode", identity_mode)?;
    value.set_item(
        "instrumentation",
        if provenance.instrumentation == ::shadowdriver::BrowserInstrumentation::Passive {
            "passive"
        } else {
            "instrumented_capture"
        },
    )?;
    value.set_item(
        "native_compatibility",
        if provenance.native_compatibility == ::shadowdriver::NativeCompatibilityMode::Enabled {
            "enabled"
        } else {
            "disabled"
        },
    )?;
    value.set_item("launch_policy_verified", provenance.launch_policy_verified)?;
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
    identity_mode: Option<PyBrowserIdentityMode>,
    instrumentation: Option<PyBrowserInstrumentation>,
    native_compatibility: Option<PyNativeCompatibilityMode>,
    backend: Option<String>,
) -> PyResult<PyOptions> {
    let backend = match backend.as_deref() {
        Some("bctl") => ::shadowdriver::BrowserBackend::Bctl,
        Some("native") => ::shadowdriver::BrowserBackend::Native,
        None if binary.is_some() || std::env::var_os("SHADOWDRIVER_CHROMIUM_BINARY").is_some_and(|value| !value.is_empty()) => ::shadowdriver::BrowserBackend::Native,
        None => ::shadowdriver::BrowserBackend::Bctl,
        Some(_) => return Err(PyValueError::new_err("backend must be 'bctl' or 'native'")),
    };
    if backend == ::shadowdriver::BrowserBackend::Bctl && binary.is_some() {
        return Err(BackendError::new_err("bctl cannot use a host binary; set SHADOWDRIVER_CHROMIUM_BINARY or backend=\"native\""));
    }
    if backend == ::shadowdriver::BrowserBackend::Bctl && profile_dir.is_some() {
        return Err(BackendError::new_err("bctl cannot use a host profile directory; set SHADOWDRIVER_CHROMIUM_BINARY or backend='native'"));
    }
    Ok(PyOptions {
        backend,
        binary: binary.unwrap_or_else(|| if backend == ::shadowdriver::BrowserBackend::Bctl { PathBuf::new() } else { default_binary() }),
        profile_dir: profile_dir.unwrap_or_else(|| if backend == ::shadowdriver::BrowserBackend::Bctl { PathBuf::new() } else { managed_profile_dir() }),
        headless,
        persistent,
        stealth,
        instrumentation: instrumentation.unwrap_or(PyBrowserInstrumentation::InstrumentedCapture),
        native_compatibility: native_compatibility.unwrap_or(PyNativeCompatibilityMode::Disabled),
        identity_mode: identity_mode.unwrap_or(PyBrowserIdentityMode::Emulated),
        terminate,
        extensions: extensions.unwrap_or_default(),
    })
}

fn default_binary() -> PathBuf {
    ::shadowdriver::default_chromium_binary()
}

fn validate_duration_secs(value: f64, what: &str) -> PyResult<()> {
    if !value.is_finite() || value < 0.0 || Duration::try_from_secs_f64(value).is_err() {
        return Err(PyValueError::new_err(format!(
            "{what} must be a finite duration >= 0 that fits in Rust's duration range"
        )));
    }
    Ok(())
}

pub(crate) fn duration_secs(value: f64, what: &str) -> PyResult<Duration> {
    validate_duration_secs(value, what)?;
    Ok(Duration::from_secs_f64(value))
}

fn duration_millis(value: f64, what: &str) -> PyResult<Duration> {
    if !value.is_finite() || value < 0.0 {
        return Err(PyValueError::new_err(format!(
            "{what} must be a finite duration >= 0"
        )));
    }
    Duration::try_from_secs_f64(value / 1000.0).map_err(|_| {
        PyValueError::new_err(format!(
            "{what} must be a finite duration >= 0 that fits in Rust's duration range"
        ))
    })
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
    ::shadowdriver::process::profile_process_commands(profile_dir)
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
    ::shadowdriver::process::terminate_profile_processes(&profile_dir);
}

fn clip_log_line(line: &str) -> String {
    if line.len() <= 1000 {
        line.to_string()
    } else {
        let mut head = 700;
        while !line.is_char_boundary(head) {
            head -= 1;
        }
        let mut tail = line.len().saturating_sub(250);
        while !line.is_char_boundary(tail) {
            tail += 1;
        }
        format!("{} ... {}", &line[..head], &line[tail..])
    }
}

pub(crate) fn with_gil<T>(f: impl for<'py> FnOnce(Python<'py>) -> T) -> T {
    Python::try_attach(f).expect("GIL must be held when called from Python event loop")
}

pub(crate) fn py_to_json(py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<json::Value> {
    let json_mod = py.import("json")?;
    let kwargs = PyDict::new(py);
    kwargs.set_item("allow_nan", false)?;
    let text: String = json_mod
        .call_method("dumps", (value,), Some(&kwargs))?
        .extract()?;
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

#[cfg(test)]
mod lifecycle_tests {
    #[test]
    fn unicode_log_clipping_keeps_both_boundaries() {
        let line = "€".repeat(501);
        let clipped = super::clip_log_line(&line);
        assert!(clipped.starts_with("€"));
        assert!(clipped.ends_with("€"));
        assert!(clipped.contains(" ... "));
        assert!(clipped.len() <= 955);
    }

    #[test]
    fn interactive_browser_uses_mock_keychain_only_on_macos() {
        let args =
            super::interactive_browser_args(std::path::Path::new("/profile"), &[], "about:blank");
        assert_eq!(
            args.iter()
                .any(|argument| argument == "--use-mock-keychain"),
            cfg!(target_os = "macos")
        );
    }
}
