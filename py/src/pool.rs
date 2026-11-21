use crate::wake::relay_wakes;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Wake, Waker};

use ::shadowdriver::{
    ActiveNetworkSnapshot, BrowserCommonOptions, BrowserError, BrowserOptions, CdpCommandTimeout,
    CdpStats, ChromiumBackendOptions, ChromiumLiveStats, ChromiumProcessStats,
    ChromiumStartupEnvironment, ChromiumStats, ChromiumTabStartupStats, ChromiumTabStats,
    BodyOmission, BodyOmissionReason, CollectedResponse, HiddenContentBounds, HookFailurePolicy, HookPhase, HookResult,
    NetworkAccessPolicy, NetworkObservation, PageFingerprint, Pool, ReadinessReason,
    ReadinessSnapshot, RenderDiagnostics, RenderFailure, RenderPolicy, RenderRequest, RenderResult,
    RenderStage, ResponseHeader, ResponseMetadata, ScriptHook, StageTiming, StylesheetSnapshot,
    VisualStabilityMode,
};
use pyo3::exceptions::PyException;
use pyo3::prelude::*;
use pyo3::types::PyBytes;

use crate::{
    PyBrowserIdentityMode, PyBrowserInstrumentation, PyNativeCompatibilityMode, duration_secs,
    parse_backend, with_gil,
};

/// Final visual-stability check performed by a render.
#[pyclass(
    name = "VisualStabilityMode",
    module = "shadowdriver",
    eq,
    from_py_object
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PyVisualStabilityMode {
    #[pyo3(name = "LAYOUT_ONLY")]
    LayoutOnly,
    #[pyo3(name = "STRICT_SCREENSHOT")]
    StrictScreenshot,
    #[pyo3(name = "DISABLED")]
    Disabled,
}

impl PyVisualStabilityMode {
    const fn from_rust(mode: VisualStabilityMode) -> Self {
        match mode {
            VisualStabilityMode::LayoutOnly => Self::LayoutOnly,
            VisualStabilityMode::StrictScreenshot => Self::StrictScreenshot,
            VisualStabilityMode::Disabled => Self::Disabled,
        }
    }

    const fn to_rust(self) -> VisualStabilityMode {
        match self {
            Self::LayoutOnly => VisualStabilityMode::LayoutOnly,
            Self::StrictScreenshot => VisualStabilityMode::StrictScreenshot,
            Self::Disabled => VisualStabilityMode::Disabled,
        }
    }
}

/// Execution point of an application-supplied script hook.
#[pyclass(name = "HookPhase", module = "shadowdriver", eq, from_py_object)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PyHookPhase {
    #[pyo3(name = "DOCUMENT_START")]
    DocumentStart,
    #[pyo3(name = "AFTER_INITIAL_SETTLE")]
    AfterInitialSettle,
    #[pyo3(name = "BEFORE_CAPTURE")]
    BeforeCapture,
}

impl PyHookPhase {
    const fn from_rust(phase: HookPhase) -> Self {
        match phase {
            HookPhase::DocumentStart => Self::DocumentStart,
            HookPhase::AfterInitialSettle => Self::AfterInitialSettle,
            HookPhase::BeforeCapture => Self::BeforeCapture,
        }
    }

    const fn to_rust(self) -> HookPhase {
        match self {
            Self::DocumentStart => HookPhase::DocumentStart,
            Self::AfterInitialSettle => HookPhase::AfterInitialSettle,
            Self::BeforeCapture => HookPhase::BeforeCapture,
        }
    }
}

#[pymethods]
impl PyHookPhase {
    /// Stable evidence string, identical to the Rust `HookPhase::as_str()`.
    fn as_str(&self) -> &'static str {
        self.to_rust().as_str()
    }
}

/// Whether an unsuccessful hook invalidates the render.
#[pyclass(
    name = "HookFailurePolicy",
    module = "shadowdriver",
    eq,
    from_py_object
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PyHookFailurePolicy {
    #[pyo3(name = "CONTINUE")]
    Continue,
    #[pyo3(name = "FAIL_RENDER")]
    FailRender,
}

impl PyHookFailurePolicy {
    const fn from_rust(policy: HookFailurePolicy) -> Self {
        match policy {
            HookFailurePolicy::Continue => Self::Continue,
            HookFailurePolicy::FailRender => Self::FailRender,
        }
    }

    const fn to_rust(self) -> HookFailurePolicy {
        match self {
            Self::Continue => HookFailurePolicy::Continue,
            Self::FailRender => HookFailurePolicy::FailRender,
        }
    }
}

#[pymethods]
impl PyHookFailurePolicy {
    /// Stable evidence string, identical to the Rust
    /// `HookFailurePolicy::as_str()`.
    fn as_str(&self) -> &'static str {
        self.to_rust().as_str()
    }
}

/// Ordered stage of the render pipeline used by `StageTiming`.
#[pyclass(name = "RenderStage", module = "shadowdriver", eq, from_py_object)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PyRenderStage {
    #[pyo3(name = "BROWSER_ACQUISITION")]
    BrowserAcquisition,
    #[pyo3(name = "TARGET_CREATION")]
    TargetCreation,
    #[pyo3(name = "TAB_STARTUP_QUEUE")]
    TabStartupQueue,
    #[pyo3(name = "TARGET_CREATE")]
    TargetCreate,
    #[pyo3(name = "TAB_WEBSOCKET_CONNECT")]
    TabWebSocketConnect,
    #[pyo3(name = "TARGET_ATTACH")]
    TargetAttach,
    #[pyo3(name = "TARGET_PREPARATION")]
    TargetPreparation,
    #[pyo3(name = "INSTRUMENTATION")]
    Instrumentation,
    #[pyo3(name = "NAVIGATION")]
    Navigation,
    #[pyo3(name = "INITIAL_SETTLE")]
    InitialSettle,
    #[pyo3(name = "DEFERRED_HYDRATION")]
    DeferredHydration,
    #[pyo3(name = "SCROLL")]
    Scroll,
    #[pyo3(name = "RESOURCE_PRELOAD")]
    ResourcePreload,
    #[pyo3(name = "FINAL_READINESS")]
    FinalReadiness,
    #[pyo3(name = "PRE_CAPTURE_HOOKS")]
    PreCaptureHooks,
    #[pyo3(name = "FINGERPRINT")]
    Fingerprint,
    #[pyo3(name = "SERIALIZATION")]
    Serialization,
    #[pyo3(name = "NETWORK_DRAIN")]
    NetworkDrain,
    #[pyo3(name = "TARGET_TEARDOWN")]
    TargetTeardown,
}

impl PyRenderStage {
    const fn from_rust(stage: RenderStage) -> Self {
        match stage {
            RenderStage::BrowserAcquisition => Self::BrowserAcquisition,
            RenderStage::TargetCreation => Self::TargetCreation,
            RenderStage::TabStartupQueue => Self::TabStartupQueue,
            RenderStage::TargetCreate => Self::TargetCreate,
            RenderStage::TabWebSocketConnect => Self::TabWebSocketConnect,
            RenderStage::TargetAttach => Self::TargetAttach,
            RenderStage::TargetPreparation => Self::TargetPreparation,
            RenderStage::Instrumentation => Self::Instrumentation,
            RenderStage::Navigation => Self::Navigation,
            RenderStage::InitialSettle => Self::InitialSettle,
            RenderStage::DeferredHydration => Self::DeferredHydration,
            RenderStage::Scroll => Self::Scroll,
            RenderStage::ResourcePreload => Self::ResourcePreload,
            RenderStage::FinalReadiness => Self::FinalReadiness,
            RenderStage::PreCaptureHooks => Self::PreCaptureHooks,
            RenderStage::Fingerprint => Self::Fingerprint,
            RenderStage::Serialization => Self::Serialization,
            RenderStage::NetworkDrain => Self::NetworkDrain,
            RenderStage::TargetTeardown => Self::TargetTeardown,
        }
    }

    const fn to_rust(self) -> RenderStage {
        match self {
            Self::BrowserAcquisition => RenderStage::BrowserAcquisition,
            Self::TargetCreation => RenderStage::TargetCreation,
            Self::TabStartupQueue => RenderStage::TabStartupQueue,
            Self::TargetCreate => RenderStage::TargetCreate,
            Self::TabWebSocketConnect => RenderStage::TabWebSocketConnect,
            Self::TargetAttach => RenderStage::TargetAttach,
            Self::TargetPreparation => RenderStage::TargetPreparation,
            Self::Instrumentation => RenderStage::Instrumentation,
            Self::Navigation => RenderStage::Navigation,
            Self::InitialSettle => RenderStage::InitialSettle,
            Self::DeferredHydration => RenderStage::DeferredHydration,
            Self::Scroll => RenderStage::Scroll,
            Self::ResourcePreload => RenderStage::ResourcePreload,
            Self::FinalReadiness => RenderStage::FinalReadiness,
            Self::PreCaptureHooks => RenderStage::PreCaptureHooks,
            Self::Fingerprint => RenderStage::Fingerprint,
            Self::Serialization => RenderStage::Serialization,
            Self::NetworkDrain => RenderStage::NetworkDrain,
            Self::TargetTeardown => RenderStage::TargetTeardown,
        }
    }
}

#[pymethods]
impl PyRenderStage {
    /// Stable evidence string, identical to the Rust `RenderStage::as_str()`.
    fn as_str(&self) -> &'static str {
        self.to_rust().as_str()
    }
}

