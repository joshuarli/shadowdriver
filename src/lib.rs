mod backend;
pub mod blocking;
pub(crate) mod cdp;
pub mod chromium;
mod cookies;
pub mod crawler;
pub mod process;
pub mod provenance;
pub mod rt;
pub mod ublock;
mod url;

pub use backend::BrowserBackend;

pub use chromium::{
    ChromiumStartupEnvironment, ChromiumStartupOptions, chromium_startup_environment,
    default_chromium_binary, enable_extension_developer_mode,
};
pub use crawler::{
    BackendError, BackendErrorKind, BlockPattern, BrowserInUseError, ChromiumSessionOptions,
    CrawlerError, CrawlerEventHandlerGuard, CrawlerSession, CrawlerTab, ProtocolError,
    ProtocolErrorKind, SegmentCapture, TabOptions,
};
pub use provenance::{
    BrowserLaunchPolicy, BrowserSessionProvenance, CaptureComponentProvenance, ExtensionProvenance,
    ProvenanceError, sha256_hex,
};
pub use ublock::{UBLOCK_ORIGIN_VERSION, UblockError, ensure_ublock_origin};

use std::path::PathBuf;
use std::time::Duration;

#[cfg(target_os = "macos")]
pub const DEFAULT_CHROMIUM_BINARY: &str = "/Applications/Chromium.app/Contents/MacOS/Chromium";

#[cfg(target_os = "linux")]
pub const DEFAULT_CHROMIUM_BINARY: &str = "/usr/bin/chromium";

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub const DEFAULT_CHROMIUM_BINARY: &str = "chromium";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum VisualStabilityMode {
    #[default]
    LayoutOnly,
    StrictScreenshot,
    Disabled,
}

/// Selects whether Shadowdriver emulates browser identity or leaves identity to Chromium.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BrowserIdentityMode {
    /// Keep Shadowdriver's current UA, platform, locale, timezone, and stealth behavior.
    #[default]
    Emulated,
    /// Use Chromium's own identity and omit identity overrides and stealth scripts.
    BrowserNative,
}

impl BrowserIdentityMode {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            BrowserIdentityMode::Emulated => "emulated",
            BrowserIdentityMode::BrowserNative => "browser_native",
        }
    }
}

/// Requests the opt-in macOS native automation compatibility overlay.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum NativeCompatibilityMode {
    #[default]
    Disabled,
    Enabled,
}

impl NativeCompatibilityMode {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::Enabled => "enabled",
        }
    }
}

/// Selects observable capture instrumentation independently of browser identity.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BrowserInstrumentation {
    #[default]
    InstrumentedCapture,
    Passive,
}

impl BrowserInstrumentation {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::InstrumentedCapture => "instrumented_capture",
            Self::Passive => "passive",
        }
    }
}

/// Stable execution points for application-supplied browser hooks. The small
/// set is intentional: it makes a capture policy inspectable without turning
/// shadowdriver into a site-specific scripting framework.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum HookPhase {
    DocumentStart,
    AfterInitialSettle,
    BeforeCapture,
}

impl HookPhase {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DocumentStart => "document_start",
            Self::AfterInitialSettle => "after_initial_settle",
            Self::BeforeCapture => "before_capture",
        }
    }
}

/// Whether an unsuccessful hook is diagnostic-only or invalidates this render.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookFailurePolicy {
    Continue,
    FailRender,
}

impl HookFailurePolicy {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Continue => "continue",
            Self::FailRender => "fail_render",
        }
    }
}

/// A provenance-carrying hook supplied as part of a per-render policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptHook {
    pub id: String,
    pub phase: HookPhase,
    pub source: String,
    pub failure_policy: HookFailurePolicy,
}

impl ScriptHook {
    pub fn source_hash(&self) -> String {
        provenance::sha256_hex(self.source.as_bytes())
    }
}

