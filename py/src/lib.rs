use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ::shadowdriver::{
    BlockPattern, ChromiumSessionOptions, ChromiumStartupOptions, CrawlerError, CrawlerSession,
    CrawlerTab, FirefoxSessionOptions, TabOptions, UBLOCK_ORIGIN_VERSION,
    chromium_startup_environment as chromium_startup_environment_impl,
    ensure_ublock_origin as ensure_ublock_origin_impl,
};
use miniserde::json;
use pyo3::exceptions::{PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::PyBytes;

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
        let _ = timeout;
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
        let _ = timeout;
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
#[pyo3(signature = (*, browser="chromium".to_string(), binary=None, profile_dir=None, headless=true, persistent=true, stealth=true, extensions=None))]
async fn ensure_browser(
    browser: String,
    binary: Option<PathBuf>,
    profile_dir: Option<PathBuf>,
    headless: bool,
    persistent: bool,
    stealth: bool,
    extensions: Option<Vec<PathBuf>>,
) -> PyResult<(PyBrowser, PyTab)> {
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
    let (browser, tab) = ensure_browser_inner(options).await?;
    Ok((PyBrowser { inner: browser }, py_tab(tab)))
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
    let profile_root =
        profile_root.unwrap_or_else(|| managed_profile_dir(BrowserBackend::Chromium));
    let mut options = ChromiumStartupOptions::new(profile_root);
    options.binary = binary.unwrap_or_else(|| default_binary(BrowserBackend::Chromium));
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
async fn default_firefox_binary() -> PathBuf {
    PathBuf::from(::shadowdriver::DEFAULT_FIREFOX_BINARY)
}

#[pyfunction]
async fn default_chromium_binary() -> PathBuf {
    PathBuf::from(::shadowdriver::DEFAULT_CHROMIUM_BINARY)
}

#[pyfunction]
#[pyo3(signature = (browser="chromium".to_string()))]
async fn default_browser_binary(browser: String) -> PyResult<PathBuf> {
    let backend = parse_backend(&browser)?;
    Ok(default_binary(backend))
}

#[pyfunction]
#[pyo3(signature = (browser="chromium".to_string()))]
async fn default_profile_dir(browser: String) -> PyResult<PathBuf> {
    let backend = parse_backend(&browser)?;
    Ok(managed_profile_dir(backend))
}

#[pyfunction]
#[pyo3(signature = (profile_dir=None, browser="chromium".to_string()))]
async fn profile_process_commands(
    profile_dir: Option<PathBuf>,
    browser: String,
) -> PyResult<Vec<String>> {
    let backend = parse_backend(&browser)?;
    let profile_dir = profile_dir.unwrap_or_else(|| managed_profile_dir(backend));
    spawn_blocking(move || profile_process_commands_for(&profile_dir)).await
}

#[pyfunction]
#[pyo3(signature = (lines=40, profile_dir=None, browser="chromium".to_string()))]
async fn firefox_log_tail(
    lines: usize,
    profile_dir: Option<PathBuf>,
    browser: String,
) -> PyResult<String> {
    let backend = parse_backend(&browser)?;
    let profile_dir = profile_dir.unwrap_or_else(|| managed_profile_dir(backend));
    spawn_blocking(move || browser_log_tail_for(lines, profile_dir, backend)).await
}

#[pyfunction]
#[pyo3(signature = (lines=40, profile_dir=None, browser="chromium".to_string()))]
async fn browser_log_tail(
    lines: usize,
    profile_dir: Option<PathBuf>,
    browser: String,
) -> PyResult<String> {
    firefox_log_tail(lines, profile_dir, browser).await
}

#[pyfunction]
#[pyo3(signature = (profile_dir=None, browser="chromium".to_string()))]
async fn kill(profile_dir: Option<PathBuf>, browser: String) -> PyResult<()> {
    let backend = parse_backend(&browser)?;
    let profile_dir = profile_dir.unwrap_or_else(|| managed_profile_dir(backend));
    spawn_blocking(move || {
        kill_profile(profile_dir, backend);
        Ok(())
    })
    .await?
}

#[pymodule]
fn shadowdriver(_py: Python<'_>, m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("__version__", env!("CARGO_PKG_VERSION"))?;
    m.add("ProtocolError", _py.get_type::<ProtocolError>())?;
    m.add("BrowserInUseError", _py.get_type::<BrowserInUseError>())?;
    m.add("BackendError", _py.get_type::<BackendError>())?;
    m.add("UblockError", _py.get_type::<UblockError>())?;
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