/// Terminal reason recorded by the bounded logical-readiness decision.
#[pyclass(name = "ReadinessReason", module = "shadowdriver", eq, from_py_object)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PyReadinessReason {
    #[pyo3(name = "STABLE")]
    Stable,
    #[pyo3(name = "DEADLINE")]
    Deadline,
    #[pyo3(name = "NAVIGATION_ERROR")]
    NavigationError,
    #[pyo3(name = "NETWORK")]
    Network,
    #[pyo3(name = "XHR")]
    Xhr,
    #[pyo3(name = "IMAGES")]
    Images,
    #[pyo3(name = "VIDEOS")]
    Videos,
    #[pyo3(name = "FONTS")]
    Fonts,
    #[pyo3(name = "CUSTOM_ELEMENTS")]
    CustomElements,
    #[pyo3(name = "ANIMATION_FRAMES")]
    AnimationFrames,
    #[pyo3(name = "INTERVALS")]
    Intervals,
    #[pyo3(name = "DOM_MUTATIONS")]
    DomMutations,
    #[pyo3(name = "UNKNOWN")]
    Unknown,
}

impl PyReadinessReason {
    const fn from_rust(reason: ReadinessReason) -> Self {
        match reason {
            ReadinessReason::Stable => Self::Stable,
            ReadinessReason::Deadline => Self::Deadline,
            ReadinessReason::NavigationError => Self::NavigationError,
            ReadinessReason::Network => Self::Network,
            ReadinessReason::Xhr => Self::Xhr,
            ReadinessReason::Images => Self::Images,
            ReadinessReason::Videos => Self::Videos,
            ReadinessReason::Fonts => Self::Fonts,
            ReadinessReason::CustomElements => Self::CustomElements,
            ReadinessReason::AnimationFrames => Self::AnimationFrames,
            ReadinessReason::Intervals => Self::Intervals,
            ReadinessReason::DomMutations => Self::DomMutations,
            ReadinessReason::Unknown => Self::Unknown,
        }
    }

    const fn to_rust(self) -> ReadinessReason {
        match self {
            Self::Stable => ReadinessReason::Stable,
            Self::Deadline => ReadinessReason::Deadline,
            Self::NavigationError => ReadinessReason::NavigationError,
            Self::Network => ReadinessReason::Network,
            Self::Xhr => ReadinessReason::Xhr,
            Self::Images => ReadinessReason::Images,
            Self::Videos => ReadinessReason::Videos,
            Self::Fonts => ReadinessReason::Fonts,
            Self::CustomElements => ReadinessReason::CustomElements,
            Self::AnimationFrames => ReadinessReason::AnimationFrames,
            Self::Intervals => ReadinessReason::Intervals,
            Self::DomMutations => ReadinessReason::DomMutations,
            Self::Unknown => ReadinessReason::Unknown,
        }
    }
}

#[pymethods]
impl PyReadinessReason {
    /// Stable evidence string, identical to the Rust `ReadinessReason::as_str()`.
    fn as_str(&self) -> &'static str {
        self.to_rust().as_str()
    }

    /// Inverse of `as_str()`; unknown strings map to `UNKNOWN`.
    #[staticmethod]
    fn parse(value: &str) -> Self {
        Self::from_rust(ReadinessReason::parse(value))
    }
}

/// One application-supplied script and the phase it runs in.
#[pyclass(
    name = "ScriptHook",
    module = "shadowdriver",
    get_all,
    set_all,
    from_py_object
)]
#[derive(Debug, Clone)]
pub struct PyScriptHook {
    pub id: String,
    pub phase: PyHookPhase,
    pub source: String,
    pub failure_policy: PyHookFailurePolicy,
}

#[pymethods]
impl PyScriptHook {
    #[new]
    fn new(
        id: String,
        phase: PyHookPhase,
        source: String,
        failure_policy: PyHookFailurePolicy,
    ) -> Self {
        Self {
            id,
            phase,
            source,
            failure_policy,
        }
    }
}

impl PyScriptHook {
    fn from_rust(hook: ScriptHook) -> Self {
        let ScriptHook {
            id,
            phase,
            source,
            failure_policy,
        } = hook;
        Self {
            id,
            phase: PyHookPhase::from_rust(phase),
            source,
            failure_policy: PyHookFailurePolicy::from_rust(failure_policy),
        }
    }

    fn to_rust(&self) -> ScriptHook {
        ScriptHook {
            id: self.id.clone(),
            phase: self.phase.to_rust(),
            source: self.source.clone(),
            failure_policy: self.failure_policy.to_rust(),
        }
    }
}

/// Generic HTTP(S) request control for one render.
#[pyclass(
    name = "NetworkAccessPolicy",
    module = "shadowdriver",
    get_all,
    set_all,
    from_py_object
)]
#[derive(Debug, Clone, Default)]
pub struct PyNetworkAccessPolicy {
    pub block_unmatched_http: bool,
    pub allowed_http_origins: Vec<String>,
    pub blocked_http_url_prefixes: Vec<String>,
}

#[pymethods]
impl PyNetworkAccessPolicy {
    #[new]
    fn new(
        block_unmatched_http: bool,
        allowed_http_origins: Vec<String>,
        blocked_http_url_prefixes: Vec<String>,
    ) -> Self {
        Self {
            block_unmatched_http,
            allowed_http_origins,
            blocked_http_url_prefixes,
        }
    }
}

impl PyNetworkAccessPolicy {
    fn from_rust(policy: NetworkAccessPolicy) -> Self {
        let NetworkAccessPolicy {
            block_unmatched_http,
            allowed_http_origins,
            blocked_http_url_prefixes,
        } = policy;
        Self {
            block_unmatched_http,
            allowed_http_origins,
            blocked_http_url_prefixes,
        }
    }

    fn to_rust(&self) -> NetworkAccessPolicy {
        NetworkAccessPolicy {
            block_unmatched_http: self.block_unmatched_http,
            allowed_http_origins: self.allowed_http_origins.clone(),
            blocked_http_url_prefixes: self.blocked_http_url_prefixes.clone(),
        }
    }
}

/// Per-page capture behavior for one render.
///
/// Duration fields (`settle`, `render_timeout`) are seconds. `network_access`
/// is a live nested object; list fields are read as copies, so replace them by
/// assignment rather than mutating the returned list.
#[pyclass(name = "RenderPolicy", module = "shadowdriver", get_all, set_all)]
#[derive(Debug)]
pub struct PyRenderPolicy {
    pub settle: f64,
    pub render_timeout: f64,
    pub scroll: bool,
    pub load_deferred_before_frames: bool,
    pub collect_assets: bool,
    pub ignored_target_url_prefixes: Vec<String>,
    pub network_access: Py<PyNetworkAccessPolicy>,
    pub visual_stability: PyVisualStabilityMode,
    pub visual_stability_tolerance_bytes: u64,
    pub hooks: Vec<Py<PyScriptHook>>,
}

#[pymethods]
impl PyRenderPolicy {
    #[new]
    #[allow(clippy::too_many_arguments)]
    fn new(
        settle: f64,
        render_timeout: f64,
        scroll: bool,
        load_deferred_before_frames: bool,
        collect_assets: bool,
        ignored_target_url_prefixes: Vec<String>,
        network_access: Py<PyNetworkAccessPolicy>,
        visual_stability: PyVisualStabilityMode,
        visual_stability_tolerance_bytes: u64,
        hooks: Vec<Py<PyScriptHook>>,
    ) -> Self {
        Self {
            settle,
            render_timeout,
            scroll,
            load_deferred_before_frames,
            collect_assets,
            ignored_target_url_prefixes,
            network_access,
            visual_stability,
            visual_stability_tolerance_bytes,
            hooks,
        }
    }

    /// Semantic identity of this exact policy, computed by the Rust
    /// `RenderPolicy::stable_hash()` so the value is byte-identical to the
    /// hash recorded in render diagnostics.
    fn stable_hash(&self, py: Python<'_>) -> PyResult<String> {
        Ok(self.to_rust(py)?.stable_hash())
    }
}

impl PyRenderPolicy {
    fn from_rust(py: Python<'_>, policy: RenderPolicy) -> PyResult<Self> {
        let RenderPolicy {
            settle,
            render_timeout,
            scroll,
            load_deferred_before_frames,
            collect_assets,
            ignored_target_url_prefixes,
            network_access,
            visual_stability,
            visual_stability_tolerance_bytes,
            hooks,
        } = policy;
        Ok(Self {
            settle: settle.as_secs_f64(),
            render_timeout: render_timeout.as_secs_f64(),
            scroll,
            load_deferred_before_frames,
            collect_assets,
            ignored_target_url_prefixes,
            network_access: Py::new(py, PyNetworkAccessPolicy::from_rust(network_access))?,
            visual_stability: PyVisualStabilityMode::from_rust(visual_stability),
            visual_stability_tolerance_bytes,
            hooks: hooks
                .into_iter()
                .map(|hook| Py::new(py, PyScriptHook::from_rust(hook)))
                .collect::<PyResult<Vec<_>>>()?,
        })
    }

    fn to_rust(&self, py: Python<'_>) -> PyResult<RenderPolicy> {
        Ok(RenderPolicy {
            settle: duration_secs(self.settle, "settle")?,
            render_timeout: duration_secs(self.render_timeout, "render_timeout")?,
            scroll: self.scroll,
            load_deferred_before_frames: self.load_deferred_before_frames,
            collect_assets: self.collect_assets,
            ignored_target_url_prefixes: self.ignored_target_url_prefixes.clone(),
            network_access: self.network_access.bind(py).borrow().to_rust(),
            visual_stability: self.visual_stability.to_rust(),
            visual_stability_tolerance_bytes: self.visual_stability_tolerance_bytes,
            hooks: self
                .hooks
                .iter()
                .map(|hook| hook.bind(py).borrow().to_rust())
                .collect(),
        })
    }
}

