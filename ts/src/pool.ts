import { Effect } from "effect";
import { Browser, DEFAULT_USER_AGENT } from "./browser.ts";
import type { BrowserConnectOptions } from "./browser.ts";
import { CdpConnection, delay, isRecord, jsonArray, jsonNumber, jsonString, validateDuration } from "./cdp.ts";
import { run_effect, try_promise } from "./effect.ts";
import { sha256Hex } from "./hash.ts";
import {
  BrowserCommonOptions,
  BrowserError,
  BrowserOptions,
  ChromiumBackendOptions,
  HookFailurePolicy,
  HookPhase,
  NetworkAccessPolicy,
  ReadinessReason,
  RenderError,
  RenderPolicy,
  RenderRequest,
  RenderStage,
  ScriptHook,
  VisualStabilityMode,
} from "./types.ts";
import type {
  BrowserProvenance,
  CdpCommandTimeout,
  CdpStats,
  ChromiumLiveStats,
  ChromiumProcessStats,
  ChromiumStats,
  ChromiumTabStartupStats,
  ChromiumTabStats,
  CollectedResponse,
  HookResult,
  JSONValue,
  NetworkObservation,
  PageFingerprint,
  ReadinessSnapshot,
  RenderDiagnostics,
  RenderResult,
  ResponseHeader,
  ResponseMetadata,
  StageTiming,
} from "./types.ts";

interface MutableObservation {
  url: string;
  resource_type: string;
  status: number | undefined;
  failed: boolean;
  failure_reason: string;
  from_cache: boolean;
  body_collected: boolean;
}

interface ResponseInfo {
  url: string;
  content_type: string;
  metadata: ResponseMetadata;
  resource_type: string;
  from_cache: boolean;
}

interface FingerprintPayload {
  text: string;
  element_count: number;
  link_count: number;
  image_count: number;
  loaded_image_count: number;
  stylesheet_count: number;
  control_count: number;
  document_width: number;
  document_height: number;
  viewport_width: number;
  viewport_height: number;
}

type Mutable<T> = { -readonly [Key in keyof T]: T[Key] };

class Semaphore {
  readonly #limit: number;
  #active = 0;
  readonly #waiters: Array<() => void> = [];

  constructor(limit: number) {
    if (!Number.isSafeInteger(limit) || limit < 1) throw new RangeError("workers must be a positive integer");
    this.#limit = limit;
  }

  async acquire(): Promise<() => void> {
    if (this.#active >= this.#limit) await new Promise<void>((resolve) => this.#waiters.push(resolve));
    this.#active += 1;
    let released = false;
    return () => {
      if (released) return;
      released = true;
      this.#active -= 1;
      this.#waiters.shift()?.();
    };
  }
}

export class Pool {
  readonly #browser: Browser;
  readonly #common: BrowserCommonOptions;
  readonly #slots: Semaphore;
  readonly #startupStats: Mutable<ChromiumTabStartupStats>;
  #closed = false;
  #active = 0;
  #highWater = 0;
  #provenance: BrowserProvenance | undefined;

  private constructor(browser: Browser, common: BrowserCommonOptions) {
    this.#browser = browser;
    this.#common = common;
    this.#slots = new Semaphore(common.workers);
    this.#startupStats = zeroStartupStats(common.workers);
  }

  static async create(options: BrowserOptions): Promise<Pool> {
    const common = options.common;
    const backend = options.backend;
    const launchOptions: BrowserConnectOptions = {
      headless: common.headless,
      persistent: !backend.fresh_browser,
      stealth: backend.stealth,
      locale: common.locale,
      timezone_id: common.timezone_id,
      user_agent: backend.user_agent || DEFAULT_USER_AGENT,
    };
    if (backend.binary !== "") launchOptions.binary = backend.binary;
    if (backend.profile_dir !== "") launchOptions.profile_dir = backend.profile_dir;
    if (backend.control_url !== undefined) launchOptions.control_url = backend.control_url;
    if (backend.startup_environment !== undefined) launchOptions.startup_environment = backend.startup_environment;
    launchOptions.extensions = backend.extensions;
    launchOptions.fresh_browser = backend.fresh_browser;
    const browser = await Browser.connect(launchOptions);
    return new Pool(browser, common);
  }

