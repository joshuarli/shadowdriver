import { Effect } from "effect";
import { Browser, DEFAULT_USER_AGENT } from "./browser.ts";
import type { BrowserConnectOptions } from "./browser.ts";
import { CdpConnection, delay, ensureBrowserError, isRecord, jsonArray, jsonNumber, jsonString, validateDuration } from "./cdp.ts";
import { run_effect, try_promise } from "./effect.ts";
import { sha256Hex, sha256HexSync } from "./hash.ts";
import { Semaphore } from "./semaphore.ts";
import { Fetch, Network, Page, Storage, SystemInfo, Target } from "./protocol.generated.ts";
import { DOM_SETTLE, FINAL_READINESS, FINGERPRINT, FORCE_LAZY, PRE_CAPTURE, PRELOAD, SCROLL, SERIALIZE } from "./browser_scripts.generated.ts";
import { boundedText, parseCapture, parseFingerprint } from "./capture.ts";
import { snapshotPolicy } from "./policy.ts";
import { captureVisual } from "./visual.ts";
import {
  BackendError,
  BrowserCommonOptions,
  BrowserCrashedError,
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
} from "./types.ts";
import type {
  BrowserProvenance,
  CdpCommandTimeout,
  CdpStats,
  ChromiumLiveStats,
  ChromiumProcessStats,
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
}

interface ResponseInfo {
  sessionId: string;
  url: string;
  content_type: string;
  metadata: ResponseMetadata;
  resource_type: string;
  from_cache: boolean;
}

type Mutable<T> = { -readonly [Key in keyof T]: T[Key] };

