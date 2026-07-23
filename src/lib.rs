pub mod bidi;
pub mod blocking;
pub mod chromium;
pub mod crawler;
pub mod firefox;
pub mod prefs;
pub mod process;
pub mod rt;
pub mod ublock;

pub use chromium::{
    ChromiumStartupEnvironment, ChromiumStartupOptions, chromium_startup_environment,
};
pub use crawler::{
    BackendError, BackendErrorKind, BlockPattern, BrowserInUseError, ChromiumSessionOptions,
    CrawlerError, CrawlerEventHandlerGuard, CrawlerSession, CrawlerTab, FirefoxSessionOptions,
    ProtocolError, ProtocolErrorKind, SegmentCapture, TabOptions,
};
pub use ublock::{UBLOCK_ORIGIN_VERSION, UblockError, ensure_ublock_origin};

use std::path::PathBuf;
use std::time::Duration;

pub const DEFAULT_FIREFOX_BINARY: &str = "/Applications/Firefox.app/Contents/MacOS/firefox";
pub const DEFAULT_CHROMIUM_BINARY: &str = "/Applications/Chromium.app/Contents/MacOS/Chromium";

#[derive(Debug, Clone)]
pub struct BrowserCommonOptions {
    pub headless: bool,
    pub workers: usize,
    pub settle: Duration,
    pub render_timeout: Duration,
    pub scroll: bool,
    pub http_only: bool,
    /// Whether renderers should transfer captured response bodies over the
    /// browser protocol. Network metadata is still collected for rendering.
    pub collect_assets: bool,
    /// URL path prefixes whose iframe response bodies should not be drained.
    /// The browser backend treats these as caller-provided policy, not as
    /// built-in crawl rules.
    pub ignored_target_url_prefixes: Vec<String>,
    pub tab_jitter: Duration,
}

#[derive(Debug, Clone)]
pub struct BrowserOptions {
    pub common: BrowserCommonOptions,
    pub backend: BackendOptions,
}

#[derive(Debug, Clone)]
pub enum BackendOptions {
    Firefox(FirefoxBackendOptions),
    Chromium(ChromiumBackendOptions),
}

#[derive(Debug, Clone)]
pub struct FirefoxBackendOptions {
    pub binary: PathBuf,
    pub profile_dir: PathBuf,
    pub stealth: bool,
    pub debug_trace_dir: Option<PathBuf>,
    pub user_agent: String,
}

#[derive(Debug, Clone)]
pub struct ChromiumBackendOptions {
    pub binary: PathBuf,
    pub profile_dir: PathBuf,
    pub control_url: Option<String>,
    pub fresh_browser: bool,
    pub extensions: Vec<PathBuf>,
    pub stealth: bool,
    pub debug_trace_dir: Option<PathBuf>,
    pub user_agent: String,
}

#[derive(Debug, Clone)]
pub struct ResponseHeader {
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone)]
pub struct ResponseMetadata {
    pub status: u16,
    pub headers: Vec<ResponseHeader>,
}

impl ResponseMetadata {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|header| header.name.eq_ignore_ascii_case(name))
            .map(|header| header.value.as_str())
    }
}