/// Pool-wide capture behavior shared by every render.
///
/// Duration fields (`settle`, `render_timeout`, `tab_jitter`) are seconds.
#[pyclass(
    name = "BrowserCommonOptions",
    module = "shadowdriver",
    get_all,
    set_all,
    from_py_object
)]
#[derive(Debug, Clone)]
pub struct PyBrowserCommonOptions {
    pub instrumentation: PyBrowserInstrumentation,
    pub identity_mode: PyBrowserIdentityMode,
    pub native_compatibility: PyNativeCompatibilityMode,
    pub headless: bool,
    pub workers: usize,
    pub settle: f64,
    pub render_timeout: f64,
    pub scroll: bool,
    pub locale: String,
    pub timezone_id: String,
    pub load_deferred_before_frames: bool,
    pub document_start_hooks: Vec<String>,
    pub pre_capture_hooks: Vec<String>,
    pub http_only: bool,
    pub collect_assets: bool,
    pub body_concurrency_per_tab: usize,
    pub ignored_target_url_prefixes: Vec<String>,
    pub tab_jitter: f64,
    pub visual_stability: PyVisualStabilityMode,
    pub visual_stability_tolerance_bytes: u64,
}

#[pymethods]
impl PyBrowserCommonOptions {
    #[new]
    #[pyo3(signature = (headless, workers, settle, render_timeout, scroll, locale, timezone_id, load_deferred_before_frames, document_start_hooks, pre_capture_hooks, http_only, collect_assets, body_concurrency_per_tab, ignored_target_url_prefixes, tab_jitter, visual_stability, visual_stability_tolerance_bytes, identity_mode=None, native_compatibility=None, instrumentation=None))]
    #[allow(clippy::too_many_arguments)]
    fn new(
        headless: bool,
        workers: usize,
        settle: f64,
        render_timeout: f64,
        scroll: bool,
        locale: String,
        timezone_id: String,
        load_deferred_before_frames: bool,
        document_start_hooks: Vec<String>,
        pre_capture_hooks: Vec<String>,
        http_only: bool,
        collect_assets: bool,
        body_concurrency_per_tab: usize,
        ignored_target_url_prefixes: Vec<String>,
        tab_jitter: f64,
        visual_stability: PyVisualStabilityMode,
        visual_stability_tolerance_bytes: u64,
        identity_mode: Option<PyBrowserIdentityMode>,
        native_compatibility: Option<PyNativeCompatibilityMode>,
        instrumentation: Option<PyBrowserInstrumentation>,
    ) -> Self {
        Self {
            instrumentation: instrumentation
                .unwrap_or(PyBrowserInstrumentation::InstrumentedCapture),
            native_compatibility: native_compatibility
                .unwrap_or(PyNativeCompatibilityMode::Disabled),
            identity_mode: identity_mode.unwrap_or(PyBrowserIdentityMode::Emulated),
            headless,
            workers,
            settle,
            render_timeout,
            scroll,
            locale,
            timezone_id,
            load_deferred_before_frames,
            document_start_hooks,
            pre_capture_hooks,
            http_only,
            collect_assets,
            body_concurrency_per_tab,
            ignored_target_url_prefixes,
            tab_jitter,
            visual_stability,
            visual_stability_tolerance_bytes,
        }
    }
}

impl PyBrowserCommonOptions {
    fn to_rust(&self) -> PyResult<BrowserCommonOptions> {
        Ok(BrowserCommonOptions {
            instrumentation: self.instrumentation.to_rust(),
            native_compatibility: self.native_compatibility.to_rust(),
            identity_mode: self.identity_mode.to_rust(),
            headless: self.headless,
            workers: self.workers,
            settle: duration_secs(self.settle, "settle")?,
            render_timeout: duration_secs(self.render_timeout, "render_timeout")?,
            scroll: self.scroll,
            locale: self.locale.clone(),
            timezone_id: self.timezone_id.clone(),
            load_deferred_before_frames: self.load_deferred_before_frames,
            document_start_hooks: self.document_start_hooks.clone(),
            pre_capture_hooks: self.pre_capture_hooks.clone(),
            http_only: self.http_only,
            collect_assets: self.collect_assets,
            body_concurrency_per_tab: self.body_concurrency_per_tab,
            ignored_target_url_prefixes: self.ignored_target_url_prefixes.clone(),
            tab_jitter: duration_secs(self.tab_jitter, "tab_jitter")?,
            visual_stability: self.visual_stability.to_rust(),
            visual_stability_tolerance_bytes: self.visual_stability_tolerance_bytes,
        })
    }
}

/// Resolved launch environment used by an externally managed browser.
///
/// Returned by `chromium_startup_environment(...)` and accepted by
/// `ChromiumBackendOptions.startup_environment`, so one resolved environment
/// flows from discovery to pool configuration.
#[pyclass(
    name = "ChromiumStartupEnvironment",
    module = "shadowdriver",
    get_all,
    set_all,
    from_py_object
)]
#[derive(Debug, Clone)]
pub struct PyChromiumStartupEnvironment {
    pub binary: PathBuf,
    pub profile_dir: PathBuf,
    pub port: u16,
    pub headless: bool,
    pub http_only: bool,
    pub identity_mode: PyBrowserIdentityMode,
    pub native_compatibility: PyNativeCompatibilityMode,
    pub extensions: Vec<PathBuf>,
    pub args: Vec<String>,
}

#[pymethods]
impl PyChromiumStartupEnvironment {
    #[new]
    #[pyo3(signature = (binary, profile_dir, port, headless, http_only, extensions, args, identity_mode=None, native_compatibility=None))]
    fn new(
        binary: PathBuf,
        profile_dir: PathBuf,
        port: u16,
        headless: bool,
        http_only: bool,
        extensions: Vec<PathBuf>,
        args: Vec<String>,
        identity_mode: Option<PyBrowserIdentityMode>,
        native_compatibility: Option<PyNativeCompatibilityMode>,
    ) -> Self {
        Self {
            binary,
            profile_dir,
            port,
            headless,
            http_only,
            native_compatibility: native_compatibility
                .unwrap_or(PyNativeCompatibilityMode::Disabled),
            identity_mode: identity_mode.unwrap_or(PyBrowserIdentityMode::Emulated),
            extensions,
            args,
        }
    }

    /// DevTools control URL derived from `port`. This is the value the pool
    /// attaches to when the browser was launched from this environment.
    #[getter]
    fn control_url(&self) -> String {
        self.to_rust().control_url()
    }
}

impl PyChromiumStartupEnvironment {
    pub(crate) fn from_rust(environment: ChromiumStartupEnvironment) -> Self {
        let ChromiumStartupEnvironment {
            binary,
            profile_dir,
            port,
            headless,
            http_only,
            identity_mode,
            native_compatibility,
            extensions,
            args,
        } = environment;
        Self {
            binary,
            profile_dir,
            port,
            headless,
            http_only,
            identity_mode: PyBrowserIdentityMode::from_rust(identity_mode),
            native_compatibility: PyNativeCompatibilityMode::from_rust(native_compatibility),
            extensions,
            args,
        }
    }

    fn to_rust(&self) -> ChromiumStartupEnvironment {
        ChromiumStartupEnvironment {
            native_compatibility: self.native_compatibility.to_rust(),
            binary: self.binary.clone(),
            profile_dir: self.profile_dir.clone(),
            port: self.port,
            headless: self.headless,
            http_only: self.http_only,
            identity_mode: self.identity_mode.to_rust(),
            extensions: self.extensions.clone(),
            args: self.args.clone(),
        }
    }
}

/// Chromium process identity and launch options for a pool.
#[pyclass(
    name = "ChromiumBackendOptions",
    module = "shadowdriver",
    get_all,
    set_all
)]
#[derive(Debug)]
pub struct PyChromiumBackendOptions {
    pub backend: Option<String>,
    pub binary: PathBuf,
    pub profile_dir: PathBuf,
    pub control_url: Option<String>,
    pub fresh_browser: bool,
    pub extensions: Vec<PathBuf>,
    pub stealth: bool,
    pub debug_trace_dir: Option<PathBuf>,
    pub user_agent: String,
    pub startup_environment: Option<Py<PyChromiumStartupEnvironment>>,
}

#[pymethods]
impl PyChromiumBackendOptions {
    #[new]
    #[pyo3(signature = (binary, profile_dir, control_url, fresh_browser, extensions, stealth, debug_trace_dir, user_agent, startup_environment, backend=None))]
    #[allow(clippy::too_many_arguments)]
    fn new(
        binary: PathBuf,
        profile_dir: PathBuf,
        control_url: Option<String>,
        fresh_browser: bool,
        extensions: Vec<PathBuf>,
        stealth: bool,
        debug_trace_dir: Option<PathBuf>,
        user_agent: String,
        startup_environment: Option<Py<PyChromiumStartupEnvironment>>,
        backend: Option<String>,
    ) -> PyResult<Self> {
        parse_backend(backend.as_deref())?;
        Ok(Self {
            backend,
            binary,
            profile_dir,
            control_url,
            fresh_browser,
            extensions,
            stealth,
            debug_trace_dir,
            user_agent,
            startup_environment,
        })
    }
}

impl PyChromiumBackendOptions {
    fn to_rust(&self, py: Python<'_>) -> PyResult<ChromiumBackendOptions> {
        Ok(ChromiumBackendOptions {
            backend: parse_backend(self.backend.as_deref())?,
            binary: self.binary.clone(),
            profile_dir: self.profile_dir.clone(),
            control_url: self.control_url.clone(),
            fresh_browser: self.fresh_browser,
            extensions: self.extensions.clone(),
            stealth: self.stealth,
            debug_trace_dir: self.debug_trace_dir.clone(),
            user_agent: self.user_agent.clone(),
            startup_environment: self
                .startup_environment
                .as_ref()
                .map(|environment| environment.bind(py).borrow().to_rust()),
        })
    }
}

