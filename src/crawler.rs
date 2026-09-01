use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use miniserde::json;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::chromium::{CdpConnection, CdpError, CdpErrorKind, CdpEvent, HandlerGuard};
use crate::process;
use crate::rt;
use crate::{BrowserLaunchPolicy, BrowserSessionProvenance, ExtensionProvenance};

/// Handler callback for generic browser events. Event names and payload
/// shapes follow the WebDriver BiDi network-event vocabulary
/// (`network.beforeRequestSent`, `network.responseCompleted`, …) even though
/// the wire protocol underneath is CDP.
pub type EventHandler = Box<dyn Fn(json::Value) + Send + Sync>;

const DEFAULT_WIDTH: u64 = 1920;
const DEFAULT_HEIGHT: u64 = 1080;
const DEFAULT_STEALTH_JS: &str = r#"function () {
    const dg = (obj, prop, value) => {
        try { Object.defineProperty(obj, prop, { get: () => value, configurable: true }); } catch (_) {}
    };
    const dgIf = (obj, prop, value) => {
        try { if (obj[prop] !== value) dg(obj, prop, value); } catch (_) {}
    };
    try {
        if (navigator.webdriver !== undefined) {
            Object.defineProperty(Navigator.prototype, "webdriver", { get: () => undefined, configurable: true });
            Object.defineProperty(navigator, "webdriver", { get: () => undefined, configurable: true });
        }
    } catch (_) {}
    try {
        if (Notification.permission !== "default") {
            Object.defineProperty(Notification, "permission", { get: () => "default", configurable: true });
            const orig = navigator.permissions.query.bind(navigator.permissions);
            navigator.permissions.query = (p) =>
                p && p.name === "notifications"
                    ? Promise.resolve({ state: Notification.permission, onchange: null })
                    : orig(p);
        }
    } catch (_) {}
    try {
        if (document.hidden !== false)
            Object.defineProperty(document, "hidden", { get: () => false, configurable: true });
        if (document.visibilityState !== "visible")
            Object.defineProperty(document, "visibilityState", { get: () => "visible", configurable: true });
    } catch (_) {}
    dgIf(window, "outerWidth", 1920);
    dgIf(window, "outerHeight", 1080);
    dgIf(window, "screenX", 0);
    dgIf(window, "screenY", 25);
    dgIf(screen, "width", 1920);
    dgIf(screen, "height", 1080);
    dgIf(screen, "availWidth", 1920);
    dgIf(screen, "availHeight", 1055);
    dgIf(screen, "colorDepth", 24);
    dgIf(screen, "pixelDepth", 24);
}"#;

#[derive(Debug, Clone)]
pub struct ChromiumSessionOptions {
    pub binary: PathBuf,
    pub profile_dir: PathBuf,
    pub control_url: Option<String>,
    pub extensions: Vec<PathBuf>,
    pub headless: bool,
    pub persistent: bool,
    pub stealth: bool,
    pub viewport_width: u64,
    pub viewport_height: u64,
}

impl ChromiumSessionOptions {
    pub fn new(binary: PathBuf, profile_dir: PathBuf) -> Self {
        ChromiumSessionOptions {
            binary,
            profile_dir,
            control_url: None,
            extensions: Vec::new(),
            headless: true,
            persistent: true,
            stealth: true,
            viewport_width: DEFAULT_WIDTH,
            viewport_height: DEFAULT_HEIGHT,
        }
    }
}

#[derive(Debug, Clone)]
pub struct TabOptions {
    pub preload_script: Option<String>,
    pub apply_stealth: bool,
    pub viewport_width: u64,
    pub viewport_height: u64,
}

impl Default for TabOptions {
    fn default() -> Self {
        TabOptions {
            preload_script: None,
            apply_stealth: true,
            viewport_width: DEFAULT_WIDTH,
            viewport_height: DEFAULT_HEIGHT,
        }
    }
}

#[derive(Debug, Clone)]
pub struct BlockPattern {
    pub protocol: String,
    pub hostname: String,
    pub pathname: String,
}

#[derive(Debug, Clone)]
pub struct BrowserInUseError {
    pub message: String,
}

impl std::fmt::Display for BrowserInUseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for BrowserInUseError {}

#[derive(Debug)]
pub enum CrawlerError {
    BrowserInUse(BrowserInUseError),
    Protocol(ProtocolError),
    Backend(BackendError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProtocolErrorKind {
    Protocol,
    ConnectionDead,
    ChannelClosed,
    CommandTimeout,
    Decode,
    MissingField,
    BrowserLimit,
    Unknown,
}

#[derive(Debug, Clone)]
pub struct ProtocolError {
    pub kind: ProtocolErrorKind,
    pub message: String,
    pub code: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendErrorKind {
    Filesystem,
    Process,
    Startup,
    Unknown,
}

#[derive(Debug, Clone)]
pub struct BackendError {
    pub kind: BackendErrorKind,
    pub message: String,
}

impl CrawlerError {
    fn protocol(kind: ProtocolErrorKind, message: impl Into<String>) -> Self {
        CrawlerError::Protocol(ProtocolError {
            kind,
            message: message.into(),
            code: None,
        })
    }

    fn backend(kind: BackendErrorKind, message: impl Into<String>) -> Self {
        CrawlerError::Backend(BackendError {
            kind,
            message: message.into(),
        })
    }
}

impl std::fmt::Display for CrawlerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CrawlerError::BrowserInUse(err) => err.fmt(f),
            CrawlerError::Protocol(err) => f.write_str(&err.message),
            CrawlerError::Backend(err) => f.write_str(&err.message),
        }
    }
}