/// Generic HTTP(S) request control for one render. The browser backend owns
/// interception; consumers supply only origin or bounded URL/path-prefix
/// policy. Non-network URLs such as `data:` and `blob:` are intentionally
/// outside this policy.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NetworkAccessPolicy {
    /// When true, abort HTTP(S) requests whose normalized origin is absent
    /// from `allowed_http_origins` and record them as failed observations.
    pub block_unmatched_http: bool,
    /// Exact `scheme://host[:port]` origins permitted while blocking is on.
    pub allowed_http_origins: Vec<String>,
    /// Full HTTP(S) URL or URL-path prefixes that are always aborted. This is
    /// an intentionally narrow declarative primitive for consumers that need
    /// to suppress a known runtime request without owning CDP interception.
    pub blocked_http_url_prefixes: Vec<String>,
}

/// Per-page capture behavior. Process identity and concurrency stay in the
/// pool options; this object is safe to resolve from a grab policy for one
/// URL without relaunching Chromium.
#[derive(Debug, Clone)]
pub struct RenderPolicy {
    pub settle: Duration,
    pub render_timeout: Duration,
    pub scroll: bool,
    pub load_deferred_before_frames: bool,
    pub collect_assets: bool,
    /// URL or path prefixes that do not keep the generic readiness network
    /// inventory active. This remains a bounded, caller-selected exception;
    /// the response is still reported in network diagnostics.
    pub ignored_target_url_prefixes: Vec<String>,
    pub network_access: NetworkAccessPolicy,
    pub visual_stability: VisualStabilityMode,
    pub visual_stability_tolerance_bytes: u64,
    pub hooks: Vec<ScriptHook>,
}

impl RenderPolicy {
    /// Convert the legacy pool-wide capture fields into an explicit request
    /// policy. Legacy anonymous sources receive deterministic IDs so their
    /// execution remains visible during the compatibility transition.
    pub fn from_common(common: &BrowserCommonOptions) -> Self {
        let document_hooks =
            common
                .document_start_hooks
                .iter()
                .enumerate()
                .map(|(index, source)| ScriptHook {
                    id: format!("legacy-document-start-{index}"),
                    phase: HookPhase::DocumentStart,
                    source: source.clone(),
                    failure_policy: HookFailurePolicy::Continue,
                });
        let pre_capture_hooks =
            common
                .pre_capture_hooks
                .iter()
                .enumerate()
                .map(|(index, source)| ScriptHook {
                    id: format!("legacy-before-capture-{index}"),
                    phase: HookPhase::BeforeCapture,
                    source: source.clone(),
                    failure_policy: HookFailurePolicy::Continue,
                });
        Self {
            settle: common.settle,
            render_timeout: common.render_timeout,
            scroll: common.scroll,
            load_deferred_before_frames: common.load_deferred_before_frames,
            collect_assets: common.collect_assets,
            ignored_target_url_prefixes: common.ignored_target_url_prefixes.clone(),
            network_access: NetworkAccessPolicy::default(),
            visual_stability: common.visual_stability,
            visual_stability_tolerance_bytes: common.visual_stability_tolerance_bytes,
            hooks: document_hooks.chain(pre_capture_hooks).collect(),
        }
    }

    /// Semantic identity of the exact per-render policy. Hook order is
    /// retained because it is execution order, while URL-prefix inputs are
    /// sorted because their order does not alter matching behavior.
    pub fn stable_hash(&self) -> String {
        let mut prefixes = self.ignored_target_url_prefixes.clone();
        prefixes.sort_unstable();
        let mut allowed_origins = self.network_access.allowed_http_origins.clone();
        allowed_origins.sort_unstable();
        let mut blocked_prefixes = self.network_access.blocked_http_url_prefixes.clone();
        blocked_prefixes.sort_unstable();
        let mut source = format!(
            "schema=shadowdriver-render-policy-v1\\nsettle_ms={}\\nrender_timeout_ms={}\\nscroll={}\\nload_deferred_before_frames={}\\ncollect_assets={}\\nblock_unmatched_http={}\\nvisual_stability={:?}\\nvisual_stability_tolerance_bytes={}",
            self.settle.as_millis(),
            self.render_timeout.as_millis(),
            self.scroll,
            self.load_deferred_before_frames,
            self.collect_assets,
            self.network_access.block_unmatched_http,
            self.visual_stability,
            self.visual_stability_tolerance_bytes,
        );
        for prefix in prefixes {
            source.push_str("\\nprefix=");
            source.push_str(&prefix);
        }
        for origin in allowed_origins {
            source.push_str("\\nallowed_http_origin=");
            source.push_str(&origin);
        }
        for prefix in blocked_prefixes {
            source.push_str("\\nblocked_http_url_prefix=");
            source.push_str(&prefix);
        }
        for hook in &self.hooks {
            source.push_str("\\nhook=");
            source.push_str(&hook.id);
            source.push('|');
            source.push_str(hook.phase.as_str());
            source.push('|');
            source.push_str(hook.failure_policy.as_str());
            source.push('|');
            source.push_str(&hook.source_hash());
        }
        provenance::sha256_hex(source.as_bytes())
    }
}

