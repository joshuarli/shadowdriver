import { sha256HexSync } from "./hash.ts";

export type JSONScalar = boolean | number | string | null;
export type JSONValue = JSONScalar | JSONValue[] | { [key: string]: JSONValue };

export const VisualStabilityMode = {
  LAYOUT_ONLY: "layout_only",
  STRICT_SCREENSHOT: "strict_screenshot",
  DISABLED: "disabled",
} as const;
export type VisualStabilityMode = (typeof VisualStabilityMode)[keyof typeof VisualStabilityMode];

export const NativeCompatibilityMode = { DISABLED: "disabled", ENABLED: "enabled" } as const;
export type NativeCompatibilityMode = (typeof NativeCompatibilityMode)[keyof typeof NativeCompatibilityMode];

export const BrowserInstrumentation = {
  INSTRUMENTED_CAPTURE: "instrumented_capture",
  PASSIVE: "passive",
} as const;
export type BrowserInstrumentation = (typeof BrowserInstrumentation)[keyof typeof BrowserInstrumentation];

export const BrowserIdentityMode = {
  EMULATED: "emulated",
  BROWSER_NATIVE: "browser_native",
} as const;
export type BrowserIdentityMode = (typeof BrowserIdentityMode)[keyof typeof BrowserIdentityMode];

export const HookPhase = {
  DOCUMENT_START: "document_start",
  AFTER_INITIAL_SETTLE: "after_initial_settle",
  BEFORE_CAPTURE: "before_capture",
} as const;
export type HookPhase = (typeof HookPhase)[keyof typeof HookPhase];

export const HookFailurePolicy = {
  CONTINUE: "continue",
  FAIL_RENDER: "fail_render",
} as const;
export type HookFailurePolicy = (typeof HookFailurePolicy)[keyof typeof HookFailurePolicy];

export const RenderStage = {
  BROWSER_ACQUISITION: "browser_acquisition",
  TARGET_CREATION: "target_creation",
  TAB_STARTUP_QUEUE: "tab_startup_queue",
  TARGET_CREATE: "target_create",
  TAB_WEBSOCKET_CONNECT: "tab_websocket_connect",
  TARGET_ATTACH: "target_attach",
  TARGET_PREPARATION: "target_preparation",
  INSTRUMENTATION: "instrumentation",
  NAVIGATION: "navigation",
  INITIAL_SETTLE: "initial_settle",
  DEFERRED_HYDRATION: "deferred_hydration",
  SCROLL: "scroll",
  RESOURCE_PRELOAD: "resource_preload",
  FINAL_READINESS: "final_readiness",
  PRE_CAPTURE_HOOKS: "pre_capture_hooks",
  FINGERPRINT: "fingerprint",
  SERIALIZATION: "serialization",
  NETWORK_DRAIN: "network_drain",
  TARGET_TEARDOWN: "target_teardown",
} as const;
export type RenderStage = (typeof RenderStage)[keyof typeof RenderStage];

const READINESS_REASON_VALUES = {
  STABLE: "stable",
  DEADLINE: "deadline",
  NAVIGATION_ERROR: "navigation_error",
  NETWORK: "network",
  XHR: "xhr",
  IMAGES: "images",
  VIDEOS: "videos",
  FONTS: "fonts",
  CUSTOM_ELEMENTS: "custom_elements",
  ANIMATION_FRAMES: "animation_frames",
  INTERVALS: "intervals",
  DOM_MUTATIONS: "dom_mutations",
  UNKNOWN: "unknown",
} as const;
export type ReadinessReason = (typeof READINESS_REASON_VALUES)[keyof typeof READINESS_REASON_VALUES];

const READINESS_REASON_SET = new Set<string>(Object.values(READINESS_REASON_VALUES));

export const ReadinessReason = {
  ...READINESS_REASON_VALUES,
  parse(value: string): ReadinessReason {
    return READINESS_REASON_SET.has(value) ? value as ReadinessReason : READINESS_REASON_VALUES.UNKNOWN;
  },
};