impl std::error::Error for CrawlerError {}

impl From<CdpError> for CrawlerError {
    fn from(value: CdpError) -> Self {
        let kind = match value.kind {
            CdpErrorKind::Protocol => ProtocolErrorKind::Protocol,
            CdpErrorKind::ConnectionDead => ProtocolErrorKind::ConnectionDead,
            CdpErrorKind::ChannelClosed => ProtocolErrorKind::ChannelClosed,
            CdpErrorKind::CommandTimeout => ProtocolErrorKind::CommandTimeout,
        };
        CrawlerError::Protocol(ProtocolError {
            kind,
            message: value.message,
            code: value.code,
        })
    }
}

#[derive(Clone)]
pub struct CrawlerSession {
    inner: Arc<ChromiumSessionInner>,
}

struct ChromiumSessionInner {
    conn: CdpConnection,
    profile_dir: PathBuf,
    child: Mutex<Option<std::process::Child>>,
    targets: Mutex<FxHashMap<String, String>>,
    claimed_initial_targets: Mutex<FxHashSet<String>>,
    internal_handlers: Mutex<Vec<HandlerGuard>>,
    persistent: bool,
    control_url: Option<String>,
    provenance_config: CrawlerProvenanceConfig,
    provenance: Mutex<Option<BrowserSessionProvenance>>,
}

#[derive(Clone)]
struct CrawlerProvenanceConfig {
    launch_policy: BrowserLaunchPolicy,
    extensions: Vec<ExtensionProvenance>,
}

impl CrawlerProvenanceConfig {
    fn from_options(opts: &ChromiumSessionOptions) -> Result<Self, CrawlerError> {
        let extensions = opts
            .extensions
            .iter()
            .map(ExtensionProvenance::from_directory)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| {
                CrawlerError::backend(
                    BackendErrorKind::Filesystem,
                    format!("configured extension provenance: {error}"),
                )
            })?;
        Ok(Self {
            launch_policy: BrowserLaunchPolicy {
                headless: opts.headless,
                http_only: false,
                stealth: opts.stealth,
                user_agent: String::new(),
                locale: String::new(),
                timezone_id: String::new(),
                load_deferred_before_frames: false,
                collect_assets: false,
                viewport_width: opts.viewport_width,
                viewport_height: opts.viewport_height,
            },
            extensions,
        })
    }
}

#[derive(Clone)]
pub struct CrawlerTab {
    session: CrawlerSession,
    context: String,
}

pub struct CrawlerEventHandlerGuard {
    _inner: HandlerGuard,
}

impl CrawlerSession {
    pub fn profile_dir(&self) -> &std::path::Path {
        &self.inner.profile_dir
    }

    /// Obtain stable browser provenance for this low-level session. The
    /// session API has no high-level capture pipeline, so its component list
    /// is intentionally empty; browser identity and configured extension
    /// content identities remain available to consumers.
    pub async fn provenance(&self) -> Result<BrowserSessionProvenance, CrawlerError> {
        if let Some(provenance) = self.inner.provenance.lock().unwrap().clone() {
            return Ok(provenance);
        }
        let config = self.inner.provenance_config.clone();
        let provenance = crate::chromium::browser_provenance_for_connection(
            &self.inner.conn,
            1,
            &config.launch_policy,
            config.extensions,
            Vec::new(),
        )
        .await
        .map_err(|message| CrawlerError::backend(BackendErrorKind::Startup, message))?;
        *self.inner.provenance.lock().unwrap() = Some(provenance.clone());
        Ok(provenance)
    }

    /// Install Chromium cookie parameters before creating or navigating tabs.
    ///
    /// The command is sent through a temporary initialized page target because
    /// Chromium exposes `Network.setCookies` on a target session. The cookie
    /// store itself is shared by every page target created afterward.
    pub async fn set_cookies(&self, cookies: json::Value) -> Result<(), CrawlerError> {
        let tab = self.new_tab(TabOptions::default()).await?;
        let result = tab
            .command("Network.setCookies", obj(&[("cookies", cookies)]))
            .await
            .map(|_| ());
        tab.close().await.ok();
        result
    }