/// Complete pool construction input.
#[pyclass(name = "BrowserOptions", module = "shadowdriver", get_all, set_all)]
#[derive(Debug)]
pub struct PyBrowserOptions {
    pub common: Py<PyBrowserCommonOptions>,
    pub backend: Py<PyChromiumBackendOptions>,
}

#[pymethods]
impl PyBrowserOptions {
    #[new]
    fn new(common: Py<PyBrowserCommonOptions>, backend: Py<PyChromiumBackendOptions>) -> Self {
        Self { common, backend }
    }
}

impl PyBrowserOptions {
    fn to_rust(&self, py: Python<'_>) -> PyResult<BrowserOptions> {
        Ok(BrowserOptions {
            common: self.common.bind(py).borrow().to_rust()?,
            backend: self.backend.bind(py).borrow().to_rust(py)?,
        })
    }
}

/// One URL together with the policy it is captured under.
#[pyclass(name = "RenderRequest", module = "shadowdriver", get_all, set_all)]
#[derive(Debug)]
pub struct PyRenderRequest {
    pub url: String,
    pub policy: Py<PyRenderPolicy>,
}

#[pymethods]
impl PyRenderRequest {
    #[new]
    fn new(url: String, policy: Py<PyRenderPolicy>) -> Self {
        Self { url, policy }
    }
}

/// One response header observed on a collected response.
#[pyclass(name = "ResponseHeader", module = "shadowdriver", frozen, get_all)]
#[derive(Debug, Clone)]
pub struct PyResponseHeader {
    pub name: String,
    pub value: String,
}

impl PyResponseHeader {
    fn from_rust(header: ResponseHeader) -> Self {
        let ResponseHeader { name, value } = header;
        Self { name, value }
    }
}

/// Status and headers of a browser response.
#[pyclass(name = "ResponseMetadata", module = "shadowdriver", frozen)]
#[derive(Debug)]
pub struct PyResponseMetadata {
    inner: ResponseMetadata,
    #[pyo3(get)]
    pub status: u16,
    #[pyo3(get)]
    pub headers: Vec<Py<PyResponseHeader>>,
}

#[pymethods]
impl PyResponseMetadata {
    /// First header matching `name`, case-insensitively, or `None`.
    fn header(&self, name: &str) -> Option<String> {
        self.inner.header(name).map(str::to_owned)
    }
}

impl PyResponseMetadata {
    fn from_rust(py: Python<'_>, metadata: ResponseMetadata) -> PyResult<Self> {
        let ResponseMetadata { status, headers } = &metadata;
        let status = *status;
        let headers = headers
            .iter()
            .cloned()
            .map(|header| Py::new(py, PyResponseHeader::from_rust(header)))
            .collect::<PyResult<Vec<_>>>()?;
        Ok(Self {
            inner: metadata,
            status,
            headers,
        })
    }
}

/// A response body captured during the render.
///
/// `body` is always `bytes`; asset bodies are never routed through JSON.
#[pyclass(name = "CollectedResponse", module = "shadowdriver", frozen)]
#[derive(Debug)]
pub struct PyCollectedResponse {
    pub url: String,
    pub body: Vec<u8>,
    pub content_type: String,
    pub source: String,
    pub metadata: Py<PyResponseMetadata>,
}

#[pymethods]
impl PyCollectedResponse {
    #[getter]
    fn url(&self) -> &str {
        &self.url
    }

    #[getter]
    fn body(&self, py: Python<'_>) -> Py<PyBytes> {
        PyBytes::new(py, &self.body).unbind()
    }

    #[getter]
    fn content_type(&self) -> &str {
        &self.content_type
    }

    #[getter]
    fn source(&self) -> &str {
        &self.source
    }

    #[getter]
    fn metadata(&self, py: Python<'_>) -> Py<PyResponseMetadata> {
        self.metadata.clone_ref(py)
    }
}

impl PyCollectedResponse {
    fn from_rust(py: Python<'_>, response: CollectedResponse) -> PyResult<Self> {
        let CollectedResponse {
            url,
            body,
            content_type,
            source,
            metadata,
        } = response;
        Ok(Self {
            url,
            body,
            content_type,
            source: source.to_owned(),
            metadata: Py::new(py, PyResponseMetadata::from_rust(py, metadata)?)?,
        })
    }
}

/// Wall-clock cost of one render stage.
#[pyclass(name = "StageTiming", module = "shadowdriver", frozen, get_all)]
#[derive(Debug, Clone)]
pub struct PyStageTiming {
    pub stage: PyRenderStage,
    pub elapsed_ms: u64,
}

impl PyStageTiming {
    fn from_rust(timing: StageTiming) -> Self {
        let StageTiming { stage, elapsed_ms } = timing;
        Self {
            stage: PyRenderStage::from_rust(stage),
            elapsed_ms,
        }
    }
}

/// Outcome of one script hook.
#[pyclass(name = "HookResult", module = "shadowdriver", frozen, get_all)]
#[derive(Debug, Clone)]
pub struct PyHookResult {
    pub id: String,
    pub phase: PyHookPhase,
    pub source_hash: String,
    pub elapsed_ms: u64,
    pub outcome: String,
    pub result: String,
    pub result_truncated: bool,
    pub error: String,
}

impl PyHookResult {
    fn from_rust(result: HookResult) -> Self {
        let HookResult {
            id,
            phase,
            source_hash,
            elapsed_ms,
            outcome,
            result,
            result_truncated,
            error,
        } = result;
        Self {
            id,
            phase: PyHookPhase::from_rust(phase),
            source_hash,
            elapsed_ms,
            outcome,
            result,
            result_truncated,
            error,
        }
    }
}

/// Bounded network-layer evidence for one render.
#[pyclass(name = "NetworkObservation", module = "shadowdriver", frozen, get_all)]
#[derive(Debug, Clone)]
pub struct PyNetworkObservation {
    pub url: String,
    pub resource_type: String,
    pub status: Option<u16>,
    pub failed: bool,
    pub failure_reason: String,
    pub from_cache: bool,
    pub body_collected: bool,
}

impl PyNetworkObservation {
    fn from_rust(observation: NetworkObservation) -> Self {
        let NetworkObservation {
            url,
            resource_type,
            status,
            failed,
            failure_reason,
            from_cache,
            body_collected,
        } = observation;
        Self {
            url,
            resource_type,
            status,
            failed,
            failure_reason,
            from_cache,
            body_collected,
        }
    }
}

/// Why a response body the render tried to collect was not returned.
#[pyclass(name = "BodyOmissionReason", module = "shadowdriver", eq, from_py_object)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PyBodyOmissionReason {
    #[pyo3(name = "READ_FAILED")]
    ReadFailed,
    #[pyo3(name = "INVALID_PAYLOAD")]
    InvalidPayload,
    #[pyo3(name = "BACKLOG_SATURATED")]
    BacklogSaturated,
}

impl PyBodyOmissionReason {
    const fn from_rust(reason: BodyOmissionReason) -> Self {
        match reason {
            BodyOmissionReason::ReadFailed => Self::ReadFailed,
            BodyOmissionReason::InvalidPayload => Self::InvalidPayload,
            BodyOmissionReason::BacklogSaturated => Self::BacklogSaturated,
        }
    }

    const fn to_rust(self) -> BodyOmissionReason {
        match self {
            Self::ReadFailed => BodyOmissionReason::ReadFailed,
            Self::InvalidPayload => BodyOmissionReason::InvalidPayload,
            Self::BacklogSaturated => BodyOmissionReason::BacklogSaturated,
        }
    }
}

#[pymethods]
impl PyBodyOmissionReason {
    /// Stable evidence string, identical to the Rust
    /// `BodyOmissionReason::as_str()`.
    fn as_str(&self) -> &'static str {
        self.to_rust().as_str()
    }
}

/// One response body the render tried to collect and did not return.
#[pyclass(name = "BodyOmission", module = "shadowdriver", frozen, get_all)]
#[derive(Debug, Clone)]
pub struct PyBodyOmission {
    pub url: String,
    pub resource_type: String,
    pub reason: PyBodyOmissionReason,
    pub detail: String,
}

impl PyBodyOmission {
    fn from_rust(omission: BodyOmission) -> Self {
        let BodyOmission {
            url,
            resource_type,
            reason,
            detail,
        } = omission;
        Self {
            url,
            resource_type,
            reason: PyBodyOmissionReason::from_rust(reason),
            detail,
        }
    }
}

/// Compact, non-reversible page shape used for replay comparisons.
#[pyclass(name = "PageFingerprint", module = "shadowdriver", frozen, get_all)]
#[derive(Debug, Clone)]
pub struct PyPageFingerprint {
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

impl PyPageFingerprint {
    fn from_rust(fingerprint: PageFingerprint) -> Self {
        let PageFingerprint {
            visible_text_sha256,
            visible_text_simhash,
            visible_text_bytes,
            visible_text_words,
            element_count,
            link_count,
            image_count,
            loaded_image_count,
            stylesheet_count,
            control_count,
            document_width,
            document_height,
            viewport_width,
            viewport_height,
            text_truncated,
        } = fingerprint;
        Self {
            visible_text_sha256,
            visible_text_simhash,
            visible_text_bytes,
            visible_text_words,
            element_count,
            link_count,
            image_count,
            loaded_image_count,
            stylesheet_count,
            control_count,
            document_width,
            document_height,
            viewport_width,
            viewport_height,
            text_truncated,
        }
    }
}

/// One request still in flight at the final readiness decision.
#[pyclass(
    name = "ActiveNetworkSnapshot",
    module = "shadowdriver",
    frozen,
    get_all
)]
#[derive(Debug, Clone)]
pub struct PyActiveNetworkSnapshot {
    pub session_id: String,
    pub target_type: String,
    pub frame_id: String,
    pub resource_type: String,
    pub url: String,
}