#[derive(Debug, Clone)]
pub struct RenderRequest {
    pub url: String,
    pub policy: RenderPolicy,
}

impl RenderRequest {
    pub fn new(url: impl Into<String>, policy: RenderPolicy) -> Self {
        Self {
            url: url.into(),
            policy,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderStage {
    BrowserAcquisition,
    TargetCreation,
    TabStartupQueue,
    TargetCreate,
    TabWebSocketConnect,
    TargetAttach,
    TargetPreparation,
    Instrumentation,
    Navigation,
    InitialSettle,
    DeferredHydration,
    Scroll,
    ResourcePreload,
    FinalReadiness,
    PreCaptureHooks,
    Fingerprint,
    Serialization,
    NetworkDrain,
    TargetTeardown,
}

impl RenderStage {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BrowserAcquisition => "browser_acquisition",
            Self::TargetCreation => "target_creation",
            Self::TabStartupQueue => "tab_startup_queue",
            Self::TargetCreate => "target_create",
            Self::TabWebSocketConnect => "tab_websocket_connect",
            Self::TargetAttach => "target_attach",
            Self::TargetPreparation => "target_preparation",
            Self::Instrumentation => "instrumentation",
            Self::Navigation => "navigation",
            Self::InitialSettle => "initial_settle",
            Self::DeferredHydration => "deferred_hydration",
            Self::Scroll => "scroll",
            Self::ResourcePreload => "resource_preload",
            Self::FinalReadiness => "final_readiness",
            Self::PreCaptureHooks => "pre_capture_hooks",
            Self::Fingerprint => "fingerprint",
            Self::Serialization => "serialization",
            Self::NetworkDrain => "network_drain",
            Self::TargetTeardown => "target_teardown",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StageTiming {
    pub stage: RenderStage,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookResult {
    pub id: String,
    pub phase: HookPhase,
    pub source_hash: String,
    pub elapsed_ms: u64,
    pub outcome: String,
    pub result: String,
    pub result_truncated: bool,
    pub error: String,
}

#[derive(Debug, Clone, Default)]
pub struct RenderDiagnostics {
    pub render_policy_hash: String,
    pub stage_timings: Vec<StageTiming>,
    pub hook_results: Vec<HookResult>,
    pub network_observations: Vec<NetworkObservation>,
    pub network_observations_truncated: bool,
    pub total_network_observation_count: u64,
    /// Responses whose body the render attempted to collect and did not
    /// return. Empty when asset collection is off. See [`BodyOmission`].
    pub body_omissions: Vec<BodyOmission>,
    pub body_omissions_truncated: bool,
    pub total_body_omission_count: u64,
    pub fingerprint: Option<PageFingerprint>,
}

/// Why a response body the render tried to collect is absent from
/// `RenderResult::collected_responses`. Body collection is best effort and
/// bounded: none of these fail the render.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyOmissionReason {
    /// `Network.getResponseBody` failed, or its read task did.
    ReadFailed,
    /// The command succeeded but its payload could not be decoded.
    InvalidPayload,
    /// The per-tab body-work backlog was full when the response finished, so
    /// its body was never requested.
    BacklogSaturated,
}

impl BodyOmissionReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ReadFailed => "read_failed",
            Self::InvalidPayload => "invalid_payload",
            Self::BacklogSaturated => "backlog_saturated",
        }
    }
}

/// One omitted response body. `detail` is bounded diagnostic text; it never
/// carries a body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BodyOmission {
    pub url: String,
    pub resource_type: String,
    pub reason: BodyOmissionReason,
    pub detail: String,
}

