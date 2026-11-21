import { mkdir, readFile, writeFile } from "node:fs/promises";
import { Effect } from "effect";
import { BROWSER_CHROMIUM_SNAPSHOT, BROWSER_LIVE_SNAPSHOT, BROWSER_NEW_TAB_WITH_STARTUP_TELEMETRY, Browser, DEFAULT_USER_AGENT, browser_recovery_state, rejectBctlFileUrl } from "./browser.ts";
import type { BrowserConnectOptions } from "./browser.ts";
import { CdpConnection, delay, ensureBrowserError, isRecord, jsonArray, jsonNumber, jsonString, validateDuration } from "./cdp.ts";
import { run_effect, try_promise } from "./effect.ts";
import { sha256Hex, sha256HexSync } from "./hash.ts";
import { Semaphore } from "./semaphore.ts";
import { Fetch, Network, Page, Storage, Target } from "./protocol.generated.ts";
import { DOM_SETTLE, FINAL_READINESS, FINGERPRINT, FORCE_LAZY, PRE_CAPTURE, PRELOAD, SCROLL, SERIALIZE } from "./browser_scripts.generated.ts";
import { boundedText, parseCapture, parseFingerprint } from "./capture.ts";
import { snapshotPolicy } from "./policy.ts";
import { captureVisual } from "./visual.ts";
import { RenderTrace } from "./debug_trace.ts";
import {
  BackendError,
  BrowserCommonOptions,
  BrowserInstrumentation,
  BrowserCrashedError,
  BrowserError,
  BrowserOptions,
  ChromiumBackendOptions,
  ChromiumStartupEnvironment,
  HookFailurePolicy,
  HookPhase,
  NetworkAccessPolicy,
  ProtocolError,
  ReadinessReason,
  RenderError,
  RenderPolicy,
  RenderRequest,
  RenderStage,
  ScriptHook,
} from "./types.ts";
import type {
  BrowserProvenance,
  ChromiumLiveStats,
  ChromiumStats,
  ChromiumTabStartupStats,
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
  body_collection_error?: string;
}

interface ResponseInfo {
  observation: MutableObservation;
  sessionId: string;
  url: string;
  frame_id: string;
  content_type: string;
  metadata: ResponseMetadata;
  resource_type: string;
}

class IncompleteDocumentNavigationError extends BrowserError {
  constructor(url: string) {
    super("connection_dead", "page did not reach a complete HTTP document after navigation", url, undefined, undefined, "chromium");
  }
}

type Mutable<T> = { -readonly [Key in keyof T]: T[Key] };

type StartupTimingStage = "queue_wait" | "target_create" | "websocket_connect" | "target_attach" | "target_preparation";

const NETWORK_IDLE_MS = 200;
const NETWORK_IDLE_MAX_WAIT_MS = 5_000;
const NETWORK_REQUEST_MAX_AGE_MS = 10_000;
const NETWORK_IDLE_POLL_MS = 100;
const DEFAULT_TAB_STARTUP_CONCURRENCY = 8;

function recordStartupTiming(stats: Mutable<ChromiumTabStartupStats>, stage: StartupTimingStage, durationNs: number): void {
  switch (stage) {
    case "queue_wait":
      stats.queue_wait_ns += durationNs;
      stats.queue_wait_max_ns = Math.max(stats.queue_wait_max_ns, durationNs);
      stats.queue_wait_count++;
      return;
    case "target_create":
      stats.target_create_ns += durationNs;
      stats.target_create_max_ns = Math.max(stats.target_create_max_ns, durationNs);
      stats.target_create_count++;
      return;
    case "websocket_connect":
      stats.websocket_connect_ns += durationNs;
      stats.websocket_connect_max_ns = Math.max(stats.websocket_connect_max_ns, durationNs);
      stats.websocket_connect_count++;
      return;
    case "target_attach":
      stats.target_attach_ns += durationNs;
      stats.target_attach_max_ns = Math.max(stats.target_attach_max_ns, durationNs);
      stats.target_attach_count++;
      return;
    case "target_preparation":
      stats.target_preparation_ns += durationNs;
      stats.target_preparation_max_ns = Math.max(stats.target_preparation_max_ns, durationNs);
      stats.target_preparation_count++;
      return;
  }
}

export class Pool {
  #browser: Browser;
  readonly #browserOptions: BrowserConnectOptions;
  readonly #common: BrowserCommonOptions;
  readonly #debugTraceDir: string | undefined;
  readonly #slots: Semaphore;
  readonly #startupSlots: Semaphore;
  readonly #startupStats: Mutable<ChromiumTabStartupStats>;
  readonly #renderControllers = new Set<AbortController>();
  readonly #provenanceByGeneration = new Map<number, BrowserProvenance>();
  #closed = false;
  #active = 0;
  #highWater = 0;
  #provenance: BrowserProvenance | undefined;
  #browserGeneration = 1;
  #browserRecovery: Promise<void> | undefined;

  private constructor(browser: Browser, browserOptions: BrowserConnectOptions, common: BrowserCommonOptions, debugTraceDir: string | undefined, provenance: BrowserProvenance) {
    this.#browser = browser;
    this.#browserOptions = browserOptions;
    this.#common = common;
    this.#debugTraceDir = debugTraceDir;
    this.#slots = new Semaphore(common.workers);
    const startupConcurrency = tabStartupConcurrency(common.workers);
    this.#startupSlots = new Semaphore(startupConcurrency);
    this.#startupStats = zeroStartupStats(startupConcurrency);
    this.#browserGeneration = provenance.generation;
    this.#provenance = provenance;
    this.#provenanceByGeneration.set(provenance.generation, provenance);
  }