impl PyActiveNetworkSnapshot {
    fn from_rust(snapshot: ActiveNetworkSnapshot) -> Self {
        let ActiveNetworkSnapshot {
            session_id,
            target_type,
            frame_id,
            resource_type,
            url,
        } = snapshot;
        Self {
            session_id,
            target_type,
            frame_id,
            resource_type,
            url,
        }
    }
}

/// Geometry of one element identified as hidden content.
#[pyclass(name = "HiddenContentBounds", module = "shadowdriver", frozen, get_all)]
#[derive(Debug, Clone)]
pub struct PyHiddenContentBounds {
    pub selector: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl PyHiddenContentBounds {
    fn from_rust(bounds: HiddenContentBounds) -> Self {
        let HiddenContentBounds {
            selector,
            x,
            y,
            width,
            height,
        } = bounds;
        Self {
            selector,
            x,
            y,
            width,
            height,
        }
    }
}

/// One stylesheet observed by the readiness instrumentation.
#[pyclass(name = "StylesheetSnapshot", module = "shadowdriver", frozen, get_all)]
#[derive(Debug, Clone)]
pub struct PyStylesheetSnapshot {
    pub url: String,
    pub media: String,
    pub disabled: bool,
    pub readable: bool,
    pub rule_count: u64,
    pub order: u64,
}

impl PyStylesheetSnapshot {
    fn from_rust(snapshot: StylesheetSnapshot) -> Self {
        let StylesheetSnapshot {
            url,
            media,
            disabled,
            readable,
            rule_count,
            order,
        } = snapshot;
        Self {
            url,
            media,
            disabled,
            readable,
            rule_count,
            order,
        }
    }
}

/// Complete bounded readiness evidence for one render.
#[pyclass(name = "ReadinessSnapshot", module = "shadowdriver", frozen, get_all)]
#[derive(Debug)]
pub struct PyReadinessSnapshot {
    pub termination: String,
    pub termination_reason: PyReadinessReason,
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
    pub active_network: Vec<Py<PyActiveNetworkSnapshot>>,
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
    pub stylesheet_details: Vec<Py<PyStylesheetSnapshot>>,
    pub unreadable_stylesheets: u64,
    pub hidden_content: u64,
    pub hidden_content_samples: Vec<String>,
    pub hidden_content_bounds: Vec<Py<PyHiddenContentBounds>>,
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

impl PyReadinessSnapshot {
    fn from_rust(py: Python<'_>, snapshot: ReadinessSnapshot) -> PyResult<Self> {
        let ReadinessSnapshot {
            termination,
            termination_reason,
            dom_mutations,
            last_mutation_ms,
            pending_timers,
            pending_intervals,
            pending_idle_callbacks,
            pending_animation_frames,
            pending_network,
            pending_images,
            pending_videos,
            pending_xhr,
            pending_web_sockets,
            pending_event_sources,
            pending_custom_elements,
            pending_fonts,
            pending_microtasks,
            cdp_active_requests,
            cdp_open_streams,
            cdp_seen_requests,
            cdp_request_types,
            lazy_strategies,
            outstanding_lazy_observers,
            active_network,
            policy_changes,
            content_elements,
            control_elements,
            overlay_elements,
            loading_elements,
            decorative_elements,
            network_completed_requests,
            network_failed_requests,
            network_canceled_requests,
            network_redirects,
            navigation_count,
            target_count,
            frame_target_count,
            worker_target_count,
            service_worker_target_count,
            extension_target_count,
            detached_target_count,
            stylesheet_count,
            stylesheet_order,
            stylesheet_details,
            unreadable_stylesheets,
            hidden_content,
            hidden_content_samples,
            hidden_content_bounds,
            component_finalizations,
            activity_quiet_polls,
            activity_deadline_ms,
            stable_frames,
            layout_shifts,
            visual_capture_count,
            visual_stable,
            visual_width,
            visual_height,
            visual_hashes,
            visual_layout_stable,
            visual_layout_width,
            visual_layout_height,
        } = snapshot;
        Ok(Self {
            termination,
            termination_reason: PyReadinessReason::from_rust(termination_reason),
            dom_mutations,
            last_mutation_ms,
            pending_timers,
            pending_intervals,
            pending_idle_callbacks,
            pending_animation_frames,
            pending_network,
            pending_images,
            pending_videos,
            pending_xhr,
            pending_web_sockets,
            pending_event_sources,
            pending_custom_elements,
            pending_fonts,
            pending_microtasks,
            cdp_active_requests,
            cdp_open_streams,
            cdp_seen_requests,
            cdp_request_types,
            lazy_strategies,
            outstanding_lazy_observers,
            active_network: active_network
                .into_iter()
                .map(|snapshot| Py::new(py, PyActiveNetworkSnapshot::from_rust(snapshot)))
                .collect::<PyResult<Vec<_>>>()?,
            policy_changes,
            content_elements,
            control_elements,
            overlay_elements,
            loading_elements,
            decorative_elements,
            network_completed_requests,
            network_failed_requests,
            network_canceled_requests,
            network_redirects,
            navigation_count,
            target_count,
            frame_target_count,
            worker_target_count,
            service_worker_target_count,
            extension_target_count,
            detached_target_count,
            stylesheet_count,
            stylesheet_order,
            stylesheet_details: stylesheet_details
                .into_iter()
                .map(|snapshot| Py::new(py, PyStylesheetSnapshot::from_rust(snapshot)))
                .collect::<PyResult<Vec<_>>>()?,
            unreadable_stylesheets,
            hidden_content,
            hidden_content_samples,
            hidden_content_bounds: hidden_content_bounds
                .into_iter()
                .map(|bounds| Py::new(py, PyHiddenContentBounds::from_rust(bounds)))
                .collect::<PyResult<Vec<_>>>()?,
            component_finalizations,
            activity_quiet_polls,
            activity_deadline_ms,
            stable_frames,
            layout_shifts,
            visual_capture_count,
            visual_stable,
            visual_width,
            visual_height,
            visual_hashes,
            visual_layout_stable,
            visual_layout_width,
            visual_layout_height,
        })
    }
}

/// Evidence recorded while capturing one page.
#[pyclass(name = "RenderDiagnostics", module = "shadowdriver", frozen, get_all)]
#[derive(Debug)]
pub struct PyRenderDiagnostics {
    pub render_policy_hash: String,
    pub stage_timings: Vec<Py<PyStageTiming>>,
    pub hook_results: Vec<Py<PyHookResult>>,
    pub network_observations: Vec<Py<PyNetworkObservation>>,
    pub network_observations_truncated: bool,
    pub total_network_observation_count: u64,
    pub body_omissions: Vec<Py<PyBodyOmission>>,
    pub body_omissions_truncated: bool,
    pub total_body_omission_count: u64,
    pub fingerprint: Option<Py<PyPageFingerprint>>,
}

impl PyRenderDiagnostics {
    fn from_rust(py: Python<'_>, diagnostics: RenderDiagnostics) -> PyResult<Self> {
        let RenderDiagnostics {
            render_policy_hash,
            stage_timings,
            hook_results,
            network_observations,
            network_observations_truncated,
            total_network_observation_count,
            body_omissions,
            body_omissions_truncated,
            total_body_omission_count,
            fingerprint,
        } = diagnostics;
        Ok(Self {
            render_policy_hash,
            stage_timings: stage_timings
                .into_iter()
                .map(|timing| Py::new(py, PyStageTiming::from_rust(timing)))
                .collect::<PyResult<Vec<_>>>()?,
            hook_results: hook_results
                .into_iter()
                .map(|result| Py::new(py, PyHookResult::from_rust(result)))
                .collect::<PyResult<Vec<_>>>()?,
            network_observations: network_observations
                .into_iter()
                .map(|observation| Py::new(py, PyNetworkObservation::from_rust(observation)))
                .collect::<PyResult<Vec<_>>>()?,
            network_observations_truncated,
            total_network_observation_count,
            body_omissions: body_omissions
                .into_iter()
                .map(|omission| Py::new(py, PyBodyOmission::from_rust(omission)))
                .collect::<PyResult<Vec<_>>>()?,
            body_omissions_truncated,
            total_body_omission_count,
            fingerprint: fingerprint
                .map(|fingerprint| Py::new(py, PyPageFingerprint::from_rust(fingerprint)))
                .transpose()?,
        })
    }
}

/// A completed page capture.
#[pyclass(name = "RenderResult", module = "shadowdriver", frozen, get_all)]
#[derive(Debug)]
pub struct PyRenderResult {
    pub browser_generation: u64,
    pub html: String,
    pub final_url: String,
    pub title: String,
    pub collected_responses: Vec<Py<PyCollectedResponse>>,
    pub document_metadata: Py<PyResponseMetadata>,
    pub canvas_data_uris: Vec<String>,
    pub readiness: Py<PyReadinessSnapshot>,
    pub diagnostics: Py<PyRenderDiagnostics>,
}

impl PyRenderResult {
    fn from_rust(py: Python<'_>, result: RenderResult) -> PyResult<Self> {
        let RenderResult {
            browser_generation,
            html,
            final_url,
            title,
            collected_responses,
            document_metadata,
            canvas_data_uris,
            readiness,
            diagnostics,
        } = result;
        Ok(Self {
            browser_generation,
            html,
            final_url,
            title,
            collected_responses: collected_responses
                .into_iter()
                .map(|response| Py::new(py, PyCollectedResponse::from_rust(py, response)?))
                .collect::<PyResult<Vec<_>>>()?,
            document_metadata: Py::new(py, PyResponseMetadata::from_rust(py, document_metadata)?)?,
            canvas_data_uris,
            readiness: Py::new(py, PyReadinessSnapshot::from_rust(py, readiness)?)?,
            diagnostics: Py::new(py, PyRenderDiagnostics::from_rust(py, diagnostics)?)?,
        })
    }
}

/// Resource use of one Chromium process.
#[pyclass(
    name = "ChromiumProcessStats",
    module = "shadowdriver",
    frozen,
    get_all
)]
#[derive(Debug, Clone)]
pub struct PyChromiumProcessStats {
    pub process_type: String,
    pub pid: u64,
    pub memory_bytes: Option<u64>,
    pub cpu_time_seconds: Option<f64>,
    pub rss_bytes: Option<u64>,
}