    pub async fn ensure_chromium(opts: ChromiumSessionOptions) -> Result<Self, CrawlerError> {
        let provenance_config = CrawlerProvenanceConfig::from_options(&opts)?;
        if let Some(control_url) = &opts.control_url {
            let browser_ws_url = crate::chromium::resolve_browser_ws_url(control_url)
                .await
                .map_err(|message| CrawlerError::backend(BackendErrorKind::Startup, message))?;
            let conn = CdpConnection::connect(&browser_ws_url)
                .await
                .map_err(|message| {
                    CrawlerError::protocol(ProtocolErrorKind::ConnectionDead, message)
                })?;
            if !opts.extensions.is_empty() {
                crate::chromium::require_extension_target(
                    &conn,
                    &opts.profile_dir,
                    &opts.extensions,
                )
                .await
                .map_err(|message| {
                    CrawlerError::backend(BackendErrorKind::Startup, message)
                })?;
            }
            return Ok(connect_chromium(
                conn,
                &opts.profile_dir,
                None,
                opts.persistent,
                opts.control_url.clone(),
                provenance_config,
            ));
        }

        if opts.persistent
            && let Some(port) = crate::chromium::read_devtools_port(&opts.profile_dir)
        {
            let control_url = format!("http://127.0.0.1:{port}");
            if process::browser_pid_alive(&opts.profile_dir) {
                match crate::chromium::resolve_browser_ws_url(&control_url).await {
                    Ok(browser_ws_url) => {
                        let conn =
                            CdpConnection::connect(&browser_ws_url)
                                .await
                                .map_err(|message| {
                                    CrawlerError::protocol(
                                        ProtocolErrorKind::ConnectionDead,
                                        message,
                                    )
                                })?;
                        // An existing persistent browser may have been
                        // launched before extensions were requested. Reusing
                        // it would silently skip uBlock, so require an
                        // extension target before accepting the connection.
                        if !opts.extensions.is_empty()
                            && crate::chromium::require_extension_target(
                                &conn,
                                &opts.profile_dir,
                                &opts.extensions,
                            )
                            .await
                            .is_err()
                        {
                            process::terminate_profile_processes(&opts.profile_dir);
                            crate::chromium::cleanup_chromium_profile(&opts.profile_dir);
                        } else {
                            return Ok(connect_chromium(
                                conn,
                                &opts.profile_dir,
                                None,
                                opts.persistent,
                                None,
                                provenance_config,
                            ));
                        }
                    }
                    Err(message) => {
                        tracing::debug!("stale Chromium DevTools port ignored: {message}")
                    }
                }
            }
        }

        if !opts.binary.exists() {
            return Err(CrawlerError::backend(
                BackendErrorKind::Filesystem,
                format!("Chromium executable not found: {}", opts.binary.display()),
            ));
        }

        if opts.persistent {
            crate::chromium::cleanup_chromium_profile(&opts.profile_dir);
            if process::browser_pid_alive(&opts.profile_dir) {
                return Err(CrawlerError::backend(
                    BackendErrorKind::Process,
                    format!(
                        "Chromium profile is already open without a usable DevTools port: {}",
                        opts.profile_dir.display()
                    ),
                ));
            }
        } else {
            process::terminate_profile_processes(&opts.profile_dir);
        }

        let port = process::free_port()
            .map_err(|message| CrawlerError::backend(BackendErrorKind::Process, message))?;
        let binary = opts.binary.clone();
        let profile_dir = opts.profile_dir.clone();
        let extensions = opts.extensions.clone();
        let child = rt::spawn_blocking(move || {
            crate::chromium::launch_chromium(
                &binary,
                &profile_dir,
                port,
                opts.headless,
                false,
                &extensions,
            )
        })
        .await
        .map_err(|e| {
            CrawlerError::backend(BackendErrorKind::Process, format!("spawn Chromium: {e}"))
        })?
        .map_err(|message| CrawlerError::backend(BackendErrorKind::Process, message))?;
        process::save_browser_pid(&opts.profile_dir, child.id());
        let browser_ws_url =
            crate::chromium::poll_devtools(port, &opts.profile_dir, Duration::from_secs(15))
                .await
                .map_err(|message| CrawlerError::backend(BackendErrorKind::Startup, message))?;
        if !process::browser_pid_alive(&opts.profile_dir) {
            return Err(CrawlerError::backend(
                BackendErrorKind::Process,
                format!(
                    "Chromium DevTools port {port} is not owned by profile {}",
                    opts.profile_dir.display()
                ),
            ));
        }
        let conn = CdpConnection::connect(&browser_ws_url)
            .await
            .map_err(|message| {
                CrawlerError::protocol(ProtocolErrorKind::ConnectionDead, message)
            })?;
        if !opts.extensions.is_empty()
            && let Err(message) = crate::chromium::require_extension_target(
                &conn,
                &opts.profile_dir,
                &opts.extensions,
            )
            .await
        {
            let _ = rt::spawn_blocking(move || process::kill_process_group(child.id())).await;
            process::terminate_profile_processes(&opts.profile_dir);
            return Err(CrawlerError::backend(BackendErrorKind::Startup, message));
        }
        crate::chromium::save_devtools_port(&opts.profile_dir, port);
        Ok(connect_chromium(
            conn,
            &opts.profile_dir,
            Some(child),
            opts.persistent,
            None,
            provenance_config,
        ))
    }

    pub async fn new_tab(&self, opts: TabOptions) -> Result<CrawlerTab, CrawlerError> {
        self.new_chromium_tab(opts).await
    }

    pub async fn command(
        &self,
        method: &str,
        params: json::Value,
    ) -> Result<json::Value, CrawlerError> {
        match method {
            "session.subscribe" => Ok(json::Value::Object(json::Object::new())),
            _ => self
                .inner
                .conn
                .command(None, method, params)
                .await
                .map_err(CrawlerError::from),
        }
    }

    pub fn add_handler(&self, method: &str, handler: EventHandler) -> CrawlerEventHandlerGuard {
        let conn = self.inner.conn.clone();
        CrawlerEventHandlerGuard {
            _inner: add_chromium_handler(&conn, method, handler),
        }
    }

    pub async fn close(&self, terminate: bool) {
        let inner = self.inner.as_ref();
        let targets = {
            let mut targets = inner.targets.lock().unwrap();
            std::mem::take(&mut *targets)
        };
        inner.claimed_initial_targets.lock().unwrap().clear();
        for (_, target_id) in targets {
            let _ = inner
                .conn
                .command(
                    None,
                    "Target.closeTarget",
                    obj(&[("targetId", strv(&target_id))]),
                )
                .await;
        }
        inner.internal_handlers.lock().unwrap().clear();
        inner.child.lock().unwrap().take();
        if inner.control_url.is_none() && (terminate || !inner.persistent) {
            process::terminate_profile_processes(&inner.profile_dir);
            if !inner.persistent {
                let _ = std::fs::remove_dir_all(&inner.profile_dir);
            }
        }
        // For close(false) on a persistent session, leave the
        // devtools-port/browser-pid rendezvous files in place. The
        // browser is intentionally still running, and the next
        // ensure_chromium call needs those files to reconnect to the
        // warm profile instead of launching a fresh browser.
    }
}