  static async create(options: BrowserOptions): Promise<Pool> {
    const common = new BrowserCommonOptions(options.common);
    if (common.instrumentation === BrowserInstrumentation.PASSIVE) {
      throw new BackendError("Pool rendering requires instrumented capture; use Browser for passive automation");
    }
    if (!Number.isSafeInteger(common.workers) || common.workers < 1) throw new RangeError("workers must be a positive integer");
    const backend = options.backend;
    if (!Number.isSafeInteger(common.body_concurrency_per_tab) || common.body_concurrency_per_tab < 1) throw new RangeError("body_concurrency_per_tab must be a positive integer");
    validateDuration(common.tab_jitter, "tab_jitter");
    const launchOptions: BrowserConnectOptions = {
      headless: common.headless,
      http_only: common.http_only,
      identity_mode: common.identity_mode,
      instrumentation: common.instrumentation,
      native_compatibility: common.native_compatibility,
      persistent: !backend.fresh_browser,
      stealth: backend.stealth,
      locale: common.locale,
      timezone_id: common.timezone_id,
      user_agent: backend.user_agent || DEFAULT_USER_AGENT,
      load_deferred_before_frames: common.load_deferred_before_frames,
      collect_assets: common.collect_assets,
    };
    if (backend.backend !== undefined) launchOptions.backend = backend.backend;
    if (backend.binary !== "") launchOptions.binary = backend.binary;
    if (backend.profile_dir !== "") launchOptions.profile_dir = backend.profile_dir;
    if (backend.control_url !== undefined) launchOptions.control_url = backend.control_url;
    if (backend.startup_environment !== undefined) launchOptions.startup_environment = backend.startup_environment;
    launchOptions.extensions = backend.extensions;
    launchOptions.fresh_browser = backend.fresh_browser;
    const browserOptions = snapshotBrowserConnectOptions(launchOptions);
    let browser: Browser;
    try { browser = await Browser.connect(browserOptions); }
    catch (error) { throw browserAcquisitionError(error); }
    let provenance: BrowserProvenance;
    try { provenance = await browser.provenance(); }
    catch (error) {
      try { await browser.close(true); }
      catch (cleanupError) { throw new AggregateError([error, cleanupError], "Pool creation and Chromium cleanup both failed"); }
      throw browserAcquisitionError(error);
    }
    return new Pool(browser, browserOptions, common, backend.debug_trace_dir, provenance);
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

  async render_with(input: RenderRequest): Promise<RenderResult> {
    const request = new RenderRequest(input.url, snapshotPolicy(input.policy));
    if (this.#browser._usesBctl()) rejectBctlFileUrl(request.url);
    validateDuration(request.policy.render_timeout, "render_timeout");
    validateDuration(request.policy.settle, "settle");
    const controller = new AbortController();
    this.#renderControllers.add(controller);
    const deadline = setTimeout(() => controller.abort(new BrowserError("timeout", `Chromium render timed out after ${request.policy.render_timeout}s`, request.url, undefined, undefined, "chromium")), Math.min(request.policy.render_timeout * 1000, 2_147_483_647));
    let release: (() => void) | undefined;
    let active = false;
    let browserGeneration = this.#browserGeneration;
    const diagnostics = emptyDiagnostics(request.policy.stable_hash());
    const trace = this.#debugTraceDir === undefined ? undefined : new RenderTrace();
    trace?.phase("render_queued");
    try {
      if (this.#closed) throw new BrowserError("pool_closed", "render pool is closed", request.url);
      if (this.#common.tab_jitter > 0) await delay(Math.random() * this.#common.tab_jitter * 1000, controller.signal);
      release = await this.#slots.acquire(controller.signal);
      controller.signal.throwIfAborted();
      if (this.#closed) throw new BrowserError("pool_closed", "render pool is closed", request.url);
      this.#active += 1;
      active = true;
      this.#highWater = Math.max(this.#highWater, this.#active);
      await this.#ensureBrowser(request.url);
      controller.signal.throwIfAborted();
      const browser = this.#browser;
      browserGeneration = this.#browserGeneration;
      for (let attempt = 0; ; attempt++) {
        try {
          const result = await run_effect(Effect.acquireUseRelease(
            try_promise(async () => {
              trace?.phase("target_creation");
              const tab = await this.#newTabWithStartupTelemetry(browser, controller.signal);
              trace?.bindTarget(tab._targetId(), tab._sessionId());
              return tab;
            }, normalizeError),
            (tab) => try_promise(async () => {
              return await this.#capture(tab, request, diagnostics, controller.signal, trace, browserGeneration);
            }, normalizeError),
            (tab) => Effect.promise(() => tab.close().catch(() => undefined)),
          ));
          await this.#provenanceForGeneration(browserGeneration, browser, controller.signal);
          return result;
        } catch (error) {
          if (!(error instanceof IncompleteDocumentNavigationError) || attempt >= 2) throw error;
          trace?.retry(attempt + 1, error.backend ?? "chromium", error.message);
          await delay(100 * (attempt + 1), controller.signal);
        }
      }
    } catch (error) {
      const browserError = toBrowserError(error, request.url);
      const failure = error instanceof RenderError ? error : new RenderError(browserError, browserGeneration, diagnostics);
      if (failure.error.kind === "timeout") trace?.timeout();
      await this.#writeDebugTrace(request.url, failure, trace);
      throw failure;
    } finally {
      clearTimeout(deadline);
      this.#renderControllers.delete(controller);
      if (active) this.#active -= 1;
      release?.();
    }
  }

  async #newTabWithStartupTelemetry(browser: Browser, signal: AbortSignal): Promise<Awaited<ReturnType<Browser["new_tab"]>>> {
    const stats = this.#startupStats;
    stats.started += 1;
    stats.in_flight += 1;
    stats.in_flight_high_water = Math.max(stats.in_flight_high_water, stats.in_flight);
    let release: (() => void) | undefined;
    try {
      const queueStartedAt = performance.now();
      try {
        release = await this.#startupSlots.acquire(signal);
      } finally {
        recordStartupTiming(stats, "queue_wait", elapsedNs(queueStartedAt));
      }
      const tab = await browser[BROWSER_NEW_TAB_WITH_STARTUP_TELEMETRY](signal, (stage, durationNs) => {
        recordStartupTiming(stats, stage, durationNs);
      });
      stats.completed += 1;
      return tab;
    } catch (error) {
      stats.failed += 1;
      throw error;
    } finally {
      stats.in_flight -= 1;
      release?.();
    }
  }

  async #writeDebugTrace(url: string, failure: RenderError, trace: RenderTrace | undefined): Promise<void> {
    if (this.#debugTraceDir === undefined || trace === undefined) return;
    const data = trace.toJSON(url, failure.message, this.#browser._cdpStats(), failure.diagnostics.render_policy_hash);
    try {
      await mkdir(this.#debugTraceDir, { recursive: true });
      const path = `${this.#debugTraceDir.replace(/[\\/]$/, "")}/chromium-${Date.now()}-${process.pid}-${crypto.randomUUID()}.json`;
      await writeFile(path, JSON.stringify(data));
    } catch (error) {
      console.warn(`failed to write Chromium debug trace: ${error instanceof Error ? error.message : String(error)}`);
    }
  }

  async #capture(tab: Awaited<ReturnType<Browser["new_tab"]>>, request: RenderRequest, diagnostics: RenderDiagnostics, signal: AbortSignal, trace?: RenderTrace, browserGeneration = this.#browserGeneration): Promise<RenderResult> {
    const { url, policy } = request;
    const timings: StageTiming[] = [];
    const hookResults: HookResult[] = [];
    const observations: MutableObservation[] = [];
    const responseByRequest = new Map<string, ResponseInfo>();
    const responseByUrl = new Map<string, ResponseInfo>();
    const collectedResponses: CollectedResponse[] = [];
    const pendingBodyReads: Promise<void>[] = [];
    const bodySlots = new Semaphore(this.#common.body_concurrency_per_tab);
    const activeRequests = new Map<string, { url: string; type: string; session: string; frame: string; startedAt: number }>();
    const completedDocumentFrames = new Set<string>();
    const failedDocumentFrames = new Set<string>();
    let pendingBodies = 0;
    const documentByFrame = new Map<string, ResponseMetadata>();
    let documentMetadata = createMetadata(0, []);

    const targetAttached = trace === undefined ? undefined : tab._connection().subscribe(Target.events.attachedToTarget, (params, parentSessionId) => {
      if (!tab._ownsSession(parentSessionId)) return;
      trace.record("Target.attachedToTarget", parentSessionId, {
        childSessionId: params.sessionId,
        targetType: params.targetInfo.type,
        url: params.targetInfo.url,
      });
    });
    const targetDetached = trace === undefined ? undefined : tab._connection().subscribe(Target.events.detachedFromTarget, (params, parentSessionId) => {
      if (tab._ownsSession(parentSessionId)) trace.record("Target.detachedFromTarget", params.sessionId);
    });
    const loadEvent = trace === undefined ? undefined : tab._connection().subscribe(Page.events.loadEventFired, (_params, sessionId) => {
      if (sessionId !== undefined && tab._ownsSession(sessionId)) trace.loadEvent(sessionId);
    });
    const lifecycleEvent = trace === undefined ? undefined : tab._connection().subscribe(Page.events.lifecycleEvent, (params, sessionId) => {
      if (sessionId !== undefined && tab._ownsSession(sessionId) && params.name === "load") trace.record("Page.lifecycleEvent.load", sessionId, { loaderId: params.loaderId });
    });
    const frameNavigation = trace === undefined ? undefined : tab._connection().subscribe(Page.events.frameNavigated, (params, sessionId) => {
      if (sessionId !== undefined && tab._ownsSession(sessionId)) trace.frameNavigation(sessionId, params.frame.url);
    });

    const requestStarted = tab._connection().subscribe(Network.events.requestWillBeSent, (params, sessionId) => {
      if (!tab._ownsSession(sessionId)) return;
      const resourceType = params.type;
      trace?.record("Network.requestWillBeSent", sessionId, { requestId: params.requestId, resourceType, url: params.request.url });
      if (resourceType === "Document") trace?.documentSeen();
      activeRequests.set(`${sessionId}:${params.requestId}`, { url: params.request.url, type: resourceType ?? "Other", session: sessionId ?? "", frame: params.frameId ?? "", startedAt: performance.now() });
    });

    const responseReceived = tab._connection().subscribe(Network.events.responseReceived, (params, sessionId) => {
      if (sessionId === undefined || !tab._ownsSession(sessionId)) return;
      if (!isRecord(params)) return;
      const requestId = jsonString(params, "requestId");
      const response = params.response;
      if (response === undefined || !isRecord(response)) return;
      const urlValue = jsonString(response, "url");
      const contentType = jsonString(response, "mimeType");
      const status = jsonNumber(response, "status");
      const resourceType = jsonString(params, "type");
      trace?.record("Network.responseReceived", sessionId, { requestId, resourceType, url: urlValue, mimeType: contentType, status });
      if (resourceType === "Document") trace?.documentSeen();
      const headers = headersFromJson(response.headers);
      const metadata = createMetadata(status, headers);
      const observation: MutableObservation = {
        url: urlValue,
        resource_type: resourceType,
        status,
        failed: false,
        failure_reason: "",
        from_cache: response.fromDiskCache === true || response.fromServiceWorker === true,
        body_collected: false,
      };
      const info: ResponseInfo = {
        observation,
        sessionId,
        url: urlValue,
        frame_id: jsonString(params, "frameId"),
        content_type: contentType,
        metadata,
        resource_type: resourceType,
      };
      if (requestId !== "") responseByRequest.set(`${sessionId}:${requestId}`, info);
      responseByUrl.set(urlValue, info);
      observations.push(observation);
      if (info.resource_type === "Document" && sessionId === tab._sessionId() && info.frame_id !== "") documentByFrame.set(info.frame_id, metadata);
    });
    const loadingFinished = tab._connection().subscribe(Network.events.loadingFinished, (params, sessionId) => {
      if (!tab._ownsSession(sessionId) || sessionId === undefined) return;
      trace?.record("Network.loadingFinished", sessionId, { requestId: params.requestId });
      const responseKey = requestKey(responseByRequest, sessionId, params.requestId);
      const response = responseKey === undefined ? undefined : responseByRequest.get(responseKey);
      if (response?.resource_type === "Document" && response.frame_id !== "") completedDocumentFrames.add(response.frame_id);
      const activeKey = requestKey(activeRequests, sessionId, params.requestId);
      if (activeKey !== undefined) activeRequests.delete(activeKey);
      if (!policy.collect_assets || !isRecord(params)) return;
      const requestId = jsonString(params, "requestId");
      const infoKey = requestKey(responseByRequest, sessionId, requestId);
      const info = infoKey === undefined ? undefined : responseByRequest.get(infoKey);
      if (info === undefined || info.resource_type === "Document") return;
      pendingBodies++;
      const task = (async () => {
        let release: (() => void) | undefined;
        try {
          release = await bodySlots.acquire(signal);
          const bodyResult = await tab._sendInSession(info.sessionId, Network.getResponseBody({ requestId }));
          const body = bodyResult.base64Encoded ? decodeBase64(bodyResult.body) : new TextEncoder().encode(bodyResult.body);
          const response: CollectedResponse = {
            url: info.url,
            body,
            content_type: info.content_type,
            source: "cdp",
            metadata: info.metadata,
          };
          collectedResponses.push(response);
          info.observation.body_collected = true;
        } catch (error) {
          signal.throwIfAborted();
          info.observation.body_collection_error = error instanceof Error ? error.message : String(error);
        } finally {
          release?.();
          pendingBodies--;
        }
      })();
      pendingBodyReads.push(task);
      return task;
    });
    const loadingFailed = tab._connection().subscribe(Network.events.loadingFailed, (params, sessionId) => {
      if (!tab._ownsSession(sessionId)) return;
      trace?.record("Network.loadingFailed", sessionId, { requestId: params.requestId, resourceType: params.type, errorText: params.errorText });
      if (params.type === "Document") trace?.documentSeen();
      const activeKey = requestKey(activeRequests, sessionId, params.requestId);
      const activeRequest = activeKey === undefined ? undefined : activeRequests.get(activeKey);
      if (params.type === "Document" && activeRequest?.frame !== undefined) failedDocumentFrames.add(activeRequest.frame);
      if (activeKey !== undefined) activeRequests.delete(activeKey);
      if (!isRecord(params)) return;
      const requestId = jsonString(params, "requestId");
      const info = responseByRequest.get(`${sessionId}:${requestId}`);
      if (info === undefined) return;
      info.observation.failed = true;
      info.observation.failure_reason = jsonString(params, "errorText");
    });

    const networkPolicy = policy.network_access;
    const restricted = networkPolicy.block_unmatched_http || networkPolicy.blocked_http_url_prefixes.length > 0;
    const allowedOrigins = new Set(networkPolicy.allowed_http_origins.map((origin) => new URL(origin).origin));
    const paused = restricted ? tab._connection().subscribe(Fetch.events.requestPaused, async (params, sessionId) => {
      if (!tab._ownsSession(sessionId) || sessionId === undefined) return;
      const parsed = new URL(params.request.url);
      const blocked = networkPolicy.blocked_http_url_prefixes.some((prefix) => prefix.startsWith("/") ? parsed.pathname.startsWith(prefix) : parsed.href.startsWith(prefix));
      if (!blocked && (!networkPolicy.block_unmatched_http || allowedOrigins.has(parsed.origin))) {
        await tab._sendInSession(sessionId, Fetch.continueRequest({ requestId: params.requestId }));
      } else {
        observations.push({ url: parsed.href, resource_type: params.resourceType, status: undefined, failed: true, failure_reason: "network_access_policy", from_cache: false, body_collected: false });
        await tab._sendInSession(sessionId, Fetch.failRequest({ requestId: params.requestId, errorReason: "Aborted" }));
      }
    }) : undefined;
    const enableNetworkPolicy = async (sessionId: string): Promise<void> => {
      if (restricted) await tab._sendInSession(sessionId, Fetch.enable({ patterns: [{ urlPattern: "http://*", requestStage: "Request" }, { urlPattern: "https://*", requestStage: "Request" }] }));
    };

    try {
      trace?.phase("instrumentation");
      await enableNetworkPolicy(tab._sessionId());
      const docHooks = policy.hooks.filter((hook) => hook.phase === HookPhase.DOCUMENT_START);
      for (const hook of docHooks) {
        const hookStarted = performance.now();
        try {
          await tab.send(Page.addScriptToEvaluateOnNewDocument({ source: hook.source }));
          hookResults.push(makeHookResult(hook, "installed", elapsedMs(hookStarted), ""));
        } catch (error) {
          const message = error instanceof Error ? error.message : String(error);
          hookResults.push(makeHookResult(hook, hook.failure_policy === HookFailurePolicy.FAIL_RENDER ? "failed_render" : "continued", elapsedMs(hookStarted), message));
          if (hook.failure_policy === HookFailurePolicy.FAIL_RENDER) throw new BrowserError("protocol", `hook ${hook.id} failed: ${message}`, url);
        }
      }
      await tab._trackChildren({
        pauseOnStart: policy.load_deferred_before_frames || restricted,
        configure: async (sessionId, type) => {
          if (type === "iframe" || type === "page" || type === "service_worker") await enableNetworkPolicy(sessionId);
          if (type === "iframe" || type === "page") {
            for (const hook of docHooks) await tab._sendInSession(sessionId, Page.addScriptToEvaluateOnNewDocument({ source: hook.source }));
          }
        },
      });

      trace?.phase("navigation");
      trace?.phase("navigation_started");
      const navStart = performance.now();
      await tab.navigate(url, "none", policy.render_timeout);
      timings.push({ stage: RenderStage.NAVIGATION, elapsed_ms: elapsedMs(navStart) });
      trace?.phase("load_wait");
      const settleStart = performance.now();
      await tab._documentReady(Math.min(policy.render_timeout, 15));
      trace?.phase("navigation_loaded");
      const mainFrame = tab._mainFrame();
      const mainDocument = documentByFrame.get(mainFrame);
      if (url !== "about:blank" && !completedDocumentFrames.has(mainFrame) && (mainDocument === undefined || failedDocumentFrames.has(mainFrame))) {
        throw new IncompleteDocumentNavigationError(url);
      }
      documentMetadata = documentByFrame.get(tab._mainFrame()) ?? documentMetadata;
      checkDocument(documentMetadata, url);
      trace?.phase("deferred_hydration");
      const hydrationStart = performance.now();
      await optionalEvaluate(tab, FORCE_LAZY, signal, trace, "force_lazy");
      trace?.phase("lazy_forced");
      timings.push({ stage: RenderStage.DEFERRED_HYDRATION, elapsed_ms: elapsedMs(hydrationStart) });
      trace?.phase("initial_settle");
      await settleDom(tab, policy.settle);
      trace?.phase("initial_settle");
      timings.push({ stage: RenderStage.INITIAL_SETTLE, elapsed_ms: elapsedMs(settleStart) });

      for (const hook of policy.hooks.filter((item) => item.phase === HookPhase.AFTER_INITIAL_SETTLE)) {
        await runHook(tab, hook, url, hookResults);
      }
      if (policy.scroll) {
        const scrollStart = performance.now();
        await tab.evaluate(SCROLL);
        await settleDom(tab, policy.settle);
        trace?.phase("scroll_settled");
        timings.push({ stage: RenderStage.SCROLL, elapsed_ms: elapsedMs(scrollStart) });
      }
      const preloadStart = performance.now();
      trace?.phase("resource_preload");
      await tab.evaluate(PRELOAD);
      await waitForNetworkIdle(activeRequests, signal, tab._connection());
      trace?.phase("preload_complete");
      timings.push({ stage: RenderStage.RESOURCE_PRELOAD, elapsed_ms: elapsedMs(preloadStart) });
      const readinessStart = performance.now();
      trace?.phase("final_readiness");
      await optionalEvaluate(tab, PRE_CAPTURE, signal, trace, "pre_capture");
      await optionalEvaluate(tab, FINAL_READINESS, signal, trace, "final_readiness");
      await waitForNetworkIdle(activeRequests, signal, tab._connection());
      trace?.phase("finalization_complete");
      timings.push({ stage: RenderStage.FINAL_READINESS, elapsed_ms: elapsedMs(readinessStart) });
      for (const hook of policy.hooks.filter((item) => item.phase === HookPhase.BEFORE_CAPTURE)) {
        await runHook(tab, hook, url, hookResults);
      }
      const visual = await captureVisual(tab, policy, signal, this.#debugTraceDir === undefined ? undefined : async (index, image) => {
        try {
          await mkdir(this.#debugTraceDir!, { recursive: true });
          await writeFile(`${this.#debugTraceDir!.replace(/[\\/]$/, "")}/screenshot-${index}.png`, image);
        } catch (error) {
          console.warn(`failed to write Chromium debug screenshot: ${error instanceof Error ? error.message : String(error)}`);
        }
      });
      trace?.phase("visual_stability_checked");
      signal.throwIfAborted();

      trace?.phase("serialization");
      const fingerprintStart = performance.now();
      const fingerprint = await parseFingerprint(await tab.evaluate(`(() => {\n${FINGERPRINT}\nreturn __shadowdriverPageFingerprint(262144);\n})()`));
      timings.push({ stage: RenderStage.FINGERPRINT, elapsed_ms: elapsedMs(fingerprintStart) });
      Object.assign(diagnostics, { fingerprint });
      const captureStart = performance.now();
      const captured = parseCapture(await tab.evaluate(SERIALIZE));
      trace?.phase("html_captured");
      timings.push({ stage: RenderStage.SERIALIZATION, elapsed_ms: elapsedMs(captureStart) });

      const bodyDrainStart = performance.now();
      trace?.phase("network_drain");
      if (policy.collect_assets) {
        let idleSince: number | undefined;
        while (true) {
          signal.throwIfAborted();
          const active = [...activeRequests.values()].some((request) =>
            request.type !== "WebSocket" && request.type !== "EventSource" && !policy.ignored_target_url_prefixes.some((prefix) => request.url.startsWith(prefix))
          );
          if (!active && pendingBodies === 0) idleSince ??= performance.now();
          else idleSince = undefined;
          if (idleSince !== undefined && performance.now() - idleSince >= NETWORK_IDLE_MS) break;
          await delay(50, signal);
        }
      }
      await Promise.allSettled(pendingBodyReads);
      signal.throwIfAborted();
      timings.push({ stage: RenderStage.NETWORK_DRAIN, elapsed_ms: elapsedMs(bodyDrainStart) });
      await tab._childrenReady();
      documentMetadata = documentByFrame.get(tab._mainFrame()) ?? responseByUrl.get(captured.url)?.metadata ?? documentMetadata;
      checkDocument(documentMetadata, url);
      const resultDiagnostics: RenderDiagnostics = {
        render_policy_hash: policy.stable_hash(),
        stage_timings: timings,
        hook_results: hookResults,
        network_observations: observations.slice(0, 10_000).map(freezeObservation),
        network_observations_truncated: observations.length > 10_000,
        total_network_observation_count: observations.length,
        fingerprint,
      };
      const readiness = makeReadiness(
        ReadinessReason.STABLE,
        observations,
        fingerprint,
        captured.readiness,
      );
      Object.assign(readiness, visual);
      const networkReadiness: Pick<ReadinessSnapshot, "cdp_active_requests" | "cdp_open_streams" | "active_network"> = {
        cdp_active_requests: activeRequests.size,
        cdp_open_streams: [...activeRequests.values()].filter((entry) => entry.type === "WebSocket" || entry.type === "EventSource").length,
        active_network: [...activeRequests.values()].map((entry) => ({ url: entry.url, resource_type: entry.type, target_type: entry.session === tab._sessionId() ? "page" : "unknown", session_id: entry.session, frame_id: entry.frame })),
      };
      Object.assign(readiness, networkReadiness);
      trace?.readiness(readiness);
      return {
        browser_generation: browserGeneration,
        html: captured.html,
        final_url: captured.url,
        title: captured.title,
        collected_responses: collectedResponses,
        document_metadata: documentMetadata,
        canvas_data_uris: captured.canvases,
        readiness,
        diagnostics: resultDiagnostics,
      };
    } finally {
      Object.assign(diagnostics, {
        stage_timings: timings,
        hook_results: hookResults,
        network_observations: observations.slice(0, 10_000).map(freezeObservation),
        network_observations_truncated: observations.length > 10_000,
        total_network_observation_count: observations.length,
      });
      responseReceived();
      requestStarted();
      loadingFinished();
      loadingFailed();
      paused?.();
      targetAttached?.();
      targetDetached?.();
      loadEvent?.();
      lifecycleEvent?.();
      frameNavigation?.();
    }
  }

  async provenance(): Promise<BrowserProvenance> {
    await this.#ensureBrowser();
    return await this.#provenanceForGeneration(this.#browserGeneration, this.#browser);
  }

  provenance_for_generation(generation: number): BrowserProvenance | undefined {
    return this.#provenanceByGeneration.get(generation);
  }

  async set_cookies_file(path: string): Promise<void> {
    const content = await readFile(path, "utf8");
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
    await this.#ensureBrowser();
    await this.#browser.send(Storage.setCookies({ cookies: values.map(Network.parseCookieParam) }));
  }

  async chromium_stats(): Promise<ChromiumStats | undefined> {
    if (this.#closed) throw new BrowserError("pool_closed", "render pool is closed");
    await this.#ensureBrowser();
    const browser = await this.#browser[BROWSER_CHROMIUM_SNAPSHOT]();
    return {
      ...browser,
      active_tab_count: this.#active,
      active_tab_high_water: this.#highWater,
      tab_startup: { ...this.#startupStats },
      cdp: this.#browser._cdpStats(),
    };
  }

  async chromium_live_stats(): Promise<ChromiumLiveStats> {
    await this.#ensureBrowser();
    const browser = await this.#browser[BROWSER_LIVE_SNAPSHOT]();
    return {
      active_tab_count: this.#active,
      active_tab_high_water: this.#highWater,
      tab_startup: { ...this.#startupStats },
      cdp: this.#browser._cdpStats(),
      ...browser,
    };
  }

  async terminate(): Promise<void> {
    if (this.#closed) return;
    this.#closed = true;
    for (const controller of this.#renderControllers) controller.abort(new BrowserError("pool_closed", "render pool is closed"));
    try {
      await this.#browserRecovery;
    } finally {
      await this.#browser.close(true);
    }
  }

  force_terminate(): void {
    this.#closed = true;
    for (const controller of this.#renderControllers) controller.abort(new BrowserError("pool_closed", "render pool is closed"));
    this.#browser.force_terminate();
  }

  async #ensureBrowser(url?: string): Promise<void> {
    if (this.#closed) throw new BrowserError("pool_closed", "render pool is closed", url);
    const browser = this.#browser;
    const recovery_state = browser_recovery_state(browser);
    if (!recovery_state.process_exited && !recovery_state.connection_closed) return;
    if (this.#browserRecovery !== undefined) {
      await this.#browserRecovery;
      return;
    }
    const recovery = this.#recoverBrowser(browser, url);
    this.#browserRecovery = recovery;
    try {
      await recovery;
    } finally {
      if (this.#browserRecovery === recovery) this.#browserRecovery = undefined;
    }
  }

  async #recoverBrowser(previous: Browser, url?: string): Promise<void> {
    if (this.#closed || this.#browser !== previous) return;
    const recovery_state = browser_recovery_state(previous);
    if (recovery_state.owned && recovery_state.process_exited) {
      await this.#replaceBrowser(previous, true, url);
      return;
    }
    let endpointChanged: boolean;
    try {
      endpointChanged = await recovery_state.reconnect();
    } catch (error) {
      if (this.#closed) return;
      await this.#replaceBrowser(previous, false, url, error);
      return;
    }
    if (this.#closed) return;
    if (endpointChanged) {
      const generation = this.#browserGeneration + 1;
      this.#browserGeneration = generation;
      this.#provenance = undefined;
      await this.#provenanceForGeneration(generation, previous);
    }
  }

  async #replaceBrowser(previous: Browser, forceFresh: boolean, url?: string, reconnectError?: unknown): Promise<void> {
    if (this.#closed || this.#browser !== previous) return;
    if (this.#browserOptions.control_url !== undefined) {
      const failure = new BrowserError("browser_crashed", "Attached browser reconnect failed", url);
      Object.defineProperty(failure, "cause", { value: reconnectError });
      throw failure;
    }
    if (browser_recovery_state(previous).owned) previous.force_terminate();
    else await previous.close(false);

    let replacement: Browser;
    const options = { ...this.#browserOptions };
    if (forceFresh) options.fresh_browser = true;
    else {
      delete options.control_url;
      options.persistent = true;
      options.fresh_browser = false;
    }
    try {
      replacement = await Browser.connect(options);
    } catch (error) {
      const cause = reconnectError === undefined ? error : new AggregateError([reconnectError, error], "CDP reconnect and Chromium replacement failed");
      throw browserAcquisitionError(cause, url);
    }
    if (this.#closed) {
      replacement.force_terminate();
      return;
    }
    let provenance: BrowserProvenance;
    try {
      provenance = await replacement.provenance();
    } catch (error) {
      replacement.force_terminate();
      throw browserAcquisitionError(error, url);
    }
    if (this.#closed) {
      replacement.force_terminate();
      return;
    }
    const generation = this.#browserGeneration + 1;
    const snapshot = { ...provenance, generation };
    this.#browser = replacement;
    this.#browserGeneration = generation;
    this.#provenance = snapshot;
    this.#provenanceByGeneration.set(generation, snapshot);
  }

  async #provenanceForGeneration(generation: number, browser: Browser, signal?: AbortSignal): Promise<BrowserProvenance> {
    if (generation === this.#browserGeneration && this.#provenance !== undefined) return this.#provenance;
    const existing = this.#provenanceByGeneration.get(generation);
    if (existing !== undefined) return existing;
    const current = await browser.provenance(signal);
    const snapshot = { ...current, generation };
    this.#provenanceByGeneration.set(generation, snapshot);
    if (this.#browserGeneration === generation && this.#browser === browser) this.#provenance = snapshot;
    return snapshot;
  }
}

function snapshotBrowserConnectOptions(options: BrowserConnectOptions): BrowserConnectOptions {
  const startupEnvironment = options.startup_environment;
  return {
    ...options,
    ...(options.extensions === undefined ? {} : { extensions: [...options.extensions] }),
    ...(startupEnvironment === undefined ? {} : { startup_environment: new ChromiumStartupEnvironment(startupEnvironment) }),
  };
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

async function optionalEvaluate(tab: Awaited<ReturnType<Browser["new_tab"]>>, source: string, signal: AbortSignal, trace?: RenderTrace, phase = ""): Promise<void> {
  try { await tab.evaluate(source); }
  catch (error) {
    trace?.record("Runtime.evaluate.optional_failed", tab._sessionId(), { phase, error: error instanceof Error ? error.message : String(error) });
    signal.throwIfAborted();
  }
}

async function settleDom(tab: Awaited<ReturnType<Browser["new_tab"]>>, seconds: number): Promise<void> {
  if (seconds === 0) return;
  const milliseconds = Math.floor(seconds * 1000);
  await tab.evaluate(`(() => {\n${DOM_SETTLE}\nreturn __shadowdriverDomSettle(${milliseconds}, ${milliseconds + 5000});\n})()`);
}

const readinessNumbers = [
  "dom_mutations", "last_mutation_ms", "pending_timers", "pending_intervals", "pending_idle_callbacks",
  "pending_animation_frames", "pending_network", "pending_images", "pending_videos", "pending_xhr",
  "pending_web_sockets", "pending_event_sources", "pending_custom_elements", "pending_fonts", "pending_microtasks",
  "outstanding_lazy_observers", "content_elements", "control_elements", "overlay_elements", "loading_elements",
  "decorative_elements", "stylesheet_count", "unreadable_stylesheets", "hidden_content", "component_finalizations",
  "activity_quiet_polls", "activity_deadline_ms", "stable_frames", "layout_shifts",
] as const;

function makeReadiness(
  reason: ReadinessReason,
  observations: readonly MutableObservation[],
  fingerprint: PageFingerprint,
  payload: JSONValue,
): ReadinessSnapshot {
  const completed = observations.filter((item) => !item.failed).length;
  const failed = observations.filter((item) => item.failed).length;
  const snapshot: Mutable<ReadinessSnapshot> = {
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
    visual_stable: false,
    visual_width: 0,
    visual_height: 0,
    visual_hashes: [],
    visual_layout_stable: false,
    visual_layout_width: 0,
    visual_layout_height: 0,
  };
  snapshot.termination = jsonString(payload, "termination", "unknown");
  snapshot.termination_reason = ReadinessReason.parse(jsonString(payload, "terminationReason"));
  for (const field of readinessNumbers) {
    const browserName = field === "last_mutation_ms" ? "lastMutation" : field.replace(/_([a-z])/g, (_match, letter: string) => letter.toUpperCase());
    snapshot[field] = Math.max(0, jsonNumber(payload, browserName));
  }
  const strings = (name: string): string[] => jsonArray(payload, name).filter((value): value is string => typeof value === "string");
  snapshot.lazy_strategies = strings("lazyStrategies");
  snapshot.policy_changes = strings("policyChanges");
  snapshot.stylesheet_order = strings("stylesheetOrder");
  snapshot.hidden_content_samples = strings("hiddenContentSamples");
  snapshot.stylesheet_details = jsonArray(payload, "stylesheetDetails").map((item) => ({
    url: jsonString(item, "url"), media: jsonString(item, "media"), disabled: isRecord(item) && item.disabled === true,
    readable: isRecord(item) && item.readable === true, rule_count: jsonNumber(item, "ruleCount"), order: jsonNumber(item, "order"),
  }));
  snapshot.hidden_content_bounds = jsonArray(payload, "hiddenContentBounds").map((item) => ({
    selector: jsonString(item, "selector"), x: jsonNumber(item, "x"), y: jsonNumber(item, "y"), width: jsonNumber(item, "width"), height: jsonNumber(item, "height"),
  }));
  return snapshot;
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

function checkDocument(metadata: ResponseMetadata, url: string): void {
  if ([404, 408, 410, 425, 429].includes(metadata.status) || metadata.status >= 500) {
    throw new BrowserError("http_status", `HTTP ${metadata.status} for ${url}`, url, metadata.status, metadata);
  }
  const contentType = metadata.header("content-type") ?? "";
  if (contentType !== "" && !/text\/html|application\/xhtml\+xml/i.test(contentType)) {
    throw new BrowserError("not_html", contentType, url);
  }
}

/** Attached frames and workers can finish a request begun by their owner session. */
function requestKey<T>(entries: ReadonlyMap<string, T>, session: string | undefined, requestId: string): string | undefined {
  const local = `${session}:${requestId}`;
  if (entries.has(local)) return local;
  const candidates = [...entries.keys()].filter((key) => key.endsWith(`:${requestId}`));
  return candidates.length === 1 ? candidates[0] : undefined;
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
    source_hash: sha256HexSync(hook.source),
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
    const result = await tab.evaluate(hook.source);
    const diagnostic = boundedText(typeof result === "string" ? result : "", 16 * 1024);
    results.push({
      id: hook.id,
      phase: hook.phase,
      source_hash: await sha256Hex(hook.source),
      elapsed_ms: elapsedMs(started),
      outcome: "success",
      result: diagnostic.text,
      result_truncated: diagnostic.truncated,
      error: "",
    });
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    results.push({
      id: hook.id,
      phase: hook.phase,
      source_hash: await sha256Hex(hook.source),
      elapsed_ms: elapsedMs(started),
      outcome: hook.failure_policy === HookFailurePolicy.FAIL_RENDER ? "failed_render" : "continued",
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

async function waitForNetworkIdle(
  activeRequests: Map<string, { type: string; startedAt: number }>,
  signal: AbortSignal,
  connection: CdpConnection,
): Promise<void> {
  const deadline = performance.now() + NETWORK_IDLE_MAX_WAIT_MS;
  let idleSince: number | undefined;
  while (true) {
    signal.throwIfAborted();
    if (connection.stats().live_connections === 0) return;
    const now = performance.now();
    let activeCount = 0;
    for (const [key, request] of activeRequests) {
      if (now - request.startedAt > NETWORK_REQUEST_MAX_AGE_MS) {
        activeRequests.delete(key);
      } else if (request.type !== "WebSocket" && request.type !== "EventSource") {
        activeCount++;
      }
    }
    if (activeCount === 0) {
      idleSince ??= now;
      if (now - idleSince >= NETWORK_IDLE_MS) break;
    } else {
      idleSince = undefined;
    }
    if (now >= deadline) break;
    await delay(NETWORK_IDLE_POLL_MS, signal);
  }
}

function elapsedNs(startedAt: number): number {
  return Math.max(0, Math.round((performance.now() - startedAt) * 1_000_000));
}

function toBrowserError(error: unknown, url: string): BrowserError {
  return ensureBrowserError(error, url);
}

function browserAcquisitionError(error: unknown, url?: string): BrowserError {
  if (error instanceof BackendError || error instanceof BrowserCrashedError || error instanceof BrowserError || error instanceof ProtocolError) {
    const browserError = ensureBrowserError(error);
    if (url === undefined || browserError.url !== undefined) return browserError;
    const failure = new BrowserError(browserError.kind, browserError.message, url, browserError.status, browserError.response, browserError.backend, browserError.code);
    if (browserError.cause !== undefined) Object.defineProperty(failure, "cause", { value: browserError.cause });
    return failure;
  }
  const failure = new BrowserError("backend", error instanceof Error ? error.message : String(error), url, undefined, undefined, "chromium");
  Object.defineProperty(failure, "cause", { value: error });
  return failure;
}

function normalizeError(error: unknown): Error {
  return error instanceof Error ? error : new Error(String(error));
}

function tabStartupConcurrency(workers: number): number {
  const defaultLimit = Math.min(workers, DEFAULT_TAB_STARTUP_CONCURRENCY);
  const override = process.env.SHADOWDRIVER_TAB_STARTUP_CONCURRENCY;
  if (override === undefined || !/^\+?\d+$/.test(override)) return defaultLimit;
  const parsed = BigInt(override);
  if (parsed <= 0n || parsed > 18_446_744_073_709_551_615n) return defaultLimit;
  const workerLimit = BigInt(workers);
  return Number(parsed < workerLimit ? parsed : workerLimit);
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

export { BrowserCommonOptions, BrowserOptions, ChromiumBackendOptions, RenderPolicy, RenderRequest };