impl PyChromiumProcessStats {
    fn from_rust(stats: ChromiumProcessStats) -> Self {
        let ChromiumProcessStats {
            process_type,
            pid,
            memory_bytes,
            cpu_time_seconds,
            rss_bytes,
        } = stats;
        Self {
            process_type,
            pid,
            memory_bytes,
            cpu_time_seconds,
            rss_bytes,
        }
    }
}

/// Heap and DOM counters for one live tab.
#[pyclass(name = "ChromiumTabStats", module = "shadowdriver", frozen, get_all)]
#[derive(Debug, Clone)]
pub struct PyChromiumTabStats {
    pub target_id: String,
    pub url: String,
    pub heap_used_bytes: Option<u64>,
    pub heap_total_bytes: Option<u64>,
    pub documents: Option<u64>,
    pub nodes: Option<u64>,
    pub js_event_listeners: Option<u64>,
}

impl PyChromiumTabStats {
    fn from_rust(stats: ChromiumTabStats) -> Self {
        let ChromiumTabStats {
            target_id,
            url,
            heap_used_bytes,
            heap_total_bytes,
            documents,
            nodes,
            js_event_listeners,
        } = stats;
        Self {
            target_id,
            url,
            heap_used_bytes,
            heap_total_bytes,
            documents,
            nodes,
            js_event_listeners,
        }
    }
}

/// Aggregate target-startup timing and occupancy.
#[pyclass(
    name = "ChromiumTabStartupStats",
    module = "shadowdriver",
    frozen,
    get_all
)]
#[derive(Debug, Clone)]
pub struct PyChromiumTabStartupStats {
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

impl PyChromiumTabStartupStats {
    fn from_rust(stats: ChromiumTabStartupStats) -> Self {
        let ChromiumTabStartupStats {
            concurrency_limit,
            started,
            completed,
            failed,
            in_flight,
            in_flight_high_water,
            queue_wait_ns,
            queue_wait_max_ns,
            queue_wait_count,
            target_create_ns,
            target_create_max_ns,
            target_create_count,
            websocket_connect_ns,
            websocket_connect_max_ns,
            websocket_connect_count,
            target_attach_ns,
            target_attach_max_ns,
            target_attach_count,
            target_preparation_ns,
            target_preparation_max_ns,
            target_preparation_count,
        } = stats;
        Self {
            concurrency_limit,
            started,
            completed,
            failed,
            in_flight,
            in_flight_high_water,
            queue_wait_ns,
            queue_wait_max_ns,
            queue_wait_count,
            target_create_ns,
            target_create_max_ns,
            target_create_count,
            websocket_connect_ns,
            websocket_connect_max_ns,
            websocket_connect_count,
            target_attach_ns,
            target_attach_max_ns,
            target_attach_count,
            target_preparation_ns,
            target_preparation_max_ns,
            target_preparation_count,
        }
    }
}

/// One command that exceeded its transport timeout.
#[pyclass(name = "CdpCommandTimeout", module = "shadowdriver", frozen, get_all)]
#[derive(Debug, Clone)]
pub struct PyCdpCommandTimeout {
    pub connection_id: u64,
    pub method: String,
    pub response_body: bool,
}

impl PyCdpCommandTimeout {
    fn from_rust(timeout: CdpCommandTimeout) -> Self {
        let CdpCommandTimeout {
            connection_id,
            method,
            response_body,
        } = timeout;
        Self {
            connection_id,
            method,
            response_body,
        }
    }
}

/// Aggregate CDP transport telemetry for one pool.
#[pyclass(name = "CdpStats", module = "shadowdriver", frozen, get_all)]
#[derive(Debug)]
pub struct PyCdpStats {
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
    pub command_timeouts: Vec<Py<PyCdpCommandTimeout>>,
}

impl PyCdpStats {
    fn from_rust(py: Python<'_>, stats: CdpStats) -> PyResult<Self> {
        let CdpStats {
            connections_created,
            tab_connections_created,
            live_connections,
            live_connections_high_water,
            commands_started,
            commands_completed,
            commands_timed_out,
            response_body_commands_timed_out,
            other_commands_timed_out,
            pending_commands,
            pending_commands_high_water,
            pending_lock_contentions,
            pending_lock_wait_ns,
            pending_lock_max_wait_ns,
            handler_lock_contentions,
            handler_lock_wait_ns,
            handler_lock_max_wait_ns,
            messages_sent,
            messages_received,
            bytes_sent,
            bytes_received,
            largest_received_message_bytes,
            write_queue_depth,
            write_queue_high_water,
            response_body_commands,
            response_body_bytes,
            response_body_in_flight,
            response_body_in_flight_high_water,
            json_parse_ns,
            json_parse_max_ns,
            dropped_responses,
            dropped_events,
            late_responses,
            per_tab_body_in_flight_high_water,
            command_timeouts,
        } = stats;
        Ok(Self {
            connections_created,
            tab_connections_created,
            live_connections,
            live_connections_high_water,
            commands_started,
            commands_completed,
            commands_timed_out,
            response_body_commands_timed_out,
            other_commands_timed_out,
            pending_commands,
            pending_commands_high_water,
            pending_lock_contentions,
            pending_lock_wait_ns,
            pending_lock_max_wait_ns,
            handler_lock_contentions,
            handler_lock_wait_ns,
            handler_lock_max_wait_ns,
            messages_sent,
            messages_received,
            bytes_sent,
            bytes_received,
            largest_received_message_bytes,
            write_queue_depth,
            write_queue_high_water,
            response_body_commands,
            response_body_bytes,
            response_body_in_flight,
            response_body_in_flight_high_water,
            json_parse_ns,
            json_parse_max_ns,
            dropped_responses,
            dropped_events,
            late_responses,
            per_tab_body_in_flight_high_water,
            command_timeouts: command_timeouts
                .into_iter()
                .map(|timeout| Py::new(py, PyCdpCommandTimeout::from_rust(timeout)))
                .collect::<PyResult<Vec<_>>>()?,
        })
    }
}

/// Chromium-reported pool telemetry. Requires a responsive control connection.
#[pyclass(name = "ChromiumStats", module = "shadowdriver", frozen, get_all)]
#[derive(Debug)]
pub struct PyChromiumStats {
    pub target_count: usize,
    pub page_target_count: usize,
    pub worker_target_count: usize,
    pub active_tab_count: usize,
    pub active_tab_high_water: usize,
    pub tab_startup: Py<PyChromiumTabStartupStats>,
    pub cdp: Py<PyCdpStats>,
    pub open_fd_count: Option<usize>,
    pub processes: Vec<Py<PyChromiumProcessStats>>,
    pub tabs: Vec<Py<PyChromiumTabStats>>,
}

impl PyChromiumStats {
    fn from_rust(py: Python<'_>, stats: ChromiumStats) -> PyResult<Self> {
        let ChromiumStats {
            target_count,
            page_target_count,
            worker_target_count,
            active_tab_count,
            active_tab_high_water,
            tab_startup,
            cdp,
            open_fd_count,
            processes,
            tabs,
        } = stats;
        Ok(Self {
            target_count,
            page_target_count,
            worker_target_count,
            active_tab_count,
            active_tab_high_water,
            tab_startup: Py::new(py, PyChromiumTabStartupStats::from_rust(tab_startup))?,
            cdp: Py::new(py, PyCdpStats::from_rust(py, cdp)?)?,
            open_fd_count,
            processes: processes
                .into_iter()
                .map(|stats| Py::new(py, PyChromiumProcessStats::from_rust(stats)))
                .collect::<PyResult<Vec<_>>>()?,
            tabs: tabs
                .into_iter()
                .map(|stats| Py::new(py, PyChromiumTabStats::from_rust(stats)))
                .collect::<PyResult<Vec<_>>>()?,
        })
    }
}

/// CDP-free pool telemetry. Reads Shadowdriver-owned state only, so it stays
/// available when the browser control connection is saturated.
#[pyclass(name = "ChromiumLiveStats", module = "shadowdriver", frozen, get_all)]
#[derive(Debug)]
pub struct PyChromiumLiveStats {
    pub active_tab_count: usize,
    pub active_tab_high_water: usize,
    pub tab_startup: Py<PyChromiumTabStartupStats>,
    pub cdp: Py<PyCdpStats>,
    pub browser_pid: Option<u32>,
    pub browser_cpu_seconds: Option<f64>,
    pub browser_rss_bytes: Option<u64>,
    pub browser_process_count: usize,
    pub browser_process_cpu_seconds: Option<f64>,
    pub browser_process_rss_bytes: Option<u64>,
}

impl PyChromiumLiveStats {
    fn from_rust(py: Python<'_>, stats: ChromiumLiveStats) -> PyResult<Self> {
        let ChromiumLiveStats {
            active_tab_count,
            active_tab_high_water,
            tab_startup,
            cdp,
            browser_pid,
            browser_cpu_seconds,
            browser_rss_bytes,
            browser_process_count,
            browser_process_cpu_seconds,
            browser_process_rss_bytes,
        } = stats;
        Ok(Self {
            active_tab_count,
            active_tab_high_water,
            tab_startup: Py::new(py, PyChromiumTabStartupStats::from_rust(tab_startup))?,
            cdp: Py::new(py, PyCdpStats::from_rust(py, cdp)?)?,
            browser_pid,
            browser_cpu_seconds,
            browser_rss_bytes,
            browser_process_count,
            browser_process_cpu_seconds,
            browser_process_rss_bytes,
        })
    }
}

/// A typed render failure.
///
/// `kind` is one of `not_html`, `http_status`, `timeout`, `pool_closed`,
/// `connection_dead`, `protocol`, `browser_crashed`, or `backend`. Payload
/// fields are populated per kind; the rest are `None`.
///
/// `is_infrastructure()` and `is_transient_render_error()` answer different
/// questions and intentionally disagree for some kinds: infrastructure means
/// the browser itself must be replaced, transient means the same URL is worth
/// retrying.
#[pyclass(name = "BrowserError", module = "shadowdriver", extends = PyException)]
pub struct PyBrowserError {
    inner: BrowserError,
    #[pyo3(get)]
    kind: String,
    #[pyo3(get)]
    url: Option<String>,
    #[pyo3(get)]
    status: Option<u16>,
    #[pyo3(get)]
    response: Option<Py<PyResponseMetadata>>,
    #[pyo3(get)]
    backend: Option<String>,
    #[pyo3(get)]
    message: Option<String>,
    #[pyo3(get)]
    code: Option<i64>,
}

#[pymethods]
impl PyBrowserError {
    fn __str__(&self) -> String {
        self.inner.to_string()
    }