impl CrawlerTab {
    pub fn context(&self) -> &str {
        &self.context
    }

    pub async fn command(
        &self,
        method: &str,
        params: json::Value,
    ) -> Result<json::Value, CrawlerError> {
        chromium_tab_command(&self.session.inner, &self.context, method, params).await
    }

    pub async fn navigate(
        &self,
        url: &str,
        wait: &str,
        timeout: Duration,
    ) -> Result<(), CrawlerError> {
        self.session
            .inner
            .conn
            .command(
                Some(&self.context),
                "Page.navigate",
                obj(&[("url", strv(url))]),
            )
            .await
            .map_err(CrawlerError::from)?;
        if wait == "complete" {
            self.ready(timeout).await?;
        }
        Ok(())
    }

    pub async fn ready(&self, timeout: Duration) -> Result<(), CrawlerError> {
        let deadline = crate::rt::Instant::now() + timeout;
        while crate::rt::Instant::now() < deadline {
            if tab_readiness_ready(&self.evaluate(TAB_READINESS_JS).await?) {
                return Ok(());
            }
            crate::rt::sleep(Duration::from_millis(100)).await;
        }
        Ok(())
    }

    pub async fn evaluate(&self, js: &str) -> Result<json::Value, CrawlerError> {
        chromium_evaluate(&self.session.inner.conn, &self.context, js).await
    }

    pub async fn activate(&self) -> Result<(), CrawlerError> {
        self.session
            .inner
            .conn
            .command(Some(&self.context), "Page.bringToFront", obj(&[]))
            .await
            .map(|_| ())
            .map_err(CrawlerError::from)
    }

    pub async fn close(&self) -> Result<(), CrawlerError> {
        let inner = &self.session.inner;
        let target_id = inner.targets.lock().unwrap().remove(&self.context);
        if let Some(target_id) = target_id {
            inner
                .claimed_initial_targets
                .lock()
                .unwrap()
                .remove(&target_id);
            return inner
                .conn
                .command(
                    None,
                    "Target.closeTarget",
                    obj(&[("targetId", strv(&target_id))]),
                )
                .await
                .map(|_| ())
                .map_err(CrawlerError::from);
        }
        Ok(())
    }

    pub fn add_handler(&self, method: &str, handler: EventHandler) -> CrawlerEventHandlerGuard {
        self.session.add_handler(method, handler)
    }

    pub async fn add_preload_script(&self, script: &str) -> Result<bool, CrawlerError> {
        let inner = &self.session.inner;
        let source = format!("({script})()");
        inner
            .conn
            .command(
                Some(&self.context),
                "Page.addScriptToEvaluateOnNewDocument",
                obj(&[("source", strv(&source))]),
            )
            .await
            .map(|_| true)
            .map_err(CrawlerError::from)
    }

    pub async fn set_viewport(&self, width: u64, height: u64) -> Result<bool, CrawlerError> {
        self.session
            .inner
            .conn
            .command(
                Some(&self.context),
                "Emulation.setDeviceMetricsOverride",
                obj(&[
                    ("width", num(width)),
                    ("height", num(height)),
                    ("deviceScaleFactor", num(1)),
                    ("mobile", json::Value::Bool(false)),
                ]),
            )
            .await
            .map(|_| true)
            .map_err(CrawlerError::from)
    }

    pub async fn block_requests(&self, patterns: Vec<BlockPattern>) -> Result<(), CrawlerError> {
        let inner = &self.session.inner;
        let cdp_patterns = patterns
            .into_iter()
            .map(|pattern| {
                obj(&[
                    (
                        "urlPattern",
                        strv(&format!(
                            "{}://{}{}*",
                            pattern.protocol, pattern.hostname, pattern.pathname
                        )),
                    ),
                    ("requestStage", strv("Request")),
                ])
            })
            .collect::<Vec<_>>();
        let conn = inner.conn.clone();
        let guard = inner.conn.add_handler("Fetch.requestPaused", move |event| {
            let conn = conn.clone();
            let request_id = field_str(&event.params, "requestId")
                .unwrap_or("")
                .to_string();
            if request_id.is_empty() {
                return;
            }
            crate::rt::spawn(async move {
                let _ = conn
                    .command(
                        event.session_id.as_deref(),
                        "Fetch.failRequest",
                        obj(&[
                            ("requestId", strv(&request_id)),
                            ("errorReason", strv("Aborted")),
                        ]),
                    )
                    .await;
            });
        });
        inner.internal_handlers.lock().unwrap().push(guard);
        inner
            .conn
            .command(
                Some(&self.context),
                "Fetch.enable",
                obj(&[("patterns", array(cdp_patterns))]),
            )
            .await
            .map(|_| ())
            .map_err(CrawlerError::from)
    }

