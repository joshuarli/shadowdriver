use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use miniserde::json;
use rustc_hash::FxHashMap;
// Protocol domains, addressed by the names the generated crate uses. Commands
// and events come from here; nothing in this file spells a known CDP method
// as a string literal (the generic `command()`/`chromium_tab_command()` raw
// escape hatch is the one deliberate exception).
use shadowdriver_cdp_protocol::{emulation, fetch, input, network, page, runtime, target};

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
#[derive(Debug, Clone)]
pub struct ChromiumSessionOptions {
    pub backend: crate::BrowserBackend,
    pub native_compatibility: crate::NativeCompatibilityMode,
    pub instrumentation: crate::BrowserInstrumentation,
    pub binary: PathBuf,
    pub profile_dir: PathBuf,
    pub control_url: Option<String>,
    pub extensions: Vec<PathBuf>,
    pub headless: bool,
    pub persistent: bool,
    pub identity_mode: crate::BrowserIdentityMode,
    pub stealth: bool,
    pub viewport_width: u64,
    pub viewport_height: u64,
    pub no_sandbox: bool,
}

impl Default for ChromiumSessionOptions {
    fn default() -> Self {
        if crate::backend::environment_binary().is_some() {
            Self::native()
        } else {
            Self::bctl()
        }
    }
}

impl ChromiumSessionOptions {
    pub fn native() -> Self {
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
        Self::new(crate::default_chromium_binary(), home.join(".cache/shadowdriver/chromium-profile"))
    }

    pub fn bctl() -> Self {
        let mut options = Self::new(PathBuf::new(), PathBuf::new());
        options.backend = crate::BrowserBackend::Bctl;
        options
    }