    fn __repr__(&self) -> String {
        format!("BrowserError({:?})", self.inner.to_string())
    }

    /// True when the browser, not the page, is the problem.
    fn is_infrastructure(&self) -> bool {
        self.inner.is_infrastructure()
    }

    /// True when retrying the same URL is expected to be worthwhile.
    fn is_transient_render_error(&self) -> bool {
        self.inner.is_transient_render_error()
    }
}

impl PyBrowserError {
    /// Build the exception instance for one Rust error. The Rust error is
    /// retained so both classifiers stay delegated rather than re-derived.
    fn build(py: Python<'_>, error: BrowserError) -> PyResult<Bound<'_, PyBrowserError>> {
        let (kind, url, status, response, backend, message, code) = (
            error_kind(&error).to_string(),
            error_url(&error),
            error_status(&error),
            error_response(&error),
            error_backend(&error),
            error_message(&error),
            error_code(&error),
        );
        let response = response
            .map(|metadata| Py::new(py, PyResponseMetadata::from_rust(py, metadata)?))
            .transpose()?;
        Bound::new(
            py,
            PyClassInitializer::from(PyBrowserError {
                inner: error,
                kind,
                url,
                status,
                response,
                backend,
                message,
                code,
            }),
        )
    }
}

fn error_kind(error: &BrowserError) -> &'static str {
    match error {
        BrowserError::NotHtml { .. } => "not_html",
        BrowserError::HttpStatus { .. } => "http_status",
        BrowserError::Timeout { .. } => "timeout",
        BrowserError::PoolClosed => "pool_closed",
        BrowserError::ConnectionDead { .. } => "connection_dead",
        BrowserError::Protocol { .. } => "protocol",
        BrowserError::BrowserCrashed { .. } => "browser_crashed",
        BrowserError::Backend { .. } => "backend",
    }
}

fn error_url(error: &BrowserError) -> Option<String> {
    match error {
        BrowserError::NotHtml { url, .. } | BrowserError::HttpStatus { url, .. } => {
            Some(url.clone())
        }
        _ => None,
    }
}

fn error_status(error: &BrowserError) -> Option<u16> {
    match error {
        BrowserError::HttpStatus { status, .. } => Some(*status),
        _ => None,
    }
}

fn error_response(error: &BrowserError) -> Option<ResponseMetadata> {
    match error {
        BrowserError::HttpStatus { response, .. } => Some(response.clone()),
        _ => None,
    }
}

fn error_backend(error: &BrowserError) -> Option<String> {
    match error {
        BrowserError::Timeout { backend, .. }
        | BrowserError::ConnectionDead { backend, .. }
        | BrowserError::Protocol { backend, .. }
        | BrowserError::BrowserCrashed { backend, .. }
        | BrowserError::Backend { backend, .. } => Some((*backend).to_string()),
        _ => None,
    }
}

fn error_message(error: &BrowserError) -> Option<String> {
    match error {
        BrowserError::NotHtml { content_type, .. } => Some(content_type.clone()),
        BrowserError::Timeout { timeout, .. } => Some(format!("{timeout:?}")),
        BrowserError::ConnectionDead { message, .. }
        | BrowserError::Protocol { message, .. }
        | BrowserError::BrowserCrashed { message, .. }
        | BrowserError::Backend { message, .. } => Some(message.clone()),
        _ => None,
    }
}

fn error_code(error: &BrowserError) -> Option<i64> {
    match error {
        BrowserError::Protocol { code, .. } => *code,
        _ => None,
    }
}

/// A render that failed after diagnostics were already collected.
///
/// Every render goes through `render_with`, so `diagnostics` and
/// `browser_generation` are populated even when the capture failed.
#[pyclass(name = "RenderError", module = "shadowdriver", extends = PyException)]
pub struct PyRenderError {
    #[pyo3(get)]
    error: Py<PyBrowserError>,
    #[pyo3(get)]
    browser_generation: Option<u64>,
    #[pyo3(get)]
    diagnostics: Py<PyRenderDiagnostics>,
}

#[pymethods]
impl PyRenderError {
    fn __str__(&self, py: Python<'_>) -> String {
        self.error.bind(py).borrow().inner.to_string()
    }

    fn __repr__(&self, py: Python<'_>) -> String {
        format!(
            "RenderError({:?})",
            self.error.bind(py).borrow().inner.to_string()
        )
    }
}

fn render_failure_to_py_err(py: Python<'_>, failure: RenderFailure) -> PyErr {
    let RenderFailure {
        error,
        browser_generation,
        diagnostics,
    } = failure;
    let built = (|| -> PyResult<PyErr> {
        let error = PyBrowserError::build(py, error)?.unbind();
        let diagnostics = Py::new(py, PyRenderDiagnostics::from_rust(py, diagnostics)?)?;
        let exception = Bound::new(
            py,
            PyClassInitializer::from(PyRenderError {
                error,
                browser_generation,
                diagnostics,
            }),
        )?;
        Ok(PyErr::from_value(exception.into_any()))
    })();
    built.unwrap_or_else(|err| err)
}

fn browser_error_to_py_err(py: Python<'_>, error: BrowserError) -> PyErr {
    match PyBrowserError::build(py, error) {
        Ok(exception) => PyErr::from_value(exception.into_any()),
        Err(err) => err,
    }
}

struct ThreadWaker(std::thread::Thread);

impl Wake for ThreadWaker {
    fn wake(self: Arc<Self>) { self.0.unpark(); }
}

enum TaskState<T> {
    Running(Option<Waker>),
    Done(Option<T>),
    Cancelled,
}

struct BlockingTask<T> {
    state: Arc<Mutex<TaskState<T>>>,
    worker: std::thread::Thread,
    cancel_on_drop: bool,
}

impl<T: Send + 'static> BlockingTask<T> {
    fn spawn<F>(future: F) -> Self
    where
        F: Future<Output = T> + Send + 'static,
    {
        let state = Arc::new(Mutex::new(TaskState::Running(None)));
        let finished = Arc::clone(&state);
        let worker = std::thread::Builder::new()
            .name("shadowdriver-render".to_owned())
            .spawn(move || {
                let mut future = std::pin::pin!(future);
                let waker = Waker::from(Arc::new(ThreadWaker(std::thread::current())));
                let mut context = Context::from_waker(&waker);
                let value = loop {
                    if matches!(*finished.lock().unwrap_or_else(|error| error.into_inner()), TaskState::Cancelled) {
                        return;
                    }
                    match future.as_mut().poll(&mut context) {
                        Poll::Ready(value) => break value,
                        Poll::Pending => std::thread::park(),
                    }
                };
                let waker = {
                    let mut state = finished.lock().unwrap_or_else(|error| error.into_inner());
                    match std::mem::replace(&mut *state, TaskState::Done(Some(value))) {
                        TaskState::Running(waker) => waker,
                        TaskState::Done(_) | TaskState::Cancelled => None,
                    }
                };
                if let Some(waker) = waker {
                    waker.wake();
                }
            })
            .expect("cannot spawn a shadowdriver render thread");
        Self { state, worker: worker.thread().clone(), cancel_on_drop: true }
    }
}

impl<T> BlockingTask<T> {
    fn detached(mut self) -> Self {
        self.cancel_on_drop = false;
        self
    }
}

impl<T> Drop for BlockingTask<T> {
    fn drop(&mut self) {
        if self.cancel_on_drop {
            let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
            if matches!(*state, TaskState::Running(_)) {
                *state = TaskState::Cancelled;
                self.worker.unpark();
            }
        }
    }
}

