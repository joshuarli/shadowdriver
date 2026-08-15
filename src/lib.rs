pub mod bidi;
pub mod blocking;
pub mod chromium;
mod cookies;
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

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum VisualStabilityMode {
    #[default]
    LayoutOnly,
    StrictScreenshot,
    Disabled,
}

#[derive(Debug, Clone)]
pub struct BrowserCommonOptions {
    pub headless: bool,
    pub workers: usize,
    pub settle: Duration,
    pub render_timeout: Duration,
    pub scroll: bool,
    /// Pause newly attached targets until document-start instrumentation has
    /// been installed. This makes frame ordering an explicit capture policy.
    pub load_deferred_before_frames: bool,
    /// Apply JavaScript-free reveal/component finalization before serialization.
    pub finalize_reveals: bool,
    /// Additional JavaScript functions installed before every document script.
    /// These hooks are scoped to the renderer tab and are best-effort.
    pub document_start_hooks: Vec<String>,
    /// Additional JavaScript functions evaluated immediately before capture.
    /// These hooks run in the same document that produces the final HTML.
    pub pre_capture_hooks: Vec<String>,
    pub http_only: bool,
    /// Whether renderers should transfer captured response bodies over the
    /// browser protocol. Network metadata is still collected for rendering.
    pub collect_assets: bool,
    /// URL path prefixes whose iframe response bodies should not be drained.
    /// The browser backend treats these as caller-provided policy, not as
    /// built-in crawl rules.
    pub ignored_target_url_prefixes: Vec<String>,
    pub tab_jitter: Duration,
    /// Controls the final visual-stability check. Layout-only uses the
    /// browser-side animation-frame metrics; strict mode also compares two
    /// full-page PNG captures after logical readiness.
    pub visual_stability: VisualStabilityMode,
    /// Maximum number of differing encoded PNG bytes tolerated between strict
    /// captures. The default is zero; callers must opt into raster tolerance.
    pub visual_stability_tolerance_bytes: u64,
}

impl BrowserCommonOptions {
    pub fn with_document_start_hook(mut self, source: impl Into<String>) -> Self {
        self.document_start_hooks.push(source.into());
        self
    }

    pub fn with_pre_capture_hook(mut self, source: impl Into<String>) -> Self {
        self.pre_capture_hooks.push(source.into());
        self
    }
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
    pub startup_environment: Option<ChromiumStartupEnvironment>,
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
    pub termination_reason: ReadinessReason,
    pub dom_mutations: u64,
    pub last_mutation_ms: f64,
    pub pending_timers: u64,
    pub pending_intervals: u64,
    pub pending_idle_callbacks: u64,
    pub pending_animation_frames: u64,
    pub pending_network: u64,
    pub pending_images: u64,
    pub pending_videos: u64,
    pub pending_xhr: u64,
    pub pending_web_sockets: u64,
    pub pending_event_sources: u64,
    pub pending_custom_elements: u64,
    pub pending_fonts: u64,
    pub pending_microtasks: u64,
    pub cdp_active_requests: u64,
    pub cdp_open_streams: u64,
    pub cdp_seen_requests: u64,
    pub cdp_request_types: Vec<String>,
    pub lazy_strategies: Vec<String>,
    pub outstanding_lazy_observers: u64,
    pub active_network: Vec<ActiveNetworkSnapshot>,
    pub policy_changes: Vec<String>,
    pub content_elements: u64,
    pub control_elements: u64,
    pub overlay_elements: u64,
    pub loading_elements: u64,
    pub decorative_elements: u64,
    pub network_completed_requests: u64,
    pub network_failed_requests: u64,
    pub network_canceled_requests: u64,
    pub network_redirects: u64,
    pub navigation_count: u64,
    pub target_count: u64,
    pub frame_target_count: u64,
    pub worker_target_count: u64,
    pub service_worker_target_count: u64,
    pub extension_target_count: u64,
    pub detached_target_count: u64,
    pub stylesheet_count: u64,
    pub stylesheet_order: Vec<String>,
    pub stylesheet_details: Vec<StylesheetSnapshot>,
    pub unreadable_stylesheets: u64,
    pub hidden_content: u64,
    pub hidden_content_samples: Vec<String>,
    pub hidden_content_bounds: Vec<HiddenContentBounds>,
    pub component_finalizations: u64,
    pub activity_quiet_polls: u64,
    pub activity_deadline_ms: u64,
    pub stable_frames: u64,
    pub layout_shifts: u64,
    pub visual_capture_count: u64,
    pub visual_stable: bool,
    pub visual_width: u64,
    pub visual_height: u64,
    pub visual_hashes: Vec<String>,
    pub visual_layout_stable: bool,
    pub visual_layout_width: u64,
    pub visual_layout_height: u64,
}