export class ProtocolError extends Error {}
export class BrowserInUseError extends Error {}
export class BackendError extends Error {}
export class UblockError extends Error {}
export class BrowserCrashedError extends Error {}

export type BrowserErrorKind =
  | "not_html"
  | "http_status"
  | "timeout"
  | "pool_closed"
  | "connection_dead"
  | "protocol"
  | "browser_crashed"
  | "backend";

export interface ResponseHeader {
  readonly name: string;
  readonly value: string;
}

export interface ResponseMetadata {
  readonly status: number;
  readonly headers: readonly ResponseHeader[];
  header(name: string): string | undefined;
}

export class BrowserError extends Error {
  constructor(
    readonly kind: BrowserErrorKind,
    message: string,
    readonly url?: string,
    readonly status?: number,
    readonly response?: ResponseMetadata,
    readonly backend?: string,
    readonly code?: number,
  ) {
    super(message);
    this.name = "BrowserError";
  }

  get messageOrUndefined(): string | undefined {
    return this.message || undefined;
  }

  is_infrastructure(): boolean {
    return this.kind === "pool_closed" || this.kind === "connection_dead" ||
      this.kind === "browser_crashed" || this.kind === "backend";
  }

  is_transient_render_error(): boolean {
    if (this.kind === "not_html") return false;
    if (this.kind === "http_status") return this.status === 408 || this.status === 425 || this.status === 429 || (this.status ?? 0) >= 500;
    return true;
  }
}

export class RenderError extends Error {
  constructor(
    readonly error: BrowserError,
    readonly browser_generation: number | undefined,
    readonly diagnostics: RenderDiagnostics,
  ) {
    super(renderErrorMessage(error));
    this.name = "RenderError";
  }
}

function renderErrorMessage(error: BrowserError): string {
  if (error.kind === "http_status" && error.status !== undefined && error.url !== undefined) {
    return `HTTP ${error.status}: ${error.url}`;
  }
  if (error.kind === "not_html" && error.url !== undefined) {
    return `non-HTML: ${error.url} (${error.message})`;
  }
  if (error.kind === "connection_dead") {
    return `${error.backend ?? "chromium"} connection dead: ${error.message}`;
  }
  return error.message;
}

export interface ExtensionProvenance {
  readonly manifest_version: number;
  readonly name: string;
  readonly version: string;
  readonly content_hash: string;
}

export interface CaptureComponentProvenance {
  readonly name: string;
  readonly content_hash: string;
}

export interface BrowserProvenance {
  readonly native_compatibility: NativeCompatibilityMode;
  readonly instrumentation: BrowserInstrumentation;
  readonly launch_policy_verified: boolean;
  readonly generation: number;
  readonly product: string;
  readonly revision: string;
  readonly protocol_version: string;
  readonly user_agent: string;
  readonly js_version: string;
  readonly headless: boolean;
  readonly identity_mode: BrowserIdentityMode;
  readonly viewport_width: number;
  readonly viewport_height: number;
  readonly locale: string | undefined;
  readonly timezone: string | undefined;
  readonly launch_policy_hash: string;
  readonly capture_build_hash: string;
  readonly observed_extension_ids: readonly string[];
  readonly extensions: readonly ExtensionProvenance[];
  readonly capture_components: readonly CaptureComponentProvenance[];
}

export class ScriptHook {
  constructor(
    readonly id: string,
    readonly phase: HookPhase,
    readonly source: string,
    readonly failure_policy: HookFailurePolicy,
  ) {}
}

/** Construction and allowed_http_origins assignments throw TypeError for entries other than HTTP(S) origins with an optional root slash. */
export class NetworkAccessPolicy {
  block_unmatched_http: boolean;
  #allowedHttpOrigins: string[];
  #blockedHttpUrlPrefixes: string[];

