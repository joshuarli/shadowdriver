from collections.abc import Awaitable, Callable, Sequence
from pathlib import Path
from typing import Literal, TypedDict

__version__: str

type JSONScalar = bool | int | float | str | None
type JSONValue = JSONScalar | list[JSONValue] | dict[str, JSONValue]

class ProtocolError(Exception): ...
class BrowserInUseError(Exception): ...
class BackendError(Exception): ...
class UblockError(Exception): ...
class BrowserCrashedError(Exception): ...

class BrowserError(Exception):
    """A failed browser operation.

    `kind` is one of `not_html`, `http_status`, `timeout`, `pool_closed`,
    `connection_dead`, `protocol`, `browser_crashed`, `backend`. Payload
    fields for the other kinds stay `None`. `is_infrastructure()` and
    `is_transient_render_error()` answer different questions and deliberately
    disagree for some kinds.
    """

    @property
    def kind(self) -> str: ...
    @property
    def url(self) -> str | None: ...
    @property
    def status(self) -> int | None: ...
    @property
    def response(self) -> ResponseMetadata | None: ...
    @property
    def backend(self) -> str | None: ...
    @property
    def message(self) -> str | None: ...
    @property
    def code(self) -> int | None: ...
    def is_infrastructure(self) -> bool: ...
    def is_transient_render_error(self) -> bool: ...

class RenderError(Exception):
    """A render that failed after diagnostics had been collected.

    `browser_generation` and `diagnostics` describe the render that failed;
    `error` carries the typed cause.
    """

    @property
    def error(self) -> BrowserError: ...
    @property
    def browser_generation(self) -> int | None: ...
    @property
    def diagnostics(self) -> RenderDiagnostics: ...

class ExtensionProvenance(TypedDict):
    manifest_version: int
    name: str
    version: str
    content_hash: str

class CaptureComponentProvenance(TypedDict):
    name: str
    content_hash: str

class BrowserProvenance(TypedDict):
    generation: int
    product: str
    revision: str
    protocol_version: str
    user_agent: str
    js_version: str
    headless: bool
    identity_mode: Literal["emulated", "browser_native"]
    viewport_width: int
    viewport_height: int
    locale: str | None
    timezone: str | None
    launch_policy_hash: str
    capture_build_hash: str
    observed_extension_ids: list[str]
    extensions: list[ExtensionProvenance]
    capture_components: list[CaptureComponentProvenance]

# Constant enums. Instances are only ever produced by the native module.
class BrowserInstrumentation:
    INSTRUMENTED_CAPTURE: BrowserInstrumentation
    PASSIVE: BrowserInstrumentation

class NativeCompatibilityMode:
    DISABLED: NativeCompatibilityMode
    ENABLED: NativeCompatibilityMode

class BrowserIdentityMode:
    EMULATED: BrowserIdentityMode
    BROWSER_NATIVE: BrowserIdentityMode

class VisualStabilityMode:
    LAYOUT_ONLY: VisualStabilityMode
    STRICT_SCREENSHOT: VisualStabilityMode
    DISABLED: VisualStabilityMode

class HookPhase:
    DOCUMENT_START: HookPhase
    AFTER_INITIAL_SETTLE: HookPhase
    BEFORE_CAPTURE: HookPhase
    def as_str(self) -> str: ...

class HookFailurePolicy:
    CONTINUE: HookFailurePolicy
    FAIL_RENDER: HookFailurePolicy
    def as_str(self) -> str: ...

class RenderStage:
    BROWSER_ACQUISITION: RenderStage
    TARGET_CREATION: RenderStage
    TAB_STARTUP_QUEUE: RenderStage
    TARGET_CREATE: RenderStage
    TAB_WEBSOCKET_CONNECT: RenderStage
    TARGET_ATTACH: RenderStage
    TARGET_PREPARATION: RenderStage
    INSTRUMENTATION: RenderStage
    NAVIGATION: RenderStage
    INITIAL_SETTLE: RenderStage
    DEFERRED_HYDRATION: RenderStage
    SCROLL: RenderStage
    RESOURCE_PRELOAD: RenderStage
    FINAL_READINESS: RenderStage
    PRE_CAPTURE_HOOKS: RenderStage
    FINGERPRINT: RenderStage
    SERIALIZATION: RenderStage
    NETWORK_DRAIN: RenderStage
    TARGET_TEARDOWN: RenderStage
    def as_str(self) -> str: ...