  default_render_policy(): RenderPolicy {
    const hooks: ScriptHook[] = [
      ...this.#common.document_start_hooks.map((source, index) =>
        new ScriptHook(`legacy-document-start-${index}`, HookPhase.DOCUMENT_START, source, HookFailurePolicy.CONTINUE)
      ),
      ...this.#common.pre_capture_hooks.map((source, index) =>
        new ScriptHook(`legacy-before-capture-${index}`, HookPhase.BEFORE_CAPTURE, source, HookFailurePolicy.CONTINUE)
      ),
    ];
    return new RenderPolicy({
      settle: this.#common.settle,
      render_timeout: this.#common.render_timeout,
      scroll: this.#common.scroll,
      load_deferred_before_frames: this.#common.load_deferred_before_frames,
      collect_assets: this.#common.collect_assets,
      ignored_target_url_prefixes: this.#common.ignored_target_url_prefixes,
      network_access: new NetworkAccessPolicy(),
      visual_stability: this.#common.visual_stability,
      visual_stability_tolerance_bytes: this.#common.visual_stability_tolerance_bytes,
      hooks,
    });
  }

  async render(url: string, policy?: RenderPolicy): Promise<RenderResult> {
    return await this.render_with(new RenderRequest(url, policy ?? this.default_render_policy()));
  }

  async render_with(request: RenderRequest): Promise<RenderResult> {
    if (this.#closed) throw new BrowserError("pool_closed", "render pool is closed", request.url);
    validateDuration(request.policy.render_timeout, "render_timeout");
    const release = await this.#slots.acquire();
    const startedAt = performance.now();
    this.#active += 1;
    this.#highWater = Math.max(this.#highWater, this.#active);
    this.#startupStats.started += 1;
    this.#startupStats.in_flight = this.#active;
    this.#startupStats.in_flight_high_water = this.#highWater;
    let diagnostics = emptyDiagnostics(request.policy.stable_hash());
    try {
      const result = await run_effect(Effect.acquireUseRelease(
        try_promise(async () => {
          const createStartedAt = performance.now();
          const tab = await this.#browser.new_tab(undefined, true);
          this.#startupStats.target_create_count += 1;
          this.#startupStats.target_create_ns += elapsedNs(createStartedAt);
          return tab;
        }, normalizeError),
        (tab) => try_promise(async () => {
          const captured = await this.#capture(tab, request, startedAt);
          this.#startupStats.completed += 1;
          diagnostics = captured.diagnostics;
          this.#provenance = await this.#browser.provenance();
          return captured;
        }, normalizeError),
        (tab) => Effect.promise(() => tab.close().catch(() => undefined)),
      ));
      return result;
    } catch (error) {
      this.#startupStats.failed += 1;
      const browserError = toBrowserError(error, request.url);
      if (error instanceof RenderError) throw error;
      throw new RenderError(browserError, 1, diagnostics);
    } finally {
      this.#active -= 1;
      this.#startupStats.in_flight = this.#active;
      release();
    }
  }

  async #capture(tab: Awaited<ReturnType<Browser["new_tab"]>>, request: RenderRequest, startedAt: number): Promise<RenderResult> {
    const { url, policy } = request;
    const timings: StageTiming[] = [];
    const hookResults: HookResult[] = [];
    const observations: MutableObservation[] = [];
    const responseByRequest = new Map<string, ResponseInfo>();
    const responseByUrl = new Map<string, ResponseInfo>();
    const collectedResponses: CollectedResponse[] = [];
    const pendingBodyReads: Promise<void>[] = [];
    let documentMetadata = createMetadata(0, []);

    const responseReceived = tab._connection().on("Network.responseReceived", (params) => {
      if (!isRecord(params)) return;
      const requestId = jsonString(params, "requestId");
      const response = params.response;
      if (response === undefined || !isRecord(response)) return;
      const urlValue = jsonString(response, "url");
      const contentType = jsonString(response, "mimeType");
      const status = jsonNumber(response, "status");
      const headers = headersFromJson(response.headers);
      const metadata = createMetadata(status, headers);
      const info: ResponseInfo = {
        url: urlValue,
        content_type: contentType,
        metadata,
        resource_type: jsonString(params, "type"),
        from_cache: response.fromDiskCache === true || response.fromServiceWorker === true,
      };
      if (requestId !== "") responseByRequest.set(requestId, info);
      responseByUrl.set(urlValue, info);
      const observation: MutableObservation = {
        url: urlValue,
        resource_type: info.resource_type,
        status,
        failed: false,
        failure_reason: "",
        from_cache: info.from_cache,
        body_collected: false,
      };
      observations.push(observation);
      if (info.resource_type === "Document" && urlValue === url) documentMetadata = metadata;
    }, tab._sessionId());
    const loadingFinished = tab._connection().on("Network.loadingFinished", (params) => {
      if (!policy.collect_assets || !isRecord(params)) return;
      const requestId = jsonString(params, "requestId");
      const info = responseByRequest.get(requestId);
      if (info === undefined || info.resource_type === "Document" || info.from_cache) return;
      const task = (async () => {
        try {
          const bodyResult = await tab.command("Network.getResponseBody", { requestId });
          if (!isRecord(bodyResult)) return;
          const text = jsonString(bodyResult, "body");
          const base64Encoded = bodyResult.base64Encoded === true;
          const body = base64Encoded ? decodeBase64(text) : new TextEncoder().encode(text);
          const response: CollectedResponse = {
            url: info.url,
            body,
            content_type: info.content_type,
            source: "cdp",
            metadata: info.metadata,
          };
          collectedResponses.push(response);
          const observation = observations.find((item) => item.url === info.url && item.resource_type === info.resource_type);
          if (observation !== undefined) observation.body_collected = true;
        } catch {
          // Chromium may discard a body before the collection command is served.
        }
      })();
      pendingBodyReads.push(task);
      return task;
    }, tab._sessionId());
    const loadingFailed = tab._connection().on("Network.loadingFailed", (params) => {
      if (!isRecord(params)) return;
      const requestId = jsonString(params, "requestId");
      const info = responseByRequest.get(requestId);
      if (info === undefined) return;
      const observation = observations.find((item) => item.url === info.url && item.resource_type === info.resource_type);
      if (observation !== undefined) {
        observation.failed = true;
        observation.failure_reason = jsonString(params, "errorText");
      }
    }, tab._sessionId());

    try {
      const docHooks = policy.hooks.filter((hook) => hook.phase === HookPhase.DOCUMENT_START);
      for (const hook of docHooks) {
        const hookStarted = performance.now();
        try {
          await tab.command("Page.addScriptToEvaluateOnNewDocument", { source: hook.source });
          hookResults.push(makeHookResult(hook, "registered", elapsedMs(hookStarted), ""));
        } catch (error) {
          const message = error instanceof Error ? error.message : String(error);
          hookResults.push(makeHookResult(hook, "failed", elapsedMs(hookStarted), message));
          if (hook.failure_policy === HookFailurePolicy.FAIL_RENDER) throw new BrowserError("protocol", `hook ${hook.id} failed: ${message}`, url);
        }
      }

      const navStart = performance.now();
      await tab.navigate(url, "none", policy.render_timeout);
      timings.push({ stage: RenderStage.NAVIGATION, elapsed_ms: elapsedMs(navStart) });
      const settleStart = performance.now();
      await tab.ready(policy.render_timeout);
      if (policy.settle > 0) await delay(policy.settle * 1000);
      timings.push({ stage: RenderStage.INITIAL_SETTLE, elapsed_ms: elapsedMs(settleStart) });

      for (const hook of policy.hooks.filter((item) => item.phase === HookPhase.AFTER_INITIAL_SETTLE)) {
        await runHook(tab, hook, url, hookResults);
      }
      if (policy.scroll) {
        const scrollStart = performance.now();
        await tab.evaluate(`(() => { const height = Math.max(document.body?.scrollHeight || 0, document.documentElement?.scrollHeight || 0); for (let y = 0; y < height; y += Math.max(320, innerHeight * 0.8)) { scrollTo(0, y); } scrollTo(0, 0); })()`);
        await tab.ready(Math.min(policy.render_timeout, 15));
        timings.push({ stage: RenderStage.SCROLL, elapsed_ms: elapsedMs(scrollStart) });
      }
      if (policy.load_deferred_before_frames) {
        const deferredStart = performance.now();
        await tab.evaluate(`(() => {
          for (const element of document.querySelectorAll("img[loading=lazy], iframe[loading=lazy]")) element.loading = "eager";
          for (const image of document.images) { if (image.dataset.src) image.src = image.dataset.src; if (image.dataset.srcset) image.srcset = image.dataset.srcset; }
        })()`);
        await tab.ready(Math.min(policy.render_timeout, 15));
        timings.push({ stage: RenderStage.DEFERRED_HYDRATION, elapsed_ms: elapsedMs(deferredStart) });
      }
      for (const hook of policy.hooks.filter((item) => item.phase === HookPhase.BEFORE_CAPTURE)) {
        await runHook(tab, hook, url, hookResults);
      }

      const captureStart = performance.now();
      const capture = await tab.evaluate(`(() => ({
        html: document.documentElement ? document.documentElement.outerHTML : "",
        final_url: location.href,
        title: document.title || "",
        canvas_data_uris: Array.from(document.querySelectorAll("canvas"), canvas => { try { return canvas.toDataURL("image/png"); } catch { return ""; } }).filter(Boolean),
        fingerprint: {
          text: document.body?.innerText || "",
          element_count: document.querySelectorAll("*").length,
          link_count: document.querySelectorAll("a[href]").length,
          image_count: document.images.length,
          loaded_image_count: Array.from(document.images).filter(image => image.complete && image.naturalWidth > 0).length,
          stylesheet_count: document.styleSheets.length,
          control_count: document.querySelectorAll("input, select, textarea, button").length,
          document_width: Math.max(document.documentElement?.scrollWidth || 0, document.body?.scrollWidth || 0),
          document_height: Math.max(document.documentElement?.scrollHeight || 0, document.body?.scrollHeight || 0),
          viewport_width: innerWidth,
          viewport_height: innerHeight
        }
      }))()`);
      timings.push({ stage: RenderStage.SERIALIZATION, elapsed_ms: elapsedMs(captureStart) });
      const captured = asCapture(capture);
      const fingerprint = await makeFingerprint(captured.fingerprint);

      await delay(20);
      const bodyDrainStart = performance.now();
      await Promise.allSettled(pendingBodyReads);
      timings.push({ stage: RenderStage.NETWORK_DRAIN, elapsed_ms: elapsedMs(bodyDrainStart) });
      const documentInfo = responseByUrl.get(url);
      if (documentInfo !== undefined) documentMetadata = documentInfo.metadata;
      if (documentMetadata.status >= 400) {
        throw new BrowserError("http_status", `HTTP ${documentMetadata.status} for ${url}`, url, documentMetadata.status, documentMetadata);
      }
      const contentType = documentMetadata.header("content-type") ?? "";
      if (contentType !== "" && !/text\/html|application\/xhtml\+xml/i.test(contentType)) {
        throw new BrowserError("not_html", `response is not HTML: ${contentType}`, url, documentMetadata.status, documentMetadata);
      }
      const resultDiagnostics: RenderDiagnostics = {
        render_policy_hash: policy.stable_hash(),
        stage_timings: [...timings, { stage: RenderStage.FINGERPRINT, elapsed_ms: 0 }],
        hook_results: hookResults,
        network_observations: observations.slice(0, 10_000).map(freezeObservation),
        network_observations_truncated: observations.length > 10_000,
        total_network_observation_count: observations.length,
        fingerprint,
      };
      const readiness = makeReadiness(
        ReadinessReason.STABLE,
        observations,
        collectedResponses.length,
        captured.fingerprint,
      );
      return {
        browser_generation: 1,
        html: captured.html,
        final_url: captured.final_url,
        title: captured.title,
        collected_responses: collectedResponses,
        document_metadata: documentMetadata,
        canvas_data_uris: captured.canvas_data_uris,
        readiness,
        diagnostics: resultDiagnostics,
      };
    } finally {
      responseReceived();
      loadingFinished();
      loadingFailed();
    }
  }

  async provenance(): Promise<BrowserProvenance> {
    this.#provenance ??= await this.#browser.provenance();
    return this.#provenance;
  }

  provenance_for_generation(generation: number): BrowserProvenance | undefined {
    return generation === this.#provenance?.generation ? this.#provenance : undefined;
  }

  async set_cookies_file(path: string): Promise<void> {
    const content = await Deno.readTextFile(path);
    let parsed: unknown;
    try {
      parsed = JSON.parse(content) as unknown;
    } catch {
      parsed = parseNetscapeCookies(content);
    }
    if (!isJSONValue(parsed)) throw new TypeError("cookie file is not valid JSON or a Netscape cookie export");
    await this.set_cookies(parsed);
  }

  async set_cookies(cookies: JSONValue): Promise<void> {
    let values: JSONValue[];
    if (Array.isArray(cookies)) values = cookies;
    else if (isRecord(cookies) && Array.isArray(cookies.cookies)) values = cookies.cookies;
    else throw new TypeError("cookies must be an array or an object containing a cookies array");
    await this.#browser.command("Storage.setCookies", { cookies: values });
  }

  async chromium_stats(): Promise<ChromiumStats | undefined> {
    try {
      const result = await this.#browser.command("Target.getTargets");
      const targets = jsonArray(result, "targetInfos").filter(isRecord);
      const pageTargets = targets.filter((target) => target.type === "page");
      const processes: ChromiumProcessStats[] = [];
      try {
        const processInfo = await this.#browser.command("SystemInfo.getProcessInfo");
        for (const item of jsonArray(processInfo, "processInfo")) {
          if (!isRecord(item)) continue;
          processes.push({
            process_type: jsonString(item, "type"),
            pid: jsonNumber(item, "id"),
            memory_bytes: undefined,
            cpu_time_seconds: undefined,
            rss_bytes: undefined,
          });
        }
      } catch {
        // Older Chromium releases do not expose process telemetry.
      }
      return {
        target_count: targets.length,
        page_target_count: pageTargets.length,
        worker_target_count: targets.filter((target) => target.type === "worker" || target.type === "service_worker").length,
        active_tab_count: this.#active,
        active_tab_high_water: this.#highWater,
        tab_startup: this.#startupStats,
        cdp: zeroCdpStats(),
        open_fd_count: undefined,
        processes,
        tabs: pageTargets.map((target) => ({
          target_id: jsonString(target, "targetId"),
          url: jsonString(target, "url"),
          heap_used_bytes: undefined,
          heap_total_bytes: undefined,
          documents: undefined,
          nodes: undefined,
          js_event_listeners: undefined,
        })),
      };
    } catch {
      return undefined;
    }
  }

  async chromium_live_stats(): Promise<ChromiumLiveStats> {
    return {
      active_tab_count: this.#active,
      active_tab_high_water: this.#highWater,
      tab_startup: this.#startupStats,
      cdp: zeroCdpStats(),
      browser_pid: undefined,
      browser_cpu_seconds: undefined,
      browser_rss_bytes: undefined,
      browser_process_count: 0,
      browser_process_cpu_seconds: undefined,
      browser_process_rss_bytes: undefined,
    };
  }

  async terminate(): Promise<void> {
    if (this.#closed) return;
    this.#closed = true;
    await this.#browser.close(true);
  }

  force_terminate(): void {
    this.#browser.force_terminate();
    this.#closed = true;
  }
}

