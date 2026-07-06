use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ::shadowdriver::{
    BlockPattern, ChromiumSessionOptions, CrawlerError, CrawlerSession, CrawlerTab,
    FirefoxSessionOptions, TabOptions, UBLOCK_ORIGIN_VERSION,
    ensure_ublock_origin as ensure_ublock_origin_impl,
};
use miniserde::json;
use pyo3::exceptions::{PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyTuple};

pyo3::create_exception!(shadowdriver, ProtocolError, pyo3::exceptions::PyException);
pyo3::create_exception!(
    shadowdriver,
    BrowserInUseError,
    pyo3::exceptions::PyException
);
pyo3::create_exception!(shadowdriver, BackendError, pyo3::exceptions::PyException);
pyo3::create_exception!(shadowdriver, UblockError, pyo3::exceptions::PyException);

#[pyclass(name = "Browser", skip_from_py_object)]
#[derive(Clone)]
struct PyBrowser {
    inner: CrawlerSession,
}

#[pyclass(name = "Tab")]
struct PyTab {
    inner: CrawlerTab,
    handlers: Mutex<Vec<::shadowdriver::CrawlerEventHandlerGuard>>,
}

#[pyclass(name = "BrowserSessionContext")]
struct PyBrowserSessionContext {
    options: PyOptions,
    state: Arc<Mutex<Option<(CrawlerSession, CrawlerTab)>>>,
}

#[derive(Clone)]
struct PyOptions {
    browser: BrowserBackend,
    binary: PathBuf,
    profile_dir: PathBuf,
    headless: bool,
    persistent: bool,
    stealth: bool,
    terminate: bool,
    extensions: Vec<PathBuf>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BrowserBackend {
    Firefox,
    Chromium,
}

#[pymethods]
impl PyBrowser {
    #[getter]
    fn profile_dir(&self) -> PathBuf {
        self.inner.profile_dir().to_path_buf()
    }

    #[pyo3(signature = (preload_script=None, apply_stealth=None))]
    fn new_tab<'py>(
        &self,
        py: Python<'py>,
        preload_script: Option<String>,
        apply_stealth: Option<bool>,
    ) -> PyResult<Bound<'py, PyAny>> {
        let session = self.inner.clone();
        let apply_stealth = apply_stealth.unwrap_or(true);
        pyo3_async_runtimes::tokio::future_into_py(py, async move {
            let tab = session
                .new_tab(TabOptions {
                    preload_script,
                    apply_stealth,
                    ..TabOptions::default()
                })
                .await
                .map_err(to_py_err)?;
            Python::attach(|py| Py::new(py, py_tab(tab)))
        })
    }

    #[pyo3(signature = (method, params=None, timeout=30.0))]
    fn command<'py>(
        &self,
        py: Python<'py>,
        method: String,
        params: Option<Bound<'py, PyAny>>,
        timeout: f64,
    ) -> PyResult<Bound<'py, PyAny>> {
        let _ = timeout;
        let session = self.inner.clone();
        let params = py_to_json_or_empty(py, params.as_ref())?;
        pyo3_async_runtimes::tokio::future_into_py(py, async move {
            let result = session.command(&method, params).await.map_err(to_py_err)?;
            Python::attach(|py| json_to_py(py, &result))
        })
    }

    #[pyo3(signature = (terminate=None))]
    fn close<'py>(&self, py: Python<'py>, terminate: Option<bool>) -> PyResult<Bound<'py, PyAny>> {
        let session = self.inner.clone();
        let terminate = terminate.unwrap_or(false);
        pyo3_async_runtimes::tokio::future_into_py(py, async move {
            session.close(terminate).await;
            Ok(())
        })
    }
}

#[pymethods]
impl PyTab {
    #[getter]
    fn context(&self) -> String {
        self.inner.context().to_string()
    }