class ReadinessReason:
    STABLE: ReadinessReason
    DEADLINE: ReadinessReason
    NAVIGATION_ERROR: ReadinessReason
    NETWORK: ReadinessReason
    XHR: ReadinessReason
    IMAGES: ReadinessReason
    VIDEOS: ReadinessReason
    FONTS: ReadinessReason
    CUSTOM_ELEMENTS: ReadinessReason
    ANIMATION_FRAMES: ReadinessReason
    INTERVALS: ReadinessReason
    DOM_MUTATIONS: ReadinessReason
    UNKNOWN: ReadinessReason
    def as_str(self) -> str: ...
    @staticmethod
    def parse(value: str) -> ReadinessReason: ...

# Option objects. Duration fields are float seconds; list-valued fields are
# read as copies, so replace them by assignment. Path fields read as `Path`
# and accept `str` or `PathLike` on assignment.
class ScriptHook:
    # `id` is the core's field name; the keyword has to match the runtime.
    def __init__(self, id: str, phase: HookPhase, source: str, failure_policy: HookFailurePolicy) -> None: ...  # noqa: A002
    id: str
    phase: HookPhase
    source: str
    failure_policy: HookFailurePolicy

class NetworkAccessPolicy:
    def __init__(
        self,
        block_unmatched_http: bool,
        allowed_http_origins: Sequence[str],
        blocked_http_url_prefixes: Sequence[str],
    ) -> None: ...
    block_unmatched_http: bool
    allowed_http_origins: list[str]
    blocked_http_url_prefixes: list[str]

class RenderPolicy:
    def __init__(
        self,
        settle: float,
        render_timeout: float,
        scroll: bool,
        load_deferred_before_frames: bool,
        collect_assets: bool,
        ignored_target_url_prefixes: Sequence[str],
        network_access: NetworkAccessPolicy,
        visual_stability: VisualStabilityMode,
        visual_stability_tolerance_bytes: int,
        hooks: Sequence[ScriptHook],
    ) -> None: ...
    settle: float
    render_timeout: float
    scroll: bool
    load_deferred_before_frames: bool
    collect_assets: bool
    ignored_target_url_prefixes: list[str]
    network_access: NetworkAccessPolicy
    visual_stability: VisualStabilityMode
    visual_stability_tolerance_bytes: int
    hooks: list[ScriptHook]
    def stable_hash(self) -> str: ...

class BrowserCommonOptions:
    def __init__(
        self,
        headless: bool,
        workers: int,
        settle: float,
        render_timeout: float,
        scroll: bool,
        locale: str,
        timezone_id: str,
        load_deferred_before_frames: bool,
        document_start_hooks: Sequence[str],
        pre_capture_hooks: Sequence[str],
        http_only: bool,
        collect_assets: bool,
        body_concurrency_per_tab: int,
        ignored_target_url_prefixes: Sequence[str],
        tab_jitter: float,
        visual_stability: VisualStabilityMode,
        visual_stability_tolerance_bytes: int,
        identity_mode: BrowserIdentityMode | None = None,
        native_compatibility: NativeCompatibilityMode | None = None,
        instrumentation: BrowserInstrumentation | None = None,
    ) -> None: ...
    instrumentation: BrowserInstrumentation
    native_compatibility: NativeCompatibilityMode
    identity_mode: BrowserIdentityMode
    headless: bool
    workers: int
    settle: float
    render_timeout: float
    scroll: bool
    locale: str
    timezone_id: str
    load_deferred_before_frames: bool
    document_start_hooks: list[str]
    pre_capture_hooks: list[str]
    http_only: bool
    collect_assets: bool
    body_concurrency_per_tab: int
    ignored_target_url_prefixes: list[str]
    tab_jitter: float
    visual_stability: VisualStabilityMode
    visual_stability_tolerance_bytes: int