export class Pool {
  readonly #browser: Browser;
  readonly #common: BrowserCommonOptions;
  readonly #slots: Semaphore;
  readonly #startupStats: Mutable<ChromiumTabStartupStats>;
  readonly #renderControllers = new Set<AbortController>();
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
    const common = new BrowserCommonOptions(options.common);
    if (!Number.isSafeInteger(common.workers) || common.workers < 1) throw new RangeError("workers must be a positive integer");
    const backend = options.backend;
    if (backend.debug_trace_dir !== undefined) throw new TypeError("debug_trace_dir is not supported by the TypeScript backend");
    if (!Number.isSafeInteger(common.body_concurrency_per_tab) || common.body_concurrency_per_tab < 1) throw new RangeError("body_concurrency_per_tab must be a positive integer");
    validateDuration(common.tab_jitter, "tab_jitter");
    const launchOptions: BrowserConnectOptions = {
      headless: common.headless,
      http_only: common.http_only,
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
    let browser: Browser;
    try { browser = await Browser.connect(launchOptions); }
    catch (error) { throw browserAcquisitionError(error); }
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

  async render_with(input: RenderRequest): Promise<RenderResult> {
    const request = new RenderRequest(input.url, snapshotPolicy(input.policy));
    if (this.#closed) throw new BrowserError("pool_closed", "render pool is closed", request.url);
    validateDuration(request.policy.render_timeout, "render_timeout");
    validateDuration(request.policy.settle, "settle");
    const controller = new AbortController();
    this.#renderControllers.add(controller);
    const deadline = setTimeout(() => controller.abort(new BrowserError("timeout", `Chromium render timed out after ${request.policy.render_timeout}s`, request.url, undefined, undefined, "chromium")), Math.min(request.policy.render_timeout * 1000, 2_147_483_647));
    let release: (() => void) | undefined;
    let active = false;
    const diagnostics = emptyDiagnostics(request.policy.stable_hash());
    try {
      if (this.#common.tab_jitter > 0) await delay(Math.random() * this.#common.tab_jitter * 1000, controller.signal);
      release = await this.#slots.acquire(controller.signal);
      controller.signal.throwIfAborted();
      if (this.#closed) throw new BrowserError("pool_closed", "render pool is closed", request.url);
      this.#active += 1;
      active = true;
      this.#highWater = Math.max(this.#highWater, this.#active);
      this.#startupStats.started += 1;
      this.#startupStats.in_flight = this.#active;
      this.#startupStats.in_flight_high_water = this.#highWater;
      const result = await run_effect(Effect.acquireUseRelease(
        try_promise(async () => {
          const createStartedAt = performance.now();
          const tab = await this.#browser.new_tab(undefined, undefined, controller.signal);
          this.#startupStats.target_create_count += 1;
          this.#startupStats.target_create_ns += elapsedNs(createStartedAt);
          return tab;
        }, normalizeError),
        (tab) => try_promise(async () => {
          const captured = await this.#capture(tab, request, diagnostics, controller.signal);
          this.#provenance ??= await this.#browser.provenance(controller.signal);
          this.#startupStats.completed += 1;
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
      clearTimeout(deadline);
      this.#renderControllers.delete(controller);
      if (active) this.#active -= 1;
      this.#startupStats.in_flight = this.#active;
      release?.();
    }
  }

  async #capture(tab: Awaited<ReturnType<Browser["new_tab"]>>, request: RenderRequest, diagnostics: RenderDiagnostics, signal: AbortSignal): Promise<RenderResult> {
    const { url, policy } = request;
    const timings: StageTiming[] = [];
    const hookResults: HookResult[] = [];
    const observations: MutableObservation[] = [];
    const responseByRequest = new Map<string, ResponseInfo>();
    const responseByUrl = new Map<string, ResponseInfo>();
    const collectedResponses: CollectedResponse[] = [];
    const pendingBodyReads: Promise<void>[] = [];
    const bodySlots = new Semaphore(this.#common.body_concurrency_per_tab);
    const activeRequests = new Map<string, { url: string; type: string; session: string; frame: string }>();
    let pendingBodies = 0;
    const documentByFrame = new Map<string, ResponseMetadata>();
    let documentMetadata = createMetadata(0, []);

    const requestStarted = tab._connection().subscribe(Network.events.requestWillBeSent, (params, sessionId) => {
      if (!tab._ownsSession(sessionId)) return;
      activeRequests.set(`${sessionId}:${params.requestId}`, { url: params.request.url, type: params.type ?? "Other", session: sessionId ?? "", frame: params.frameId ?? "" });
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
      const headers = headersFromJson(response.headers);
      const metadata = createMetadata(status, headers);
      const info: ResponseInfo = {
        sessionId,
        url: urlValue,
        content_type: contentType,
        metadata,
        resource_type: jsonString(params, "type"),
        from_cache: response.fromDiskCache === true || response.fromServiceWorker === true,
      };
      if (requestId !== "") responseByRequest.set(`${sessionId}:${requestId}`, info);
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
      if (info.resource_type === "Document" && sessionId === tab._sessionId() && params.frameId !== undefined) documentByFrame.set(params.frameId, metadata);
    });
    const loadingFinished = tab._connection().subscribe(Network.events.loadingFinished, (params, sessionId) => {
      if (!tab._ownsSession(sessionId) || sessionId === undefined) return;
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
      const activeKey = requestKey(activeRequests, sessionId, params.requestId);
      if (activeKey !== undefined) activeRequests.delete(activeKey);
      if (!isRecord(params)) return;
      const requestId = jsonString(params, "requestId");
      const info = responseByRequest.get(`${sessionId}:${requestId}`);
      if (info === undefined) return;
      const observation = observations.find((item) => item.url === info.url && item.resource_type === info.resource_type);
      if (observation !== undefined) {
        observation.failed = true;
        observation.failure_reason = jsonString(params, "errorText");
      }
    });

    const networkPolicy = policy.network_access;
    const restricted = networkPolicy.block_unmatched_http || networkPolicy.blocked_http_url_prefixes.length > 0;
    const allowedOrigins = new Set(networkPolicy.allowed_http_origins.flatMap((raw) => {
      try { const parsed = new URL(raw); return /^https?:$/.test(parsed.protocol) ? [parsed.origin] : []; }
      catch { return []; }
    }));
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
          // Worker HTTP requests are intercepted by their owning page; workers do not expose Fetch.
          if (type === "iframe" || type === "page") await enableNetworkPolicy(sessionId);
          if (type === "iframe" || type === "page") {
            for (const hook of docHooks) await tab._sendInSession(sessionId, Page.addScriptToEvaluateOnNewDocument({ source: hook.source }));
          }
        },
      });

      const navStart = performance.now();
      await tab.navigate(url, "none", policy.render_timeout);
      timings.push({ stage: RenderStage.NAVIGATION, elapsed_ms: elapsedMs(navStart) });
      const settleStart = performance.now();
      await tab._documentReady(Math.min(policy.render_timeout, 15));
      documentMetadata = documentByFrame.get(tab._mainFrame()) ?? documentMetadata;
      checkDocument(documentMetadata, url);
      const hydrationStart = performance.now();
      await optionalEvaluate(tab, FORCE_LAZY, signal);
      timings.push({ stage: RenderStage.DEFERRED_HYDRATION, elapsed_ms: elapsedMs(hydrationStart) });
      await settleDom(tab, policy.settle);
      timings.push({ stage: RenderStage.INITIAL_SETTLE, elapsed_ms: elapsedMs(settleStart) });

      for (const hook of policy.hooks.filter((item) => item.phase === HookPhase.AFTER_INITIAL_SETTLE)) {
        await runHook(tab, hook, url, hookResults);
      }
      if (policy.scroll) {
        const scrollStart = performance.now();
        await tab.evaluate(SCROLL);
        await settleDom(tab, policy.settle);
        timings.push({ stage: RenderStage.SCROLL, elapsed_ms: elapsedMs(scrollStart) });
      }
      const preloadStart = performance.now();
      await tab.evaluate(PRELOAD);
      timings.push({ stage: RenderStage.RESOURCE_PRELOAD, elapsed_ms: elapsedMs(preloadStart) });
      const readinessStart = performance.now();
      await optionalEvaluate(tab, PRE_CAPTURE, signal);
      await optionalEvaluate(tab, FINAL_READINESS, signal);
      timings.push({ stage: RenderStage.FINAL_READINESS, elapsed_ms: elapsedMs(readinessStart) });
      for (const hook of policy.hooks.filter((item) => item.phase === HookPhase.BEFORE_CAPTURE)) {
        await runHook(tab, hook, url, hookResults);
      }
      const visual = await captureVisual(tab, policy, signal);
      signal.throwIfAborted();

      const fingerprintStart = performance.now();
      const fingerprint = await parseFingerprint(await tab.evaluate(`(() => {\n${FINGERPRINT}\nreturn __shadowdriverPageFingerprint(262144);\n})()`));
      timings.push({ stage: RenderStage.FINGERPRINT, elapsed_ms: elapsedMs(fingerprintStart) });
      Object.assign(diagnostics, { fingerprint });
      const captureStart = performance.now();
      const captured = parseCapture(await tab.evaluate(SERIALIZE));
      timings.push({ stage: RenderStage.SERIALIZATION, elapsed_ms: elapsedMs(captureStart) });

      const bodyDrainStart = performance.now();
      if (policy.collect_assets) {
        let idleSince: number | undefined;
        while (true) {
          signal.throwIfAborted();
          const active = [...activeRequests.values()].some((request) =>
            request.type !== "WebSocket" && request.type !== "EventSource" && !policy.ignored_target_url_prefixes.some((prefix) => request.url.startsWith(prefix))
          );
          if (!active && pendingBodies === 0) idleSince ??= performance.now();
          else idleSince = undefined;
          if (idleSince !== undefined && performance.now() - idleSince >= 200) break;
          await delay(50, signal);
        }
      }
      await Promise.allSettled(pendingBodyReads);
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
      return {
        browser_generation: 1,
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
    await this.#browser.send(Storage.setCookies({ cookies: values.map(Network.parseCookieParam) }));
  }

  async chromium_stats(): Promise<ChromiumStats | undefined> {
    try {
      const result = await this.#browser.send(Target.getTargets());
      const targets = jsonArray(result, "targetInfos").filter(isRecord);
      const pageTargets = targets.filter((target) => target.type === "page");
      const processes: ChromiumProcessStats[] = [];
      try {
        const processInfo = await this.#browser.send(SystemInfo.getProcessInfo());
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
        tab_startup: { ...this.#startupStats },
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
      tab_startup: { ...this.#startupStats },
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
    for (const controller of this.#renderControllers) controller.abort(new BrowserError("pool_closed", "render pool is closed"));
    await this.#browser.close(true);
  }

  force_terminate(): void {
    for (const controller of this.#renderControllers) controller.abort(new BrowserError("pool_closed", "render pool is closed"));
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

async function optionalEvaluate(tab: Awaited<ReturnType<Browser["new_tab"]>>, source: string, signal: AbortSignal): Promise<void> {
  try { await tab.evaluate(source); }
  catch { signal.throwIfAborted(); }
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
  snapshot.termination_reason = Object.values(ReadinessReason).find((value) => value === jsonString(payload, "terminationReason")) ?? ReadinessReason.UNKNOWN;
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
    throw new BrowserError("not_html", `response is not HTML: ${contentType}`, url, metadata.status, metadata);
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

function elapsedNs(startedAt: number): number {
  return elapsedMs(startedAt) * 1_000_000;
}

function toBrowserError(error: unknown, url: string): BrowserError {
  return ensureBrowserError(error, url);
}

function browserAcquisitionError(error: unknown): BrowserError {
  if (error instanceof BackendError || error instanceof BrowserCrashedError || error instanceof BrowserError) {
    return ensureBrowserError(error);
  }
  const failure = new BrowserError("backend", error instanceof Error ? error.message : String(error), undefined, undefined, undefined, "chromium");
  Object.defineProperty(failure, "cause", { value: error });
  return failure;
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