impl Default for ResponseMetadata {
    fn default() -> Self {
        ResponseMetadata {
            status: 200,
            headers: Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct CollectedResponse {
    pub url: String,
    pub body: Vec<u8>,
    pub content_type: String,
    pub source: &'static str,
    pub metadata: ResponseMetadata,
}

#[derive(Debug, Clone)]
pub struct RenderResult {
    pub html: String,
    pub final_url: String,
    pub title: String,
    pub collected_responses: Vec<CollectedResponse>,
    pub document_metadata: ResponseMetadata,
    /// Data URIs from canvas elements (indexed by data-grab-canvas attribute).
    pub canvas_data_uris: Vec<String>,
    pub readiness: ReadinessSnapshot,
}

#[derive(Debug, Clone, Default)]
pub struct ReadinessSnapshot {
    pub termination: String,
    pub dom_mutations: u64,
    pub pending_timers: u64,
    pub pending_animation_frames: u64,
    pub pending_network: u64,
    pub pending_images: u64,
    pub pending_xhr: u64,
    pub stylesheet_count: u64,
    pub unreadable_stylesheets: u64,
    pub hidden_content: u64,
    pub component_finalizations: u64,
}

#[derive(Debug, Clone)]
pub struct ChromiumProcessStats {
    pub process_type: String,
    pub pid: u64,
    pub memory_bytes: Option<u64>,
    pub cpu_time_seconds: Option<f64>,
    pub rss_bytes: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct ChromiumTabStats {
    pub target_id: String,
    pub url: String,
    pub heap_used_bytes: Option<u64>,
    pub heap_total_bytes: Option<u64>,
    pub documents: Option<u64>,
    pub nodes: Option<u64>,
    pub js_event_listeners: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct ChromiumStats {
    pub target_count: usize,
    pub page_target_count: usize,
    pub worker_target_count: usize,
    pub active_tab_count: usize,
    pub open_fd_count: Option<usize>,
    pub processes: Vec<ChromiumProcessStats>,
    pub tabs: Vec<ChromiumTabStats>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrowserError {
    NotHtml {
        url: String,
        content_type: String,
    },
    HttpStatus {
        url: String,
        status: u16,
    },
    Timeout {
        backend: &'static str,
        timeout: Duration,
    },
    PoolClosed,
    ConnectionDead {
        backend: &'static str,
        message: String,
    },
    Protocol {
        backend: &'static str,
        message: String,
        code: Option<i64>,
    },
    BrowserCrashed {
        backend: &'static str,
        message: String,
    },
    Backend {
        backend: &'static str,
        message: String,
    },
}

impl BrowserError {
    pub fn is_infrastructure(&self) -> bool {
        matches!(
            self,
            BrowserError::PoolClosed
                | BrowserError::ConnectionDead { .. }
                | BrowserError::BrowserCrashed { .. }
                | BrowserError::Backend { .. }
        )
    }

    pub fn is_transient_render_error(&self) -> bool {
        match self {
            BrowserError::HttpStatus { status, .. } => {
                matches!(*status, 408 | 425 | 429) || *status >= 500
            }
            BrowserError::NotHtml { .. } => false,
            _ => true,
        }
    }
}

impl std::fmt::Display for BrowserError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BrowserError::NotHtml { url, content_type } => {
                write!(f, "non-HTML: {url} ({content_type})")
            }
            BrowserError::HttpStatus { url, status } => write!(f, "HTTP {status}: {url}"),
            BrowserError::Timeout { backend, timeout } => {
                write!(f, "{backend} render timed out after {timeout:?}")
            }
            BrowserError::PoolClosed => f.write_str("browser pool closed"),
            BrowserError::ConnectionDead { backend, message } => {
                write!(f, "{backend} connection dead: {message}")
            }
            BrowserError::Protocol {
                backend,
                message,
                code,
            } => {
                if let Some(code) = code {
                    write!(f, "{backend} protocol error {code}: {message}")
                } else {
                    write!(f, "{backend} protocol error: {message}")
                }
            }
            BrowserError::BrowserCrashed { backend, message } => {
                write!(f, "{backend} browser crashed: {message}")
            }
            BrowserError::Backend { backend, message } => {
                write!(f, "{backend} backend error: {message}")
            }
        }
    }
}

impl std::error::Error for BrowserError {}

impl From<bidi::BidiError> for BrowserError {
    fn from(value: bidi::BidiError) -> Self {
        let message = value.message;
        match value.kind {
            bidi::BidiErrorKind::Protocol => BrowserError::Protocol {
                backend: "firefox",
                message,
                code: value.code,
            },
            bidi::BidiErrorKind::ConnectionDead
            | bidi::BidiErrorKind::ChannelClosed
            | bidi::BidiErrorKind::CommandTimeout => BrowserError::ConnectionDead {
                backend: "firefox",
                message,
            },
        }
    }
}

pub enum Pool {
    Firefox(firefox::Pool),
    Chromium(chromium::Pool),
}

impl Pool {
    pub async fn new(opts: BrowserOptions) -> Result<Self, BrowserError> {
        match opts.backend {
            BackendOptions::Firefox(backend) => {
                let opts = firefox::Options {
                    common: opts.common,
                    binary: backend.binary,
                    profile_dir: backend.profile_dir,
                    stealth: backend.stealth,
                    debug_trace_dir: backend.debug_trace_dir,
                    user_agent: backend.user_agent,
                };
                firefox::Pool::new(opts)
                    .await
                    .map(Pool::Firefox)
                    .map_err(|message| BrowserError::Backend {
                        backend: "firefox",
                        message,
                    })
            }
            BackendOptions::Chromium(backend) => {
                let opts = chromium::Options {
                    common: opts.common,
                    binary: backend.binary,
                    profile_dir: backend.profile_dir,
                    control_url: backend.control_url,
                    fresh_browser: backend.fresh_browser,
                    extensions: backend.extensions,
                    stealth: backend.stealth,
                    debug_trace_dir: backend.debug_trace_dir,
                    user_agent: backend.user_agent,
                };
                chromium::Pool::new(opts)
                    .await
                    .map(Pool::Chromium)
                    .map_err(|message| BrowserError::Backend {
                        backend: "chromium",
                        message,
                    })
            }
        }
    }

    pub async fn render(&self, url: &str) -> Result<RenderResult, BrowserError> {
        match self {
            Pool::Firefox(pool) => pool.render(url).await,
            Pool::Chromium(pool) => pool.render(url).await,
        }
    }

    pub async fn chromium_stats(&self) -> Result<Option<ChromiumStats>, BrowserError> {
        match self {
            Pool::Firefox(_) => Ok(None),
            Pool::Chromium(pool) => pool.stats().await.map(Some),
        }
    }

    pub async fn terminate(&self) {
        let terminated = rt::timeout(Duration::from_secs(10), async {
            match self {
                Pool::Firefox(pool) => pool.terminate().await,
                Pool::Chromium(pool) => pool.terminate().await,
            }
        })
        .await;
        if terminated.is_err() {
            tracing::warn!("browser termination timed out; exiting without graceful cleanup");
        }
    }

    pub fn force_terminate(&self) {
        match self {
            Pool::Firefox(_) => {}
            Pool::Chromium(pool) => pool.force_terminate(),
        }
    }
}

pub fn force_lazy_load_js() -> &'static str {
    include_str!("../js/force_lazy.js")
}

pub fn pre_capture_fixups_js() -> &'static str {
    include_str!("../js/pre_capture.js")
}

pub fn document_start_js() -> &'static str {
    include_str!("../js/document_start.js")
}

pub fn final_readiness_js() -> &'static str {
    include_str!("../js/final_readiness.js")
}