class ChromiumStartupEnvironment:
    def __init__(
        self,
        binary: str | Path,
        profile_dir: str | Path,
        port: int,
        headless: bool,
        http_only: bool,
        extensions: Sequence[str | Path],
        args: Sequence[str],
        identity_mode: BrowserIdentityMode | None = None,
        native_compatibility: NativeCompatibilityMode | None = None,
    ) -> None: ...
    @property
    def binary(self) -> Path: ...
    @binary.setter
    def binary(self, value: str | Path) -> None: ...
    @property
    def profile_dir(self) -> Path: ...
    @profile_dir.setter
    def profile_dir(self, value: str | Path) -> None: ...
    port: int
    headless: bool
    http_only: bool
    native_compatibility: NativeCompatibilityMode
    identity_mode: BrowserIdentityMode
    @property
    def extensions(self) -> list[Path]: ...
    @extensions.setter
    def extensions(self, value: Sequence[str | Path]) -> None: ...
    args: list[str]
    @property
    def control_url(self) -> str: ...

class ChromiumBackendOptions:
    def __init__(
        self,
        binary: str | Path,
        profile_dir: str | Path,
        control_url: str | None,
        fresh_browser: bool,
        extensions: Sequence[str | Path],
        stealth: bool,
        debug_trace_dir: str | Path | None,
        user_agent: str,
        startup_environment: ChromiumStartupEnvironment | None,
        backend: Literal["bctl", "native"] | None = None,
    ) -> None: ...
    backend: Literal["bctl", "native"] | None
    @property
    def binary(self) -> Path: ...
    @binary.setter
    def binary(self, value: str | Path) -> None: ...
    @property
    def profile_dir(self) -> Path: ...
    @profile_dir.setter
    def profile_dir(self, value: str | Path) -> None: ...
    control_url: str | None
    fresh_browser: bool
    @property
    def extensions(self) -> list[Path]: ...
    @extensions.setter
    def extensions(self, value: Sequence[str | Path]) -> None: ...
    stealth: bool
    @property
    def debug_trace_dir(self) -> Path | None: ...
    @debug_trace_dir.setter
    def debug_trace_dir(self, value: str | Path | None) -> None: ...
    user_agent: str
    startup_environment: ChromiumStartupEnvironment | None

class BrowserOptions:
    def __init__(self, common: BrowserCommonOptions, backend: ChromiumBackendOptions) -> None: ...
    common: BrowserCommonOptions
    backend: ChromiumBackendOptions

class RenderRequest:
    def __init__(self, url: str, policy: RenderPolicy) -> None: ...
    url: str
    policy: RenderPolicy

# Capture evidence. Every class below is read-only.
class ResponseHeader:
    name: str
    value: str

class ResponseMetadata:
    status: int
    headers: list[ResponseHeader]
    def header(self, name: str) -> str | None: ...

class CollectedResponse:
    url: str
    body: bytes
    content_type: str
    source: str
    metadata: ResponseMetadata

class StageTiming:
    stage: RenderStage
    elapsed_ms: int

class HookResult:
    id: str
    phase: HookPhase
    source_hash: str
    elapsed_ms: int
    outcome: str
    result: str
    result_truncated: bool
    error: str

class NetworkObservation:
    url: str
    resource_type: str
    status: int | None
    failed: bool
    failure_reason: str
    from_cache: bool
    body_collected: bool

class BodyOmissionReason:
    READ_FAILED: BodyOmissionReason
    INVALID_PAYLOAD: BodyOmissionReason
    BACKLOG_SATURATED: BodyOmissionReason
    def as_str(self) -> str: ...

class BodyOmission:
    url: str
    resource_type: str
    reason: BodyOmissionReason
    detail: str

class PageFingerprint:
    visible_text_sha256: str
    visible_text_simhash: int
    visible_text_bytes: int
    visible_text_words: int
    element_count: int
    link_count: int
    image_count: int
    loaded_image_count: int
    stylesheet_count: int
    control_count: int
    document_width: int
    document_height: int
    viewport_width: int
    viewport_height: int
    text_truncated: bool