    #[pyo3(signature = (method, params=None, timeout=30.0))]
    fn command<'py>(
        &self,
        py: Python<'py>,
        method: String,
        params: Option<Bound<'py, PyAny>>,
        timeout: f64,
    ) -> PyResult<Bound<'py, PyAny>> {
        let _ = timeout;
        let tab = self.inner.clone();
        let params = py_to_json_or_empty(py, params.as_ref())?;
        pyo3_async_runtimes::tokio::future_into_py(py, async move {
            let result = tab.command(&method, params).await.map_err(to_py_err)?;
            Python::attach(|py| json_to_py(py, &result))
        })
    }

    #[pyo3(signature = (url, wait="none".to_string(), timeout=15.0))]
    fn navigate<'py>(
        &self,
        py: Python<'py>,
        url: String,
        wait: String,
        timeout: f64,
    ) -> PyResult<Bound<'py, PyAny>> {
        let tab = self.inner.clone();
        let timeout = Duration::from_secs_f64(timeout.max(0.0));
        pyo3_async_runtimes::tokio::future_into_py(py, async move {
            tab.navigate(&url, &wait, timeout).await.map_err(to_py_err)
        })
    }

    #[pyo3(signature = (timeout=20.0))]
    fn wait_ready<'py>(
        &self,
        py: Python<'py>,
        timeout: Option<f64>,
    ) -> PyResult<Bound<'py, PyAny>> {
        let tab = self.inner.clone();
        let timeout = Duration::from_secs_f64(timeout.unwrap_or(20.0).max(0.0));
        pyo3_async_runtimes::tokio::future_into_py(py, async move {
            tab.wait_ready(timeout).await.map_err(to_py_err)
        })
    }

    fn evaluate<'py>(&self, py: Python<'py>, js: String) -> PyResult<Bound<'py, PyAny>> {
        let tab = self.inner.clone();
        pyo3_async_runtimes::tokio::future_into_py(py, async move {
            let result = tab.evaluate(&js).await.map_err(to_py_err)?;
            Python::attach(|py| json_to_py(py, &result))
        })
    }

    fn activate<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let tab = self.inner.clone();
        pyo3_async_runtimes::tokio::future_into_py(py, async move {
            tab.activate().await.map_err(to_py_err)
        })
    }

    fn close<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let tab = self.inner.clone();
        self.handlers.lock().unwrap().clear();
        pyo3_async_runtimes::tokio::future_into_py(py, async move {
            tab.close().await.map_err(to_py_err)
        })
    }

    fn fetch_bytes<'py>(&self, py: Python<'py>, url: String) -> PyResult<Bound<'py, PyAny>> {
        let tab = self.inner.clone();
        pyo3_async_runtimes::tokio::future_into_py(py, async move {
            let body = tab.fetch_bytes(&url).await.map_err(to_py_err)?;
            Python::attach(|py| Ok(pyo3::types::PyBytes::new(py, &body).into_any().unbind()))
        })
    }

    fn get_cookies<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let tab = self.inner.clone();
        pyo3_async_runtimes::tokio::future_into_py(py, async move {
            let result = tab.get_cookies().await.map_err(to_py_err)?;
            Python::attach(|py| json_to_py(py, &result))
        })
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

    fn block_requests<'py>(
        &self,
        py: Python<'py>,
        patterns: Bound<'py, PyAny>,
    ) -> PyResult<Bound<'py, PyAny>> {
        let tab = self.inner.clone();
        let patterns = parse_block_patterns(&patterns)?;
        pyo3_async_runtimes::tokio::future_into_py(py, async move {
            tab.block_requests(patterns).await.map_err(to_py_err)
        })
    }

    fn human_click<'py>(&self, py: Python<'py>, x: f64, y: f64) -> PyResult<Bound<'py, PyAny>> {
        let tab = self.inner.clone();
        pyo3_async_runtimes::tokio::future_into_py(py, async move {
            tab.human_click(x, y).await.map_err(to_py_err)
        })
    }

    fn human_scroll<'py>(&self, py: Python<'py>, target_y: f64) -> PyResult<Bound<'py, PyAny>> {
        let tab = self.inner.clone();
        pyo3_async_runtimes::tokio::future_into_py(py, async move {
            tab.human_scroll(target_y).await.map_err(to_py_err)
        })
    }
}