impl<T> Future for BlockingTask<T> {
    type Output = T;

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<T> {
        let mut state = self
            .get_mut()
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        match &mut *state {
            TaskState::Done(value) => {
                Poll::Ready(value.take().expect("blocking task polled after completion"))
            }
            TaskState::Cancelled => panic!("cancelled task polled"),
            TaskState::Running(waker) => {
                *waker = Some(context.waker().clone());
                Poll::Pending
            }
        }
    }
}

/// A live pool of Chromium renderers.
///
/// One pool owns one browser process generation. `terminate()` releases it
/// gracefully; `force_terminate()` is synchronous and safe to call from a
/// signal handler.
#[pyclass(name = "Pool", module = "shadowdriver")]
pub struct PyPool {
    inner: Arc<Pool>,
}

#[pymethods]
impl PyPool {
    /// Launch (or attach to) a browser and return a ready pool.
    #[staticmethod]
    async fn create(options: Py<PyBrowserOptions>) -> PyResult<Self> {
        relay_wakes(async move {
            let options = with_gil(|py| options.bind(py).borrow().to_rust(py))?;
            let inner = BlockingTask::spawn(async move { Pool::new(options).await }).await;
            let inner = inner.map_err(|error| with_gil(|py| browser_error_to_py_err(py, error)))?;
            Ok(Self {
                inner: Arc::new(inner),
            })
        })
        .await
    }

    /// Capture one URL.
    ///
    /// `policy=None` uses `default_render_policy()`. Failures always raise
    /// `RenderError` with diagnostics and the browser generation attached.
    #[pyo3(signature = (url, *, policy=None))]
    async fn render(
        &self,
        url: String,
        policy: Option<Py<PyRenderPolicy>>,
    ) -> PyResult<Py<PyRenderResult>> {
        relay_wakes(async move {
            let policy = match policy {
                Some(policy) => with_gil(|py| policy.bind(py).borrow().to_rust(py))?,
                None => self.inner.default_render_policy(),
            };
            let pool = Arc::clone(&self.inner);
            let outcome =
                BlockingTask::spawn(
                    async move { pool.render_with(RenderRequest::new(url, policy)).await },
                )
                .await;
            with_gil(|py| match outcome {
                Ok(result) => Ok(Py::new(py, PyRenderResult::from_rust(py, result)?)?),
                Err(failure) => Err(render_failure_to_py_err(py, failure)),
            })
        })
        .await
    }

    /// The pool's compatibility policy: the seed for per-render adjustments.
    fn default_render_policy(&self, py: Python<'_>) -> PyResult<PyRenderPolicy> {
        PyRenderPolicy::from_rust(py, self.inner.default_render_policy())
    }

    /// Provenance for the browser generation currently attached to this pool.
    async fn provenance(&self) -> PyResult<Py<PyAny>> {
        relay_wakes(async move {
            let pool = Arc::clone(&self.inner);
            let provenance = BlockingTask::spawn(async move { pool.provenance().await })
                .await
                .map_err(|error| with_gil(|py| browser_error_to_py_err(py, error)))?;
            with_gil(|py| crate::provenance_to_py(py, &provenance))
        })
        .await
    }

    /// Immutable provenance captured at the start of one render generation.
    /// Never issues a browser query, so it stays valid after replacement.
    fn provenance_for_generation(&self, generation: u64) -> PyResult<Option<Py<PyAny>>> {
        self.inner
            .provenance_for_generation(generation)
            .map(|provenance| with_gil(|py| crate::provenance_to_py(py, &provenance)))
            .transpose()
    }

    /// Open a visible Chromium target in the existing browser context.
    async fn open_interactive_tab(&self, url: String) -> PyResult<()> {
        relay_wakes(async move {
            let pool = Arc::clone(&self.inner);
            BlockingTask::spawn(async move { pool.open_interactive_tab(&url).await })
                .await
                .map_err(|error| with_gil(|py| browser_error_to_py_err(py, error)))
        })
        .await
    }

    /// A transient cookie snapshot for authenticated clients. Never log it.
    async fn cookies_json(&self) -> PyResult<String> {
        relay_wakes(async move {
            let pool = Arc::clone(&self.inner);
            BlockingTask::spawn(async move { pool.cookies_json().await })
                .await
                .map_err(|error| with_gil(|py| browser_error_to_py_err(py, error)))
        })
        .await
    }

    /// Install cookies from a JSON or Netscape cookie export.
    async fn set_cookies_file(&self, path: PathBuf) -> PyResult<()> {
        relay_wakes(async move {
            let pool = Arc::clone(&self.inner);
            BlockingTask::spawn(async move { pool.set_cookies_file(&path).await })
                .await
                .map_err(|error| with_gil(|py| browser_error_to_py_err(py, error)))
        })
        .await
    }

    /// Install cookie parameters in the browser's shared cookie store.
    async fn set_cookies(&self, cookies: Py<PyAny>) -> PyResult<()> {
        relay_wakes(async move {
            let cookies = with_gil(|py| crate::py_to_json(py, cookies.bind(py)))?;
            let pool = Arc::clone(&self.inner);
            BlockingTask::spawn(async move { pool.set_cookies(cookies).await })
                .await
                .map_err(|error| with_gil(|py| browser_error_to_py_err(py, error)))
        })
        .await
    }

    /// Chromium-reported targets and process telemetry, or `None` when the
    /// control connection cannot answer within the telemetry timeout.
    async fn chromium_stats(&self) -> PyResult<Option<Py<PyChromiumStats>>> {
        relay_wakes(async move {
            let pool = Arc::clone(&self.inner);
            let stats = BlockingTask::spawn(async move { pool.chromium_stats().await })
                .await
                .map_err(|error| with_gil(|py| browser_error_to_py_err(py, error)))?;
            with_gil(|py| {
                stats
                    .map(|stats| Py::new(py, PyChromiumStats::from_rust(py, stats)?))
                    .transpose()
            })
        })
        .await
    }

    /// Local pool/CDP telemetry that never issues a Chromium command.
    async fn chromium_live_stats(&self) -> PyResult<Py<PyChromiumLiveStats>> {
        relay_wakes(async move {
            let pool = Arc::clone(&self.inner);
            let stats = BlockingTask::spawn(async move { pool.chromium_live_stats().await }).await;
            with_gil(|py| Py::new(py, PyChromiumLiveStats::from_rust(py, stats)?))
        })
        .await
    }

    /// Graceful shutdown, bounded by the core's termination timeout.
    async fn terminate(&self) -> PyResult<()> {
        relay_wakes(async move {
            let pool = Arc::clone(&self.inner);
            BlockingTask::spawn(async move { pool.terminate().await }).detached().await;
            Ok(())
        })
        .await
    }

    /// Synchronous emergency termination for signal handlers.
    fn force_terminate(&self) {
        self.inner.force_terminate();
    }
}

pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<PyVisualStabilityMode>()?;
    m.add_class::<PyHookPhase>()?;
    m.add_class::<PyHookFailurePolicy>()?;
    m.add_class::<PyRenderStage>()?;
    m.add_class::<PyReadinessReason>()?;
    m.add_class::<PyScriptHook>()?;
    m.add_class::<PyNetworkAccessPolicy>()?;
    m.add_class::<PyRenderPolicy>()?;
    m.add_class::<PyBrowserCommonOptions>()?;
    m.add_class::<PyChromiumStartupEnvironment>()?;
    m.add_class::<PyChromiumBackendOptions>()?;
    m.add_class::<PyBrowserOptions>()?;
    m.add_class::<PyRenderRequest>()?;
    m.add_class::<PyResponseHeader>()?;
    m.add_class::<PyResponseMetadata>()?;
    m.add_class::<PyCollectedResponse>()?;
    m.add_class::<PyStageTiming>()?;
    m.add_class::<PyHookResult>()?;
    m.add_class::<PyNetworkObservation>()?;
    m.add_class::<PyBodyOmissionReason>()?;
    m.add_class::<PyBodyOmission>()?;
    m.add_class::<PyPageFingerprint>()?;
    m.add_class::<PyActiveNetworkSnapshot>()?;
    m.add_class::<PyHiddenContentBounds>()?;
    m.add_class::<PyStylesheetSnapshot>()?;
    m.add_class::<PyReadinessSnapshot>()?;
    m.add_class::<PyRenderDiagnostics>()?;
    m.add_class::<PyRenderResult>()?;
    m.add_class::<PyChromiumProcessStats>()?;
    m.add_class::<PyChromiumTabStats>()?;
    m.add_class::<PyChromiumTabStartupStats>()?;
    m.add_class::<PyCdpCommandTimeout>()?;
    m.add_class::<PyCdpStats>()?;
    m.add_class::<PyChromiumStats>()?;
    m.add_class::<PyChromiumLiveStats>()?;
    m.add_class::<PyBrowserError>()?;
    m.add_class::<PyRenderError>()?;
    m.add_class::<PyPool>()?;
    Ok(())
}


#[cfg(test)]
mod cancellation_tests {
    use super::*;

    #[test]
    fn dropping_bridge_cancels_and_drops_owned_operation() {
        struct Operation {
            started: Option<std::sync::mpsc::Sender<()>>,
            dropped: std::sync::mpsc::Sender<()>,
        }
        impl Future for Operation {
            type Output = ();
            fn poll(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<()> {
                if let Some(started) = self.started.take() { started.send(()).unwrap(); }
                Poll::Pending
            }
        }
        impl Drop for Operation {
            fn drop(&mut self) { let _ = self.dropped.send(()); }
        }
        let (started_tx, started) = std::sync::mpsc::channel();
        let (dropped_tx, dropped) = std::sync::mpsc::channel();
        let task = BlockingTask::spawn(Operation { started: Some(started_tx), dropped: dropped_tx });
        started.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        drop(task);
        dropped.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
    }
}