class ActiveNetworkSnapshot:
    session_id: str
    target_type: str
    frame_id: str
    resource_type: str
    url: str

class HiddenContentBounds:
    selector: str
    x: float
    y: float
    width: float
    height: float

class StylesheetSnapshot:
    url: str
    media: str
    disabled: bool
    readable: bool
    rule_count: int
    order: int

class ReadinessSnapshot:
    termination: str
    termination_reason: ReadinessReason
    dom_mutations: int
    last_mutation_ms: float
    pending_timers: int
    pending_intervals: int
    pending_idle_callbacks: int
    pending_animation_frames: int
    pending_network: int
    pending_images: int
    pending_videos: int
    pending_xhr: int
    pending_web_sockets: int
    pending_event_sources: int
    pending_custom_elements: int
    pending_fonts: int
    pending_microtasks: int
    cdp_active_requests: int
    cdp_open_streams: int
    cdp_seen_requests: int
    cdp_request_types: list[str]
    lazy_strategies: list[str]
    outstanding_lazy_observers: int
    active_network: list[ActiveNetworkSnapshot]
    policy_changes: list[str]
    content_elements: int
    control_elements: int
    overlay_elements: int
    loading_elements: int
    decorative_elements: int
    network_completed_requests: int
    network_failed_requests: int
    network_canceled_requests: int
    network_redirects: int
    navigation_count: int
    target_count: int
    frame_target_count: int
    worker_target_count: int
    service_worker_target_count: int
    extension_target_count: int
    detached_target_count: int
    stylesheet_count: int
    stylesheet_order: list[str]
    stylesheet_details: list[StylesheetSnapshot]
    unreadable_stylesheets: int
    hidden_content: int
    hidden_content_samples: list[str]
    hidden_content_bounds: list[HiddenContentBounds]
    component_finalizations: int
    activity_quiet_polls: int
    activity_deadline_ms: int
    stable_frames: int
    layout_shifts: int
    visual_capture_count: int
    visual_stable: bool
    visual_width: int
    visual_height: int
    visual_hashes: list[str]
    visual_layout_stable: bool
    visual_layout_width: int
    visual_layout_height: int

class RenderDiagnostics:
    render_policy_hash: str
    stage_timings: list[StageTiming]
    hook_results: list[HookResult]
    network_observations: list[NetworkObservation]
    network_observations_truncated: bool
    total_network_observation_count: int
    body_omissions: list[BodyOmission]
    body_omissions_truncated: bool
    total_body_omission_count: int
    fingerprint: PageFingerprint | None

class RenderResult:
    browser_generation: int
    html: str
    final_url: str
    title: str
    collected_responses: list[CollectedResponse]
    document_metadata: ResponseMetadata
    canvas_data_uris: list[str]
    readiness: ReadinessSnapshot
    diagnostics: RenderDiagnostics

# Telemetry
class ChromiumProcessStats:
    process_type: str
    pid: int
    memory_bytes: int | None
    cpu_time_seconds: float | None
    rss_bytes: int | None

class ChromiumTabStats:
    target_id: str
    url: str
    heap_used_bytes: int | None
    heap_total_bytes: int | None
    documents: int | None
    nodes: int | None
    js_event_listeners: int | None

class ChromiumTabStartupStats:
    concurrency_limit: int
    started: int
    completed: int
    failed: int
    in_flight: int
    in_flight_high_water: int
    queue_wait_ns: int
    queue_wait_max_ns: int
    queue_wait_count: int
    target_create_ns: int
    target_create_max_ns: int
    target_create_count: int
    websocket_connect_ns: int
    websocket_connect_max_ns: int
    websocket_connect_count: int
    target_attach_ns: int
    target_attach_max_ns: int
    target_attach_count: int
    target_preparation_ns: int
    target_preparation_max_ns: int
    target_preparation_count: int

class CdpCommandTimeout:
    connection_id: int
    method: str
    response_body: bool