#[pymethods]
impl PyBrowserSessionContext {
    fn __aenter__<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let options = self.options.clone();
        let state = Arc::clone(&self.state);
        pyo3_async_runtimes::tokio::future_into_py(py, async move {
            let (browser, tab) = ensure_browser_inner(options).await?;
            *state.lock().unwrap() = Some((browser.clone(), tab.clone()));
            Python::attach(|py| {
                let browser = Py::new(py, PyBrowser { inner: browser })?;
                let tab = Py::new(py, py_tab(tab))?;
                Ok(PyTuple::new(py, [browser.into_any(), tab.into_any()])?.unbind())
            })
        })
    }

    fn __aexit__<'py>(
        &self,
        py: Python<'py>,
        _exc_type: Bound<'py, PyAny>,
        _exc: Bound<'py, PyAny>,
        _tb: Bound<'py, PyAny>,
    ) -> PyResult<Bound<'py, PyAny>> {
        let state = Arc::clone(&self.state);
        let terminate = self.options.terminate;
        pyo3_async_runtimes::tokio::future_into_py(py, async move {
            let pair = state.lock().unwrap().take();
            if let Some((browser, tab)) = pair {
                let _ = tab.close().await;
                browser.close(terminate).await;
            }
            Ok(false)
        })
    }
}

#[pyfunction]
#[pyo3(signature = (*, browser="chromium".to_string(), binary=None, profile_dir=None, headless=true, persistent=true, stealth=true, extensions=None))]
fn ensure_browser<'py>(
    py: Python<'py>,
    browser: String,
    binary: Option<PathBuf>,
    profile_dir: Option<PathBuf>,
    headless: bool,
    persistent: bool,
    stealth: bool,
    extensions: Option<Vec<PathBuf>>,
) -> PyResult<Bound<'py, PyAny>> {
    let options = options(
        &browser,
        binary,
        profile_dir,
        headless,
        persistent,
        stealth,
        true,
        extensions,
    )?;
    pyo3_async_runtimes::tokio::future_into_py(py, async move {
        let (browser, tab) = ensure_browser_inner(options).await?;
        Python::attach(|py| {
            let browser = Py::new(py, PyBrowser { inner: browser })?;
            let tab = Py::new(py, py_tab(tab))?;
            Ok(PyTuple::new(py, [browser.into_any(), tab.into_any()])?.unbind())
        })
    })
}

#[pyfunction]
#[pyo3(signature = (*, browser="chromium".to_string(), binary=None, profile_dir=None, headless=true, persistent=true, stealth=true, terminate=true, extensions=None))]
fn browser_session(
    browser: String,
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
            &browser,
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
fn navigate<'py>(
    py: Python<'py>,
    tab: PyRef<'py, PyTab>,
    url: String,
    timeout: Option<f64>,
) -> PyResult<Bound<'py, PyAny>> {
    tab.navigate(py, url, "none".to_string(), timeout.unwrap_or(15.0))
}

#[pyfunction]
fn fetch_bytes<'py>(
    py: Python<'py>,
    tab: PyRef<'py, PyTab>,
    url: String,
) -> PyResult<Bound<'py, PyAny>> {
    tab.fetch_bytes(py, url)
}

#[pyfunction]
fn human_click<'py>(
    py: Python<'py>,
    tab: PyRef<'py, PyTab>,
    x: f64,
    y: f64,
) -> PyResult<Bound<'py, PyAny>> {
    tab.human_click(py, x, y)
}