    pub fn new(binary: PathBuf, profile_dir: PathBuf) -> Self {
        ChromiumSessionOptions {
            backend: crate::BrowserBackend::Native,
            instrumentation: crate::BrowserInstrumentation::InstrumentedCapture,
            native_compatibility: crate::NativeCompatibilityMode::Disabled,
            binary,
            profile_dir,
            control_url: None,
            extensions: Vec::new(),
            headless: true,
            persistent: true,
            identity_mode: crate::BrowserIdentityMode::Emulated,
            stealth: true,
            viewport_width: DEFAULT_WIDTH,
            viewport_height: DEFAULT_HEIGHT,
            no_sandbox: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct TabOptions {
    pub preload_script: Option<String>,
    pub apply_stealth: bool,
    pub viewport_width: u64,
    pub viewport_height: u64,
    /// Keep the tab out of the tab strip. The page still renders as visible and
    /// focused, and the browser closes the tab when this session disconnects.
    pub hidden: bool,
}

impl Default for TabOptions {
    fn default() -> Self {
        TabOptions {
            preload_script: None,
            apply_stealth: true,
            viewport_width: DEFAULT_WIDTH,
            viewport_height: DEFAULT_HEIGHT,
            hidden: false,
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
    /// Classify a transport failure into the crawler's public error vocabulary.
    ///
    /// The transport's taxonomy is finer than the four kinds this crate has
    /// always reported, so several map onto one: anything that means "this
    /// connection cannot answer any more" is `ConnectionDead`, and anything
    /// that means "no answer will arrive, but nothing is wrong with the
    /// browser" — a deadline, a cancellation, or a refusal to admit the
    /// command — is reported as the closed channel it used to be.
    fn from(value: CdpError) -> Self {
        let kind = match value.kind() {
            CdpErrorKind::Protocol | CdpErrorKind::Unsupported => ProtocolErrorKind::Protocol,
            CdpErrorKind::Decode => ProtocolErrorKind::Decode,
            CdpErrorKind::Timeout => ProtocolErrorKind::CommandTimeout,
            CdpErrorKind::Cancelled | CdpErrorKind::Overloaded => ProtocolErrorKind::ChannelClosed,
            CdpErrorKind::SessionClosed | CdpErrorKind::Closed | CdpErrorKind::Transport => {
                ProtocolErrorKind::ConnectionDead
            }
        };
        CrawlerError::Protocol(ProtocolError {
            kind,
            message: value.message().to_owned(),
            code: value.code(),
        })
    }
}

#[derive(Clone)]
pub struct CrawlerSession {
    inner: Arc<ChromiumSessionInner>,
}

struct ChromiumSessionInner {
    conn: CdpConnection,
    bctl: Mutex<Option<crate::backend::BctlSession>>,
    profile_dir: PathBuf,
    child: Mutex<Option<std::process::Child>>,
    targets: Mutex<FxHashMap<String, String>>,
    tab_creation: crate::rt::sync::AsyncMutex<TabCreationState>,
    internal_handlers: Mutex<Vec<HandlerGuard>>,
    persistent: bool,
    control_url: Option<String>,
    provenance_config: CrawlerProvenanceConfig,
    provenance: Mutex<Option<BrowserSessionProvenance>>,
}

impl Drop for ChromiumSessionInner {
    fn drop(&mut self) {
        if let Some(child) = self.child.get_mut().unwrap().take() {
            drop(process::BrowserChild::new(child, self.profile_dir.clone()));
        }
    }
}

struct TabCreationState {
    // Target allocation is serialized so only the first allocation can adopt
    // Chromium's startup page; later allocations always create their own
    // target, even when another tab is still at about:blank.
    startup_target_claimed: bool,
}

#[derive(Clone)]
struct CrawlerProvenanceConfig {
    launch_policy: BrowserLaunchPolicy,
    extensions: Vec<ExtensionProvenance>,
    launch_policy_verified: bool,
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
                instrumentation: opts.instrumentation,
                native_compatibility: opts.native_compatibility,
                headless: opts.headless,
                http_only: false,
                identity_mode: opts.identity_mode,
                stealth: opts.identity_mode == crate::BrowserIdentityMode::Emulated && opts.stealth,
                user_agent: String::new(),
                locale: String::new(),
                timezone_id: String::new(),
                load_deferred_before_frames: false,
                collect_assets: false,
                viewport_width: opts.viewport_width,
                viewport_height: opts.viewport_height,
            },
            extensions,
            launch_policy_verified: false,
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
        let mut provenance = crate::chromium::browser_provenance_for_connection(
            &self.inner.conn,
            1,
            &config.launch_policy,
            config.extensions.clone(),
            if config.launch_policy.instrumentation == crate::BrowserInstrumentation::Passive {
                Vec::new()
            } else {
                let mut components = vec![crate::CaptureComponentProvenance::from_bytes(
                    "document-start",
                    crate::document_start_js().as_bytes(),
                )];
                if config.launch_policy.stealth {
                    components.push(crate::CaptureComponentProvenance::from_bytes(
                        "chromium-stealth",
                        default_stealth_js().as_bytes(),
                    ));
                }
                components
            },
        )
        .await
        .map_err(|message| CrawlerError::backend(BackendErrorKind::Startup, message))?;
        provenance.launch_policy_verified = config.launch_policy_verified;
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
        let result = crate::chromium::set_cookies_command(&self.inner.conn, &tab.context, cookies)
            .await
            .map_err(CrawlerError::from);
        tab.close().await.ok();
        result
    }

    pub async fn connect_external(control_url: String, stealth: bool) -> Result<Self, CrawlerError> {
        Self::connect_external_with_instrumentation(control_url, stealth, crate::BrowserInstrumentation::InstrumentedCapture).await
    }

    pub async fn connect_external_with_instrumentation(control_url: String, stealth: bool, instrumentation: crate::BrowserInstrumentation) -> Result<Self, CrawlerError> {
        let mut opts = ChromiumSessionOptions::new(PathBuf::new(), PathBuf::new());
        opts.control_url = Some(control_url);
        opts.stealth = stealth;
        opts.instrumentation = instrumentation;
        Self::ensure_chromium(opts).await.map_err(|_| {
            CrawlerError::backend(BackendErrorKind::Startup, "external browser connection failed")
        })
    }

    pub async fn ensure_chromium(mut opts: ChromiumSessionOptions) -> Result<Self, CrawlerError> {
        if opts.instrumentation == crate::BrowserInstrumentation::Passive
            && opts.identity_mode == crate::BrowserIdentityMode::Emulated
            && opts.stealth
        {
            return Err(CrawlerError::backend(
                BackendErrorKind::Startup,
                "passive automation requires BrowserNative identity or stealth=false",
            ));
        }
        if opts.control_url.is_none() && opts.backend == crate::BrowserBackend::Native {
            let defaults = ChromiumSessionOptions::native();
            if opts.binary.as_os_str().is_empty() {
                opts.binary = defaults.binary;
            }
            if opts.profile_dir.as_os_str().is_empty() {
                opts.profile_dir = defaults.profile_dir;
            }
        }
        let mut owned_bctl = None;
        if opts.control_url.is_none() && opts.backend == crate::BrowserBackend::Bctl {
            if let Some(message) = crate::backend::unsupported_options(&[
                ("a host binary", !opts.binary.as_os_str().is_empty()),
                ("a host profile directory", !opts.profile_dir.as_os_str().is_empty()),
                ("host extensions", !opts.extensions.is_empty()),
                ("no_sandbox", opts.no_sandbox),
                (crate::backend::RENDERER_PROCESS_LIMIT_ENV, crate::backend::renderer_process_limit_set()),
                (
                    "native_compatibility",
                    opts.native_compatibility != crate::NativeCompatibilityMode::Disabled,
                ),
            ]) {
                return Err(CrawlerError::backend(BackendErrorKind::Startup, message));
            }
            let headless = opts.headless;
            let (session, url) = rt::spawn_blocking(move || crate::backend::BctlSession::start(headless))
                .await
                .map_err(|_| CrawlerError::backend(BackendErrorKind::Startup, "bctl startup task failed"))?
                .map_err(|error| CrawlerError::backend(BackendErrorKind::Startup, error))?;
            owned_bctl = Some(session);
            opts.control_url = Some(url);
        }
        crate::chromium::apply_native_compatibility(
            &mut Vec::new(),
            opts.identity_mode,
            opts.native_compatibility,
        )
        .map_err(|message| CrawlerError::backend(BackendErrorKind::Startup, message))?;
        let mut provenance_config = CrawlerProvenanceConfig::from_options(&opts)?;
        if let Some(control_url) = &opts.control_url {
            let browser_ws_url = crate::chromium::resolve_browser_ws_url(control_url)
                .await
                .map_err(|message| CrawlerError::backend(BackendErrorKind::Startup, message))?;
            let conn = CdpConnection::connect_redacted(&browser_ws_url)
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
                .map_err(|message| CrawlerError::backend(BackendErrorKind::Startup, message))?;
            }
            crate::chromium::verify_native_compatibility(&conn, opts.native_compatibility)
                .await
                .map_err(|message| CrawlerError::backend(BackendErrorKind::Startup, message))?;
            let session = connect_chromium(
                conn,
                &opts.profile_dir,
                None,
                opts.persistent,
                opts.control_url.clone(),
                provenance_config,
            );
            *session.inner.bctl.lock().unwrap() = owned_bctl;
            return Ok(session);
        }

        process::wait_for_browser_cleanup(&opts.profile_dir).await;
        if opts.persistent
            && let Some(port) = crate::chromium::read_devtools_port(&opts.profile_dir)
        {
            let control_url = format!("http://127.0.0.1:{port}");
            if process::browser_pid_alive(&opts.profile_dir) {
                let mut args = crate::chromium::chromium_args(
                    &opts.profile_dir,
                    port,
                    opts.headless,
                    false,
                    &opts.extensions,
                    false,
                    opts.identity_mode,
                    opts.no_sandbox,
                );
                crate::chromium::apply_native_compatibility(
                    &mut args,
                    opts.identity_mode,
                    opts.native_compatibility,
                )
                .map_err(|message| CrawlerError::backend(BackendErrorKind::Startup, message))?;
                process::validate_browser_launch(&opts.profile_dir, &opts.binary, &args)
                    .map_err(|message| CrawlerError::backend(BackendErrorKind::Startup, message))?;
                provenance_config.launch_policy_verified = true;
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
                            process::cleanup_chromium_profile(&opts.profile_dir);
                        } else {
                            crate::chromium::verify_native_compatibility(
                                &conn,
                                opts.native_compatibility,
                            )
                            .await
                            .map_err(|message| {
                                CrawlerError::backend(BackendErrorKind::Startup, message)
                            })?;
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

        if !process::profile_process_commands(&opts.profile_dir).is_empty()
            && !process::browser_pid_alive(&opts.profile_dir)
        {
            return Err(CrawlerError::backend(
                BackendErrorKind::Process,
                "profile has a live browser without verified managed ownership; attach explicitly or close it first",
            ));
        }
        if opts.persistent {
            if process::browser_pid_alive(&opts.profile_dir) {
                return Err(CrawlerError::backend(
                    BackendErrorKind::Process,
                    format!(
                        "Chromium profile is already open without a usable DevTools port: {}",
                        opts.profile_dir.display()
                    ),
                ));
            }
            process::cleanup_chromium_profile(&opts.profile_dir);
        } else {
            let profile = opts.profile_dir.clone();
            let _ =
                rt::spawn_blocking(move || process::terminate_profile_processes(&profile)).await;
        }

        let port = process::free_port()
            .map_err(|message| CrawlerError::backend(BackendErrorKind::Process, message))?;
        let binary = opts.binary.clone();
        let profile_dir = opts.profile_dir.clone();
        let extensions = opts.extensions.clone();
        let identity_mode = opts.identity_mode;
        let native_compatibility = opts.native_compatibility;
        let no_sandbox = opts.no_sandbox;
        let child = rt::spawn_blocking(move || {
            let child = crate::chromium::launch_chromium(
                &binary,
                &profile_dir,
                port,
                opts.headless,
                false,
                &extensions,
                identity_mode,
                native_compatibility,
                no_sandbox,
            )?;
            let pid = child.id();
            let child = process::BrowserChild::new(child, profile_dir.clone());
            process::save_browser_pid(&profile_dir, pid);
            Ok::<_, String>(child)
        })
        .await
        .map_err(|e| {
            CrawlerError::backend(BackendErrorKind::Process, format!("spawn Chromium: {e}"))
        })?
        .map_err(|message| CrawlerError::backend(BackendErrorKind::Process, message))?;
        let browser_ws_url =
            crate::chromium::await_managed_browser(port, &opts.profile_dir)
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
            child.terminate().await;
            return Err(CrawlerError::backend(BackendErrorKind::Startup, message));
        }
        crate::chromium::verify_native_compatibility(&conn, opts.native_compatibility)
            .await
            .map_err(|message| CrawlerError::backend(BackendErrorKind::Startup, message))?;
        provenance_config.launch_policy_verified = true;
        crate::chromium::save_devtools_port(&opts.profile_dir, port);
        Ok(connect_chromium(
            conn,
            &opts.profile_dir,
            Some(child.into_child()),
            opts.persistent,
            None,
            provenance_config,
        ))
    }

    /// Returns a tab only after all required initialization succeeds.
    ///
    /// If initialization fails, attempts to close the target before returning
    /// the initialization error. If target cleanup fails, the target remains
    /// tracked for later session cleanup.
    pub async fn new_tab(&self, opts: TabOptions) -> Result<CrawlerTab, CrawlerError> {
        self.new_chromium_tab(opts).await
    }

    /// Open `url` in a new visible tab in front of the user and return its target ID.
    /// This session does not attach to the tab, so the page runs undisturbed.
    pub async fn show_page(&self, url: &str) -> Result<String, CrawlerError> {
        let conn = self.inner.conn.transport();
        let shown = target::methods::CreateTarget::new(url).send(conn).await.map_err(CrawlerError::from)?.target_id;
        target::methods::ActivateTarget::new(shown.clone()).send(conn).await.map_err(CrawlerError::from)?;
        Ok(shown.into_string())
    }

    /// Close a tab that `show_page` opened.
    pub async fn close_page(&self, target_id: &str) -> Result<(), CrawlerError> {
        crate::chromium::close_target(&self.inner.conn, target_id).await.map_err(CrawlerError::from)
    }

    pub async fn command(
        &self,
        method: &str,
        params: json::Value,
    ) -> Result<json::Value, CrawlerError> {
        self.command_with_timeout(method, params, Duration::from_secs(60)).await
    }

    /// Send a raw command within the caller's transport budget.
    pub async fn command_with_timeout(
        &self, method: &str, params: json::Value, timeout: Duration,
    ) -> Result<json::Value, CrawlerError> {
        match method {
            "session.subscribe" => Ok(json::Value::Object(json::Object::new())),
            _ => self
                .inner
                .conn
                .command(None, method, params, timeout)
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
        let session = self.clone();
        let _ = rt::spawn(async move { session.close_owned(terminate).await }).await;
    }

    async fn close_owned(&self, terminate: bool) {
        let inner = self.inner.as_ref();
        let targets = inner.targets.lock().unwrap().clone();
        for (context, target_id) in targets {
            if crate::chromium::close_target(&inner.conn, &target_id).await.is_ok() {
                inner.targets.lock().unwrap().remove(&context);
            }
        }
        inner.internal_handlers.lock().unwrap().clear();
        if inner.control_url.is_some() {
            inner.conn.close();
        }
        let bctl = inner.bctl.lock().unwrap().take();
        if let Some(bctl) = bctl {
            let _ = rt::spawn_blocking(move || drop(bctl)).await;
        }
        let child = inner.child.lock().unwrap().take();
        if inner.control_url.is_none() && (terminate || !inner.persistent) {
            let profile = inner.profile_dir.clone();
            if let Some(child) = child {
                process::BrowserChild::new(child, profile.clone())
                    .terminate()
                    .await;
            } else {
                let cleanup_profile = profile.clone();
                let _ = rt::spawn_blocking(move || {
                    process::terminate_profile_processes(&cleanup_profile)
                })
                .await;
            }
            if !inner.persistent {
                let _ = rt::spawn_blocking(move || std::fs::remove_dir_all(profile)).await;
            }
        } else if let Some(mut child) = child {
            // Keep the browser warm, but retain a waiter so eventual exit is reaped.
            std::thread::spawn(move || {
                if let Err(error) = child.wait() {
                    tracing::error!(%error, "reap warm browser failed");
                }
            });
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
        self.command_with_timeout(method, params, Duration::from_secs(60)).await
    }

    /// Send a raw tab command within the caller's transport budget.
    pub async fn command_with_timeout(
        &self, method: &str, params: json::Value, timeout: Duration,
    ) -> Result<json::Value, CrawlerError> {
        chromium_tab_command(&self.session.inner, &self.context, method, params, timeout).await
    }

    pub async fn navigate(
        &self,
        url: &str,
        wait: &str,
        timeout: Duration,
    ) -> Result<(), CrawlerError> {
        if crate::backend::host_file_url(url) && self.session.inner.bctl.lock().unwrap().is_some() {
            return Err(CrawlerError::backend(BackendErrorKind::Startup, crate::backend::FILE_URL_ERROR));
        }
        let navigation = page::methods::Navigate::new(url)
            .send(&self.session.inner.conn.session(&self.context))
            .await
            .map_err(CrawlerError::from)?;
        // The envelope succeeding does not mean the navigation did: Chromium
        // reports a failed navigation as `errorText` on an otherwise normal
        // response.
        if let Some(error_text) = navigation.error_text {
            return Err(CrawlerError::protocol(
                ProtocolErrorKind::Protocol,
                format!("Page.navigate failed: {error_text}"),
            ));
        }
        if wait == "complete" {
            if self
                .session
                .inner
                .provenance_config
                .launch_policy
                .instrumentation
                == crate::BrowserInstrumentation::Passive
            {
                self.document_ready(timeout).await?;
            } else {
                self.ready(timeout).await?;
            }
        }
        Ok(())
    }

    pub async fn ready(&self, timeout: Duration) -> Result<(), CrawlerError> {
        if self
            .session
            .inner
            .provenance_config
            .launch_policy
            .instrumentation
            == crate::BrowserInstrumentation::Passive
        {
            return Err(CrawlerError::backend(
                BackendErrorKind::Startup,
                "application readiness requires instrumented capture; use document_ready for passive automation",
            ));
        }
        self.wait_for_readiness(timeout, false).await
    }

    pub async fn document_ready(&self, timeout: Duration) -> Result<(), CrawlerError> {
        self.wait_for_readiness(timeout, true).await
    }

    async fn wait_for_readiness(
        &self,
        timeout: Duration,
        document_only: bool,
    ) -> Result<(), CrawlerError> {
        let deadline = crate::rt::Instant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(crate::rt::Instant::now());
            if remaining.is_zero() {
                return Err(tab_readiness_timeout(timeout));
            }
            let readiness = match rt::timeout(
                remaining,
                self.evaluate(if document_only {
                    "document.readyState"
                } else {
                    tab_readiness_js()
                }),
            )
            .await
            {
                Ok(readiness) => readiness?,
                Err(_) => return Err(tab_readiness_timeout(timeout)),
            };
            if crate::rt::Instant::now() >= deadline {
                return Err(tab_readiness_timeout(timeout));
            }
            if (document_only
                && matches!(&readiness, json::Value::String(state) if state == "complete"))
                || (!document_only && tab_readiness_ready(&readiness))
            {
                return Ok(());
            }
            let remaining = deadline.saturating_duration_since(crate::rt::Instant::now());
            if remaining.is_zero() {
                return Err(tab_readiness_timeout(timeout));
            }
            crate::rt::sleep(remaining.min(Duration::from_millis(100))).await;
        }
    }

    pub async fn evaluate(&self, js: &str) -> Result<json::Value, CrawlerError> {
        chromium_evaluate(&self.session.inner.conn, &self.context, js).await
    }

    pub async fn activate(&self) -> Result<(), CrawlerError> {
        page::methods::BringToFront::new()
            .send(&self.session.inner.conn.session(&self.context))
            .await
            .map_err(CrawlerError::from)
            .map(|_| ())
    }

    /// Capture the current viewport as PNG bytes.
    pub async fn screenshot(&self) -> Result<Vec<u8>, CrawlerError> {
        self.screenshot_clip(None).await
    }

    /// Capture a CSS-pixel rectangle of the viewport as PNG bytes.
    /// The clip is in device-independent pixels, so the image is at
    /// device scale when the page is zoomed or the display is HiDPI.
    pub async fn screenshot_clip(&self, clip: Option<(f64, f64, f64, f64)>) -> Result<Vec<u8>, CrawlerError> {
        let mut request = page::methods::CaptureScreenshot::new()
            .with_format(page::types::CaptureScreenshotFormat::Png)
            .with_from_surface(true);
        if let Some((x, y, width, height)) = clip {
            request = request.with_clip(page::types::Viewport { x, y, width, height, scale: 2.0 });
        }
        let response = request
            .send(&self.session.inner.conn.session(&self.context))
            .await
            .map_err(CrawlerError::from)?;
        let data = response.data;
        base64::engine::general_purpose::STANDARD
            .decode(&data)
            .map_err(|error| CrawlerError::protocol(ProtocolErrorKind::Decode, format!("screenshot base64: {error}")))
    }

    /// Click at CSS-pixel viewport coordinates with a real pointer press and release.
    pub async fn click(&self, x: f64, y: f64) -> Result<(), CrawlerError> {
        let session = self.session.inner.conn.session(&self.context);
        let moved = input::methods::DispatchMouseEvent::new(input::types::DispatchMouseEventType::MouseMoved, x, y);
        moved.send(&session).await.map_err(CrawlerError::from)?;
        let pressed = input::methods::DispatchMouseEvent::new(input::types::DispatchMouseEventType::MousePressed, x, y)
            .with_button(input::types::MouseButton::Left)
            .with_click_count(1);
        pressed.send(&session).await.map_err(CrawlerError::from)?;
        // Hold briefly: some pages ignore sub-frame press/release pairs.
        crate::rt::sleep(Duration::from_millis(120)).await;
        let released = input::methods::DispatchMouseEvent::new(input::types::DispatchMouseEventType::MouseReleased, x, y)
            .with_button(input::types::MouseButton::Left)
            .with_click_count(1);
        released.send(&session).await.map_err(CrawlerError::from)?;
        Ok(())
    }

    pub async fn close(&self) -> Result<(), CrawlerError> {
        let inner = &self.session.inner;
        let target_id = inner.targets.lock().unwrap().get(&self.context).cloned();
        if let Some(target_id) = target_id {
            crate::chromium::close_target(&inner.conn, &target_id)
                .await
                .map_err(CrawlerError::from)?;
            inner.targets.lock().unwrap().remove(&self.context);
        }
        Ok(())
    }

    pub fn add_handler(&self, method: &str, handler: EventHandler) -> CrawlerEventHandlerGuard {
        let conn = self.session.inner.conn.clone();
        CrawlerEventHandlerGuard {
            _inner: add_chromium_handler_for_session(&conn, method, Some(&self.context), handler),
        }
    }

    pub async fn add_preload_script(&self, script: &str) -> Result<bool, CrawlerError> {
        let inner = &self.session.inner;
        let source = format!("({script})()");
        page::methods::AddScriptToEvaluateOnNewDocument::new(source)
            .send(&inner.conn.session(&self.context))
            .await
            .map(|_| true)
            .map_err(CrawlerError::from)
    }

    async fn add_preload_source(&self, source: &str) -> Result<(), CrawlerError> {
        page::methods::AddScriptToEvaluateOnNewDocument::new(source)
            .send(&self.session.inner.conn.session(&self.context))
            .await
            .map(|_| ())
            .map_err(CrawlerError::from)
    }

    pub async fn clear_viewport(&self) -> Result<(), CrawlerError> {
        emulation::methods::ClearDeviceMetricsOverride::default()
            .send(&self.session.inner.conn.session(&self.context))
            .await
            .map(|_| ())
            .map_err(CrawlerError::from)
    }

    pub async fn set_viewport(&self, width: u64, height: u64) -> Result<bool, CrawlerError> {
        emulation::methods::SetDeviceMetricsOverride::new(width as i64, height as i64, 1.0, false)
            .send(&self.session.inner.conn.session(&self.context))
            .await
            .map(|_| true)
            .map_err(CrawlerError::from)
    }

    pub async fn block_requests(&self, patterns: Vec<BlockPattern>) -> Result<(), CrawlerError> {
        let inner = &self.session.inner;
        let cdp_patterns = patterns
            .into_iter()
            .map(|pattern| fetch::types::RequestPattern {
                url_pattern: Some(format!(
                    "{}://{}{}*",
                    pattern.protocol, pattern.hostname, pattern.pathname
                )),
                resource_type: None,
                request_stage: Some(fetch::types::RequestStage::Request),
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
            let session_id = event.session_id.clone();
            crate::rt::spawn(async move {
                let cmd = fetch::methods::FailRequest::new(
                    fetch::types::RequestId::new(request_id),
                    network::types::ErrorReason::Aborted,
                );
                let _ = match session_id.as_deref() {
                    Some(session_id) => cmd.send(&conn.session(session_id)).await,
                    None => cmd.send(conn.transport()).await,
                };
            });
        });
        inner.internal_handlers.lock().unwrap().push(guard);
        fetch::methods::Enable::new()
            .with_patterns(cdp_patterns)
            .send(&inner.conn.session(&self.context))
            .await
            .map_err(CrawlerError::from)
            .map(|_| ())
    }

    pub async fn fetch_bytes(&self, url: &str) -> Result<Vec<u8>, CrawlerError> {
        if crate::backend::host_file_url(url) && self.session.inner.bctl.lock().unwrap().is_some() {
            return Err(CrawlerError::backend(BackendErrorKind::Startup, crate::backend::FILE_URL_ERROR));
        }
        let js = fetch_bytes_js(url);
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

    /// Read a completed network response body and reject results above the
    /// caller's positive byte limit before decoding a base64 payload.
    pub async fn response_body(
        &self,
        request_id: &str,
        max_bytes: usize,
    ) -> Result<Vec<u8>, CrawlerError> {
        if max_bytes == 0 {
            return Err(CrawlerError::protocol(
                ProtocolErrorKind::Protocol,
                "max_bytes must be positive",
            ));
        }

        let response = network::methods::GetResponseBody::new(network::types::RequestId::new(
            request_id.to_owned(),
        ))
        .send(&self.session.inner.conn.session(&self.context))
        .await
        .map_err(CrawlerError::from)?;
        decode_response_body(response.body, response.base64_encoded, max_bytes)
    }

    pub async fn get_cookies(&self) -> Result<json::Value, CrawlerError> {
        // `Network.getAllCookies` is deprecated upstream in favor of
        // `Storage.getCookies`, but this is what this surface has always
        // called; keep the existing wire behavior rather than changing it
        // as a side effect of typing the call.
        #[allow(deprecated)]
        let response = network::methods::GetAllCookies::new()
            .send(&self.session.inner.conn.session(&self.context))
            .await
            .map_err(CrawlerError::from)?;
        let cookies = deser_value::to_value(&response.cookies).map_err(|error| {
            CrawlerError::protocol(
                ProtocolErrorKind::Decode,
                format!("encode Network.getAllCookies response: {error}"),
            )
        })?;
        Ok(crate::cdp::bridge::to_miniserde(&deser_value::value!({
            "cookies": cookies,
        })))
    }

    pub async fn human_click(&self, x: f64, y: f64) -> Result<(), CrawlerError> {
        use input::types::{DispatchMouseEventType, MouseButton};
        for (event_type, button, click_count) in [
            (DispatchMouseEventType::MouseMoved, MouseButton::None, 0),
            (DispatchMouseEventType::MousePressed, MouseButton::Left, 1),
            (DispatchMouseEventType::MouseReleased, MouseButton::Left, 1),
        ] {
            input::methods::DispatchMouseEvent::new(event_type, x, y)
                .with_button(button)
                .with_click_count(click_count)
                .send(&self.session.inner.conn.session(&self.context))
                .await
                .map_err(CrawlerError::from)?;
        }
        Ok(())
    }

    pub async fn human_scroll(&self, target_y: f64) -> Result<(), CrawlerError> {
        let current = self
            .evaluate(scroll_y_js())
            .await?
            .as_f64()
            .unwrap_or_default();
        let delta = target_y - current;
        if delta.abs() < 5.0 {
            return Ok(());
        }
        input::methods::DispatchMouseEvent::new(
            input::types::DispatchMouseEventType::MouseWheel,
            900.0,
            500.0,
        )
        .with_delta_x(0.0)
        .with_delta_y(delta)
        .send(&self.session.inner.conn.session(&self.context))
        .await
        .map_err(CrawlerError::from)
        .map(|_| ())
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
            bctl: Mutex::new(None),
            profile_dir: profile_dir.to_path_buf(),
            child: Mutex::new(child),
            targets: Mutex::new(FxHashMap::default()),
            tab_creation: crate::rt::sync::AsyncMutex::new(TabCreationState {
                startup_target_claimed: control_url.is_some(),
            }),
            internal_handlers: Mutex::new(Vec::new()),
            persistent,
            control_url,
            provenance_config,
            provenance: Mutex::new(None),
        }),
    }
}

struct CrawlerAllocationGuard {
    session: CrawlerSession,
    key: Option<String>,
}

impl Drop for CrawlerAllocationGuard {
    fn drop(&mut self) {
        let Some(key) = self.key.take() else { return; };
        let session = self.session.clone();
        rt::spawn(async move {
            let target = session.inner.targets.lock().unwrap().get(&key).cloned();
            if let Some(target) = target {
                match crate::chromium::close_target(&session.inner.conn, &target).await {
                    Ok(()) => { session.inner.targets.lock().unwrap().remove(&key); }
                    Err(error) => tracing::error!(%error, %target, "close allocated crawler target failed"),
                }
            }
        });
    }
}

impl CrawlerSession {
    async fn new_chromium_tab(&self, opts: TabOptions) -> Result<CrawlerTab, CrawlerError> {
        let inner = &self.inner;
        let mut allocation = CrawlerAllocationGuard { session: self.clone(), key: None };
        let (target_id, context) = {
            let mut creation = inner.tab_creation.lock().await;
            let startup_target = if !opts.hidden && !creation.startup_target_claimed {
                creation.startup_target_claimed = true;
                try_attach_initial_target(&inner.conn, &mut allocation).await?
            } else {
                None
            };
            let (target_id, context) = if let Some((tid, sid)) = startup_target {
                (tid, sid)
            } else {
                let mut create = target::methods::CreateTarget::new("about:blank");
                if opts.hidden {
                    create = create.with_hidden(true).with_background(true);
                }
                let target = create
                    .send(inner.conn.transport())
                    .await
                    .map_err(CrawlerError::from)?;
                let tid = target.target_id.into_string();
                inner.targets.lock().unwrap().insert(tid.clone(), tid.clone());
                allocation.key = Some(tid.clone());
                let attach = target::methods::AttachToTarget::new(tid.as_str().into())
                    .send(inner.conn.transport())
                    .await
                    .map_err(CrawlerError::from)?;
                let sid = attach.session_id.into_string();
                (tid, sid)
            };
            {
                let mut targets = inner.targets.lock().unwrap();
                if let Some(key) = allocation.key.take() { targets.remove(&key); }
                targets.insert(context.clone(), target_id.clone());
                allocation.key = Some(context.clone());
            }
            (target_id, context)
        };

        let tab = CrawlerTab {
            session: self.clone(),
            context,
        };
        let initialization: Result<(), CrawlerError> = async {
            let session = inner.conn.session(&tab.context);
            page::methods::Enable::default()
                .send(&session)
                .await
                .map_err(CrawlerError::from)?;
            runtime::methods::Enable::default()
                .send(&session)
                .await
                .map_err(CrawlerError::from)?;
            network::methods::Enable::default()
                .send(&session)
                .await
                .map_err(CrawlerError::from)?;
            if inner.provenance_config.launch_policy.instrumentation
                == crate::BrowserInstrumentation::InstrumentedCapture
            {
                tab.add_preload_source(crate::document_start_js()).await?;
            }
            if inner.provenance_config.launch_policy.instrumentation
                == crate::BrowserInstrumentation::InstrumentedCapture
                && opts.apply_stealth
                && inner.provenance_config.launch_policy.identity_mode
                    == crate::BrowserIdentityMode::Emulated
            {
                tab.add_preload_source(default_stealth_js()).await?;
            }
            if let Some(script) = opts.preload_script {
                tab.add_preload_script(&script).await?;
            }
            if opts.hidden {
                emulation::methods::SetFocusEmulationEnabled::new(true)
                    .send(&session)
                    .await
                    .map_err(CrawlerError::from)?;
            }
            tab.set_viewport(opts.viewport_width, opts.viewport_height)
                .await?;
            Ok(())
        }
        .await;
        if let Err(error) = initialization {
            allocation.key = None;
            match crate::chromium::close_target(&inner.conn, &target_id).await {
                Ok(()) => {
                    inner.targets.lock().unwrap().remove(&tab.context);
                }
                Err(cleanup_error) => {
                    tracing::error!(%cleanup_error, %target_id, "close target after tab initialization failed");
                }
            }
            return Err(error);
        }
        allocation.key = None;
        Ok(tab)
    }
}

/// Find and attach to the initial about:blank page target the browser opens
/// at startup. Returns (targetId, sessionId) on success, None if no suitable
/// target exists (e.g. attaching to an already-controlled browser that had
/// its initial tab closed).
async fn try_attach_initial_target(conn: &CdpConnection, allocation: &mut CrawlerAllocationGuard) -> Result<Option<(String, String)>, CrawlerError> {
    let result = target::methods::GetTargets::default()
        .send(conn.transport())
        .await
        .map_err(CrawlerError::from)?;
    for info in &result.target_infos {
        if info.type_ != "page" || info.url != "about:blank" {
            continue;
        }
        let target_id = info.target_id.clone();
        let key = target_id.as_str().to_owned();
        allocation.session.inner.targets.lock().unwrap().insert(key.clone(), key.clone());
        allocation.key = Some(key);
        let attach = target::methods::AttachToTarget::new(target_id.clone())
            .send(conn.transport())
            .await
            .map_err(CrawlerError::from)?;
        return Ok(Some((target_id.into_string(), attach.session_id.into_string())));
    }
    Ok(None)
}

async fn chromium_tab_command(
    inner: &ChromiumSessionInner,
    context: &str,
    method: &str,
    params: json::Value,
    timeout: Duration,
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
            let response = page::methods::AddScriptToEvaluateOnNewDocument::new(source)
                .send(&inner.conn.session(context))
                .await
                .map_err(CrawlerError::from)?;
            Ok(obj(&[("identifier", strv(response.identifier.as_str()))]))
        }
        _ => inner
            .conn
            .command(Some(context), method, params, timeout)
            .await
            .map_err(CrawlerError::from),
    }
}

async fn chromium_evaluate(
    conn: &CdpConnection,
    context: &str,
    js: &str,
) -> Result<json::Value, CrawlerError> {
    // `crate::chromium::evaluate` already turns a thrown-exception response
    // into an `Err` (with the exception's own message, not a generic one),
    // so this no longer needs its own `exceptionDetails` check.
    let result = crate::chromium::evaluate(conn, context, js, true)
        .await
        .map_err(CrawlerError::from)?;
    Ok(match result.value {
        Some(value) => crate::cdp::bridge::to_miniserde(&value),
        None => json::Value::Null,
    })
}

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

fn tab_readiness_timeout(timeout: Duration) -> CrawlerError {
    CrawlerError::protocol(
        ProtocolErrorKind::CommandTimeout,
        format!("tab readiness timed out after {timeout:?}"),
    )
}

fn add_chromium_handler(conn: &CdpConnection, method: &str, handler: EventHandler) -> HandlerGuard {
    add_chromium_handler_for_session(conn, method, None, handler)
}

fn add_chromium_handler_for_session(
    conn: &CdpConnection,
    method: &str,
    session_id: Option<&str>,
    handler: EventHandler,
) -> HandlerGuard {
    let cdp_method = match method {
        "network.beforeRequestSent" => "Network.requestWillBeSent",
        "network.responseStarted" | "network.responseCompleted" => "Network.responseReceived",
        "network.fetchError" => "Network.loadingFailed",
        _ => method,
    };
    let generic_method = method.to_string();
    let session_id = session_id.map(str::to_owned);
    conn.add_handler(cdp_method, move |event| {
        if session_id
            .as_deref()
            .is_some_and(|expected| event.session_id.as_deref() != Some(expected))
        {
            return;
        }
        let params = cdp_event_to_generic(&generic_method, event);
        handler(params);
    })
}

fn decode_response_body(
    body: String,
    base64_encoded: bool,
    max_bytes: usize,
) -> Result<Vec<u8>, CrawlerError> {
    if max_bytes == 0 {
        return Err(CrawlerError::protocol(
            ProtocolErrorKind::Protocol,
            "max_bytes must be positive",
        ));
    }
    if !base64_encoded {
        if body.len() > max_bytes {
            return Err(response_body_limit_error(max_bytes));
        }
        return Ok(body.into_bytes());
    }

    let decoded_len = base64_decoded_len(body.as_bytes()).ok_or_else(|| {
        CrawlerError::protocol(
            ProtocolErrorKind::Decode,
            "decode Network.getResponseBody result: invalid base64 length",
        )
    })?;
    if decoded_len > max_bytes {
        return Err(response_body_limit_error(max_bytes));
    }
    base64::engine::general_purpose::STANDARD
        .decode(body)
        .map_err(|error| {
            CrawlerError::protocol(
                ProtocolErrorKind::Decode,
                format!("decode Network.getResponseBody result: {error}"),
            )
        })
}

fn base64_decoded_len(encoded: &[u8]) -> Option<usize> {
    if !encoded.len().is_multiple_of(4) {
        return None;
    }
    let padding = encoded
        .iter()
        .rev()
        .take_while(|byte| **byte == b'=')
        .count();
    if padding > 2 {
        return None;
    }
    (encoded.len() / 4).checked_mul(3)?.checked_sub(padding)
}

fn response_body_limit_error(max_bytes: usize) -> CrawlerError {
    CrawlerError::protocol(
        ProtocolErrorKind::BrowserLimit,
        format!("response body exceeds the {max_bytes}-byte limit"),
    )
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
    let (without_fragment, fragment) = match url.split_once('#') {
        Some((head, fragment)) => (head, Some(fragment)),
        None => (url, None),
    };
    let Some((base, query)) = without_fragment.split_once('?') else {
        return url.to_string();
    };
    let kept = query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .filter(|pair| {
            let key = pair.split_once('=').map_or(*pair, |(key, _)| key);
            key != "bytestart" && key != "byteend"
        })
        .collect::<Vec<_>>();
    let mut stripped = base.to_string();
    if !kept.is_empty() {
        stripped.push('?');
        stripped.push_str(&kept.join("&"));
    }
    if let Some(fragment) = fragment {
        stripped.push('#');
        stripped.push_str(fragment);
    }
    stripped
}

fn obj(pairs: &[(&str, json::Value)]) -> json::Value {
    let mut m = json::Object::new();
    for (key, value) in pairs {
        m.insert((*key).to_string(), value.clone());
    }
    json::Value::Object(m)
}

fn strv(s: &str) -> json::Value {
    json::Value::String(s.to_string())
}

fn default_stealth_js() -> &'static str {
    include_str!("../ts/browser/generated/crawler/stealth.js")
}