class CdpStats:
    connections_created: int
    tab_connections_created: int
    live_connections: int
    live_connections_high_water: int
    commands_started: int
    commands_completed: int
    commands_timed_out: int
    response_body_commands_timed_out: int
    other_commands_timed_out: int
    pending_commands: int
    pending_commands_high_water: int
    pending_lock_contentions: int
    pending_lock_wait_ns: int
    pending_lock_max_wait_ns: int
    handler_lock_contentions: int
    handler_lock_wait_ns: int
    handler_lock_max_wait_ns: int
    messages_sent: int
    messages_received: int
    bytes_sent: int
    bytes_received: int
    largest_received_message_bytes: int
    write_queue_depth: int
    write_queue_high_water: int
    response_body_commands: int
    response_body_bytes: int
    response_body_in_flight: int
    response_body_in_flight_high_water: int
    json_parse_ns: int
    json_parse_max_ns: int
    dropped_responses: int
    dropped_events: int
    late_responses: int
    per_tab_body_in_flight_high_water: int
    command_timeouts: list[CdpCommandTimeout]

class ChromiumStats:
    target_count: int
    page_target_count: int
    worker_target_count: int
    active_tab_count: int
    active_tab_high_water: int
    tab_startup: ChromiumTabStartupStats
    cdp: CdpStats
    open_fd_count: int | None
    processes: list[ChromiumProcessStats]
    tabs: list[ChromiumTabStats]

class ChromiumLiveStats:
    active_tab_count: int
    active_tab_high_water: int
    tab_startup: ChromiumTabStartupStats
    cdp: CdpStats
    browser_pid: int | None
    browser_cpu_seconds: float | None
    browser_rss_bytes: int | None
    browser_process_count: int
    browser_process_cpu_seconds: float | None
    browser_process_rss_bytes: int | None

class Pool:
    """A live pool of Chromium renderers.

    One pool owns one browser process generation. `terminate()` releases it
    gracefully; `force_terminate()` is synchronous and safe to call from a
    signal handler.
    """

    @staticmethod
    def create(options: BrowserOptions) -> Awaitable[Pool]: ...
    def render(self, url: str, *, policy: RenderPolicy | None = None) -> Awaitable[RenderResult]: ...
    def default_render_policy(self) -> RenderPolicy: ...
    def provenance(self) -> Awaitable[BrowserProvenance]: ...
    def provenance_for_generation(self, generation: int) -> BrowserProvenance | None: ...
    def open_interactive_tab(self, url: str) -> Awaitable[None]: ...
    def cookies_json(self) -> Awaitable[str]: ...
    def set_cookies_file(self, path: str | Path) -> Awaitable[None]: ...
    def set_cookies(self, cookies: JSONValue) -> Awaitable[None]: ...
    def chromium_stats(self) -> Awaitable[ChromiumStats | None]: ...
    def chromium_live_stats(self) -> Awaitable[ChromiumLiveStats]: ...
    def terminate(self) -> Awaitable[None]: ...
    def force_terminate(self) -> None: ...

class Browser:
    @property
    def profile_dir(self) -> Path: ...
    def provenance(self) -> Awaitable[BrowserProvenance]: ...
    def new_tab(self, preload_script: str | None = None, apply_stealth: bool | None = None) -> Awaitable[Tab]: ...
    def command(
        self,
        method: str,
        params: dict[str, JSONValue] | None = None,
        timeout: float = 30.0,
    ) -> Awaitable[JSONValue]: ...
    def close(self, terminate: bool | None = None) -> Awaitable[None]: ...

class Tab:
    @property
    def context(self) -> str: ...
    def command(
        self,
        method: str,
        params: dict[str, JSONValue] | None = None,
        timeout: float = 30.0,
    ) -> Awaitable[JSONValue]: ...
    def clear_viewport(self) -> Awaitable[None]: ...
    def navigate(self, url: str, wait: str = "none", timeout: float = 15.0) -> Awaitable[None]: ...
    def ready(self, timeout: float | None = None) -> Awaitable[None]: ...
    def document_ready(self, timeout: float | None = None) -> Awaitable[None]: ...
    def evaluate(self, js: str) -> Awaitable[JSONValue]: ...
    def activate(self) -> Awaitable[None]: ...
    def close(self) -> Awaitable[None]: ...
    def fetch_bytes(self, url: str) -> Awaitable[bytes]: ...
    def response_body(self, request_id: str, *, max_bytes: int) -> Awaitable[bytes]: ...
    def get_cookies(self) -> Awaitable[list[dict[str, JSONValue]]]: ...
    def add_handler(self, method: str, callback: Callable[[JSONValue], object]) -> None: ...
    def clear_handlers(self) -> None: ...
    def block_requests(self, patterns: list[dict[str, str]]) -> Awaitable[None]: ...
    def human_click(self, x: float, y: float) -> Awaitable[None]: ...
    def human_scroll(self, target_y: float) -> Awaitable[None]: ...