/// Bounded metadata inventory from Chromium's network layer. It deliberately
/// excludes headers and bodies because those can contain secrets or duplicate
/// the mirror's response storage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkObservation {
    pub url: String,
    pub resource_type: String,
    pub status: Option<u16>,
    pub failed: bool,
    pub failure_reason: String,
    pub from_cache: bool,
    pub body_collected: bool,
}

/// Compact browser-observed page shape used for replay comparisons. Raw
/// visible text never leaves the renderer as evidence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageFingerprint {
    pub visible_text_sha256: String,
    pub visible_text_simhash: u64,
    pub visible_text_bytes: u64,
    pub visible_text_words: u64,
    pub element_count: u64,
    pub link_count: u64,
    pub image_count: u64,
    pub loaded_image_count: u64,
    pub stylesheet_count: u64,
    pub control_count: u64,
    pub document_width: u64,
    pub document_height: u64,
    pub viewport_width: u64,
    pub viewport_height: u64,
    pub text_truncated: bool,
}

/// A detailed failure keeps the exact generation reference and work already
/// observed. Callers resolve `browser_generation` through `Pool`'s immutable
/// startup snapshot; no browser identity query occurs on the failure path.
#[derive(Debug, Clone)]
pub struct RenderFailure {
    pub error: BrowserError,
    pub browser_generation: Option<u64>,
    pub diagnostics: RenderDiagnostics,
}

impl std::fmt::Display for RenderFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.error.fmt(f)
    }
}

impl std::error::Error for RenderFailure {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.error)
    }
}

#[derive(Debug, Clone)]
pub struct BrowserCommonOptions {
    pub native_compatibility: NativeCompatibilityMode,
    pub instrumentation: BrowserInstrumentation,
    pub identity_mode: BrowserIdentityMode,
    pub headless: bool,
    pub workers: usize,
    pub settle: Duration,
    pub render_timeout: Duration,
    pub scroll: bool,
    /// Browser locale applied through CDP before navigation.
    pub locale: String,
    /// Browser timezone identifier applied through CDP before navigation.
    pub timezone_id: String,
    /// Pause newly attached targets until document-start instrumentation has
    /// been installed. This makes frame ordering an explicit capture policy.
    pub load_deferred_before_frames: bool,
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
    /// Maximum simultaneous `Network.getResponseBody` commands on one tab
    /// transport. A zero value is normalized to one by the Chromium backend.
    pub body_concurrency_per_tab: usize,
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
    pub backend: ChromiumBackendOptions,
}