#[pyfunction]
fn human_scroll<'py>(
    py: Python<'py>,
    tab: PyRef<'py, PyTab>,
    target_y: f64,
) -> PyResult<Bound<'py, PyAny>> {
    tab.human_scroll(py, target_y)
}

#[pyfunction]
#[pyo3(signature = (min_s=None, max_s=None))]
fn think<'py>(
    py: Python<'py>,
    min_s: Option<f64>,
    max_s: Option<f64>,
) -> PyResult<Bound<'py, PyAny>> {
    let min_s = min_s.unwrap_or(1.5).max(0.0);
    let max_s = max_s.unwrap_or(5.0).max(min_s);
    pyo3_async_runtimes::tokio::future_into_py(py, async move {
        let secs = min_s + (max_s - min_s) * fastrand::f64();
        tokio::time::sleep(Duration::from_secs_f64(secs)).await;
        Ok(())
    })
}

#[pyfunction]
fn sleep<'py>(py: Python<'py>, ms: f64) -> PyResult<Bound<'py, PyAny>> {
    let duration = Duration::from_secs_f64((ms / 1000.0).max(0.0));
    pyo3_async_runtimes::tokio::future_into_py(py, async move {
        tokio::time::sleep(duration).await;
        Ok(())
    })
}

#[pyfunction]
fn ensure_ublock_origin<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    pyo3_async_runtimes::tokio::future_into_py(py, async move {
        let path = ensure_ublock_origin_impl()
            .await
            .map_err(|e| UblockError::new_err(e.to_string()))?;
        Ok(path)
    })
}

#[pyfunction]
fn default_firefox_binary<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    pyo3_async_runtimes::tokio::future_into_py(py, async {
        Ok(PathBuf::from(::shadowdriver::DEFAULT_FIREFOX_BINARY))
    })
}

#[pyfunction]
fn default_chromium_binary<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    pyo3_async_runtimes::tokio::future_into_py(py, async {
        Ok(PathBuf::from(::shadowdriver::DEFAULT_CHROMIUM_BINARY))
    })
}

#[pyfunction]
#[pyo3(signature = (browser="chromium".to_string()))]
fn default_browser_binary<'py>(py: Python<'py>, browser: String) -> PyResult<Bound<'py, PyAny>> {
    let backend = parse_backend(&browser)?;
    pyo3_async_runtimes::tokio::future_into_py(py, async move { Ok(default_binary(backend)) })
}

#[pyfunction]
#[pyo3(signature = (browser="chromium".to_string()))]
fn default_profile_dir<'py>(py: Python<'py>, browser: String) -> PyResult<Bound<'py, PyAny>> {
    let backend = parse_backend(&browser)?;
    pyo3_async_runtimes::tokio::future_into_py(py, async move { Ok(managed_profile_dir(backend)) })
}

#[pyfunction]
#[pyo3(signature = (profile_dir=None, browser="chromium".to_string()))]
fn profile_process_commands<'py>(
    py: Python<'py>,
    profile_dir: Option<PathBuf>,
    browser: String,
) -> PyResult<Bound<'py, PyAny>> {
    let backend = parse_backend(&browser)?;
    pyo3_async_runtimes::tokio::future_into_py(py, async move {
        spawn_blocking(move || {
            profile_process_commands_for(
                &profile_dir.unwrap_or_else(|| managed_profile_dir(backend)),
            )
        })
        .await
    })
}

#[pyfunction]
#[pyo3(signature = (lines=40, profile_dir=None, browser="chromium".to_string()))]
fn firefox_log_tail<'py>(
    py: Python<'py>,
    lines: usize,
    profile_dir: Option<PathBuf>,
    browser: String,
) -> PyResult<Bound<'py, PyAny>> {
    let backend = parse_backend(&browser)?;
    pyo3_async_runtimes::tokio::future_into_py(py, async move {
        spawn_blocking(move || {
            browser_log_tail_for(
                lines,
                profile_dir.unwrap_or_else(|| managed_profile_dir(backend)),
                backend,
            )
        })
        .await
    })
}