    pub async fn fetch_bytes(&self, url: &str) -> Result<Vec<u8>, CrawlerError> {
        let js = format!(
            r#"
                (async function() {{
                    const res = await fetch({}, {{
                        cache: "force-cache",
                        credentials: "omit",
                        mode: "cors"
                    }});
                    if (!res.ok) throw new Error("HTTP " + res.status);
                    const buf = await res.arrayBuffer();
                    const bytes = new Uint8Array(buf);
                    let binary = "";
                    const chunk = 0x8000;
                    for (let i = 0; i < bytes.length; i += chunk) {{
                        binary += String.fromCharCode.apply(null, bytes.subarray(i, i + chunk));
                    }}
                    return btoa(binary);
                }})()
            "#,
            json::to_string(&strv(url))
        );
        let value = self.evaluate(&js).await?;
        let encoded = match value {
            json::Value::String(s) => s,
            _ => {
                return Err(CrawlerError::protocol(
                    ProtocolErrorKind::Decode,
                    "fetch_bytes did not return a string",
                ));
            }
        };
        base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .map_err(|e| {
                CrawlerError::protocol(
                    ProtocolErrorKind::Decode,
                    format!("decode fetch_bytes result: {e}"),
                )
            })
    }

    pub async fn get_cookies(&self) -> Result<json::Value, CrawlerError> {
        self.session
            .inner
            .conn
            .command(Some(&self.context), "Network.getAllCookies", obj(&[]))
            .await
            .map_err(CrawlerError::from)
    }

    pub async fn human_click(&self, x: f64, y: f64) -> Result<(), CrawlerError> {
        for (event_type, button, click_count) in [
            ("mouseMoved", "none", 0),
            ("mousePressed", "left", 1),
            ("mouseReleased", "left", 1),
        ] {
            self.session
                .inner
                .conn
                .command(
                    Some(&self.context),
                    "Input.dispatchMouseEvent",
                    obj(&[
                        ("type", strv(event_type)),
                        ("x", json::Value::Number(json::Number::F64(x))),
                        ("y", json::Value::Number(json::Number::F64(y))),
                        ("button", strv(button)),
                        ("clickCount", num(click_count)),
                    ]),
                )
                .await
                .map_err(CrawlerError::from)?;
        }
        Ok(())
    }

    pub async fn human_scroll(&self, target_y: f64) -> Result<(), CrawlerError> {
        let current = self
            .evaluate("window.scrollY")
            .await?
            .as_f64()
            .unwrap_or_default();
        let delta = target_y - current;
        if delta.abs() < 5.0 {
            return Ok(());
        }
        self.session
            .inner
            .conn
            .command(
                Some(&self.context),
                "Input.dispatchMouseEvent",
                obj(&[
                    ("type", strv("mouseWheel")),
                    ("x", num(900)),
                    ("y", num(500)),
                    ("deltaX", num(0)),
                    ("deltaY", json::Value::Number(json::Number::F64(delta))),
                ]),
            )
            .await
            .map(|_| ())
            .map_err(CrawlerError::from)
    }
}

#[derive(Default, Debug, Clone)]
pub struct SegmentCapture {
    segments: FxHashMap<String, FxHashMap<u64, Vec<u8>>>,
    totals: FxHashMap<String, u64>,
}

impl SegmentCapture {
    pub fn add(&mut self, url: &str, bytestart: u64, body: Vec<u8>, total: Option<u64>) {
        let base = strip_byte_range(url);
        self.segments
            .entry(base.clone())
            .or_default()
            .insert(bytestart, body);
        if let Some(total) = total {
            self.totals.insert(base, total);
        }
    }

    pub fn known_bases(&self) -> Vec<String> {
        self.segments.keys().cloned().collect()
    }

    pub fn is_complete(&self, base: &str) -> bool {
        let Some(parts) = self.segments.get(base) else {
            return false;
        };
        let Some(total) = self.totals.get(base) else {
            return false;
        };
        parts.values().map(Vec::len).sum::<usize>() as u64 >= *total
    }

    pub fn assemble(&self, base: &str) -> Option<Vec<u8>> {
        let parts = self.segments.get(base)?;
        let mut ordered = parts.iter().collect::<Vec<_>>();
        ordered.sort_by_key(|(offset, _)| *offset);
        let mut body = Vec::new();
        for (_, part) in ordered {
            body.extend_from_slice(part);
        }
        Some(body)
    }
}

fn connect_chromium(
    conn: CdpConnection,
    profile_dir: &std::path::Path,
    child: Option<std::process::Child>,
    persistent: bool,
    control_url: Option<String>,
    provenance_config: CrawlerProvenanceConfig,
) -> CrawlerSession {
    CrawlerSession {
        inner: Arc::new(ChromiumSessionInner {
            conn,
            profile_dir: profile_dir.to_path_buf(),
            child: Mutex::new(child),
            targets: Mutex::new(FxHashMap::default()),
            claimed_initial_targets: Mutex::new(FxHashSet::default()),
            internal_handlers: Mutex::new(Vec::new()),
            persistent,
            control_url,
            provenance_config,
            provenance: Mutex::new(None),
        }),
    }
}