#[derive(Debug, Clone)]
pub struct ChromiumBackendOptions {
    /// `None` selects native Chromium when `binary` or `SHADOWDRIVER_CHROMIUM_BINARY` is set and bctl otherwise.
    pub backend: Option<BrowserBackend>,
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResponseHeader {
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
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
    /// Logical Chromium-process identity captured with this render. Full
    /// provenance is queried once when the generation starts and remains
    /// available from the pool by this stable key.
    pub browser_generation: u64,
    pub html: String,
    pub final_url: String,
    pub title: String,
    pub collected_responses: Vec<CollectedResponse>,
    pub document_metadata: ResponseMetadata,
    /// Data URIs from canvas elements (indexed by data-grab-canvas attribute).
    pub canvas_data_uris: Vec<String>,
    pub readiness: ReadinessSnapshot,
    pub diagnostics: RenderDiagnostics,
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

/// Aggregate Chromium DevTools Protocol transport telemetry for one browser
/// pool. The counters include retired dedicated tab transports so short-lived
/// high-concurrency renders remain observable after their tabs have closed.
#[derive(Debug, Clone, Default)]
pub struct CdpStats {
    pub connections_created: u64,
    pub tab_connections_created: u64,
    pub live_connections: u64,
    pub live_connections_high_water: u64,
    pub commands_started: u64,
    pub commands_completed: u64,
    pub commands_timed_out: u64,
    pub response_body_commands_timed_out: u64,
    pub other_commands_timed_out: u64,
    pub pending_commands: u64,
    pub pending_commands_high_water: u64,
    pub pending_lock_contentions: u64,
    pub pending_lock_wait_ns: u64,
    pub pending_lock_max_wait_ns: u64,
    pub handler_lock_contentions: u64,
    pub handler_lock_wait_ns: u64,
    pub handler_lock_max_wait_ns: u64,
    pub messages_sent: u64,
    pub messages_received: u64,
    pub bytes_sent: u64,
    pub bytes_received: u64,
    pub largest_received_message_bytes: u64,
    pub write_queue_depth: u64,
    pub write_queue_high_water: u64,
    pub response_body_commands: u64,
    pub response_body_bytes: u64,
    pub response_body_in_flight: u64,
    pub response_body_in_flight_high_water: u64,
    pub json_parse_ns: u64,
    pub json_parse_max_ns: u64,
    pub dropped_responses: u64,
    pub dropped_events: u64,
    pub late_responses: u64,
    pub per_tab_body_in_flight_high_water: u64,
    pub command_timeouts: Vec<CdpCommandTimeout>,
}

#[derive(Debug, Clone)]
pub struct CdpCommandTimeout {
    pub connection_id: u64,
    pub method: String,
    pub response_body: bool,
}

#[derive(Debug, Clone)]
pub struct ChromiumStats {
    pub target_count: usize,
    pub page_target_count: usize,
    pub worker_target_count: usize,
    pub active_tab_count: usize,
    pub active_tab_high_water: usize,
    pub tab_startup: ChromiumTabStartupStats,
    pub cdp: CdpStats,
    pub open_fd_count: Option<usize>,
    pub processes: Vec<ChromiumProcessStats>,
    pub tabs: Vec<ChromiumTabStats>,
}

/// Aggregate timing and occupancy for Chromium target startup. Each stage is
/// measured around the concrete operation, so a slow target create, DevTools
/// WebSocket upgrade, attach, or protocol preparation remains distinguishable.
#[derive(Debug, Clone, Default)]
pub struct ChromiumTabStartupStats {
    pub concurrency_limit: usize,
    pub started: u64,
    pub completed: u64,
    pub failed: u64,
    pub in_flight: u64,
    pub in_flight_high_water: u64,
    pub queue_wait_ns: u64,
    pub queue_wait_max_ns: u64,
    pub queue_wait_count: u64,
    pub target_create_ns: u64,
    pub target_create_max_ns: u64,
    pub target_create_count: u64,
    pub websocket_connect_ns: u64,
    pub websocket_connect_max_ns: u64,
    pub websocket_connect_count: u64,
    pub target_attach_ns: u64,
    pub target_attach_max_ns: u64,
    pub target_attach_count: u64,
    pub target_preparation_ns: u64,
    pub target_preparation_max_ns: u64,
    pub target_preparation_count: u64,
}

/// CDP-free pool telemetry suitable for a saturated browser.
///
/// `ChromiumStats` asks Chromium for target and process information. This
/// smaller snapshot reads Shadowdriver-owned state only, so stress harnesses
/// can report startup progress when the browser control connection is busy.
#[derive(Debug, Clone)]
pub struct ChromiumLiveStats {
    pub active_tab_count: usize,
    pub active_tab_high_water: usize,
    pub tab_startup: ChromiumTabStartupStats,
    pub cdp: CdpStats,
    pub browser_pid: Option<u32>,
    pub browser_cpu_seconds: Option<f64>,
    pub browser_rss_bytes: Option<u64>,
    pub browser_process_count: usize,
    pub browser_process_cpu_seconds: Option<f64>,
    pub browser_process_rss_bytes: Option<u64>,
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
        /// Generic main-document response metadata. Consumers own policy such
        /// as Retry-After/backoff; the browser layer merely preserves what it
        /// observed on the response that caused this render to stop.
        response: ResponseMetadata,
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
            BrowserError::HttpStatus { url, status, .. } => write!(f, "HTTP {status}: {url}"),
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

pub struct Pool {
    inner: chromium::Pool,
}

impl Pool {
    pub async fn new(opts: BrowserOptions) -> Result<Self, BrowserError> {
        let opts = chromium::Options {
            backend: opts.backend.backend,
            common: opts.common,
            binary: opts.backend.binary,
            profile_dir: opts.backend.profile_dir,
            control_url: opts.backend.control_url,
            fresh_browser: opts.backend.fresh_browser,
            extensions: opts.backend.extensions,
            stealth: opts.backend.stealth,
            debug_trace_dir: opts.backend.debug_trace_dir,
            user_agent: opts.backend.user_agent,
            startup_environment: opts.backend.startup_environment,
        };
        chromium::Pool::new(opts)
            .await
            .map(|inner| Pool { inner })
            .map_err(|message| BrowserError::Backend {
                backend: "chromium",
                message,
            })
    }

    pub async fn render(&self, url: &str) -> Result<RenderResult, BrowserError> {
        let request = RenderRequest::new(url, self.default_render_policy());
        Box::pin(self.render_with(request))
            .await
            .map_err(|failure| failure.error)
    }

    /// The compatibility policy derived from the pool options. Applications
    /// may clone and adjust this before calling `render_with`.
    pub fn default_render_policy(&self) -> RenderPolicy {
        self.inner.default_render_policy()
    }

    /// Render one URL with explicit, typed page-capture policy. The simple
    /// `render` convenience method continues to use the pool's legacy default
    /// policy for callers that have not migrated yet.
    pub async fn render_with(&self, request: RenderRequest) -> Result<RenderResult, RenderFailure> {
        Box::pin(self.inner.render_with(request)).await
    }

    /// Return the provenance for the browser generation currently attached to
    /// this pool. Chromium is queried only at generation startup/replacement.
    pub async fn provenance(&self) -> Result<BrowserSessionProvenance, BrowserError> {
        self.inner.provenance().await
    }

    /// Resolve the immutable provenance captured at the start of a specific
    /// render generation. This never makes a browser/CDP query, so it remains
    /// safe to call after a later generation has replaced the current browser.
    pub fn provenance_for_generation(&self, generation: u64) -> Option<BrowserSessionProvenance> {
        self.inner.provenance_for_generation(generation)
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
        self.inner.set_cookies(cookies).await
    }

    /// Open a normal Chromium tab for an operator to finish login or a challenge.
    pub async fn open_interactive_tab(&self, url: &str) -> Result<(), BrowserError> {
        self.inner.open_interactive_tab(url).await
    }

    /// Read the browser's current cookie jar for an explicitly authenticated
    /// caller. Never persist this value.
    pub async fn cookies_json(&self) -> Result<String, BrowserError> {
        self.inner.cookies_json().await
    }

    pub async fn chromium_stats(&self) -> Result<Option<ChromiumStats>, BrowserError> {
        rt::timeout(Duration::from_secs(5), self.inner.stats())
            .await
            .map_err(|_| BrowserError::Timeout {
                backend: "chromium telemetry",
                timeout: Duration::from_secs(5),
            })?
            .map(Some)
    }

    /// Return local pool/CDP telemetry without issuing a Chromium command.
    /// Use `chromium_stats()` after a capture for Chromium-reported targets
    /// and all browser-process details.
    pub async fn chromium_live_stats(&self) -> ChromiumLiveStats {
        self.inner.live_stats().await
    }

    pub async fn terminate(&self) {
        let terminated = rt::timeout(Duration::from_secs(10), async {
            self.inner.terminate().await
        })
        .await;
        if terminated.is_err() {
            tracing::warn!("browser termination timed out; exiting without graceful cleanup");
        }
    }

    pub fn force_terminate(&self) {
        self.inner.force_terminate();
    }
}

pub fn force_lazy_load_js() -> &'static str {
    include_str!("../ts/browser/generated/force_lazy.js")
}

pub fn pre_capture_fixups_js() -> &'static str {
    include_str!("../ts/browser/generated/pre_capture.js")
}

pub fn document_start_js() -> &'static str {
    include_str!("../ts/browser/generated/document_start.js")
}

pub fn final_readiness_js() -> &'static str {
    include_str!("../ts/browser/generated/final_readiness.js")
}