fn fetch_bytes_js(url: &str) -> String {
    format!(
        "(() => {{\n{}\nreturn __shadowdriverFetchBytes({});\n}})()",
        include_str!("../ts/browser/generated/crawler/fetch_bytes.js"),
        json::to_string(&strv(url)),
    )
}

fn scroll_y_js() -> &'static str {
    include_str!("../ts/browser/generated/crawler/scroll_y.js")
}

fn tab_readiness_js() -> &'static str {
    include_str!("../ts/browser/generated/crawler/tab_readiness.js")
}

#[cfg(test)]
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
    use crate::cdp::testkit::{FakePeer, Handshake};
    use deser_value::value as json;


    #[test]
    fn allocated_crawler_target_is_closed_after_attach_cancellation() {
        let peer = FakePeer::start(Handshake::Valid);
        let tab = test_tab(connected_fake_peer(&peer), "unused");
        async_io::block_on(async {
            let mut creation = Box::pin(tab.session.new_tab(TabOptions::default()));
            for (method, reply) in [
                ("Target.getTargets", json!({"targetInfos": []})),
                ("Target.createTarget", json!({"targetId": "allocated"})),
            ] {
                let request = futures_lite::future::race(
                    async { let _ = creation.as_mut().await; panic!("creation ended early") },
                    peer.read_text(),
                ).await;
                let command: deser_value::Value = deser_json::from_str(&request).unwrap();
                assert_eq!(command["method"], method);
                peer.reply(request_id(&request), reply).await;
            }
            let request = futures_lite::future::race(
                async { let _ = creation.as_mut().await; panic!("creation ended early") },
                peer.read_text(),
            ).await;
            let command: deser_value::Value = deser_json::from_str(&request).unwrap();
            assert_eq!(command["method"], "Target.attachToTarget");
            assert_eq!(tab.session.inner.targets.lock().unwrap().get("allocated").map(String::as_str), Some("allocated"));
            drop(creation);
            let request = peer.read_text().await;
            let command: deser_value::Value = deser_json::from_str(&request).unwrap();
            assert_eq!(command["method"], "Target.closeTarget");
            peer.reply(request_id(&request), json!({"success": true})).await;
            crate::rt::timeout(Duration::from_secs(5), async {
                while !tab.session.inner.targets.lock().unwrap().is_empty() {
                    futures_lite::future::yield_now().await;
                }
            }).await.ok().expect("allocation cleanup completes");
        });
        close_test_connection(tab);
    }

    #[test]
    fn failed_and_cancelled_close_retain_target_for_retry() {
        let peer = FakePeer::start(Handshake::Valid);
        let tab = test_tab(connected_fake_peer(&peer), "session-a");
        tab.session.inner.targets.lock().unwrap().insert("session-a".into(), "target-a".into());
        async_io::block_on(async {
            for cancelled in [true, false] {
                let mut closing = Box::pin(tab.close());
                let request = futures_lite::future::race(
                    async { let _ = closing.as_mut().await; panic!("close ended early") },
                    peer.read_text(),
                ).await;
                if cancelled { drop(closing); }
                else {
                    peer.reply_error(request_id(&request), -32001, "close rejected").await;
                    assert!(closing.await.is_err());
                }
                assert!(tab.session.inner.targets.lock().unwrap().contains_key("session-a"));
            }
            let mut closing = Box::pin(tab.close());
            let request = futures_lite::future::race(
                async { let _ = closing.as_mut().await; panic!("close ended early") },
                peer.read_text(),
            ).await;
            peer.reply(request_id(&request), json!({"success": true})).await;
            closing.await.unwrap();
            assert!(tab.session.inner.targets.lock().unwrap().is_empty());
        });
        close_test_connection(tab);
    }

    #[test]
    fn raw_command_uses_short_and_long_caller_budgets() {
        let peer = FakePeer::start(Handshake::Valid);
        let tab = test_tab(connected_fake_peer(&peer), "session-a");
        async_io::block_on(async {
            let short = tab.command_with_timeout("Runtime.evaluate", obj(&[]), Duration::from_millis(1));
            assert!(short.await.is_err());
            let _ = peer.read_text().await;
            let params = obj(&[]);
            let mut long = Box::pin(tab.session.command_with_timeout("Browser.getVersion", params, Duration::from_secs(180)));
            let request = futures_lite::future::race(
                async { let _ = long.as_mut().await; panic!("long command ended early") },
                peer.read_text(),
            ).await;
            peer.reply(request_id(&request), json!({"product": "fixture"})).await;
            long.await.unwrap();
        });
        close_test_connection(tab);
    }
    #[test]
    fn byte_range_parameters_are_stripped_from_the_segment_base() {
        assert_eq!(
            strip_byte_range("https://a.test/v.mp4?id=7&bytestart=0&byteend=99&q=1#t"),
            "https://a.test/v.mp4?id=7&q=1#t"
        );
        assert_eq!(
            strip_byte_range("https://a.test/v.mp4?bytestart=0&byteend=99"),
            "https://a.test/v.mp4"
        );
        assert_eq!(strip_byte_range("https://a.test/v.mp4"), "https://a.test/v.mp4");
    }

    fn connected_fake_peer(peer: &FakePeer) -> CdpConnection {
        async_io::block_on(async {
            let connection = CdpConnection::connect(peer.url())
                .await
                .expect("connect to the fake CDP peer");
            assert_eq!(
                peer.handshake().await,
                "GET /devtools/browser/fake HTTP/1.1"
            );
            connection
        })
    }

    fn test_tab(conn: CdpConnection, context: &str) -> CrawlerTab {
        test_tab_with_mode(conn, context, crate::BrowserIdentityMode::Emulated)
    }

    fn test_tab_with_mode(
        conn: CdpConnection,
        context: &str,
        identity_mode: crate::BrowserIdentityMode,
    ) -> CrawlerTab {
        CrawlerTab {
            session: CrawlerSession {
                inner: Arc::new(ChromiumSessionInner {
                    conn,
                    bctl: Mutex::new(None),
                    profile_dir: PathBuf::new(),
                    child: Mutex::new(None),
                    targets: Mutex::new(FxHashMap::default()),
                    tab_creation: crate::rt::sync::AsyncMutex::new(TabCreationState {
                        startup_target_claimed: false,
                    }),
                    internal_handlers: Mutex::new(Vec::new()),
                    persistent: true,
                    control_url: None,
                    provenance_config: CrawlerProvenanceConfig {
                        launch_policy_verified: false,
                        launch_policy: BrowserLaunchPolicy {
                            instrumentation: crate::BrowserInstrumentation::InstrumentedCapture,
                            native_compatibility: crate::NativeCompatibilityMode::Disabled,
                            headless: true,
                            http_only: false,
                            identity_mode,
                            stealth: true,
                            user_agent: String::new(),
                            locale: String::new(),
                            timezone_id: String::new(),
                            load_deferred_before_frames: false,
                            collect_assets: false,
                            viewport_width: DEFAULT_WIDTH,
                            viewport_height: DEFAULT_HEIGHT,
                        },
                        extensions: Vec::new(),
                    },
                    provenance: Mutex::new(None),
                }),
            },
            context: context.to_owned(),
        }
    }

    fn close_test_connection(tab: CrawlerTab) {
        let transport = tab.session.inner.conn.transport().clone();
        drop(tab);
        transport.close();
        async_io::block_on(transport.closed());
    }

    fn request_id(request: &str) -> u64 {
        deser_json::from_str::<deser_value::Value>(request)
            .expect("command JSON")
            .get("id")
            .and_then(|value| value.as_u64())
            .expect("command id")
    }

    #[test]
    fn tab_initialization_propagates_each_failure_and_closes_the_target() {
        for failure_index in 0..7 {
            for reuse_startup in [false, true] {
                assert_tab_initialization_failure(failure_index, reuse_startup, false);
            }
        }
    }

    #[test]
    fn tab_initialization_preserves_the_primary_error_when_close_fails() {
        assert_tab_initialization_failure(0, false, true);
    }

    fn assert_tab_initialization_failure(
        failure_index: usize,
        reuse_startup: bool,
        close_fails: bool,
    ) {
        let peer = FakePeer::start(Handshake::Valid);
        let tab = test_tab_with_mode(
            connected_fake_peer(&peer),
            "unused",
            crate::BrowserIdentityMode::Emulated,
        );
        let session = tab.session.clone();
        let operation = crate::rt::spawn(async move {
            session
                .new_tab(TabOptions {
                    preload_script: Some("() => { window.callerPreload = true; }".into()),
                    ..TabOptions::default()
                })
                .await
        });

        async_io::block_on(async {
            let request = peer.read_text().await;
            let command: deser_value::Value = deser_json::from_str(&request).unwrap();
            assert_eq!(command["method"], "Target.getTargets");
            let targets = if reuse_startup {
                json!([{
                    "targetId": "target-a",
                    "type": "page",
                    "title": "",
                    "url": "about:blank",
                    "attached": false,
                    "canAccessOpener": false
                }])
            } else {
                json!([])
            };
            peer.reply(request_id(&request), json!({"targetInfos": targets}))
                .await;
            if !reuse_startup {
                let request = peer.read_text().await;
                let command: deser_value::Value = deser_json::from_str(&request).unwrap();
                assert_eq!(command["method"], "Target.createTarget");
                peer.reply(request_id(&request), json!({"targetId": "target-a"}))
                    .await;
            }
            let request = peer.read_text().await;
            let command: deser_value::Value = deser_json::from_str(&request).unwrap();
            assert_eq!(command["method"], "Target.attachToTarget");
            assert_eq!(command["params"]["targetId"], "target-a");
            peer.reply(request_id(&request), json!({"sessionId": "session-a"}))
                .await;

            for (index, method) in [
                "Page.enable",
                "Runtime.enable",
                "Network.enable",
                "Page.addScriptToEvaluateOnNewDocument",
                "Page.addScriptToEvaluateOnNewDocument",
                "Page.addScriptToEvaluateOnNewDocument",
                "Emulation.setDeviceMetricsOverride",
            ]
            .into_iter()
            .enumerate()
            .take(failure_index + 1)
            {
                let request = peer.read_text().await;
                let command: deser_value::Value = deser_json::from_str(&request).unwrap();
                assert_eq!(command["method"], method);
                assert_eq!(command["sessionId"], "session-a");
                if index == failure_index {
                    peer.reply_error(request_id(&request), -32001, "initialization rejected")
                        .await;
                } else {
                    let result = if index >= 3 {
                        json!({"identifier": "script-a"})
                    } else {
                        json!({})
                    };
                    peer.reply(request_id(&request), result).await;
                }
            }
            let request = peer.read_text().await;
            let command: deser_value::Value = deser_json::from_str(&request).unwrap();
            assert_eq!(
                command["method"], "Target.closeTarget",
                "failed step {failure_index}"
            );
            assert_eq!(command["params"]["targetId"], "target-a");
            assert!(command.get("sessionId").is_none());
            if close_fails {
                peer.reply_error(request_id(&request), -32002, "cleanup rejected")
                    .await;
            } else {
                peer.reply(request_id(&request), json!({"success": true}))
                    .await;
            }
        });

        let result = async_io::block_on(operation).expect("tab creation task");
        let Err(CrawlerError::Protocol(error)) = result else {
            panic!("tab initialization must return its protocol error");
        };
        assert_eq!(error.kind, ProtocolErrorKind::Protocol);
        assert_eq!(error.code, Some(-32001));
        if close_fails {
            assert_eq!(
                tab.session
                    .inner
                    .targets
                    .lock()
                    .unwrap()
                    .get("session-a")
                    .map(String::as_str),
                Some("target-a")
            );
            let session = tab.session.clone();
            let cleanup = crate::rt::spawn(async move { session.close(false).await });
            async_io::block_on(async {
                let request = peer.read_text().await;
                let command: deser_value::Value = deser_json::from_str(&request).unwrap();
                assert_eq!(command["method"], "Target.closeTarget");
                assert_eq!(command["params"]["targetId"], "target-a");
                peer.reply(request_id(&request), json!({"success": true}))
                    .await;
                cleanup.await.expect("session cleanup task");
            });
        }
        assert!(tab.session.inner.targets.lock().unwrap().is_empty());
        close_test_connection(tab);
    }

    #[test]
    fn browser_native_crawler_keeps_document_setup_and_viewport_without_stealth() {
        let peer = FakePeer::start(Handshake::Valid);
        let session_tab = test_tab_with_mode(
            connected_fake_peer(&peer),
            "unused",
            crate::BrowserIdentityMode::BrowserNative,
        );
        let session = session_tab.session.clone();
        let operation =
            crate::rt::spawn(async move { session.new_tab(TabOptions::default()).await });

        async_io::block_on(async {
            let request = peer.read_text().await;
            let command: deser_value::Value = deser_json::from_str(&request).unwrap();
            assert_eq!(command["method"], "Target.getTargets");
            peer.reply(request_id(&request), json!({"targetInfos": []}))
                .await;

            let request = peer.read_text().await;
            let command: deser_value::Value = deser_json::from_str(&request).unwrap();
            assert_eq!(command["method"], "Target.createTarget");
            peer.reply(request_id(&request), json!({"targetId": "target-native"}))
                .await;

            let request = peer.read_text().await;
            let command: deser_value::Value = deser_json::from_str(&request).unwrap();
            assert_eq!(command["method"], "Target.attachToTarget");
            peer.reply(request_id(&request), json!({"sessionId": "session-native"}))
                .await;

            for method in [
                "Page.enable",
                "Runtime.enable",
                "Network.enable",
                "Page.addScriptToEvaluateOnNewDocument",
                "Emulation.setDeviceMetricsOverride",
            ] {
                let request = peer.read_text().await;
                let command: deser_value::Value = deser_json::from_str(&request).unwrap();
                assert_eq!(command["method"], method);
                assert_eq!(command["sessionId"], "session-native");
                if method == "Page.addScriptToEvaluateOnNewDocument" {
                    assert_eq!(command["params"]["source"], crate::document_start_js());
                }
                if method == "Emulation.setDeviceMetricsOverride" {
                    assert_eq!(command["params"]["width"], DEFAULT_WIDTH);
                    assert_eq!(command["params"]["height"], DEFAULT_HEIGHT);
                }
                let response = if method == "Page.addScriptToEvaluateOnNewDocument" {
                    json!({"identifier": "document-start"})
                } else {
                    json!({})
                };
                peer.reply(request_id(&request), response).await;
            }
        });

        let result = async_io::block_on(operation).expect("tab creation task");
        let tab = result.expect("native browser tab");
        close_test_connection(tab);
    }

    #[test]
    #[ignore = "requires local Chromium"]
    fn persistent_profile_without_devtools_preserves_live_owner() {
        assert_persistent_profile_preserves_live_owner(false);
    }

    #[test]
    #[ignore = "requires local Chromium"]
    fn persistent_profile_with_unreachable_devtools_preserves_live_owner() {
        assert_persistent_profile_preserves_live_owner(true);
    }

    fn assert_persistent_profile_preserves_live_owner(unreachable_port: bool) {
        use std::os::unix::process::CommandExt;
        let root = std::env::temp_dir().join(format!(
            "crawler-occupied-{}-{unreachable_port}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let profile = root.canonicalize().unwrap().join("profile");
        std::fs::create_dir_all(&profile).unwrap();
        let binary = PathBuf::from(crate::DEFAULT_CHROMIUM_BINARY);
        let child = std::process::Command::new(&binary)
            .arg(format!("--user-data-dir={}", profile.display()))
            .args([
                "--headless=new",
                "--disable-gpu",
                "--no-first-run",
                "--no-default-browser-check",
                "--use-mock-keychain",
                "about:blank",
            ])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .process_group(0)
            .spawn()
            .unwrap();
        let pid = child.id();
        let child = process::BrowserChild::new(child, profile.clone());
        process::save_browser_pid(&profile, pid);
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !process::browser_pid_alive(&profile)
            || std::fs::symlink_metadata(profile.join("SingletonLock")).is_err()
        {
            assert!(
                std::time::Instant::now() < deadline,
                "first browser did not acquire profile"
            );
            std::thread::yield_now();
        }
        assert!(crate::chromium::read_devtools_port(&profile).is_none());
        let singleton = std::fs::read_link(profile.join("SingletonLock")).unwrap();
        if unreachable_port {
            crate::chromium::save_devtools_port(&profile, process::free_port().unwrap());
        }
        let result = async_io::block_on(CrawlerSession::ensure_chromium(
            ChromiumSessionOptions::new(binary, profile.clone()),
        ));
        let owners = process::profile_process_commands(&profile);
        let marker = std::fs::read_to_string(profile.join("browser-pid")).ok();
        let remaining_singleton = std::fs::read_link(profile.join("SingletonLock")).ok();
        let rejected = matches!(&result, Err(CrawlerError::Backend(error))
            if error.kind == BackendErrorKind::Process
                && error.message.contains("already open without a usable DevTools port"));
        eprintln!(
            "original PID: {pid}; owners after ensure: {owners:?}; PID marker: {marker:?}; result: {:?}",
            result.as_ref().err()
        );
        if let Ok(session) = result {
            async_io::block_on(session.close(true));
        }
        async_io::block_on(child.terminate());
        std::fs::remove_dir_all(root).unwrap();
        assert!(
            rejected,
            "occupied persistent profile must be rejected before launching a second browser"
        );
        assert_eq!(marker.as_deref(), Some(pid.to_string().as_str()));
        assert_eq!(remaining_singleton, Some(singleton));
        assert_eq!(owners.len(), 1, "one browser root must own the profile");
    }

    #[test]
    fn cancelled_crawler_discovery_reaps_owned_child() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!("crawler-cancel-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let binary = root.join("fake-browser");
        std::fs::write(&binary, "#!/bin/sh\nexec sleep 60\n").unwrap();
        std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).unwrap();
        let profile = root.join("profile");
        let (started_tx, started_rx) = rt::sync::oneshot::channel();
        let observed_profile = profile.clone();
        let watcher = std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            loop {
                if let Ok(text) = std::fs::read_to_string(observed_profile.join("browser-pid"))
                    && let Ok(pid) = text.parse::<u32>()
                {
                    let _ = started_tx.send(pid);
                    return;
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "browser did not spawn"
                );
                std::thread::yield_now();
            }
        });
        let pid = async_io::block_on(async {
            let startup = CrawlerSession::ensure_chromium(ChromiumSessionOptions::new(
                binary,
                profile.clone(),
            ));
            futures_lite::future::race(
                async {
                    let result = startup.await;
                    panic!("startup completed before cancellation: {:?}", result.err());
                },
                async { started_rx.await.unwrap() },
            )
            .await
        });
        watcher.join().unwrap();
        // Cancellation can also drop the blocking launch receiver before
        // its worker hands over the guard. Wait for that ownership unwind.
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        async_io::block_on(async {
            while profile.join("browser-pid").exists() {
                process::wait_for_browser_cleanup(&profile).await;
                assert!(
                    std::time::Instant::now() < deadline,
                    "cancelled browser marker survived"
                );
                futures_lite::future::yield_now().await;
            }
        });
        assert!(!profile.join("browser-pid").exists());
        assert!(
            rustix::process::test_kill_process(rustix::process::Pid::from_raw(pid as i32).unwrap())
                .is_err(),
            "cancelled child was not reaped"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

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
            field_str(get_field(&mapped, "request"), "request"),
            Some("req-2")
        );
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
    fn fetch_bytes_wrapper_evaluates_to_helper_promise_without_placeholders() {
        let expression = fetch_bytes_js("https://example.test/asset.bin");
        assert!(!expression.contains("__SHADOWDRIVER_FETCH_URL__"));
        assert!(
            expression.contains("__shadowdriverFetchBytes("),
            "fetch wrapper must invoke the helper with the target URL"
        );
        assert!(
            expression.contains("return __shadowdriverFetchBytes"),
            "the CDP expression must evaluate to the helper promise"
        );
    }

    #[test]
    fn response_body_uses_the_tab_session_and_decodes_base64() {
        let peer = FakePeer::start(Handshake::Valid);
        let tab = test_tab(connected_fake_peer(&peer), "session-a");
        let request_tab = tab.clone();
        let operation =
            crate::rt::spawn(async move { request_tab.response_body("request-a", 5).await });

        async_io::block_on(async {
            let command = peer.read_text().await;
            let command_json: deser_value::Value =
                deser_json::from_str(&command).expect("command JSON");
            assert_eq!(command_json["method"], "Network.getResponseBody");
            assert_eq!(command_json["sessionId"], "session-a");
            assert_eq!(command_json["params"]["requestId"], "request-a");
            peer.reply(
                request_id(&command),
                json!({"body": "aGVsbG8=", "base64Encoded": true}),
            )
            .await;
        });

        assert_eq!(
            async_io::block_on(operation)
                .expect("operation task")
                .expect("response body"),
            b"hello"
        );
        assert_eq!(
            tab.session.inner.conn.transport().metrics().evidence()["responseBodyCommands"],
            1
        );
        close_test_connection(tab);
    }

    #[test]
    fn response_body_rejects_oversized_payload_and_zero_limit_without_a_command() {
        let peer = FakePeer::start(Handshake::Valid);
        let tab = test_tab(connected_fake_peer(&peer), "session-a");

        let error = async_io::block_on(tab.response_body("request-a", 0))
            .expect_err("zero is not a valid response body limit");
        assert!(matches!(
            error,
            CrawlerError::Protocol(ProtocolError {
                kind: ProtocolErrorKind::Protocol,
                ..
            })
        ));
        assert_eq!(
            tab.session.inner.conn.transport().metrics().evidence()["responseBodyCommands"],
            0
        );

        let request_tab = tab.clone();
        let operation =
            crate::rt::spawn(async move { request_tab.response_body("request-b", 5).await });
        async_io::block_on(async {
            let command = peer.read_text().await;
            let command_json: deser_value::Value =
                deser_json::from_str(&command).expect("command JSON");
            assert_eq!(command_json["method"], "Network.getResponseBody");
            assert_eq!(command_json["params"]["requestId"], "request-b");
            peer.reply(
                request_id(&command),
                json!({"body": "YWJjZGVm", "base64Encoded": true}),
            )
            .await;
        });
        let error = async_io::block_on(operation)
            .expect("operation task")
            .expect_err("six bytes exceed the five-byte limit");
        assert!(matches!(
            error,
            CrawlerError::Protocol(ProtocolError {
                kind: ProtocolErrorKind::BrowserLimit,
                ..
            })
        ));
        assert_eq!(
            tab.session.inner.conn.transport().metrics().evidence()["responseBodyCommands"],
            1
        );
        close_test_connection(tab);
    }

    #[test]
    fn response_body_preserves_protocol_errors_without_replaying_the_command() {
        let peer = FakePeer::start(Handshake::Valid);
        let tab = test_tab(connected_fake_peer(&peer), "session-a");
        let request_tab = tab.clone();
        let operation =
            crate::rt::spawn(async move { request_tab.response_body("request-a", 32).await });

        async_io::block_on(async {
            let command = peer.read_text().await;
            let command_json: deser_value::Value =
                deser_json::from_str(&command).expect("command JSON");
            assert_eq!(command_json["method"], "Network.getResponseBody");
            assert_eq!(command_json["params"]["requestId"], "request-a");
            peer.reply_error(
                request_id(&command),
                -32000,
                "No resource with given identifier",
            )
            .await;
        });

        let error = async_io::block_on(operation)
            .expect("operation task")
            .expect_err("CDP protocol error should be returned");
        assert!(matches!(
            error,
            CrawlerError::Protocol(ProtocolError {
                kind: ProtocolErrorKind::Protocol,
                code: Some(-32000),
                ..
            })
        ));
        assert_eq!(
            tab.session.inner.conn.transport().metrics().evidence()["responseBodyCommands"],
            1,
            "one failed request must not be replayed"
        );
        close_test_connection(tab);
    }

    #[test]
    fn tab_handlers_receive_only_events_from_their_session() {
        let peer = FakePeer::start(Handshake::Valid);
        let connection = connected_fake_peer(&peer);
        let tab_a = test_tab(connection.clone(), "session-a");
        let tab_b = test_tab(connection, "session-b");
        let (events_a_tx, events_a_rx) = async_channel::bounded::<String>(2);
        let (events_b_tx, events_b_rx) = async_channel::bounded::<String>(2);
        let handler_a = tab_a.add_handler(
            "Network.loadingFinished",
            Box::new(move |event| {
                let _ = events_a_tx.try_send(field_str(&event, "requestId").unwrap_or("").into());
            }),
        );
        let handler_b = tab_b.add_handler(
            "Network.loadingFinished",
            Box::new(move |event| {
                let _ = events_b_tx.try_send(field_str(&event, "requestId").unwrap_or("").into());
            }),
        );

        async_io::block_on(async {
            peer.send_event(
                "Network.loadingFinished",
                Some("session-b"),
                json!({"requestId": "same-request-id"}),
            )
            .await;
            assert_eq!(events_b_rx.recv().await.unwrap(), "same-request-id");
            assert!(events_a_rx.try_recv().is_err());

            peer.send_event(
                "Network.loadingFinished",
                Some("session-a"),
                json!({"requestId": "same-request-id"}),
            )
            .await;
            assert_eq!(events_a_rx.recv().await.unwrap(), "same-request-id");
            assert!(events_b_rx.try_recv().is_err());
        });

        drop(handler_a);
        drop(handler_b);
        close_test_connection(tab_a);
        drop(tab_b);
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
    fn ready_reports_a_typed_timeout_when_the_condition_does_not_settle() {
        let peer = FakePeer::start(Handshake::Valid);
        let tab = test_tab(connected_fake_peer(&peer), "session-a");
        let cleanup_tab = tab.clone();
        let operation = crate::rt::spawn(async move { tab.ready(Duration::from_millis(20)).await });

        async_io::block_on(async {
            let request = peer.read_text().await;
            let command: deser_value::Value = deser_json::from_str(&request).unwrap();
            assert_eq!(command["method"], "Runtime.evaluate");
            peer.reply(
                request_id(&request),
                json!({"result": {"type": "object", "value": {"documentReady": false}}}),
            )
            .await;
        });

        let error = async_io::block_on(operation)
            .expect("operation task")
            .expect_err("an unsatisfied readiness condition must time out");
        assert!(matches!(
            error,
            CrawlerError::Protocol(ProtocolError {
                kind: ProtocolErrorKind::CommandTimeout,
                ..
            })
        ));
        close_test_connection(cleanup_tab);
    }

    #[test]
    fn navigate_complete_reports_readiness_timeout() {
        let peer = FakePeer::start(Handshake::Valid);
        let tab = test_tab(connected_fake_peer(&peer), "session-a");
        let cleanup_tab = tab.clone();
        let operation = crate::rt::spawn(async move {
            tab.navigate("https://example.com", "complete", Duration::from_millis(20))
                .await
        });

        async_io::block_on(async {
            let request = peer.read_text().await;
            let command: deser_value::Value = deser_json::from_str(&request).unwrap();
            assert_eq!(command["method"], "Page.navigate");
            peer.reply(request_id(&request), json!({"frameId": "main"}))
                .await;

            let request = peer.read_text().await;
            let command: deser_value::Value = deser_json::from_str(&request).unwrap();
            assert_eq!(command["method"], "Runtime.evaluate");
            peer.reply(
                request_id(&request),
                json!({"result": {"type": "object", "value": {"documentReady": false}}}),
            )
            .await;
        });

        let error = async_io::block_on(operation)
            .expect("operation task")
            .expect_err("navigate complete must report an unsatisfied readiness condition");
        assert!(matches!(
            error,
            CrawlerError::Protocol(ProtocolError {
                kind: ProtocolErrorKind::CommandTimeout,
                ..
            })
        ));
        close_test_connection(cleanup_tab);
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