impl CrawlerSession {
    async fn new_chromium_tab(&self, opts: TabOptions) -> Result<CrawlerTab, CrawlerError> {
        let inner = &self.inner;
        // Try to reuse the initial about:blank target the browser opened at
        // startup. Creating a second target via Target.createTarget leaves the
        // initial tab orphaned, which on macOS can steal keyboard focus from
        // the tab we actually navigate.
        let (target_id, context) = if let Some((tid, sid)) =
            try_attach_initial_target(&inner.conn, &inner.claimed_initial_targets).await
        {
            (tid, sid)
        } else {
            let target = inner
                .conn
                .command(
                    None,
                    "Target.createTarget",
                    obj(&[("url", strv("about:blank"))]),
                )
                .await
                .map_err(CrawlerError::from)?;
            let tid = field_str(&target, "targetId")
                .ok_or_else(|| {
                    CrawlerError::protocol(
                        ProtocolErrorKind::MissingField,
                        "Target.createTarget missing targetId",
                    )
                })?
                .to_string();
            let attach = inner
                .conn
                .command(
                    None,
                    "Target.attachToTarget",
                    obj(&[
                        ("targetId", strv(&tid)),
                        ("flatten", json::Value::Bool(true)),
                    ]),
                )
                .await
                .map_err(CrawlerError::from)?;
            let sid = field_str(&attach, "sessionId")
                .ok_or_else(|| {
                    CrawlerError::protocol(
                        ProtocolErrorKind::MissingField,
                        "Target.attachToTarget missing sessionId",
                    )
                })?
                .to_string();
            (tid, sid)
        };
        inner
            .targets
            .lock()
            .unwrap()
            .insert(context.clone(), target_id);

        for method in ["Page.enable", "Runtime.enable", "Network.enable"] {
            inner
                .conn
                .command(Some(&context), method, obj(&[]))
                .await
                .ok();
        }
        let tab = CrawlerTab {
            session: self.clone(),
            context,
        };
        tab.add_preload_script(crate::document_start_js())
            .await
            .ok();
        if opts.apply_stealth {
            tab.add_preload_script(DEFAULT_STEALTH_JS).await.ok();
        }
        if let Some(script) = opts.preload_script {
            tab.add_preload_script(&script).await.ok();
        }
        tab.set_viewport(opts.viewport_width, opts.viewport_height)
            .await
            .ok();
        Ok(tab)
    }
}

/// Find and attach to the initial about:blank page target the browser opens
/// at startup. Returns (targetId, sessionId) on success, None if no suitable
/// target exists (e.g. attaching to an already-controlled browser that had
/// its initial tab closed).
async fn try_attach_initial_target(
    conn: &CdpConnection,
    claimed_targets: &Mutex<FxHashSet<String>>,
) -> Option<(String, String)> {
    let result = conn
        .command(None, "Target.getTargets", obj(&[]))
        .await
        .ok()?;
    let targets = match &result {
        json::Value::Object(map) => match map.get("targetInfos") {
            Some(json::Value::Array(arr)) => arr,
            _ => return None,
        },
        _ => return None,
    };
    for target in targets {
        if field_str(target, "type") != Some("page") {
            continue;
        }
        if field_str(target, "url") != Some("about:blank") {
            continue;
        }
        let target_id = field_str(target, "targetId")?.to_string();
        if !claimed_targets.lock().unwrap().insert(target_id.clone()) {
            continue;
        }
        let attach = conn
            .command(
                None,
                "Target.attachToTarget",
                obj(&[
                    ("targetId", strv(&target_id)),
                    ("flatten", json::Value::Bool(true)),
                ]),
            )
            .await
            .ok();
        let Some(attach) = attach else {
            claimed_targets.lock().unwrap().remove(&target_id);
            continue;
        };
        let Some(session_id) = field_str(&attach, "sessionId") else {
            claimed_targets.lock().unwrap().remove(&target_id);
            continue;
        };
        return Some((target_id, session_id.to_string()));
    }
    None
}

async fn chromium_tab_command(
    inner: &ChromiumSessionInner,
    context: &str,
    method: &str,
    params: json::Value,
) -> Result<json::Value, CrawlerError> {
    match method {
        "session.subscribe" | "network.failRequest" => Ok(json::Value::Object(json::Object::new())),
        "script.addPreloadScript" => {
            let source = match field_str(&params, "functionDeclaration") {
                Some(decl) => format!("({decl})()"),
                None => {
                    return Err(CrawlerError::protocol(
                        ProtocolErrorKind::MissingField,
                        "script.addPreloadScript missing functionDeclaration",
                    ));
                }
            };
            inner
                .conn
                .command(
                    Some(context),
                    "Page.addScriptToEvaluateOnNewDocument",
                    obj(&[("source", strv(&source))]),
                )
                .await
                .map_err(CrawlerError::from)
        }
        _ => inner
            .conn
            .command(Some(context), method, params)
            .await
            .map_err(CrawlerError::from),
    }
}

async fn chromium_evaluate(
    conn: &CdpConnection,
    context: &str,
    js: &str,
) -> Result<json::Value, CrawlerError> {
    let result = conn
        .command(
            Some(context),
            "Runtime.evaluate",
            obj(&[
                ("expression", strv(js)),
                ("awaitPromise", json::Value::Bool(true)),
                ("returnByValue", json::Value::Bool(true)),
            ]),
        )
        .await
        .map_err(CrawlerError::from)?;
    if !matches!(get_field(&result, "exceptionDetails"), json::Value::Null) {
        return Err(CrawlerError::protocol(
            ProtocolErrorKind::Protocol,
            "JavaScript evaluation failed",
        ));
    }
    Ok(get_field(get_field(&result, "result"), "value").clone())
}

const TAB_READINESS_JS: &str = r#"(() => {
    const state = window.__grabReadinessSnapshot ? window.__grabReadinessSnapshot() : {};
    return {
        documentReady: document.readyState === "complete",
        pendingTimers: state.pendingTimers || 0,
        pendingAnimationFrames: state.pendingAnimationFrames || 0,
        pendingNetwork: state.pendingNetwork || 0,
        pendingXhr: state.pendingXhr || 0,
        lastMutation: state.lastMutation || 0
    };
})()"#;