#[pyfunction]
#[pyo3(signature = (lines=40, profile_dir=None, browser="chromium".to_string()))]
fn browser_log_tail<'py>(
    py: Python<'py>,
    lines: usize,
    profile_dir: Option<PathBuf>,
    browser: String,
) -> PyResult<Bound<'py, PyAny>> {
    firefox_log_tail(py, lines, profile_dir, browser)
}

#[pyfunction]
#[pyo3(signature = (profile_dir=None, browser="chromium".to_string()))]
fn kill<'py>(
    py: Python<'py>,
    profile_dir: Option<PathBuf>,
    browser: String,
) -> PyResult<Bound<'py, PyAny>> {
    let backend = parse_backend(&browser)?;
    pyo3_async_runtimes::tokio::future_into_py(py, async move {
        spawn_blocking(move || {
            kill_profile(
                profile_dir.unwrap_or_else(|| managed_profile_dir(backend)),
                backend,
            )
        })
        .await
    })
}

#[pymodule]
fn shadowdriver(py: Python<'_>, m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("__version__", env!("CARGO_PKG_VERSION"))?;
    m.add("ProtocolError", py.get_type::<ProtocolError>())?;
    m.add("BrowserInUseError", py.get_type::<BrowserInUseError>())?;
    m.add("BackendError", py.get_type::<BackendError>())?;
    m.add("UblockError", py.get_type::<UblockError>())?;
    m.add("UBLOCK_ORIGIN_VERSION", UBLOCK_ORIGIN_VERSION)?;
    m.add_class::<PyBrowser>()?;
    m.add_class::<PyTab>()?;
    m.add_class::<PyBrowserSessionContext>()?;
    m.add_function(wrap_pyfunction!(ensure_browser, m)?)?;
    m.add_function(wrap_pyfunction!(browser_session, m)?)?;
    m.add_function(wrap_pyfunction!(ensure_ublock_origin, m)?)?;
    m.add_function(wrap_pyfunction!(navigate, m)?)?;
    m.add_function(wrap_pyfunction!(fetch_bytes, m)?)?;
    m.add_function(wrap_pyfunction!(human_click, m)?)?;
    m.add_function(wrap_pyfunction!(human_scroll, m)?)?;
    m.add_function(wrap_pyfunction!(think, m)?)?;
    m.add_function(wrap_pyfunction!(sleep, m)?)?;
    m.add_function(wrap_pyfunction!(default_firefox_binary, m)?)?;
    m.add_function(wrap_pyfunction!(default_chromium_binary, m)?)?;
    m.add_function(wrap_pyfunction!(default_browser_binary, m)?)?;
    m.add_function(wrap_pyfunction!(default_profile_dir, m)?)?;
    m.add_function(wrap_pyfunction!(profile_process_commands, m)?)?;
    m.add_function(wrap_pyfunction!(firefox_log_tail, m)?)?;
    m.add_function(wrap_pyfunction!(browser_log_tail, m)?)?;
    m.add_function(wrap_pyfunction!(kill, m)?)?;
    Ok(())
}