  constructor(
    block_unmatched_http = false,
    allowed_http_origins: readonly string[] = [],
    blocked_http_url_prefixes: readonly string[] = [],
  ) {
    this.block_unmatched_http = block_unmatched_http;
    this.#allowedHttpOrigins = validateHttpOrigins(allowed_http_origins);
    this.#blockedHttpUrlPrefixes = [...blocked_http_url_prefixes];
  }

  get allowed_http_origins(): string[] { return [...this.#allowedHttpOrigins]; }
  set allowed_http_origins(value: readonly string[]) { this.#allowedHttpOrigins = validateHttpOrigins(value); }

  get blocked_http_url_prefixes(): string[] { return [...this.#blockedHttpUrlPrefixes]; }
  set blocked_http_url_prefixes(value: readonly string[]) { this.#blockedHttpUrlPrefixes = [...value]; }
}

function validateHttpOrigins(origins: readonly string[]): string[] {
  return origins.map((origin) => {
    if (!/^https?:\/\/[^\s/@?#\\]+\/?$/i.test(origin)) {
      throw new TypeError("allowed_http_origins entries must be HTTP(S) origins without credentials, path, query, or fragment");
    }
    new URL(origin);
    return origin;
  });
}

export class RenderPolicy {
  settle: number;
  render_timeout: number;
  scroll: boolean;
  load_deferred_before_frames: boolean;
  collect_assets: boolean;
  #ignoredTargetUrlPrefixes: string[];
  network_access: NetworkAccessPolicy;
  visual_stability: VisualStabilityMode;
  visual_stability_tolerance_bytes: number;
  #hooks: ScriptHook[];

  constructor(options: Partial<RenderPolicy> = {}) {
    this.settle = options.settle ?? 1.5;
    this.render_timeout = options.render_timeout ?? 120;
    this.scroll = options.scroll ?? true;
    this.load_deferred_before_frames = options.load_deferred_before_frames ?? true;
    this.collect_assets = options.collect_assets ?? true;
    this.#ignoredTargetUrlPrefixes = [...(options.ignored_target_url_prefixes ?? [])];
    this.network_access = options.network_access ?? new NetworkAccessPolicy();
    this.visual_stability = options.visual_stability ?? VisualStabilityMode.LAYOUT_ONLY;
    this.visual_stability_tolerance_bytes = options.visual_stability_tolerance_bytes ?? 0;
    this.#hooks = [...(options.hooks ?? [])];
  }

  get ignored_target_url_prefixes(): string[] { return [...this.#ignoredTargetUrlPrefixes]; }
  set ignored_target_url_prefixes(value: readonly string[]) { this.#ignoredTargetUrlPrefixes = [...value]; }

  get hooks(): ScriptHook[] { return [...this.#hooks]; }
  set hooks(value: readonly ScriptHook[]) { this.#hooks = [...value]; }

  stable_hash(): string {
    const visual = {
      layout_only: "LayoutOnly", strict_screenshot: "StrictScreenshot", disabled: "Disabled",
    }[this.visual_stability];
    let source = `schema=shadowdriver-render-policy-v1\\nsettle_ms=${Math.floor(this.settle * 1000)}\\nrender_timeout_ms=${Math.floor(this.render_timeout * 1000)}\\nscroll=${this.scroll}\\nload_deferred_before_frames=${this.load_deferred_before_frames}\\ncollect_assets=${this.collect_assets}\\nblock_unmatched_http=${this.network_access.block_unmatched_http}\\nvisual_stability=${visual}\\nvisual_stability_tolerance_bytes=${this.visual_stability_tolerance_bytes}`;
    for (const prefix of [...this.ignored_target_url_prefixes].sort(compareUtf8)) source += `\\nprefix=${prefix}`;
    for (const origin of [...this.network_access.allowed_http_origins].sort(compareUtf8)) source += `\\nallowed_http_origin=${origin}`;
    for (const prefix of [...this.network_access.blocked_http_url_prefixes].sort(compareUtf8)) source += `\\nblocked_http_url_prefix=${prefix}`;
    for (const hook of this.hooks) source += `\\nhook=${hook.id}|${hook.phase}|${hook.failure_policy}|${sha256HexSync(hook.source)}`;
    return sha256HexSync(source);
  }
}

function compareUtf8(left: string, right: string): number {
  const a = new TextEncoder().encode(left);
  const b = new TextEncoder().encode(right);
  for (let index = 0; index < Math.min(a.length, b.length); index++) {
    if (a[index] !== b[index]) return a[index]! - b[index]!;
  }
  return a.length - b.length;
}

export class BrowserCommonOptions {
  native_compatibility: NativeCompatibilityMode;
  instrumentation: BrowserInstrumentation;
  identity_mode: BrowserIdentityMode;
  headless: boolean;
  workers: number;
  settle: number;
  render_timeout: number;
  scroll: boolean;
  locale: string;
  timezone_id: string;
  load_deferred_before_frames: boolean;
  #documentStartHooks: string[];
  #preCaptureHooks: string[];
  http_only: boolean;
  collect_assets: boolean;
  body_concurrency_per_tab: number;
  #ignoredTargetUrlPrefixes: string[];
  tab_jitter: number;
  visual_stability: VisualStabilityMode;
  visual_stability_tolerance_bytes: number;

  constructor(options: Partial<BrowserCommonOptions> = {}) {
    this.native_compatibility = options.native_compatibility ?? NativeCompatibilityMode.DISABLED;
    this.instrumentation = options.instrumentation ?? BrowserInstrumentation.INSTRUMENTED_CAPTURE;
    this.identity_mode = options.identity_mode ?? BrowserIdentityMode.EMULATED;
    this.headless = options.headless ?? true;
    this.workers = options.workers ?? 1;
    this.settle = options.settle ?? 1.5;
    this.render_timeout = options.render_timeout ?? 120;
    this.scroll = options.scroll ?? true;
    this.locale = options.locale ?? "en-US";
    this.timezone_id = options.timezone_id ?? "America/Los_Angeles";
    this.load_deferred_before_frames = options.load_deferred_before_frames ?? true;
    this.#documentStartHooks = [...(options.document_start_hooks ?? [])];
    this.#preCaptureHooks = [...(options.pre_capture_hooks ?? [])];
    this.http_only = options.http_only ?? false;
    this.collect_assets = options.collect_assets ?? true;
    this.body_concurrency_per_tab = options.body_concurrency_per_tab ?? 4;
    this.#ignoredTargetUrlPrefixes = [...(options.ignored_target_url_prefixes ?? [])];
    this.tab_jitter = options.tab_jitter ?? 0;
    this.visual_stability = options.visual_stability ?? VisualStabilityMode.LAYOUT_ONLY;
    this.visual_stability_tolerance_bytes = options.visual_stability_tolerance_bytes ?? 0;
  }

  get document_start_hooks(): string[] { return [...this.#documentStartHooks]; }
  set document_start_hooks(value: readonly string[]) { this.#documentStartHooks = [...value]; }

  get pre_capture_hooks(): string[] { return [...this.#preCaptureHooks]; }
  set pre_capture_hooks(value: readonly string[]) { this.#preCaptureHooks = [...value]; }

  get ignored_target_url_prefixes(): string[] { return [...this.#ignoredTargetUrlPrefixes]; }
  set ignored_target_url_prefixes(value: readonly string[]) { this.#ignoredTargetUrlPrefixes = [...value]; }
}

export class ChromiumStartupEnvironment {
  native_compatibility: NativeCompatibilityMode;
  binary: string;
  profile_dir: string;
  port: number;
  headless: boolean;
  http_only: boolean;
  identity_mode: BrowserIdentityMode;
  #extensions: string[];
  #args: string[];

  constructor(options: {
    binary: string;
    profile_dir: string;
    port: number;
    headless: boolean;
    http_only: boolean;
    identity_mode?: BrowserIdentityMode;
    native_compatibility?: NativeCompatibilityMode;
    extensions?: readonly string[];
    args?: readonly string[];
  }) {
    this.binary = options.binary;
    this.profile_dir = options.profile_dir;
    this.port = options.port;
    this.headless = options.headless;
    this.http_only = options.http_only;
    this.native_compatibility = options.native_compatibility ?? NativeCompatibilityMode.DISABLED;
    this.identity_mode = options.identity_mode ?? BrowserIdentityMode.EMULATED;
    this.#extensions = [...(options.extensions ?? [])];
    this.#args = [...(options.args ?? [])];
  }

  get extensions(): string[] { return [...this.#extensions]; }
  set extensions(value: readonly string[]) { this.#extensions = [...value]; }

  get args(): string[] { return [...this.#args]; }
  set args(value: readonly string[]) { this.#args = [...value]; }

  get control_url(): string {
    return `http://127.0.0.1:${this.port}`;
  }
}

export class ChromiumBackendOptions {
  backend: "bctl" | "native" | undefined;
  binary: string;
  profile_dir: string;
  control_url: string | undefined;
  fresh_browser: boolean;
  #extensions: string[];
  stealth: boolean;
  debug_trace_dir: string | undefined;
  user_agent: string;
  startup_environment: ChromiumStartupEnvironment | undefined;

  constructor(options: Partial<ChromiumBackendOptions> = {}) {
    this.backend = options.backend;
    this.binary = options.binary ?? "";
    this.profile_dir = options.profile_dir ?? "";
    this.control_url = options.control_url;
    this.fresh_browser = options.fresh_browser ?? false;
    this.#extensions = [...(options.extensions ?? [])];
    this.stealth = options.stealth ?? true;
    this.debug_trace_dir = options.debug_trace_dir;
    this.user_agent = options.user_agent ?? "";
    this.startup_environment = options.startup_environment;
  }

  get extensions(): string[] { return [...this.#extensions]; }
  set extensions(value: readonly string[]) { this.#extensions = [...value]; }
}

export class BrowserOptions {
  constructor(
    readonly common = new BrowserCommonOptions(),
    readonly backend = new ChromiumBackendOptions(),
  ) {}
}

export class RenderRequest {
  constructor(readonly url: string, readonly policy: RenderPolicy) {}
}

export interface CollectedResponse {
  readonly url: string;
  readonly body: Uint8Array;
  readonly content_type: string;
  readonly source: string;
  readonly metadata: ResponseMetadata;
}

export interface StageTiming {
  readonly stage: RenderStage;
  readonly elapsed_ms: number;
}

export interface HookResult {
  readonly id: string;
  readonly phase: HookPhase;
  readonly source_hash: string;
  readonly elapsed_ms: number;
  readonly outcome: string;
  readonly result: string;
  readonly result_truncated: boolean;
  readonly error: string;
}

export interface NetworkObservation {
  readonly url: string;
  readonly resource_type: string;
  readonly status: number | undefined;
  readonly failed: boolean;
  readonly failure_reason: string;
  readonly from_cache: boolean;
  readonly body_collected: boolean;
  readonly body_collection_error?: string;
}

export interface PageFingerprint {
  readonly visible_text_sha256: string;
  readonly visible_text_simhash: bigint;
  readonly visible_text_bytes: number;
  readonly visible_text_words: number;
  readonly element_count: number;
  readonly link_count: number;
  readonly image_count: number;
  readonly loaded_image_count: number;
  readonly stylesheet_count: number;
  readonly control_count: number;
  readonly document_width: number;
  readonly document_height: number;
  readonly viewport_width: number;
  readonly viewport_height: number;
  readonly text_truncated: boolean;
}

export interface ActiveNetworkSnapshot {
  readonly session_id: string;
  readonly target_type: string;
  readonly frame_id: string;
  readonly resource_type: string;
  readonly url: string;
}

export interface HiddenContentBounds {
  readonly selector: string;
  readonly x: number;
  readonly y: number;
  readonly width: number;
  readonly height: number;
}

export interface StylesheetSnapshot {
  readonly url: string;
  readonly media: string;
  readonly disabled: boolean;
  readonly readable: boolean;
  readonly rule_count: number;
  readonly order: number;
}

export interface ReadinessSnapshot {
  readonly termination: string;
  readonly termination_reason: ReadinessReason;
  readonly dom_mutations: number;
  readonly last_mutation_ms: number;
  readonly pending_timers: number;
  readonly pending_intervals: number;
  readonly pending_idle_callbacks: number;
  readonly pending_animation_frames: number;
  readonly pending_network: number;
  readonly pending_images: number;
  readonly pending_videos: number;
  readonly pending_xhr: number;
  readonly pending_web_sockets: number;
  readonly pending_event_sources: number;
  readonly pending_custom_elements: number;
  readonly pending_fonts: number;
  readonly pending_microtasks: number;
  readonly cdp_active_requests: number;
  readonly cdp_open_streams: number;
  readonly cdp_seen_requests: number;
  readonly cdp_request_types: readonly string[];
  readonly lazy_strategies: readonly string[];
  readonly outstanding_lazy_observers: number;
  readonly active_network: readonly ActiveNetworkSnapshot[];
  readonly policy_changes: readonly string[];
  readonly content_elements: number;
  readonly control_elements: number;
  readonly overlay_elements: number;
  readonly loading_elements: number;
  readonly decorative_elements: number;
  readonly network_completed_requests: number;
  readonly network_failed_requests: number;
  readonly network_canceled_requests: number;
  readonly network_redirects: number;
  readonly navigation_count: number;
  readonly target_count: number;
  readonly frame_target_count: number;
  readonly worker_target_count: number;
  readonly service_worker_target_count: number;
  readonly extension_target_count: number;
  readonly detached_target_count: number;
  readonly stylesheet_count: number;
  readonly stylesheet_order: readonly string[];
  readonly stylesheet_details: readonly StylesheetSnapshot[];
  readonly unreadable_stylesheets: number;
  readonly hidden_content: number;
  readonly hidden_content_samples: readonly string[];
  readonly hidden_content_bounds: readonly HiddenContentBounds[];
  readonly component_finalizations: number;
  readonly activity_quiet_polls: number;
  readonly activity_deadline_ms: number;
  readonly stable_frames: number;
  readonly layout_shifts: number;
  readonly visual_capture_count: number;
  readonly visual_stable: boolean;
  readonly visual_width: number;
  readonly visual_height: number;
  readonly visual_hashes: readonly string[];
  readonly visual_layout_stable: boolean;
  readonly visual_layout_width: number;
  readonly visual_layout_height: number;
}

export interface RenderDiagnostics {
  readonly render_policy_hash: string;
  readonly stage_timings: readonly StageTiming[];
  readonly hook_results: readonly HookResult[];
  readonly network_observations: readonly NetworkObservation[];
  readonly network_observations_truncated: boolean;
  readonly total_network_observation_count: number;
  readonly fingerprint: PageFingerprint | undefined;
}

export interface RenderResult {
  readonly browser_generation: number;
  readonly html: string;
  readonly final_url: string;
  readonly title: string;
  readonly collected_responses: readonly CollectedResponse[];
  readonly document_metadata: ResponseMetadata;
  readonly canvas_data_uris: readonly string[];
  readonly readiness: ReadinessSnapshot;
  readonly diagnostics: RenderDiagnostics;
}

export interface ChromiumProcessStats {
  readonly process_type: string;
  readonly pid: number;
  readonly memory_bytes: number | undefined;
  readonly cpu_time_seconds: number | undefined;
  readonly rss_bytes: number | undefined;
}

export interface ChromiumTabStats {
  readonly target_id: string;
  readonly url: string;
  readonly heap_used_bytes: number | undefined;
  readonly heap_total_bytes: number | undefined;
  readonly documents: number | undefined;
  readonly nodes: number | undefined;
  readonly js_event_listeners: number | undefined;
}

export interface ChromiumTabStartupStats {
  readonly concurrency_limit: number;
  readonly started: number;
  readonly completed: number;
  readonly failed: number;
  readonly in_flight: number;
  readonly in_flight_high_water: number;
  readonly queue_wait_ns: number;
  readonly queue_wait_max_ns: number;
  readonly queue_wait_count: number;
  readonly target_create_ns: number;
  readonly target_create_max_ns: number;
  readonly target_create_count: number;
  readonly websocket_connect_ns: number;
  readonly websocket_connect_max_ns: number;
  readonly websocket_connect_count: number;
  readonly target_attach_ns: number;
  readonly target_attach_max_ns: number;
  readonly target_attach_count: number;
  readonly target_preparation_ns: number;
  readonly target_preparation_max_ns: number;
  readonly target_preparation_count: number;
}

export interface CdpCommandTimeout {
  readonly connection_id: number;
  readonly method: string;
  readonly response_body: boolean;
}

export interface CdpStats {
  readonly connections_created: number;
  readonly tab_connections_created: number;
  readonly live_connections: number;
  readonly live_connections_high_water: number;
  readonly commands_started: number;
  readonly commands_completed: number;
  readonly commands_timed_out: number;
  readonly response_body_commands_timed_out: number;
  readonly other_commands_timed_out: number;
  readonly pending_commands: number;
  readonly pending_commands_high_water: number;
  readonly pending_lock_contentions: number;
  readonly pending_lock_wait_ns: number;
  readonly pending_lock_max_wait_ns: number;
  readonly handler_lock_contentions: number;
  readonly handler_lock_wait_ns: number;
  readonly handler_lock_max_wait_ns: number;
  readonly messages_sent: number;
  readonly messages_received: number;
  readonly bytes_sent: number;
  readonly bytes_received: number;
  readonly largest_received_message_bytes: number;
  readonly write_queue_depth: number;
  readonly write_queue_high_water: number;
  readonly response_body_commands: number;
  readonly response_body_bytes: number;
  readonly response_body_in_flight: number;
  readonly response_body_in_flight_high_water: number;
  readonly json_parse_ns: number;
  readonly json_parse_max_ns: number;
  readonly dropped_responses: number;
  readonly dropped_events: number;
  readonly late_responses: number;
  readonly per_tab_body_in_flight_high_water: number;
  readonly command_timeouts: readonly CdpCommandTimeout[];
}

export interface ChromiumStats {
  readonly target_count: number;
  readonly page_target_count: number;
  readonly worker_target_count: number;
  readonly active_tab_count: number;
  readonly active_tab_high_water: number;
  readonly tab_startup: ChromiumTabStartupStats;
  readonly cdp: CdpStats;
  readonly open_fd_count: number | undefined;
  readonly processes: readonly ChromiumProcessStats[];
  readonly tabs: readonly ChromiumTabStats[];
}

export interface ChromiumLiveStats {
  readonly active_tab_count: number;
  readonly active_tab_high_water: number;
  readonly tab_startup: ChromiumTabStartupStats;
  readonly cdp: CdpStats;
  readonly browser_pid: number | undefined;
  readonly browser_cpu_seconds: number | undefined;
  readonly browser_rss_bytes: number | undefined;
  readonly browser_process_count: number;
  readonly browser_process_cpu_seconds: number | undefined;
  readonly browser_process_rss_bytes: number | undefined;
}

export const UBLOCK_ORIGIN_VERSION = "1.72.0";