fn tab_readiness_ready(value: &json::Value) -> bool {
    let document_ready = matches!(get_field(value, "documentReady"), json::Value::Bool(true));
    let pending = [
        "pendingTimers",
        "pendingAnimationFrames",
        "pendingNetwork",
        "pendingXhr",
    ]
    .iter()
    .all(|field| get_field(value, field).as_u64().unwrap_or(0) == 0);
    document_ready && pending
}

fn add_chromium_handler(conn: &CdpConnection, method: &str, handler: EventHandler) -> HandlerGuard {
    let cdp_method = match method {
        "network.beforeRequestSent" => "Network.requestWillBeSent",
        "network.responseStarted" | "network.responseCompleted" => "Network.responseReceived",
        "network.fetchError" => "Network.loadingFailed",
        _ => method,
    };
    let generic_method = method.to_string();
    conn.add_handler(cdp_method, move |event| {
        let params = cdp_event_to_generic(&generic_method, event);
        handler(params);
    })
}

/// Map a CDP event to the generic network-event payload shape exposed to
/// handlers (WebDriver BiDi naming: `network.beforeRequestSent`, …).
fn cdp_event_to_generic(method: &str, event: CdpEvent) -> json::Value {
    match method {
        "network.beforeRequestSent" => chromium_before_request(event),
        "network.responseStarted" | "network.responseCompleted" => chromium_response(event),
        "network.fetchError" => chromium_fetch_error(event),
        _ => event.params,
    }
}

fn chromium_before_request(event: CdpEvent) -> json::Value {
    let request = get_field(&event.params, "request");
    obj(&[
        ("context", strv(event.session_id.as_deref().unwrap_or(""))),
        (
            "request",
            obj(&[
                (
                    "request",
                    strv(field_str(&event.params, "requestId").unwrap_or("")),
                ),
                ("url", strv(field_str(request, "url").unwrap_or(""))),
                (
                    "destination",
                    strv(chromium_resource_destination(
                        field_str(&event.params, "type").unwrap_or(""),
                    )),
                ),
            ]),
        ),
    ])
}

fn chromium_response(event: CdpEvent) -> json::Value {
    let response = get_field(&event.params, "response");
    obj(&[
        ("context", strv(event.session_id.as_deref().unwrap_or(""))),
        (
            "request",
            obj(&[
                (
                    "request",
                    strv(field_str(&event.params, "requestId").unwrap_or("")),
                ),
                (
                    "destination",
                    strv(chromium_resource_destination(
                        field_str(&event.params, "type").unwrap_or(""),
                    )),
                ),
            ]),
        ),
        (
            "response",
            obj(&[
                ("url", strv(field_str(response, "url").unwrap_or(""))),
                ("status", get_field(response, "status").clone()),
                (
                    "mimeType",
                    strv(field_str(response, "mimeType").unwrap_or("")),
                ),
                ("headers", chromium_headers(get_field(response, "headers"))),
            ]),
        ),
    ])
}

fn chromium_fetch_error(event: CdpEvent) -> json::Value {
    obj(&[
        ("context", strv(event.session_id.as_deref().unwrap_or(""))),
        (
            "request",
            obj(&[
                (
                    "request",
                    strv(field_str(&event.params, "requestId").unwrap_or("")),
                ),
                ("url", strv("")),
            ]),
        ),
        (
            "errorText",
            strv(field_str(&event.params, "errorText").unwrap_or("")),
        ),
    ])
}

fn chromium_headers(headers: &json::Value) -> json::Value {
    let mut out = json::Array::new();
    let json::Value::Object(map) = headers else {
        return json::Value::Array(out);
    };
    for (name, value) in map {
        let header_value = match value {
            json::Value::String(value) => value.clone(),
            _ => json::to_string(value),
        };
        out.push(obj(&[("name", strv(name)), ("value", strv(&header_value))]));
    }
    json::Value::Array(out)
}

fn chromium_resource_destination(resource_type: &str) -> &'static str {
    match resource_type {
        "Image" => "image",
        "Media" => "video",
        "Font" => "font",
        "Stylesheet" => "style",
        "Script" => "script",
        "Document" => "document",
        _ => "",
    }
}

fn strip_byte_range(url: &str) -> String {
    let Ok(mut parsed) = url::Url::parse(url) else {
        return url.to_string();
    };
    let pairs = parsed
        .query_pairs()
        .filter(|(key, _)| key != "bytestart" && key != "byteend")
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect::<Vec<_>>();
    parsed.query_pairs_mut().clear().extend_pairs(pairs);
    parsed.to_string()
}

fn obj(pairs: &[(&str, json::Value)]) -> json::Value {
    let mut m = json::Object::new();
    for (key, value) in pairs {
        m.insert((*key).to_string(), value.clone());
    }
    json::Value::Object(m)
}

fn array(values: Vec<json::Value>) -> json::Value {
    let mut out = json::Array::new();
    for value in values {
        out.push(value);
    }
    json::Value::Array(out)
}

fn strv(s: &str) -> json::Value {
    json::Value::String(s.to_string())
}

fn num(n: u64) -> json::Value {
    json::Value::Number(json::Number::U64(n))
}

fn get_field<'a>(v: &'a json::Value, key: &str) -> &'a json::Value {
    match v {
        json::Value::Object(obj) => obj.get(key).unwrap_or(&json::Value::Null),
        _ => &json::Value::Null,
    }
}