class BrowserSessionContext:
    def __aenter__(self) -> Awaitable[tuple[Browser, Tab]]: ...
    def __aexit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        tb: object,
    ) -> Awaitable[bool]: ...

def connect_browser(control_url: str, *, stealth: bool = True, instrumentation: BrowserInstrumentation | None = None) -> Awaitable[tuple[Browser, Tab]]: ...

def ensure_browser(
    *,
    binary: str | Path | None = None,
    profile_dir: str | Path | None = None,
    headless: bool = True,
    persistent: bool = True,
    stealth: bool = True,
    extensions: Sequence[str | Path] | None = None,
    identity_mode: BrowserIdentityMode | None = None,
    instrumentation: BrowserInstrumentation | None = None,
    native_compatibility: NativeCompatibilityMode | None = None,
    backend: Literal["bctl", "native"] | None = None,
) -> Awaitable[tuple[Browser, Tab]]: ...
def browser_session(
    *,
    binary: str | Path | None = None,
    profile_dir: str | Path | None = None,
    headless: bool = True,
    persistent: bool = True,
    stealth: bool = True,
    terminate: bool = True,
    extensions: Sequence[str | Path] | None = None,
    identity_mode: BrowserIdentityMode | None = None,
    instrumentation: BrowserInstrumentation | None = None,
    native_compatibility: NativeCompatibilityMode | None = None,
    backend: Literal["bctl", "native"] | None = None,
) -> BrowserSessionContext: ...
def navigate(tab: Tab, url: str, timeout: float | None = None) -> Awaitable[None]: ...
def fetch_bytes(tab: Tab, url: str) -> Awaitable[bytes]: ...
def human_click(tab: Tab, x: float, y: float) -> Awaitable[None]: ...
def human_scroll(tab: Tab, target_y: float) -> Awaitable[None]: ...
def think(
    min_s: float | None = None,
    max_s: float | None = None,
) -> Awaitable[None]: ...
def sleep(ms: float) -> Awaitable[None]: ...
def default_chromium_binary() -> Awaitable[Path]: ...
def default_profile_dir() -> Awaitable[Path]: ...
def profile_process_commands(
    profile_dir: str | Path | None = None,
) -> Awaitable[list[str]]: ...
def browser_log_tail(
    lines: int = 40,
    profile_dir: str | Path | None = None,
) -> Awaitable[str]: ...
def kill(
    profile_dir: str | Path | None = None,
) -> Awaitable[None]: ...
def launch_browser_window(
    profile_dir: str | Path | None = None,
    binary: str | Path | None = None,
    url: str = "about:blank",
    extra_args: Sequence[str] | None = None,
    activate: bool = True,
) -> Awaitable[None]: ...
def wait_browser_window_exit(
    profile_dir: str | Path | None = None,
    poll_interval: float = 1.0,
    startup_timeout: float = 20.0,
) -> Awaitable[None]: ...
def ensure_ublock_origin() -> Awaitable[Path]: ...
def chromium_startup_environment(
    profile_root: str | Path | None = None,
    binary: str | Path | None = None,
    headless: bool = True,
    http_only: bool = False,
    ublock: bool = True,
    keep_browser_extensions: bool = False,
    extensions: Sequence[str | Path] | None = None,
    identity_mode: BrowserIdentityMode | None = None,
    native_compatibility: NativeCompatibilityMode | None = None,
) -> Awaitable[ChromiumStartupEnvironment]: ...

UBLOCK_ORIGIN_VERSION: str