async fn ensure_browser_inner(options: PyOptions) -> PyResult<(CrawlerSession, CrawlerTab)> {
    let browser = match options.browser {
        BrowserBackend::Firefox => {
            let mut opts = FirefoxSessionOptions::new(options.binary, options.profile_dir);
            opts.headless = options.headless;
            opts.persistent = options.persistent;
            opts.stealth = options.stealth;
            CrawlerSession::ensure_firefox(opts)
                .await
                .map_err(to_py_err)?
        }
        BrowserBackend::Chromium => {
            let mut opts = ChromiumSessionOptions::new(options.binary, options.profile_dir);
            opts.headless = options.headless;
            opts.persistent = options.persistent;
            opts.stealth = options.stealth;
            opts.extensions = options.extensions.clone();
            CrawlerSession::ensure_chromium(opts)
                .await
                .map_err(to_py_err)?
        }
    };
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

fn options(
    browser: &str,
    binary: Option<PathBuf>,
    profile_dir: Option<PathBuf>,
    headless: bool,
    persistent: bool,
    stealth: bool,
    terminate: bool,
    extensions: Option<Vec<PathBuf>>,
) -> PyResult<PyOptions> {
    let browser = parse_backend(browser)?;
    if !extensions.as_ref().map_or(true, |e| e.is_empty()) && browser == BrowserBackend::Firefox {
        return Err(PyValueError::new_err(
            "extensions are only supported with Chromium",
        ));
    }
    Ok(PyOptions {
        browser,
        binary: binary.unwrap_or_else(|| default_binary(browser)),
        profile_dir: profile_dir.unwrap_or_else(|| managed_profile_dir(browser)),
        headless,
        persistent,
        stealth,
        terminate,
        extensions: extensions.unwrap_or_default(),
    })
}

fn parse_backend(raw: &str) -> PyResult<BrowserBackend> {
    match raw {
        "firefox" => Ok(BrowserBackend::Firefox),
        "chromium" => Ok(BrowserBackend::Chromium),
        _ => Err(PyValueError::new_err(
            "browser must be either 'firefox' or 'chromium'",
        )),
    }
}

fn default_binary(browser: BrowserBackend) -> PathBuf {
    match browser {
        BrowserBackend::Firefox => std::env::var("SHADOWDRIVER_FIREFOX_BINARY")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from(::shadowdriver::DEFAULT_FIREFOX_BINARY)),
        BrowserBackend::Chromium => std::env::var("SHADOWDRIVER_CHROMIUM_BINARY")
            .map(PathBuf::from)
            .unwrap_or_else(|_| first_existing_chromium_binary()),
    }
}

fn first_existing_chromium_binary() -> PathBuf {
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
    PathBuf::from(::shadowdriver::DEFAULT_CHROMIUM_BINARY)
}

fn managed_profile_dir(browser: BrowserBackend) -> PathBuf {
    let name = match browser {
        BrowserBackend::Firefox => "firefox-profile",
        BrowserBackend::Chromium => "chromium-profile",
    };
    std::env::var("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
        .join(".cache")
        .join("shadowdriver")
        .join(name)
}

async fn spawn_blocking<T>(task: impl FnOnce() -> T + Send + 'static) -> PyResult<T>
where
    T: Send + 'static,
{
    tokio::task::spawn_blocking(task)
        .await
        .map_err(|err| PyRuntimeError::new_err(format!("background task failed: {err}")))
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

fn browser_log_tail_for(lines: usize, profile_dir: PathBuf, browser: BrowserBackend) -> String {
    let log_name = match browser {
        BrowserBackend::Firefox => "firefox.log",
        BrowserBackend::Chromium => "chromium.log",
    };
    let log_file = profile_dir.join(log_name);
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

fn kill_profile(profile_dir: PathBuf, browser: BrowserBackend) {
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
    match browser {
        BrowserBackend::Firefox => {
            let _ = std::fs::remove_file(profile_dir.join("bidi-port"));
            let _ = std::fs::remove_file(profile_dir.join("WebDriverBiDiServer.json"));
        }
        BrowserBackend::Chromium => {
            let _ = std::fs::remove_file(profile_dir.join("devtools-port"));
            let _ = std::fs::remove_file(profile_dir.join("DevToolsActivePort"));
        }
    }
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

fn py_to_json_or_empty(py: Python<'_>, value: Option<&Bound<'_, PyAny>>) -> PyResult<json::Value> {
    match value {
        Some(value) if !value.is_none() => py_to_json(py, value),
        _ => Ok(json::Value::Object(json::Object::new())),
    }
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
        let dict = item.cast::<PyDict>()?;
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