fn field_str<'a>(v: &'a json::Value, key: &str) -> Option<&'a str> {
    match v {
        json::Value::Object(obj) => match obj.get(key) {
            Some(json::Value::String(s)) => Some(s),
            _ => None,
        },
        _ => None,
    }
}

trait JsonExt {
    fn as_f64(&self) -> Option<f64>;
    fn as_u64(&self) -> Option<u64>;
}

impl JsonExt for json::Value {
    fn as_f64(&self) -> Option<f64> {
        match self {
            json::Value::Number(json::Number::U64(n)) => Some(*n as f64),
            json::Value::Number(json::Number::I64(n)) => Some(*n as f64),
            json::Value::Number(json::Number::F64(n)) => Some(*n),
            _ => None,
        }
    }

    fn as_u64(&self) -> Option<u64> {
        match self {
            json::Value::Number(json::Number::U64(n)) => Some(*n),
            json::Value::Number(json::Number::I64(n)) => u64::try_from(*n).ok(),
            json::Value::Number(json::Number::F64(n)) if *n >= 0.0 => Some(*n as u64),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chromium_before_request_maps_to_generic_shape() {
        let event = CdpEvent {
            session_id: Some("session-1".into()),
            params: obj(&[
                ("requestId", strv("req-1")),
                ("type", strv("Image")),
                (
                    "request",
                    obj(&[("url", strv("https://example.com/a.jpg"))]),
                ),
            ]),
        };

        let mapped = cdp_event_to_generic("network.beforeRequestSent", event);

        assert_eq!(field_str(&mapped, "context"), Some("session-1"));
        let request = get_field(&mapped, "request");
        assert_eq!(field_str(request, "request"), Some("req-1"));
        assert_eq!(field_str(request, "url"), Some("https://example.com/a.jpg"));
        assert_eq!(field_str(request, "destination"), Some("image"));
    }

    #[test]
    fn chromium_response_maps_status_mime_headers_and_destination() {
        let event = CdpEvent {
            session_id: Some("session-2".into()),
            params: obj(&[
                ("requestId", strv("req-2")),
                ("type", strv("Media")),
                (
                    "response",
                    obj(&[
                        ("url", strv("https://example.com/v.mp4")),
                        ("status", num(206)),
                        ("mimeType", strv("video/mp4")),
                        (
                            "headers",
                            obj(&[
                                ("content-range", strv("bytes 0-9/100")),
                                ("x-count", num(2)),
                            ]),
                        ),
                    ]),
                ),
            ]),
        };

        let mapped = cdp_event_to_generic("network.responseCompleted", event);

        assert_eq!(field_str(&mapped, "context"), Some("session-2"));
        assert_eq!(
            field_str(get_field(&mapped, "request"), "destination"),
            Some("video")
        );
        let response = get_field(&mapped, "response");
        assert_eq!(
            field_str(response, "url"),
            Some("https://example.com/v.mp4")
        );
        assert_eq!(field_str(response, "mimeType"), Some("video/mp4"));
        assert!(matches!(
            get_field(response, "status"),
            json::Value::Number(json::Number::U64(206))
        ));
        let json::Value::Array(headers) = get_field(response, "headers") else {
            panic!("headers should be an array");
        };
        assert!(headers.iter().any(|header| {
            field_str(header, "name") == Some("content-range")
                && field_str(header, "value") == Some("bytes 0-9/100")
        }));
        assert!(headers.iter().any(|header| {
            field_str(header, "name") == Some("x-count") && field_str(header, "value") == Some("2")
        }));
    }

    #[test]
    fn chromium_fetch_error_maps_context_request_and_error() {
        let event = CdpEvent {
            session_id: Some("session-3".into()),
            params: obj(&[
                ("requestId", strv("req-3")),
                ("errorText", strv("net::ERR_ABORTED")),
            ]),
        };

        let mapped = cdp_event_to_generic("network.fetchError", event);

        assert_eq!(field_str(&mapped, "context"), Some("session-3"));
        assert_eq!(
            field_str(get_field(&mapped, "request"), "request"),
            Some("req-3")
        );
        assert_eq!(field_str(&mapped, "errorText"), Some("net::ERR_ABORTED"));
    }

    #[test]
    fn tab_readiness_requires_document_and_finite_activity_to_settle() {
        let ready = obj(&[
            ("documentReady", json::Value::Bool(true)),
            ("pendingTimers", num(0)),
            ("pendingAnimationFrames", num(0)),
            ("pendingNetwork", num(0)),
            ("pendingXhr", num(0)),
        ]);
        assert!(tab_readiness_ready(&ready));

        let active = obj(&[
            ("documentReady", json::Value::Bool(true)),
            ("pendingTimers", num(1)),
        ]);
        assert!(!tab_readiness_ready(&active));

        let loading = obj(&[("documentReady", json::Value::Bool(false))]);
        assert!(!tab_readiness_ready(&loading));
    }

    #[test]
    fn readiness_decision_can_be_recomputed_from_snapshot() {
        let mut snapshot = crate::ReadinessSnapshot {
            termination: "stable".into(),
            termination_reason: crate::ReadinessReason::Stable,
            stable_frames: 3,
            ..Default::default()
        };
        assert!(snapshot.decision_matches_recorded_reason());
        snapshot.pending_network = 1;
        assert_eq!(
            snapshot.recompute_reason(),
            crate::ReadinessReason::Deadline
        );
        assert!(!snapshot.decision_matches_recorded_reason());
    }
}