function isJSONValue(value: unknown): value is JSONValue {
  if (value === null || typeof value === "string" || typeof value === "boolean") return true;
  if (typeof value === "number") return Number.isFinite(value);
  if (Array.isArray(value)) return value.every(isJSONValue);
  if (typeof value === "object" && value !== null) return Object.values(value).every(isJSONValue);
  return false;
}

function parseNetscapeCookies(content: string): JSONValue[] {
  const cookies: JSONValue[] = [];
  for (const line of content.split(/\r?\n/)) {
    if (line === "" || line.startsWith("# ") || line.startsWith("#HttpOnly_")) {
      if (!line.startsWith("#HttpOnly_")) continue;
    }
    const fields = line.replace(/^#HttpOnly_/, "").split("\t");
    if (fields.length !== 7) continue;
    const [domain, includeSubdomains, path, secure, expires, name, value] = fields;
    if (domain === undefined || includeSubdomains === undefined || path === undefined || secure === undefined || expires === undefined || name === undefined || value === undefined) continue;
    cookies.push({
      domain: domain.startsWith(".") ? domain : includeSubdomains === "TRUE" ? `.${domain}` : domain,
      path,
      secure: secure === "TRUE",
      expires: Number(expires),
      name,
      value,
    });
  }
  return cookies;
}

function asCapture(value: JSONValue): {
  html: string;
  final_url: string;
  title: string;
  canvas_data_uris: string[];
  fingerprint: FingerprintPayload;
} {
  const empty: FingerprintPayload = {
    text: "",
    element_count: 0,
    link_count: 0,
    image_count: 0,
    loaded_image_count: 0,
    stylesheet_count: 0,
    control_count: 0,
    document_width: 0,
    document_height: 0,
    viewport_width: 0,
    viewport_height: 0,
  };
  const fingerprint = isRecord(value) ? value.fingerprint : undefined;
  return {
    html: jsonString(value, "html"),
    final_url: jsonString(value, "final_url"),
    title: jsonString(value, "title"),
    canvas_data_uris: jsonArray(value, "canvas_data_uris").filter((entry): entry is string => typeof entry === "string"),
    fingerprint: {
      ...empty,
      text: jsonString(fingerprint ?? null, "text"),
      element_count: jsonNumber(fingerprint ?? null, "element_count"),
      link_count: jsonNumber(fingerprint ?? null, "link_count"),
      image_count: jsonNumber(fingerprint ?? null, "image_count"),
      loaded_image_count: jsonNumber(fingerprint ?? null, "loaded_image_count"),
      stylesheet_count: jsonNumber(fingerprint ?? null, "stylesheet_count"),
      control_count: jsonNumber(fingerprint ?? null, "control_count"),
      document_width: jsonNumber(fingerprint ?? null, "document_width"),
      document_height: jsonNumber(fingerprint ?? null, "document_height"),
      viewport_width: jsonNumber(fingerprint ?? null, "viewport_width"),
      viewport_height: jsonNumber(fingerprint ?? null, "viewport_height"),
    },
  };
}

async function makeFingerprint(payload: FingerprintPayload): Promise<PageFingerprint> {
  const text = payload.text;
  const words = text.match(/\S+/gu) ?? [];
  const visible_text_simhash = simhash(words);
  return {
    visible_text_sha256: await sha256Hex(text),
    visible_text_simhash,
    visible_text_bytes: new TextEncoder().encode(text).length,
    visible_text_words: words.length,
    element_count: payload.element_count,
    link_count: payload.link_count,
    image_count: payload.image_count,
    loaded_image_count: payload.loaded_image_count,
    stylesheet_count: payload.stylesheet_count,
    control_count: payload.control_count,
    document_width: payload.document_width,
    document_height: payload.document_height,
    viewport_width: payload.viewport_width,
    viewport_height: payload.viewport_height,
    text_truncated: false,
  };
}

function simhash(words: readonly string[]): bigint {
  if (words.length === 0) return 0n;
  const weights = new Array<number>(64).fill(0);
  for (const word of words) {
    let hash = 0xcbf29ce484222325n;
    for (const byte of new TextEncoder().encode(word.toLowerCase())) {
      hash ^= BigInt(byte);
      hash = BigInt.asUintN(64, hash * 0x100000001b3n);
    }
    for (let bit = 0; bit < 64; bit++) weights[bit] = weights[bit]! + ((hash >> BigInt(bit)) & 1n ? 1 : -1);
  }
  let result = 0n;
  for (let bit = 0; bit < 64; bit++) if (weights[bit]! >= 0) result |= 1n << BigInt(bit);
  return result;
}

function makeReadiness(
  reason: ReadinessReason,
  observations: readonly MutableObservation[],
  bodyCount: number,
  fingerprint: FingerprintPayload,
): ReadinessSnapshot {
  const completed = observations.filter((item) => !item.failed).length;
  const failed = observations.filter((item) => item.failed).length;
  const imageCount = observations.filter((item) => item.resource_type === "Image").length;
  return {
    termination: reason === ReadinessReason.STABLE ? "stable" : "deadline",
    termination_reason: reason,
    dom_mutations: 0,
    last_mutation_ms: 0,
    pending_timers: 0,
    pending_intervals: 0,
    pending_idle_callbacks: 0,
    pending_animation_frames: 0,
    pending_network: 0,
    pending_images: 0,
    pending_videos: 0,
    pending_xhr: 0,
    pending_web_sockets: 0,
    pending_event_sources: 0,
    pending_custom_elements: 0,
    pending_fonts: 0,
    pending_microtasks: 0,
    cdp_active_requests: 0,
    cdp_open_streams: 0,
    cdp_seen_requests: observations.length,
    cdp_request_types: unique(observations.map((item) => item.resource_type)),
    lazy_strategies: [],
    outstanding_lazy_observers: 0,
    active_network: [],
    policy_changes: [],
    content_elements: fingerprint.element_count,
    control_elements: fingerprint.control_count,
    overlay_elements: 0,
    loading_elements: 0,
    decorative_elements: 0,
    network_completed_requests: completed,
    network_failed_requests: failed,
    network_canceled_requests: observations.filter((item) => item.failure_reason.toLowerCase().includes("cancel")).length,
    network_redirects: observations.filter((item) => item.status !== undefined && item.status >= 300 && item.status < 400).length,
    navigation_count: 1,
    target_count: 1,
    frame_target_count: 1,
    worker_target_count: 0,
    service_worker_target_count: 0,
    extension_target_count: 0,
    detached_target_count: 0,
    stylesheet_count: fingerprint.stylesheet_count,
    stylesheet_order: [],
    stylesheet_details: [],
    unreadable_stylesheets: 0,
    hidden_content: 0,
    hidden_content_samples: [],
    hidden_content_bounds: [],
    component_finalizations: 0,
    activity_quiet_polls: 0,
    activity_deadline_ms: 0,
    stable_frames: 0,
    layout_shifts: 0,
    visual_capture_count: 0,
    visual_stable: true,
    visual_width: fingerprint.document_width,
    visual_height: fingerprint.document_height,
    visual_hashes: [],
    visual_layout_stable: true,
    visual_layout_width: fingerprint.document_width,
    visual_layout_height: fingerprint.document_height,
  };
}

function emptyDiagnostics(policyHash: string): RenderDiagnostics {
  return {
    render_policy_hash: policyHash,
    stage_timings: [],
    hook_results: [],
    network_observations: [],
    network_observations_truncated: false,
    total_network_observation_count: 0,
    fingerprint: undefined,
  };
}

function createMetadata(status: number, headers: readonly ResponseHeader[]): ResponseMetadata {
  const normalized = headers.map((header) => ({ name: header.name, value: header.value }));
  return {
    status,
    headers: normalized,
    header(name: string): string | undefined {
      return normalized.find((header) => header.name.toLowerCase() === name.toLowerCase())?.value;
    },
  };
}

function headersFromJson(value: JSONValue | undefined): ResponseHeader[] {
  if (value === undefined || !isRecord(value)) return [];
  const headers: ResponseHeader[] = [];
  for (const [name, field] of Object.entries(value)) {
    if (typeof field === "string") headers.push({ name, value: field });
    else if (Array.isArray(field)) headers.push({ name, value: field.filter((item): item is string => typeof item === "string").join(", ") });
  }
  return headers;
}

function decodeBase64(value: string): Uint8Array {
  const binary = atob(value);
  const result = new Uint8Array(binary.length);
  for (let index = 0; index < binary.length; index++) result[index] = binary.charCodeAt(index);
  return result;
}

function freezeObservation(value: MutableObservation): NetworkObservation {
  return { ...value };
}

function makeHookResult(hook: ScriptHook, outcome: string, elapsed_ms: number, error: string): HookResult {
  return {
    id: hook.id,
    phase: hook.phase,
    source_hash: "",
    elapsed_ms,
    outcome,
    result: "",
    result_truncated: false,
    error,
  };
}

async function runHook(tab: Awaited<ReturnType<Browser["new_tab"]>>, hook: ScriptHook, url: string, results: HookResult[]): Promise<void> {
  const started = performance.now();
  try {
    const source = `((async () => { ${hook.source}\n })())`;
    const result = await tab.evaluate(source);
    results.push({
      id: hook.id,
      phase: hook.phase,
      source_hash: await sha256Hex(hook.source),
      elapsed_ms: elapsedMs(started),
      outcome: "ok",
      result: typeof result === "string" ? result.slice(0, 4096) : JSON.stringify(result),
      result_truncated: typeof result === "string" && result.length > 4096,
      error: "",
    });
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    results.push({
      id: hook.id,
      phase: hook.phase,
      source_hash: await sha256Hex(hook.source),
      elapsed_ms: elapsedMs(started),
      outcome: "failed",
      result: "",
      result_truncated: false,
      error: message,
    });
    if (hook.failure_policy === HookFailurePolicy.FAIL_RENDER) {
      throw new BrowserError("protocol", `hook ${hook.id} failed at ${url}: ${message}`, url);
    }
  }
}

function unique(values: readonly string[]): string[] {
  return [...new Set(values)];
}

function elapsedMs(startedAt: number): number {
  return Math.max(0, Math.round(performance.now() - startedAt));
}

function elapsedNs(startedAt: number): number {
  return elapsedMs(startedAt) * 1_000_000;
}

function toBrowserError(error: unknown, url: string): BrowserError {
  if (error instanceof BrowserError) return error;
  return new BrowserError("protocol", error instanceof Error ? error.message : String(error), url);
}

function normalizeError(error: unknown): Error {
  return error instanceof Error ? error : new Error(String(error));
}

function zeroStartupStats(concurrency_limit: number): ChromiumTabStartupStats {
  return {
    concurrency_limit,
    started: 0,
    completed: 0,
    failed: 0,
    in_flight: 0,
    in_flight_high_water: 0,
    queue_wait_ns: 0,
    queue_wait_max_ns: 0,
    queue_wait_count: 0,
    target_create_ns: 0,
    target_create_max_ns: 0,
    target_create_count: 0,
    websocket_connect_ns: 0,
    websocket_connect_max_ns: 0,
    websocket_connect_count: 0,
    target_attach_ns: 0,
    target_attach_max_ns: 0,
    target_attach_count: 0,
    target_preparation_ns: 0,
    target_preparation_max_ns: 0,
    target_preparation_count: 0,
  };
}

function zeroCdpStats(): CdpStats {
  return {
    connections_created: 1,
    tab_connections_created: 0,
    live_connections: 1,
    live_connections_high_water: 1,
    commands_started: 0,
    commands_completed: 0,
    commands_timed_out: 0,
    response_body_commands_timed_out: 0,
    other_commands_timed_out: 0,
    pending_commands: 0,
    pending_commands_high_water: 0,
    pending_lock_contentions: 0,
    pending_lock_wait_ns: 0,
    pending_lock_max_wait_ns: 0,
    handler_lock_contentions: 0,
    handler_lock_wait_ns: 0,
    handler_lock_max_wait_ns: 0,
    messages_sent: 0,
    messages_received: 0,
    bytes_sent: 0,
    bytes_received: 0,
    largest_received_message_bytes: 0,
    write_queue_depth: 0,
    write_queue_high_water: 0,
    response_body_commands: 0,
    response_body_bytes: 0,
    response_body_in_flight: 0,
    response_body_in_flight_high_water: 0,
    json_parse_ns: 0,
    json_parse_max_ns: 0,
    dropped_responses: 0,
    dropped_events: 0,
    late_responses: 0,
    per_tab_body_in_flight_high_water: 0,
    command_timeouts: [] as CdpCommandTimeout[],
  };
}

export { BrowserCommonOptions, BrowserOptions, ChromiumBackendOptions, RenderPolicy, RenderRequest };