impl ReadinessSnapshot {
    /// Recompute the terminal logical-readiness decision from the persisted
    /// snapshot. This deliberately mirrors the bounded finalization policy:
    /// finite work must be empty and three layout-stable frames are required.
    /// It lets a trace consumer audit a recorded decision without rerunning
    /// page JavaScript.
    pub fn recompute_reason(&self) -> ReadinessReason {
        let finite_work = self.pending_network
            + self.pending_images
            + self.pending_videos
            + self.pending_xhr
            + self.pending_custom_elements
            + self.pending_fonts
            + self.pending_intervals
            + self.pending_microtasks;
        if finite_work == 0 && self.stable_frames >= 3 {
            ReadinessReason::Stable
        } else {
            ReadinessReason::Deadline
        }
    }

    pub fn decision_matches_recorded_reason(&self) -> bool {
        match self.recompute_reason() {
            ReadinessReason::Stable => self.termination_reason == ReadinessReason::Stable,
            ReadinessReason::Deadline => self.termination != "stable",
            _ => false,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ActiveNetworkSnapshot {
    pub session_id: String,
    pub target_type: String,
    pub frame_id: String,
    pub resource_type: String,
    pub url: String,
}

#[derive(Debug, Clone, Default)]
pub struct HiddenContentBounds {
    pub selector: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, Default)]
pub struct StylesheetSnapshot {
    pub url: String,
    pub media: String,
    pub disabled: bool,
    pub readable: bool,
    pub rule_count: u64,
    pub order: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ReadinessReason {
    Stable,
    Deadline,
    NavigationError,
    Network,
    Xhr,
    Images,
    Videos,
    Fonts,
    CustomElements,
    AnimationFrames,
    Intervals,
    DomMutations,
    #[default]
    Unknown,
}

impl ReadinessReason {
    pub fn parse(value: &str) -> Self {
        match value {
            "stable" => Self::Stable,
            "deadline" => Self::Deadline,
            "navigation_error" => Self::NavigationError,
            "network" => Self::Network,
            "xhr" => Self::Xhr,
            "images" => Self::Images,
            "videos" => Self::Videos,
            "fonts" => Self::Fonts,
            "custom_elements" => Self::CustomElements,
            "animation_frames" => Self::AnimationFrames,
            "intervals" => Self::Intervals,
            "dom_mutations" => Self::DomMutations,
            _ => Self::Unknown,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::Deadline => "deadline",
            Self::NavigationError => "navigation_error",
            Self::Network => "network",
            Self::Xhr => "xhr",
            Self::Images => "images",
            Self::Videos => "videos",
            Self::Fonts => "fonts",
            Self::CustomElements => "custom_elements",
            Self::AnimationFrames => "animation_frames",
            Self::Intervals => "intervals",
            Self::DomMutations => "dom_mutations",
            Self::Unknown => "unknown",
        }
    }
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
                    startup_environment: backend.startup_environment,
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

    /// Install cookies from a JSON or Netscape cookie export before rendering.
    pub async fn set_cookies_file(&self, path: &std::path::Path) -> Result<(), BrowserError> {
        let cookies = cookies::load(path).map_err(|message| BrowserError::Backend {
            backend: "cookies",
            message,
        })?;
        self.set_cookies(cookies).await
    }

    /// Install cookie parameters in the browser's shared cookie store.
    pub async fn set_cookies(&self, cookies: miniserde::json::Value) -> Result<(), BrowserError> {
        match self {
            Pool::Firefox(pool) => pool.set_cookies(cookies).await,
            Pool::Chromium(pool) => pool.set_cookies(cookies).await,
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
