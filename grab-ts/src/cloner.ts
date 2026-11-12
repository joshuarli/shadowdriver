import * as fsSync from "node:fs";
import * as fs from "node:fs/promises";
/** One site's crawl queues, origin gates, browser renders, and output tree. */
import type { BrowserProvenance, RenderResult } from "shadowdriver";
import { BrowserError, HookFailurePolicy, HookPhase, NetworkAccessPolicy, RenderError, RenderPolicy, ScriptHook } from "shadowdriver";
import { Kind, blacklisted_asset, canonicalize, disallowed_page, ext, in_scope, is_shopify_checkout_web, is_tracking_subdomain, key, likely_page, local_path, normalize as normalize_url, original_image, rel, same_registrable_domain, same_site, substack_archive_page, SubdomainsAll, TraversalDirection, traversal_direction, Url } from "./urlx.ts";
import type { Subdomains } from "./urlx.ts";
import { rewrite_html } from "./asset/html.ts";
import { rewrite_css } from "./asset/css.ts";
import { Downloader, DownloadError } from "./download.ts";
import { classifyRenderedHtml } from "./page/classify.ts";
import type { Blocked, Retry } from "./page/classify.ts";
import { retryAfterMs } from "./retry.ts";
import { offline_reveal_hook } from "./mirror_policy.ts";
import { Seen } from "./seen.ts";
import type { CaptureAttemptDetails } from "./seen.ts";
import { allowAll, allowed, MAX_ROBOTS_BYTES, parse as parseRobots } from "./robots.ts";
import { nativeSitemapFetcher, seedFromSitemaps } from "./sitemap.ts";
import { auditCodec } from "./audit_codec.ts";
import { failed as failedFinalization, run as finalize } from "./finalize.ts";
import { mirrorPath, validateMirrorNamespace, writeMirrorFile } from "./mirror_fs.ts";
import { readBoundedResponseBody, ResponseTooLargeError } from "./http_body.ts";
import { positiveConcurrencyCount } from "./concurrency.ts";
import { detect_platform } from "./site/platform.ts";
import type { Platform } from "./site/platform.ts";
import { contributors_json, resolve_for_page } from "./site/policy.ts";
import { ASSET_BACKOFF_CAP, BACKOFF_EXPONENT_CAP, BROWSER_INFRA_REQUEUES, BROWSER_REQUEUE_BACKOFF_CAP, BROWSER_REQUEUE_EXPONENT_CAP, MAX_ASSET_RETRIES, MIN_PAGE_BYTES, PAGE_RENDER_RETRIES, RATE_LIMIT_REQUEUES } from "./config.ts";
import type { FinalizationSummary, ResourceMeta as FinalizedResourceMeta } from "./finalize.ts";
import { CrawlError, ErrorKind } from "./errors.ts";
import { BrowserAdmission, BrowserCircuit, PageOriginBackoff, WorkQueue } from "./admission.ts";
import type { TerminationReason } from "./admission.ts";
import { fingerprintJson, hookResultsJson, stageTimingsJson } from "./evidence.ts";
import { Stats } from "./stats.ts";
import { HostRetryBatches } from "./asset_retry.ts";

export interface CrawlConfig {
  readonly outDir?: string;
  readonly out_dir?: string;
  readonly workers?: number;
  readonly assetWorkers?: number;
  readonly asset_workers?: number;
  readonly browserPages?: number;
  readonly browser_pages?: number;
  readonly maxPages?: number;
  readonly max_pages?: number;
  readonly maxDepth?: number;
  readonly max_depth?: number;
  readonly maxAssetBytes?: number;
  readonly max_asset_bytes?: number;
  readonly minAssetBytes?: number;
  readonly min_asset_bytes?: number;
  readonly timeoutMs?: number;
  readonly timeout?: number;
  readonly userAgent?: string;
  readonly user_agent?: string;
  readonly assetSameDomain?: boolean;
  readonly asset_same_domain?: boolean;
  readonly ban_threshold?: number;
  readonly policy?: RenderPolicy;
  readonly subdomains?: Subdomains;
  readonly scope_prefix?: string;
  readonly exclude_paths?: readonly string[];
  readonly crawl_up?: boolean;
  readonly crawl_down?: boolean;
  readonly crawl_same?: boolean;
  readonly sort_query?: boolean;
  readonly strip_www?: boolean;
  readonly reserved?: string;
  readonly accept_asset_exts?: ReadonlySet<string>;
  readonly keep_noscript?: boolean;
  readonly offline_reveal?: boolean;
  readonly single?: boolean;
  readonly follow_sitemap?: boolean;
  readonly respect_robots?: boolean;
  readonly persist?: boolean;
  readonly http_only?: boolean;
  readonly traversal?: "bfs" | "dfs";
  readonly retry_failed?: boolean;
  readonly max_attempts?: number;
  readonly update?: boolean;
  readonly full_update?: boolean;
  readonly max_runtime?: number;
  readonly debug_trace_dir?: string;
}
export interface CrawlResult {
  readonly seed: string;
  readonly outDir: string;
  readonly pages: number;
  readonly assets: number;
  readonly failures: readonly string[];
  readonly finalization: FinalizationSummary;
  readonly runtime_expired: boolean;
  readonly termination_reason: TerminationReason | null;
}

export type CrawlPageCapture = Pick<RenderResult, "html" | "final_url" | "document_metadata" | "collected_responses" | "canvas_data_uris">
  & Partial<Pick<RenderResult, "browser_generation" | "readiness" | "diagnostics">>;

/** Rendering is the only browser capability owned by an individual site. */
export interface CrawlBrowser {
  render(url: string, policy?: RenderPolicy): Promise<CrawlPageCapture>;
  default_render_policy?(): RenderPolicy;
  provenance?(): Promise<BrowserProvenance>;
  provenance_for_generation?(generation: number): BrowserProvenance | undefined;
}

export interface ClonerAdmissionContext {
  readonly browserAdmission?: BrowserAdmission;
  readonly siteIndex?: number;
  readonly cancellation?: AbortSignal;
}

interface NormalizedCrawlConfig {
  readonly outDir: string;
  readonly workers: number;
  readonly assetWorkers: number;
  readonly browserPages: number;
  readonly maxPages: number;
  readonly maxDepth: number;
  readonly maxAssetBytes: number;
  readonly minAssetBytes: number;
  readonly timeoutMs: number;
  readonly userAgent: string;
  readonly assetSameDomain: boolean;
  readonly subdomains: Subdomains;
  readonly scopePrefix: string;
  readonly excludePaths: readonly string[];
  readonly crawlUp: boolean;
  readonly crawlDown: boolean;
  readonly crawlSame: boolean;
  readonly sortQuery: boolean;
  readonly stripWww: boolean;
  readonly reserved: string;
  readonly acceptAssetExts: ReadonlySet<string>;
  readonly keepNoscript: boolean;
  readonly offlineReveal: boolean;
  readonly single: boolean;
  readonly followSitemap: boolean;
  readonly respectRobots: boolean;
  readonly persist: boolean;
  readonly httpOnly: boolean;
  readonly traversal: "bfs" | "dfs";
  readonly retryFailed: boolean;
  readonly update: boolean;
  readonly fullUpdate: boolean;
  readonly maxRuntimeMs: number;
  readonly debugTraceDir: string | null;
  readonly policy: RenderPolicy;
}

interface PageJob { url: URL; depth: number; retries: number; browserRetries: number; rateLimitRetries: number }
interface AssetJob { url: URL; referer: string; retries: number; fallback?: URL }

export class Cloner {
  readonly #seed: URL;
  readonly #seedUrl: Url;
  readonly #cfg: NormalizedCrawlConfig;
  readonly #pool: CrawlBrowser;
  readonly #browserAdmission: BrowserAdmission;
  readonly #siteIndex: number;
  readonly #cancellation: AbortSignal;
  readonly #externalCancellation: AbortSignal | undefined;
  readonly #externalCancellationListener: () => void;
  readonly #localCancellation = new AbortController();
  readonly #pages: WorkQueue<PageJob>;
  readonly #assets: WorkQueue<AssetJob>;
  readonly #seenPages = new Set<string>();
  readonly #seenAssets = new Set<string>();
  readonly #failures: string[] = [];
  readonly #stats = new Stats();
  readonly #downloader: Downloader;
  readonly #pageGates = new Map<string, PageOriginBackoff>();
  readonly #browserCircuit = new BrowserCircuit();
  readonly #platforms = new Map<string, Platform>();
  readonly #latestCaptureAttempts = new Map<string, number>();
  readonly #assetRetryBatches = new HostRetryBatches<AssetJob>();
  readonly #assetRetryTasks = new Set<Promise<void>>();
  readonly #state: Seen;
  #robots = allowAll();
  #outstanding = 0;
  #pagesDone = 0;
  #assetsDone = 0;
  #stopping = false;
  #workerFailed = false;
  #workerError: unknown;
  #runtimeExpired = false;
  #terminationReason: TerminationReason | null = null;

  constructor(seed: string, cfg: CrawlConfig, pool: CrawlBrowser, admission: ClonerAdmissionContext = {}) {
    const workers = positiveConcurrencyCount("workers", cfg.workers ?? 4);
    const assetWorkers = positiveConcurrencyCount("assetWorkers", cfg.assetWorkers ?? cfg.asset_workers ?? 8);
    const browserPages = positiveConcurrencyCount("browserPages", cfg.browserPages ?? cfg.browser_pages ?? 4);
    const reserved = validateMirrorNamespace(cfg.reserved ?? "_grab");
    this.#seedUrl = normalize_url(null, seed, cfg.sort_query ?? true, cfg.strip_www ?? true);
    this.#seed = new URL(this.#seedUrl.toString());
    const outDir = cfg.outDir ?? cfg.out_dir;
    if (!outDir) throw new TypeError("crawl output directory is required");
    this.#cfg = {
      outDir,
      workers,
      assetWorkers,
      browserPages,
      maxPages: cfg.maxPages ?? cfg.max_pages ?? 0,
      maxDepth: cfg.maxDepth ?? cfg.max_depth ?? 0,
      maxAssetBytes: cfg.maxAssetBytes ?? cfg.max_asset_bytes ?? 512 * 1024 * 1024,
      minAssetBytes: cfg.minAssetBytes ?? cfg.min_asset_bytes ?? 0,
      timeoutMs: cfg.timeoutMs ?? cfg.timeout ?? 30_000,
      userAgent: cfg.userAgent ?? cfg.user_agent ?? "grab",
      assetSameDomain: cfg.assetSameDomain ?? cfg.asset_same_domain ?? false,
      subdomains: cfg.subdomains ?? new SubdomainsAll(),
      scopePrefix: cfg.scope_prefix ?? "",
      excludePaths: [...(cfg.exclude_paths ?? [])],
      crawlUp: cfg.crawl_up ?? true,
      crawlDown: cfg.crawl_down ?? true,
      crawlSame: cfg.crawl_same ?? true,
      sortQuery: cfg.sort_query ?? true,
      stripWww: cfg.strip_www ?? true,
      reserved,
      acceptAssetExts: new Set(cfg.accept_asset_exts ?? []),
      keepNoscript: cfg.keep_noscript ?? false,
      offlineReveal: cfg.offline_reveal ?? true,
      single: cfg.single ?? false,
      followSitemap: cfg.follow_sitemap ?? true,
      respectRobots: cfg.respect_robots ?? false,
      persist: cfg.persist ?? true,
      httpOnly: cfg.http_only ?? false,
      traversal: cfg.traversal ?? "bfs",
      retryFailed: cfg.retry_failed ?? false,
      update: cfg.update ?? false,
      fullUpdate: cfg.full_update ?? false,
      maxRuntimeMs: cfg.max_runtime ?? 0,
      debugTraceDir: cfg.debug_trace_dir ?? null,
      policy: capturePolicy(cfg.policy ?? pool.default_render_policy?.() ?? new RenderPolicy(), cfg.offline_reveal ?? true),
    };
    this.#pool = pool;
    this.#browserAdmission = admission.browserAdmission ?? new BrowserAdmission(browserPages);
    this.#siteIndex = admission.siteIndex ?? 0;
    this.#externalCancellation = admission.cancellation;
    this.#externalCancellationListener = () => {
      if (this.#externalCancellation?.reason === "runtime-budget" || this.#externalCancellation?.reason === "interrupted") {
        this.#terminationReason = this.#externalCancellation.reason;
        this.#runtimeExpired = this.#terminationReason === "runtime-budget";
      }
      this.#stopping = true;
      this.#cancelQueues();
      this.#localCancellation.abort(this.#externalCancellation?.reason);
    };
    this.#cancellation = AbortSignal.any([admission.cancellation ?? new AbortController().signal, this.#localCancellation.signal]);
    this.#pages = new WorkQueue(workers * 8);
    this.#assets = new WorkQueue(assetWorkers * 8);
    this.#externalCancellation?.addEventListener("abort", this.#externalCancellationListener, { once: true });
    if (this.#externalCancellation?.aborted) this.#externalCancellationListener();
    this.#state = new Seen(cfg.max_attempts ?? 0);
    this.#downloader = new Downloader({
      maxBytes: this.#cfg.maxAssetBytes,
      minBytes: this.#cfg.minAssetBytes,
      timeoutMs: this.#cfg.timeoutMs,
      maxPerOrigin: this.#cfg.assetWorkers,
      userAgent: this.#cfg.userAgent,
      httpOnly: this.#cfg.httpOnly,
      banThreshold: cfg.ban_threshold ?? 0,
      canonicalize: (raw) => key(normalize_url(null, this.#transportUrl(new URL(raw)).href, this.#cfg.sortQuery, this.#cfg.stripWww)),
    });
  }

  async run(): Promise<CrawlResult> {
    let result: CrawlResult | undefined;
    let failure: unknown;
    let failed = false;
    try {
      result = await this.#runInner();
      const progress = this.#stats.snapshot();
      console.info(
        `Done: ${progress.pages} pages (${progress.page_paths} paths, ${progress.pages_linked} linked), ` +
          `${progress.assets} assets, ${progress.asset_skipped} skipped, ${progress.page_errors} page errors, ` +
          `${progress.asset_errors} asset errors`,
      );
      if (result.termination_reason === null) this.#state.finishRun(progress);
      else this.#state.interruptRun(progress, result.termination_reason);
    } catch (error) {
      failure = error;
      failed = true;
      try { this.#state.interruptRun(this.#stats.snapshot(), String(error)); }
      catch (finishError) { console.error(`could not interrupt crawl state after failure: ${String(finishError)}`); }
    }
    try { this.#state.save(); }
    catch (error) {
      if (!failed) { failure = error; failed = true; }
      else console.error(`could not checkpoint crawl state after failure: ${String(error)}`);
    }
    try { this.#state.close(); }
    catch (error) {
      if (!failed) { failure = error; failed = true; }
      else console.error(`could not close crawl state after failure: ${String(error)}`);
    }
    try { this.#downloader.close(); }
    catch (error) {
      if (!failed) { failure = error; failed = true; }
      else console.error(`could not close HTTP transport after failure: ${String(error)}`);
    }
    this.#externalCancellation?.removeEventListener("abort", this.#externalCancellationListener);
    if (failed) throw failure;
    if (result === undefined) throw new Error("crawl completed without a result");
    return result;
  }

  async #runInner(): Promise<CrawlResult> {
    await fs.mkdir(this.#cfg.outDir, { recursive: true });
    if (this.#cfg.respectRobots) await this.#loadRobots();
    if (this.#cfg.persist) {
      const resumeStarted = performance.now();
      const statePath = await mirrorPath(this.#cfg.outDir, `${this.#cfg.reserved}/state.db`, true);
      const loaded = this.#state.open(statePath);
      this.#state.beginRun(this.#cfg.update ? "update" : "crawl", { seedOrigin: this.#seed.origin });
      console.info(
        `resume: loaded state in ${((performance.now() - resumeStarted) / 1000).toFixed(3)}s ` +
          `(${loaded.visitedCount} visited, ${loaded.unseen.length} pending pages, ${loaded.assetsUnseen.length} pending assets)`,
      );
      if (loaded.visitedCount > 0) console.info(`resume: ${loaded.visitedCount} pages already done`);
      const queuedBeforeRestore = this.#outstanding;
      let failedAssetCount = 0;
      for (const page of loaded.unseen) {
        const url = this.#parseDurableUrl(page.url, "pending page");
        if (url !== null) this.#enqueuePendingPage(url, page.depth, page.referer);
      }
      for (const asset of loaded.assetsUnseen) {
        const url = this.#parseDurableUrl(asset.url, "pending asset");
        if (url !== null) this.#enqueuePendingAsset(url, asset.referer);
      }
      for (const [, url] of this.#state.failedEntries()) {
        const parsed = this.#parseDurableUrl(url, "failed page");
        if (parsed !== null) this.#enqueueFailedPage(parsed);
      }
      for (const asset of this.#state.failedAssetsForRetry(this.#cfg.retryFailed)) {
        const source = this.#cfg.retryFailed ? "retry-failed" : "retry";
        const url = this.#parseDurableUrl(asset.url, "failed asset");
        if (url !== null) {
          this.#enqueueFailedAsset(url, asset.referer, source);
          failedAssetCount += 1;
        }
      }
      if (this.#cfg.update) {
        for (const page of this.#state.prepareUpdate()) {
          const url = this.#parseDurableUrl(page.url, "update page");
          if (url !== null) this.#enqueueExistingPage(url, page.depth, page.referer);
        }
        if (this.#cfg.fullUpdate) {
          for (const asset of this.#state.prepareAssetUpdate()) {
            const url = this.#parseDurableUrl(asset.url, "update asset");
            if (url !== null) this.#enqueueUpdatedAsset(url, asset.referer);
          }
        }
      }
      console.info(
        `resume: restored scheduler work in ${((performance.now() - resumeStarted) / 1000).toFixed(3)}s ` +
          `(${this.#outstanding - queuedBeforeRestore} pages and assets restored)`,
      );
      if (this.#cfg.retryFailed) {
        console.info(failedAssetCount > 0
          ? `--retry-failed: ${failedAssetCount} failed assets requeued`
          : "--retry-failed: no failed assets to retry");
      }
    }
    if (!this.#cfg.persist) this.#state.beginRun(this.#cfg.update ? "update" : "crawl", { seedOrigin: this.#seed.origin });
    this.#offerPage(this.#seed, 0, "", "seed");
    const runtimeTimer = this.#cfg.maxRuntimeMs > 0
      ? setTimeout(() => {
        this.#runtimeExpired = true;
        this.#terminationReason = "runtime-budget";
        this.#stopping = true;
        this.#localCancellation.abort("runtime-budget");
        this.#cancelQueues();
      }, this.#cfg.maxRuntimeMs)
      : undefined;
    if (this.#cfg.followSitemap && !this.#cfg.single) await this.#seedSitemaps();
    if (this.#outstanding === 0) { this.#pages.close(); this.#assets.close(); }
    const workers = [
      ...Array.from({ length: this.#cfg.workers }, (_, i) => () => this.#pageWorker(i)),
      ...Array.from({ length: this.#cfg.assetWorkers }, (_, i) => () => this.#assetWorker(i)),
    ];
    await Promise.all(workers.map(async (worker) => {
      try { await worker(); }
      catch (error) {
        if (!this.#workerFailed) { this.#workerFailed = true; this.#workerError = error; }
        this.#stopping = true;
        this.#localCancellation.abort("worker-failed");
        this.#cancelQueues();
      }
    }));
    await Promise.all([...this.#assetRetryTasks]);
    if (runtimeTimer !== undefined) clearTimeout(runtimeTimer);
    if (this.#workerFailed) throw this.#workerError;
    if (this.#runtimeExpired) {
      return {
        seed: this.#seed.href,
        outDir: this.#cfg.outDir,
        pages: this.#pagesDone,
        assets: this.#assetsDone,
        failures: this.#failures,
        finalization: failedFinalization("skipped: max-runtime"),
        runtime_expired: true,
      termination_reason: "runtime-budget",
      };
    }
  if (this.#terminationReason === "interrupted") {
    return {
      seed: this.#seed.href,
      outDir: this.#cfg.outDir,
      pages: this.#pagesDone,
      assets: this.#assetsDone,
      failures: this.#failures,
      finalization: failedFinalization("skipped: interrupted"),
      runtime_expired: false,
      termination_reason: "interrupted",
    };
  }
    const finalizationState = {
      completed_resources: () => this.#state.completedResources().map((resource) => ({
        kind: resource.kind,
        key: resource.key,
        local_path: resource.localPath,
        content_type: resource.contentType,
      })),
      mark_asset_finalized: (key: string, meta: FinalizedResourceMeta) => this.#state.markAssetDoneMeta(key, {
        localPath: meta.local_path,
        contentType: meta.content_type,
        contentLength: meta.content_length,
        contentHash: meta.content_hash,
      }),
    };
    let finalization: FinalizationSummary;
    try { finalization = await finalize(this.#cfg.outDir, finalizationState, auditCodec); }
    catch (error) {
      finalization = failedFinalization(String(error));
      this.#failures.push(`finalization: ${String(error)}`);
    }
    return {
      seed: this.#seed.href,
      outDir: this.#cfg.outDir,
      pages: this.#pagesDone,
      assets: this.#assetsDone,
      failures: this.#failures,
      finalization,
      runtime_expired: false,
      termination_reason: null,
    };
  }

  #offerPage(url: URL, depth: number, referer = "", discoverySource = "html"): boolean {
    const parsed = normalize_url(null, url.href, this.#cfg.sortQuery, this.#cfg.stripWww);
    const canonical = new URL(parsed.toString());
    const normalized = key(parsed);
    const decision = (accepted: boolean, reason: string): void => this.#state.recordDiscovery({
      kind: "page", key: normalized, url: canonical.href, depth, source: discoverySource, sourceUrl: referer, accepted, reason,
    });
    if (this.#stopping) { decision(false, "runtime-budget"); return false; }
    if (this.#cfg.maxDepth > 0 && depth > this.#cfg.maxDepth) { decision(false, "max-depth"); return false; }
    if (disallowed_page(parsed) || substack_archive_page(parsed)) {
      console.info(`  ✗  disallowed: ${canonical.href}`);
      decision(false, "disallowed");
      return false;
    }
    if (!likely_page(parsed)) {
      this.#offerAsset(canonical, referer, discoverySource);
      return false;
    }
    if (!this.#pageInScope(parsed)) {
      decision(false, "out-of-scope");
      if (discoverySource === "resume" || discoverySource === "retry") {
        this.#state.markPageSkipped(normalized, canonical.href, "out-of-scope", "outside configured page scope");
      }
      return false;
    }
    if (referer !== "") {
      const direction = traversal_direction(normalize_url(null, referer, this.#cfg.sortQuery, this.#cfg.stripWww), parsed);
      if (direction === TraversalDirection.UP && !this.#cfg.crawlUp) return false;
      if (direction === TraversalDirection.DOWN && !this.#cfg.crawlDown) return false;
      if (direction === TraversalDirection.SAME && !this.#cfg.crawlSame) return false;
    }
    if (["visited", "not_found", "skipped"].includes(this.#state.pageStatus(normalized) ?? "")) {
      decision(false, "already-visited");
      return false;
    }
    if (this.#seenPages.has(normalized) || this.#seenAssets.has(normalized)) { decision(false, "duplicate"); return false; }
    if (this.#cfg.maxPages > 0 && this.#seenPages.size >= this.#cfg.maxPages) { decision(false, "max-pages"); return false; }
    if (discoverySource !== "resume" && !this.#state.offerPage(normalized, canonical.href, depth, referer, discoverySource)) { decision(false, "duplicate"); return false; }
    this.#seenPages.add(normalized);
    this.#pushPage({ url: canonical, depth, retries: 0, browserRetries: 0, rateLimitRetries: 0 });
    this.#outstanding += 1;
    decision(true, "queued");
    return true;
  }

  #offerAsset(url: URL, referer: string, discoverySource = "html"): boolean {
    const parsed = normalize_url(null, url.href, this.#cfg.sortQuery, this.#cfg.stripWww);
    const canonical = new URL(parsed.toString());
    const assetKey = key(parsed);
    const decision = (accepted: boolean, reason: string): void => this.#state.recordDiscovery({
      kind: "asset", key: assetKey, url: canonical.href, depth: null, source: discoverySource, sourceUrl: referer, accepted, reason,
    });
    if (this.#stopping) { decision(false, "runtime-budget"); return false; }
    if (url.protocol !== "http:" && url.protocol !== "https:") return false;
    if (is_tracking_subdomain(parsed.host ?? "")) {
      console.info(`  ✗  tracking pixel skipped: ${canonical.href}`);
      decision(false, "tracking-subdomain");
      return false;
    }
    if (blacklisted_asset(parsed)) {
      decision(false, is_shopify_checkout_web(parsed) ? "shopify-checkout-web" : "blacklisted");
      return false;
    }
    const rewrittenReference = discoverySource === "html" || discoverySource === "css";
    if (rewrittenReference && this.#cfg.assetSameDomain && !same_registrable_domain(this.#seedUrl, parsed)) return false;
    const extension = ext(parsed).toLowerCase();
    if (rewrittenReference && extension !== "" && this.#cfg.acceptAssetExts.size > 0 && !this.#cfg.acceptAssetExts.has(extension)) return false;
    if (this.#seenAssets.has(assetKey)) { decision(false, "duplicate"); return true; }
    if (this.#seenPages.has(assetKey)) { decision(false, "duplicate"); return false; }
    const completedPath = this.#state.assetLocalPath(assetKey);
    if (completedPath !== null) {
      if (!this.#cfg.update || (!this.#cfg.fullUpdate && isFile(`${this.#cfg.outDir}/${completedPath}`))) {
        decision(true, "reused-existing");
        return true;
      }
      if (!this.#state.prepareAssetForUpdate(assetKey, canonical.href, referer, discoverySource)) { decision(false, "duplicate"); return false; }
      this.#enqueueExistingAsset(canonical, referer);
      decision(true, "queued");
      return true;
    }
    if (discoverySource !== "resume" && !this.#state.offerAssetUrl(assetKey, canonical.href, referer, discoverySource)) { decision(false, "duplicate"); return false; }
    this.#seenAssets.add(assetKey);
    const original = original_image(parsed);
    const fallback = original === null ? undefined : new URL(canonicalize(original, this.#cfg.sortQuery, this.#cfg.stripWww).toString());
    this.#assets.push_back({ url: canonical, referer, retries: 0, ...(fallback === undefined ? {} : { fallback }) });
    this.#outstanding += 1;
    decision(true, "queued");
    return true;
  }

  async #pageWorker(_worker: number): Promise<void> {
    while (!this.#stopping) {
      const job = await this.#pages.recv();
      if (job === undefined) return;
      try { await this.#render(job); }
      catch (error) {
        if (this.#cancellation.aborted) return;
        const status = statusFromError(error);
        if (error instanceof PageClassificationError && error.retryable) {
          const rateLimited = error.disposition.type === "retry" && error.disposition.reason === "rate_limited";
          const used = rateLimited ? job.rateLimitRetries : job.retries;
          const limit = rateLimited ? RATE_LIMIT_REQUEUES : error.maxRetries;
          if (used < limit) {
            console.warn(`retrying page url=${job.url.href} attempt=${used + 1} reason=${String(error)}`);
            if (!await delayOrAbort(error.retryDelay(used), this.#cancellation)) return;
            this.#pages.push_back({ ...job, retries: rateLimited ? 0 : job.retries + 1, rateLimitRetries: rateLimited ? used + 1 : job.rateLimitRetries });
            this.#outstanding += 1;
          } else {
            const pageKey = key(normalize_url(null, job.url.href, this.#cfg.sortQuery, this.#cfg.stripWww));
            this.#state.markPageFailed(pageKey, String(error), ErrorKind.PAGE_RENDER);
            this.#linkLatestCaptureAttempt(pageKey);
            this.#stats.record_page_error();
            this.#failures.push(`page ${job.url.href}: ${String(error)}`);
            console.warn(`page render failed url=${job.url.href} attempts=${used + 1} reason=${String(error)}`);
          }
        } else if (isTransientRenderFailure(error) && job.retries < PAGE_RENDER_RETRIES) {
          console.warn(`retrying page url=${job.url.href} attempt=${job.retries + 1} reason=${String(error)}`);
          if (!await delayOrAbort(renderRetryDelay(job.retries + 1), this.#cancellation)) return;
          this.#pages.push_back({ ...job, retries: job.retries + 1 });
          this.#outstanding += 1;
        } else if (status === 404 || status === 410) {
          const pageKey = key(normalize_url(null, job.url.href, this.#cfg.sortQuery, this.#cfg.stripWww));
          this.#state.markPageNotFound(pageKey, status);
          this.#linkLatestCaptureAttempt(pageKey);
          this.#stats.record_page_error();
          console.info(`  -  ${job.url.href}  (HTTP ${status})`);
        } else if (status === 429 && job.rateLimitRetries < RATE_LIMIT_REQUEUES) {
          console.warn(`rate-limited by server, requeueing url=${job.url.href} rate_limit_retries=${job.rateLimitRetries + 1}`);
          if (!await delayOrAbort(retryAfter(error), this.#cancellation)) return;
          this.#pages.push_back({ ...job, retries: 0, rateLimitRetries: job.rateLimitRetries + 1 });
          this.#outstanding += 1;
        } else if (isInfrastructureRenderFailure(error) && job.browserRetries < BROWSER_INFRA_REQUEUES) {
          console.warn(`page render disrupted by browser failure url=${job.url.href} attempts=${job.browserRetries + 1} reason=${String(error)}`);
          if (!await delayOrAbort(browserRequeueDelay(job.browserRetries + 1), this.#cancellation)) return;
          this.#pages.push_back({ ...job, retries: 0, browserRetries: job.browserRetries + 1 });
          this.#outstanding += 1;
        } else {
          const pageKey = key(normalize_url(null, job.url.href, this.#cfg.sortQuery, this.#cfg.stripWww));
          this.#state.markPageFailed(pageKey, String(error), error instanceof CrawlError ? error.kind : undefined);
          this.#linkLatestCaptureAttempt(pageKey);
          this.#stats.record_page_error();
          this.#failures.push(`page ${job.url.href}: ${String(error)}`);
          console.warn(`page render failed url=${job.url.href} reason=${String(error)}`);
        }
      }
      finally { this.#completeWork(); }
    }
  }

  async #assetWorker(_worker: number): Promise<void> {
    while (!this.#stopping) {
      const job = await this.#assets.recv();
      if (job === undefined) return;
      const assetKey = key(normalize_url(null, job.url.href, this.#cfg.sortQuery, this.#cfg.stripWww));
      const assetAttemptId = this.#state.beginAssetCaptureAttempt(assetKey, job.url.href, await sha256Hex(new TextEncoder().encode("grab-asset-capture-v1")));
      try { await this.#download(job, assetAttemptId); }
      catch (error) {
        const skipped = error instanceof DownloadError && (error.kind === "too_large" || error.kind === "too_small");
        const failureKind = error instanceof CrawlError ? error.kind : error instanceof DownloadError ? downloadFailureKind(error) : ErrorKind.ASSET_NETWORK;
        if (skipped) {
          this.#state.markAssetSkipped(assetKey, failureKind, String(error));
          this.#stats.record_asset_skipped();
        } else {
          this.#state.markAssetFailed(assetKey, job.url.href, job.referer, String(error), failureKind);
          this.#stats.record_asset_error();
        }
        this.#state.finishCaptureAttempt(assetAttemptId, skipped ? "skipped" : "failed", "", error instanceof DownloadError ? error.status ?? null : error instanceof CrawlError ? error.http_status : null, "", null, String(error), {
          classifierId: "asset.capture",
          classificationDecision: skipped ? "skipped" : "failed",
        }, failureKind);
        this.#state.setResourceManifestLatestAttempt("asset", assetKey, assetAttemptId);
        if (!skipped) this.#failures.push(`asset ${job.url.href}: ${String(error)}`);
        if (skipped) console.warn(`  ${job.url.href} (skipped: ${String(error)})`);
        else console.warn(`asset error: ${String(error)}\n    ${job.url.href}`);
      }
      finally { this.#completeWork(); }
    }
  }

  async #render(job: PageJob): Promise<void> {
    if (this.#cfg.respectRobots && !allowed(this.#robots, job.url.pathname)) {
      const pageKey = key(normalize_url(null, job.url.href, this.#cfg.sortQuery, this.#cfg.stripWww));
      this.#state.markPageSkipped(pageKey, job.url.href, ErrorKind.ROBOTS_DENIED, "robots.txt disallowed path");
      this.#stats.record_skipped();
      return;
    }
    const gate = this.#pageGates.get(job.url.origin) ?? new PageOriginBackoff();
    this.#pageGates.set(job.url.origin, gate);
    if (job.url.origin === this.#seed.origin) gate.set_minimum_interval(this.#robots.crawlDelay * 1000);
    let recoveryProbe = false;
    while (true) {
      const now = performance.now() / 1000;
      const next = gate.wait_until_or_claim_admission(now);
      if (next === null) { recoveryProbe = gate.probe_active; break; }
      if (!await delayOrAbort(Math.max(1, Math.ceil((next - now) * 1000)), this.#cancellation)) return;
    }
    let result: CrawlPageCapture;
    const renderPolicy = this.#pageRenderPolicy(job.url.hostname);
    const attemptId = this.#state.beginCaptureAttempt(
      key(normalize_url(null, job.url.href, this.#cfg.sortQuery, this.#cfg.stripWww)),
      job.url.href,
      renderPolicy.policy.stable_hash(),
      renderPolicy.resolved.stable_hash(),
      renderPolicy.contributors,
    );
    const pageKey = key(normalize_url(null, job.url.href, this.#cfg.sortQuery, this.#cfg.stripWww));
    if (attemptId !== null) this.#latestCaptureAttempts.set(pageKey, attemptId);
    let latestAttemptId = attemptId;
    let rateLimitDelay: number | null = null;
    let renderedSuccessfully = false;
    try {
      await this.#browserCircuit.acquire(this.#cancellation);
      if (this.#cancellation.aborted) {
        this.#state.finishCaptureAttempt(attemptId, "failed", "", null, "", null, "site cancelled");
        return;
      }
      const permit = await this.#browserAdmission.acquire(this.#siteIndex, this.#cancellation);
      if (permit === null) {
        this.#state.finishCaptureAttempt(attemptId, "failed", "", null, "", null, "site cancelled");
        return;
      }
      try {
        result = await this.#pool.render(this.#transportUrl(job.url).href, renderPolicy.policy);
        if (this.#cancellation.aborted) {
          this.#state.finishCaptureAttempt(attemptId, "failed", "", null, "", null, "site cancelled");
          return;
        }
      } finally { permit.release(); }
      await this.#attachBrowserSession(attemptId, result);
      await this.#writeTrace(job.url.href, result, null);
      const firstDisposition = classifyRenderedHtml(result.html, MIN_PAGE_BYTES);
      if (firstDisposition.type === "retry" && firstDisposition.reason === "rate_limited") {
        rateLimitDelay = retryAfter(result.document_metadata) / 1000;
      }
      if (result.document_metadata.status === 429) {
        rateLimitDelay = retryAfter(result.document_metadata) / 1000;
        const error = new Error(`HTTP 429 from ${job.url.href}`) as Error & { status: number; retryAfterMs: number };
        error.status = 429;
        error.retryAfterMs = retryAfter(result.document_metadata);
        throw error;
      }
      renderedSuccessfully = true;
      this.#browserCircuit.observe(false);
    } catch (error) {
      if (this.#cancellation.aborted) {
        this.#state.finishCaptureAttempt(attemptId, "failed", "", null, "", null, "site cancelled");
        return;
      }
      this.#browserCircuit.observe(isInfrastructureRenderFailure(error));
      this.#state.finishCaptureAttempt(attemptId, "failed", "", statusFromError(error) ?? null, "", null, String(error));
      await this.#writeTrace(job.url.href, null, error);
      const status = statusFromError(error);
      if (status === 429) rateLimitDelay = retryAfter(error) / 1000;
      throw error;
    } finally {
      gate.finish(recoveryProbe, rateLimitDelay, renderedSuccessfully, this.#cfg.browserPages);
    }
    if (result.document_metadata.status === 404) {
      this.#state.finishCaptureAttempt(attemptId, "not_found", result.final_url, 404, "text/html", new TextEncoder().encode(result.html).byteLength, "", captureAttemptDetails(result, "generic.soft_not_found", "not_found"));
      this.#state.markPageNotFound(pageKey, 404);
      this.#linkLatestCaptureAttempt(pageKey);
      this.#stats.record_page_error();
      console.info(`  -  ${job.url.href}  (HTTP 404)`);
      return;
    }
    const disposition = classifyRenderedHtml(result.html, MIN_PAGE_BYTES);
    if (disposition.type === "not_found") {
      this.#state.finishCaptureAttempt(attemptId, "not_found", result.final_url, result.document_metadata.status, "text/html", new TextEncoder().encode(result.html).byteLength, "not_found", captureAttemptDetails(result, disposition.classifierId(), disposition.decision()));
      this.#state.markPageNotFound(pageKey, 404);
      this.#linkLatestCaptureAttempt(pageKey);
      this.#stats.record_page_error();
      console.info(`  -  ${job.url.href}  (soft 404)`);
      return;
    }
    if (disposition.type === "retry") {
      this.#state.finishCaptureAttempt(attemptId, "retry", result.final_url, result.document_metadata.status, "text/html", new TextEncoder().encode(result.html).byteLength, disposition.reason, captureAttemptDetails(result, disposition.classifierId(), disposition.decision()));
      const rateLimited = disposition.reason === "rate_limited";
      const backoff = rateLimited ? retryAfter(result.document_metadata) : 0;
      throw new PageClassificationError(disposition, rateLimited ? RATE_LIMIT_REQUEUES : PAGE_RENDER_RETRIES, backoff, true);
    }
    if (disposition.type === "blocked") {
      this.#state.finishCaptureAttempt(attemptId, "rejected", result.final_url, result.document_metadata.status, "text/html", new TextEncoder().encode(result.html).byteLength, "blocked", captureAttemptDetails(result, disposition.classifierId(), disposition.decision()));
      const waf = disposition.challenge === "waf_challenge";
      throw new PageClassificationError(disposition, waf ? PAGE_RENDER_RETRIES : 0, 8_000, waf);
    }
    let acceptedAttemptId = attemptId;
    let acceptedDetails = captureAttemptDetails(result, disposition.classifierId(), disposition.decision());
    let platform = detect_platform(result.html);
    if (platform !== null) {
      const previous = this.#platforms.get(job.url.hostname);
      this.#platforms.set(job.url.hostname, platform.platform);
      this.#state.recordPlatformDetection(key(normalize_url(null, job.url.href, this.#cfg.sortQuery, this.#cfg.stripWww)), job.url.hostname, platform.platform, platform.detector_id, platform.evidence);
      if (job.depth === 0 && previous !== platform.platform) {
        const selected = this.#pageRenderPolicy(job.url.hostname);
        const generic = this.#pageRenderPolicy(job.url.hostname, null);
        if (selected.resolved.stable_hash() !== generic.resolved.stable_hash()) {
          let recaptureAttempt: number | null = null;
          try {
            recaptureAttempt = this.#state.beginCaptureAttempt(
              key(normalize_url(null, job.url.href, this.#cfg.sortQuery, this.#cfg.stripWww)),
              result.final_url || job.url.href,
              selected.policy.stable_hash(),
              selected.resolved.stable_hash(),
              selected.contributors,
            );
            latestAttemptId = recaptureAttempt;
            if (recaptureAttempt !== null) this.#latestCaptureAttempts.set(pageKey, recaptureAttempt);
            const recaptured = await this.#pool.render(result.final_url || job.url.href, selected.policy);
            await this.#attachBrowserSession(recaptureAttempt, recaptured);
            if (classifyRenderedHtml(recaptured.html, MIN_PAGE_BYTES).type === "accept") {
              this.#state.finishCaptureAttempt(attemptId, "success", result.final_url, result.document_metadata.status, result.document_metadata.header("content-type") ?? "text/html", new TextEncoder().encode(result.html).byteLength, "", captureAttemptDetails(result, disposition.classifierId(), disposition.decision()));
              result = recaptured;
              acceptedAttemptId = recaptureAttempt;
              acceptedDetails = captureAttemptDetails(recaptured, "generic.accept", "accept");
              this.#state.markPlatformSeedRecaptured(key(normalize_url(null, job.url.href, this.#cfg.sortQuery, this.#cfg.stripWww)), platform.platform);
            } else {
              this.#state.finishCaptureAttempt(recaptureAttempt, "rejected", recaptured.final_url, recaptured.document_metadata.status, "text/html", new TextEncoder().encode(recaptured.html).byteLength, "page classification rejected recapture", captureAttemptDetails(recaptured));
            }
          } catch (error) {
            this.#state.finishCaptureAttempt(recaptureAttempt, "failed", "", statusFromError(error) ?? null, "", null, String(error));
            console.warn(`platform recapture failed for ${job.url.href}: ${String(error)}`);
          }
        }
      }
    }
    const pageUrl = new URL(result.final_url || job.url.href);
    const page = normalize_url(null, pageUrl.href, this.#cfg.sortQuery, this.#cfg.stripWww);
    const relative = local_path(this.#seed.hostname, normalize_url(null, job.url.href, this.#cfg.sortQuery, this.#cfg.stripWww), Kind.PAGE, this.#cfg.reserved);
    const source = result.html;
    const discoveredPages: Array<{ url: URL; depth: number; referer: string }> = [];
    const [html, htmlReport] = rewrite_html(source, page.toString(), (raw, kind) => {
      const fragment = new URL(raw).hash;
      const parsed = canonicalize(Url.parse(raw), this.#cfg.sortQuery, this.#cfg.stripWww);
      const target = new URL(parsed.toString());
      let admitted = false;
      let targetPath: string;
      if (kind === "page") {
        admitted = this.#canRewritePage(target, job.depth + 1, page.toString());
        if (admitted && !this.#cfg.single && !disallowed_page(parsed) && !substack_archive_page(parsed)) {
          discoveredPages.push({ url: target, depth: job.depth + 1, referer: page.toString() });
        }
        targetPath = local_path(this.#seed.hostname, parsed, Kind.PAGE, this.#cfg.reserved);
      } else {
        admitted = this.#offerAsset(target, page.toString());
        targetPath = this.#assetPath(parsed);
      }
      if (!admitted) return raw;
      return `${rel(dirname(relative), targetPath)}${kind === "page" ? fragment : ""}`;
    }, {
      banner: `cloned by grab from ${job.url.href}`,
      keep_noscript: this.#cfg.keepNoscript,
      preserve_hidden_states: !this.#cfg.offlineReveal,
      respect_meta_robots: this.#cfg.respectRobots,
      accept_exts: this.#cfg.acceptAssetExts,
      sort_query: this.#cfg.sortQuery,
      strip_www: this.#cfg.stripWww,
      canvas_data_uris: result.canvas_data_uris,
    });
    if (!htmlReport.meta_robots_nofollow) {
      for (const discovered of discoveredPages) this.#offerPage(discovered.url, discovered.depth, discovered.referer);
    }
    this.#downloader.remember(result.collected_responses, this.#assets.values().flatMap((asset) => [asset.url.href, ...(asset.fallback === undefined ? [] : [asset.fallback.href])]));
    try {
      await writeText(this.#cfg.outDir, relative, html);
    } catch (error) {
      const pageWriteError = CrawlError.new(ErrorKind.PAGE_WRITE, String(error));
      this.#state.finishCaptureAttempt(acceptedAttemptId, "rejected", result.final_url, result.document_metadata.status, "text/html", new TextEncoder().encode(html).byteLength, pageWriteError.reason, acceptedDetails, pageWriteError.kind);
      throw pageWriteError;
    }
    this.#state.finishCaptureAttempt(acceptedAttemptId, "success", result.final_url, result.document_metadata.status, result.document_metadata.header("content-type") ?? "text/html", new TextEncoder().encode(result.html).byteLength, "", acceptedDetails);
    await this.#state.markVisitedMeta(key(normalize_url(null, job.url.href, this.#cfg.sortQuery, this.#cfg.stripWww)), page.toString(), {
      localPath: relative,
      contentType: "text/html; charset=utf-8",
      contentLength: new TextEncoder().encode(html).byteLength,
      contentHash: await sha256Hex(new TextEncoder().encode(html)),
    });
    const linkKeys = htmlReport.meta_robots_nofollow ? [] : [...new Set(discoveredPages.map((item) => key(normalize_url(null, item.url.href, this.#cfg.sortQuery, this.#cfg.stripWww))))].sort();
    await this.#state.setLinkSetHash(key(normalize_url(null, job.url.href, this.#cfg.sortQuery, this.#cfg.stripWww)), await sha256Hex(new TextEncoder().encode(linkKeys.join("\n"))));
    this.#state.setManifestLatestAttempt(pageKey, latestAttemptId);
    this.#pagesDone += 1;
    this.#stats.record_page(local_path(this.#seed.hostname, normalize_url(null, job.url.href, this.#cfg.sortQuery, this.#cfg.stripWww), Kind.PAGE, this.#cfg.reserved), false);
    console.info(`  ${relative} (${format_size(new TextEncoder().encode(html).byteLength)})`);
  }

  async #download(job: AssetJob, assetAttemptId: number | null): Promise<void> {
    const assetKey = key(normalize_url(null, job.url.href, this.#cfg.sortQuery, this.#cfg.stripWww));
    let result;
    let fallbackUsed = false;
    try { result = await this.#downloader.get(this.#transportUrl(job.url).href, job.referer, job.retries > 0); }
    catch (error) {
      if (job.fallback !== undefined && error instanceof DownloadError && (!error.retryable || job.retries >= MAX_ASSET_RETRIES)) {
        try {
          result = await this.#downloader.get(this.#transportUrl(job.fallback).href, job.referer, job.retries > 0);
          fallbackUsed = true;
        }
        catch (fallbackError) {
          if (fallbackError instanceof DownloadError && (fallbackError.kind === "too_large" || fallbackError.kind === "too_small")) throw fallbackError;
          throw error;
        }
      } else {
        if (error instanceof DownloadError && error.retryable && job.retries < MAX_ASSET_RETRIES) {
          console.warn(`retrying asset url=${job.url.href} attempt=${job.retries + 1} reason=${String(error)}`);
          const failureKind = downloadFailureKind(error);
          this.#state.markAssetFailed(assetKey, job.url.href, job.referer, String(error), failureKind);
          this.#state.finishCaptureAttempt(assetAttemptId, "retry", "", error.status ?? null, "", null, String(error), {
            classifierId: "asset.capture",
            classificationDecision: "retry",
          }, failureKind);
          this.#state.setResourceManifestLatestAttempt("asset", assetKey, assetAttemptId);
          this.#queueAssetRetry(job);
          return;
        }
        throw error;
      }
    }
    const path = local_path(this.#seed.hostname, normalize_url(null, job.url.href, this.#cfg.sortQuery, this.#cfg.stripWww), Kind.ASSET, this.#cfg.reserved);
    let bytes = result.bytes;
    if (result.contentType.startsWith("text/css") || path.endsWith(".css")) {
      const css = rewrite_css(new TextDecoder().decode(bytes), job.url.href, (raw) => {
        const fragment = new URL(raw).hash;
        const parsed = normalize_url(null, raw, this.#cfg.sortQuery, this.#cfg.stripWww);
        if (!this.#offerAsset(new URL(parsed.toString()), job.url.href, "css")) return raw;
        return `${rel(dirname(path), this.#assetPath(parsed))}${fragment}`;
      }, { sort_query: this.#cfg.sortQuery, strip_www: this.#cfg.stripWww });
      bytes = new TextEncoder().encode(css);
    }
    try { await writeBytes(this.#cfg.outDir, path, bytes); }
    catch (error) { throw CrawlError.new(ErrorKind.ASSET_WRITE, String(error)); }
    const etag = result.metadata.header("etag");
    const lastModified = result.metadata.header("last-modified");
    const metadata = {
      localPath: path,
      contentType: result.contentType,
      contentLength: bytes.byteLength,
      contentHash: await sha256Hex(bytes),
      httpStatus: result.metadata.status,
      ...(etag === undefined ? {} : { etag }),
      ...(lastModified === undefined ? {} : { lastModified }),
    };
    await this.#state.markAssetDoneMeta(assetKey, metadata);
    this.#state.finishCaptureAttempt(assetAttemptId, "success", job.url.href, result.metadata.status, result.contentType, bytes.byteLength, "", {
      classifierId: "asset.capture",
      classificationDecision: "success",
    }, "", metadata.contentHash);
    this.#state.setResourceManifestLatestAttempt("asset", assetKey, assetAttemptId);
    this.#assetsDone += 1;
    this.#stats.record_asset();
    const logSuffix = fallbackUsed ? " (fallback original)" : "";
    console.info(`  ${path} (${format_size(bytes.byteLength)})${logSuffix}`);
  }

  #queueAssetRetry(job: AssetJob): void {
    const host = job.url.hostname.toLowerCase();
    const startCoordinator = this.#assetRetryBatches.enqueue(host, { ...job, retries: job.retries + 1 }, performance.now() + assetRetryDelay(job.retries + 1));
    this.#outstanding += 1;
    if (!startCoordinator) return;
    let task: Promise<void>;
    task = this.#coordinateAssetRetries(host).catch((error: unknown) => {
      if (!this.#workerFailed) {
        this.#workerFailed = true;
        this.#workerError = error;
      }
      this.#stopping = true;
      this.#localCancellation.abort("worker-failed");
      this.#cancelQueues();
    }).finally(() => this.#assetRetryTasks.delete(task));
    this.#assetRetryTasks.add(task);
  }

  async #coordinateAssetRetries(host: string): Promise<void> {
    while (true) {
      const nextFlush = this.#assetRetryBatches.nextFlush(host);
      if (nextFlush === undefined) return;
      if (!await delayOrAbort(Math.max(0, nextFlush - performance.now()), this.#cancellation)) {
        this.#releaseWork(this.#assetRetryBatches.discard(host));
        return;
      }
      if (this.#stopping || this.#cancellation.aborted) {
        this.#releaseWork(this.#assetRetryBatches.discard(host));
        return;
      }
      const pending = this.#assetRetryBatches.takeDue(host, performance.now());
      if (pending === undefined) continue;
      for (let index = 0; index < pending.length; index += 1) {
        const job = pending[index]!;
        try {
          const assetKey = key(normalize_url(null, job.url.href, this.#cfg.sortQuery, this.#cfg.stripWww));
          this.#state.retryAsset(assetKey);
          if (!this.#assets.push_back(job)) this.#releaseWork(1);
        } catch (error) {
          this.#releaseWork(pending.length - index);
          throw error;
        }
      }
      if (this.#assetRetryBatches.finish(host)) return;
    }
  }

  #assetPath(url: Url): string {
    return this.#state.assetLocalPath(key(url)) ?? local_path(this.#seed.hostname, url, Kind.ASSET, this.#cfg.reserved);
  }

  #canRewritePage(url: URL, depth: number, referer: string): boolean {
    const parsed = normalize_url(null, url.href, this.#cfg.sortQuery, this.#cfg.stripWww);
    if (!same_site(this.#seedUrl, parsed, this.#cfg.subdomains)) return false;
    if (!this.#pageInScope(parsed)) {
      this.#state.recordDiscovery({
        kind: "page", key: key(parsed), url: parsed.toString(), depth, source: "html", sourceUrl: referer,
        accepted: false, reason: "out-of-scope",
      });
      return false;
    }
    const direction = traversal_direction(normalize_url(null, referer, this.#cfg.sortQuery, this.#cfg.stripWww), parsed);
    if (direction === TraversalDirection.UP && !this.#cfg.crawlUp) return false;
    if (direction === TraversalDirection.DOWN && !this.#cfg.crawlDown) return false;
    if (direction === TraversalDirection.SAME && !this.#cfg.crawlSame) return false;
    return true;
  }

  #pageInScope(url: Url): boolean {
    return key(url) === key(this.#seedUrl) || in_scope(this.#seedUrl, url, {
      subdomains: this.#cfg.subdomains,
      scope_prefix: this.#cfg.scopePrefix,
      exclude_paths: this.#cfg.excludePaths,
    });
  }

  #parseDurableUrl(raw: string, kind: string): URL | null {
    try { return new URL(raw); }
    catch (error) {
      this.#failures.push(`invalid durable ${kind} URL ${JSON.stringify(raw)}: ${String(error)}`);
      return null;
    }
  }

  #enqueueExistingPage(url: URL, depth: number, referer: string): void {
    const parsed = normalize_url(null, url.href, this.#cfg.sortQuery, this.#cfg.stripWww);
    const canonical = new URL(parsed.toString());
    const normalized = key(parsed);
    if (!this.#pageInScope(parsed)) {
      this.#state.recordDiscovery({ kind: "page", key: normalized, url: canonical.href, depth, source: "update", sourceUrl: referer, accepted: false, reason: "out-of-scope" });
      return;
    }
    if (this.#cfg.maxDepth > 0 && depth > this.#cfg.maxDepth) return;
    if (this.#seenPages.has(normalized)) return;
    if (!this.#state.preparePageForUpdate(normalized)) return;
    this.#seenPages.add(normalized);
    this.#pushPage({ url: canonical, depth, retries: 0, browserRetries: 0, rateLimitRetries: 0 });
    this.#outstanding += 1;
    this.#state.recordDiscovery({ kind: "page", key: normalized, url: canonical.href, depth, source: "update", sourceUrl: referer, accepted: true, reason: "queued" });
  }

  #enqueueExistingAsset(url: URL, referer: string): void {
    const parsed = normalize_url(null, url.href, this.#cfg.sortQuery, this.#cfg.stripWww);
    const assetKey = key(parsed);
    if (this.#seenAssets.has(assetKey) || this.#seenPages.has(assetKey)) return;
    this.#seenAssets.add(assetKey);
    this.#assets.push_back({ url: new URL(parsed.toString()), referer, retries: 0 });
    this.#outstanding += 1;
  }

  #enqueueUpdatedAsset(url: URL, referer: string): void {
    if (this.#stopping) return;
    const parsed = normalize_url(null, url.href, this.#cfg.sortQuery, this.#cfg.stripWww);
    const assetKey = key(parsed);
    if (this.#seenAssets.has(assetKey) || this.#seenPages.has(assetKey)) return;
    if (!this.#state.prepareAssetForUpdate(assetKey, parsed.toString(), referer, "update")) return;
    this.#enqueueExistingAsset(new URL(parsed.toString()), referer);
    this.#state.recordDiscovery({ kind: "asset", key: assetKey, url: parsed.toString(), depth: null, source: "full-update", sourceUrl: referer, accepted: true, reason: "queued" });
  }

  #enqueuePendingPage(url: URL, depth: number, referer: string): void {
    if (this.#stopping) return;
    const parsed = normalize_url(null, url.href, this.#cfg.sortQuery, this.#cfg.stripWww);
    const canonical = new URL(parsed.toString());
    const normalized = key(parsed);
    if (["visited", "not_found", "skipped"].includes(this.#state.pageStatus(normalized) ?? "")) return;
    if (this.#cfg.maxPages > 0 && this.#seenPages.size >= this.#cfg.maxPages) return;
    if (!this.#pageInScope(parsed)) {
      this.#state.recordDiscovery({ kind: "page", key: normalized, url: canonical.href, depth, source: "resume", sourceUrl: "", accepted: false, reason: "out-of-scope" });
      this.#state.markPageSkipped(normalized, canonical.href, "out-of-scope", "outside configured page scope");
      return;
    }
    if (this.#seenPages.has(normalized) || this.#seenAssets.has(normalized)) return;
    this.#seenPages.add(normalized);
    this.#pushPage({ url: canonical, depth, retries: 0, browserRetries: 0, rateLimitRetries: 0 });
    this.#outstanding += 1;
  }

  #enqueuePendingAsset(url: URL, referer: string): void {
    this.#offerAsset(url, referer, "resume");
  }

  #enqueueFailedPage(url: URL): void {
    if (this.#stopping) return;
    const parsed = normalize_url(null, url.href, this.#cfg.sortQuery, this.#cfg.stripWww);
    const canonical = new URL(parsed.toString());
    const normalized = key(parsed);
    const decision = (accepted: boolean, reason: string): void => this.#state.recordDiscovery({
      kind: "page", key: normalized, url: canonical.href, depth: 0, source: "retry", sourceUrl: "", accepted, reason,
    });
    if (disallowed_page(parsed) || substack_archive_page(parsed)) { decision(false, "disallowed"); return; }
    if (!likely_page(parsed)) { this.#offerAsset(canonical, "", "retry"); return; }
    if (!this.#pageInScope(parsed)) {
      decision(false, "out-of-scope");
      this.#state.markPageSkipped(normalized, canonical.href, "out-of-scope", "outside configured page scope");
      return;
    }
    if (["visited", "not_found", "skipped"].includes(this.#state.pageStatus(normalized) ?? "")) { decision(false, "already-visited"); return; }
    if (this.#seenPages.has(normalized) || this.#seenAssets.has(normalized)) { decision(false, "duplicate"); return; }
    if (this.#cfg.maxPages > 0 && this.#seenPages.size >= this.#cfg.maxPages) { decision(false, "max-pages"); return; }
    if (!this.#state.preparePageRetry(normalized)) { decision(false, "duplicate"); return; }
    this.#seenPages.add(normalized);
    this.#pushPage({ url: canonical, depth: 0, retries: 0, browserRetries: 0, rateLimitRetries: 0 });
    this.#outstanding += 1;
    decision(true, "queued");
  }

  #enqueueFailedAsset(url: URL, referer: string, source: string): void {
    if (this.#stopping) return;
    const parsed = normalize_url(null, url.href, this.#cfg.sortQuery, this.#cfg.stripWww);
    const assetKey = key(parsed);
    const decision = (accepted: boolean, reason: string): void => this.#state.recordDiscovery({
      kind: "asset", key: assetKey, url: parsed.toString(), depth: null, source, sourceUrl: referer, accepted, reason,
    });
    if (is_tracking_subdomain(parsed.host ?? "")) { decision(false, "tracking-subdomain"); return; }
    if (blacklisted_asset(parsed)) { decision(false, is_shopify_checkout_web(parsed) ? "shopify-checkout-web" : "blacklisted"); return; }
    if (this.#seenAssets.has(assetKey) || this.#seenPages.has(assetKey)) { decision(false, "duplicate"); return; }
    if (!this.#state.prepareAssetRetry(assetKey, source, this.#cfg.retryFailed)) { decision(false, "duplicate"); return; }
    this.#seenAssets.add(assetKey);
    this.#assets.push_back({ url: new URL(parsed.toString()), referer, retries: 0 });
    this.#outstanding += 1;
    decision(true, "queued");
  }

  async #loadRobots(): Promise<void> {
    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort(), this.#cfg.timeoutMs);
    let response: Response | undefined;
    try {
      const robotsUrl = new URL("/robots.txt", this.#transportUrl(this.#seed));
      response = await fetch(robotsUrl, { headers: { "user-agent": this.#cfg.userAgent }, signal: controller.signal, redirect: "manual" });
      if (!response.ok) return;
      const bytes = await readBoundedResponseBody(response, MAX_ROBOTS_BYTES, {
        resource: "robots.txt", url: robotsUrl.href, abort: () => controller.abort(),
      });
      this.#robots = parseRobots(new TextDecoder().decode(bytes), "grab");
    } catch (error) {
      if (error instanceof ResponseTooLargeError) throw error;
      // An unavailable robots file permits crawling, but an oversized one is a policy violation.
    }
    finally {
      clearTimeout(timer);
      await response?.body?.cancel().catch(() => undefined);
    }
  }

  async #seedSitemaps(): Promise<void> {
    const sitemapStarted = performance.now();
    console.info("seeding from sitemaps …");
    const policy = {
      canonicalize: (raw: string): string => {
        try { return canonicalize(Url.parse(raw), this.#cfg.sortQuery, this.#cfg.stripWww).toString(); }
        catch { return raw; }
      },
      resolvePage: (raw: string): URL | null => {
        try {
          const parsed = normalize_url(null, raw, this.#cfg.sortQuery, this.#cfg.stripWww);
          if (!in_scope(this.#seedUrl, parsed, { subdomains: this.#cfg.subdomains, scope_prefix: "", exclude_paths: [] }) || !likely_page(parsed)) return null;
          return new URL(parsed.toString());
        } catch { return null; }
      },
    };
    const entries = await seedFromSitemaps(nativeSitemapFetcher, this.#transportUrl(this.#seed), this.#robots.sitemaps, this.#cfg.timeoutMs / 1000, policy, this.#cfg.stripWww);
    console.info(`sitemap: discovery finished in ${((performance.now() - sitemapStarted) / 1000).toFixed(3)}s`);
    if (entries.length === 0) {
      console.info("sitemap: 0 URLs collected");
      console.warn("sitemap discovery returned no crawlable URLs; crawl completion cannot establish sitemap coverage");
      return;
    }
    const candidates: URL[] = [];
    for (const entry of entries) {
      const parsed = normalize_url(null, entry.url.href, this.#cfg.sortQuery, this.#cfg.stripWww);
      const canonical = new URL(parsed.toString());
      const pageKey = key(parsed);
      if (disallowed_page(parsed) || substack_archive_page(parsed) || !likely_page(parsed)) continue;
      if (!this.#pageInScope(parsed)) {
        this.#state.recordDiscovery({ kind: "page", key: pageKey, url: canonical.href, depth: 1, source: "sitemap", sourceUrl: "", accepted: false, reason: "out-of-scope" });
        continue;
      }
      candidates.push(canonical);
    }
    const remaining = this.#cfg.maxPages > 0 ? Math.max(0, this.#cfg.maxPages - this.#seenPages.size) : candidates.length;
    let enqueued = 0;
    for (const canonical of candidates.slice(0, remaining)) {
      const pageKey = key(Url.parse(canonical.href));
      if (this.#seenPages.has(pageKey) || !this.#state.offerPage(pageKey, canonical.href, 1, "", "sitemap")) continue;
      this.#seenPages.add(pageKey);
      this.#pushPage({ url: canonical, depth: 1, retries: 0, browserRetries: 0, rateLimitRetries: 0 });
      this.#outstanding += 1;
      enqueued += 1;
    }
    const skipped = entries.length - enqueued;
    console.info(skipped > 0
      ? `sitemap: ${entries.length} URLs collected, ${skipped} already done, ${enqueued} enqueued`
      : `sitemap: ${entries.length} URLs collected, all enqueued`);
    const bySitemap = new Map<string, number>();
    for (const entry of entries) bySitemap.set(entry.sitemap, (bySitemap.get(entry.sitemap) ?? 0) + 1);
    for (const [sitemap, count] of bySitemap) console.info(`sitemap ${sitemap} collected ${count} URLs`);
  }

  #transportUrl(url: URL): URL {
    const result = new URL(url.href);
    if (this.#cfg.httpOnly && result.protocol === "https:") result.protocol = "http:";
    return result;
  }

  #pageRenderPolicy(host: string, platform: Platform | null = this.#platforms.get(host) ?? null): { policy: RenderPolicy; resolved: ReturnType<typeof resolve_for_page>; contributors: string } {
    const resolved = resolve_for_page(host, platform, { scroll: this.#cfg.policy.scroll, settle_ms: Math.floor(this.#cfg.policy.settle * 1000) });
    const hooks = [
      ...this.#cfg.policy.hooks,
      ...resolved.document_start_hooks.map((hook) => new ScriptHook(hook.id, HookPhase.DOCUMENT_START, hook.definition, HookFailurePolicy.CONTINUE)),
      ...resolved.behavior_hooks.map((hook) => new ScriptHook(hook.id, HookPhase.AFTER_INITIAL_SETTLE, hook.definition, HookFailurePolicy.CONTINUE)),
      ...resolved.pre_capture_hooks.map((hook) => new ScriptHook(hook.id, HookPhase.BEFORE_CAPTURE, hook.definition, HookFailurePolicy.CONTINUE)),
    ];
    const policy = new RenderPolicy({
      ...this.#cfg.policy,
      scroll: resolved.auto_scroll ?? this.#cfg.policy.scroll,
      settle: (resolved.settle_timeout_ms ?? Math.floor(this.#cfg.policy.settle * 1000)) / 1000,
      network_access: new NetworkAccessPolicy(this.#cfg.policy.network_access.block_unmatched_http, this.#cfg.policy.network_access.allowed_http_origins, [...this.#cfg.policy.network_access.blocked_http_url_prefixes, ...resolved.request_blocks.map((rule) => rule.pattern)]),
      ignored_target_url_prefixes: [...this.#cfg.policy.ignored_target_url_prefixes, ...resolved.readiness_ignores.map((rule) => rule.signal)],
      hooks: [...hooks, ...(this.#cfg.offlineReveal ? [offline_reveal_hook()] : [])],
    });
    return { policy, resolved, contributors: contributors_json(resolved) };
  }

  async #attachBrowserSession(attemptId: number | null, result: CrawlPageCapture): Promise<void> {
    if (attemptId === null || this.#pool.provenance === undefined) return;
    const generation = result.browser_generation;
    if (generation === undefined) return;
    const provenance = this.#pool.provenance_for_generation?.(generation) ?? await this.#pool.provenance();
    if (generation !== undefined && provenance.generation !== generation) {
      throw new Error(`browser provenance generation ${provenance.generation} does not match render generation ${generation}`);
    }
    const sessionId = this.#state.recordBrowserSession(provenance);
    this.#state.setCaptureAttemptBrowserSession(attemptId, sessionId);
  }

  #linkLatestCaptureAttempt(pageKey: string): void {
    this.#state.setManifestLatestAttempt(pageKey, this.#latestCaptureAttempts.get(pageKey) ?? null);
  }

  async #writeTrace(url: string, result: CrawlPageCapture | null, error: unknown): Promise<void> {
    if (this.#cfg.debugTraceDir === null) return;
    const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(url)));
    const name = Array.from(digest, (byte) => byte.toString(16).padStart(2, "0")).join("");
    await fs.mkdir(this.#cfg.debugTraceDir, { recursive: true });
    await fs.writeFile(`${this.#cfg.debugTraceDir}/${name}.json`, JSON.stringify({
      url,
      browser_generation: result?.browser_generation ?? null,
      readiness: result?.readiness ?? null,
      diagnostics: result?.diagnostics ?? (error instanceof RenderError ? error.diagnostics : null),
      error: error === null ? null : String(error),
    }, null, 2));
  }

  #pushPage(job: PageJob): void {
    if (this.#cfg.traversal === "dfs") this.#pages.push_front(job);
    else this.#pages.push_back(job);
  }

  #completeWork(): void {
    this.#releaseWork(1);
  }

  #releaseWork(count: number): void {
    this.#outstanding = Math.max(0, this.#outstanding - count);
    if (this.#outstanding === 0) { this.#pages.close(); this.#assets.close(); }
  }

  #cancelQueues(): void {
    const pendingRetries = this.#assetRetryBatches.clear();
    this.#releaseWork(this.#pages.cancel() + this.#assets.cancel() + pendingRetries);
  }
}

function dirname(path: string): string { const at = path.lastIndexOf("/"); return at < 0 ? "" : path.slice(0, at); }
function browserErrorFromRender(error: unknown): BrowserError | null {
  if (error instanceof RenderError) return error.error;
  return error instanceof BrowserError ? error : null;
}
function isTransientRenderFailure(error: unknown): boolean {
  const browserError = browserErrorFromRender(error);
  if (browserError === null || browserError.kind === "not_html") return false;
  if (browserError.kind === "http_status") return browserError.status === 408 || browserError.status === 425 || browserError.status === 429 || (browserError.status ?? 0) >= 500;
  return browserError.kind === "timeout" || browserError.kind === "connection_dead" || browserError.kind === "pool_closed" || browserError.kind === "browser_crashed" || browserError.kind === "backend";
}
function isInfrastructureRenderFailure(error: unknown): boolean {
  return browserErrorFromRender(error)?.is_infrastructure() ?? false;
}
function renderRetryDelay(attempt: number): number {
  const seconds = Math.min(1 << Math.min(Math.max(attempt - 1, 0), BACKOFF_EXPONENT_CAP), Math.ceil(ASSET_BACKOFF_CAP / 1000));
  const jitter = Math.random() * seconds * 0.5;
  return (Math.random() < 0.5 ? seconds + jitter : seconds - jitter) * 1000;
}
function assetRetryDelay(attempt: number): number {
  const seconds = Math.min(1 << Math.min(Math.max(attempt - 1, 0), BACKOFF_EXPONENT_CAP), ASSET_BACKOFF_CAP / 1000);
  const jitter = Math.random() * seconds * 0.5;
  return (Math.random() < 0.5 ? seconds + jitter : seconds - jitter) * 1000;
}
function browserRequeueDelay(attempt: number): number {
  return Math.min(1 << Math.min(Math.max(attempt - 1, 0), BROWSER_REQUEUE_EXPONENT_CAP), BROWSER_REQUEUE_BACKOFF_CAP / 1000) * 1000;
}
function downloadFailureKind(error: DownloadError): ErrorKind {
  if (error.kind === "too_large") return ErrorKind.ASSET_TOO_LARGE;
  if (error.kind === "too_small") return ErrorKind.ASSET_TOO_SMALL;
  if (error.kind === "host_banned") return ErrorKind.HOST_BANNED;
  if (error.kind === "timeout") return ErrorKind.TIMEOUT;
  if (error.networkKind === "write") return ErrorKind.ASSET_WRITE;
  return error.status === undefined ? ErrorKind.ASSET_NETWORK : ErrorKind.ASSET_HTTP;
}
function captureAttemptDetails(result: CrawlPageCapture, classifierId = "", classificationDecision = ""): CaptureAttemptDetails {
  return {
    readinessTermination: result.readiness?.termination ?? "",
    readinessJson: result.readiness === undefined ? "" : jsonEvidence(result.readiness),
    stageTimingsJson: result.diagnostics === undefined ? "[]" : stageTimingsJson(result.diagnostics),
    hookResultsJson: result.diagnostics === undefined ? "[]" : hookResultsJson(result.diagnostics),
    fingerprintJson: fingerprintJson(result.diagnostics?.fingerprint),
    networkObservationsTruncated: result.diagnostics?.network_observations_truncated ?? false,
    classifierId,
    classificationDecision,
  };
}
function jsonEvidence(value: unknown): string {
  const marker = "__grab_json_bigint__";
  const json = JSON.stringify(value, (_key, entry: unknown) => typeof entry === "bigint" ? `${marker}${entry}` : entry);
  return json.replace(new RegExp(`"${marker}(-?\\d+)"`, "g"), "$1");
}
function statusFromError(error: unknown): number | undefined {
  if (error instanceof RenderError) return error.error.status;
  if (typeof error === "object" && error !== null && "status" in error && typeof error.status === "number") return error.status;
  return undefined;
}

function capturePolicy(base: RenderPolicy, reveal: boolean, platform: Platform | null = null): RenderPolicy {
  const blocked = platform === "shopify" ? [...base.network_access.blocked_http_url_prefixes, "/cdn/shopifycloud/checkout-web/"] : base.network_access.blocked_http_url_prefixes;
  return new RenderPolicy({
    ...base,
    network_access: new NetworkAccessPolicy(base.network_access.block_unmatched_http, base.network_access.allowed_http_origins, blocked),
    hooks: [...base.hooks, ...(reveal ? [offline_reveal_hook()] : [])],
  });
}
function retryAfter(error: unknown): number {
  if (error instanceof RenderError) return retryAfter(error.error);
  if (error instanceof BrowserError && error.response !== undefined) return retryAfter(error.response);
  if (typeof error === "object" && error !== null && "retryAfterMs" in error && typeof error.retryAfterMs === "number") return error.retryAfterMs;
  if (typeof error === "object" && error !== null && "header" in error && typeof error.header === "function") {
    const value: unknown = error.header("retry-after");
    if (typeof value === "string") return retryAfterMs(value) ?? 10_000;
  }
  return 10_000;
}

function format_size(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1_048_576) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / 1_048_576).toFixed(1)} MB`;
}
function isFile(path: string): boolean { try { return fsSync.statSync(path).isFile(); } catch { return false; } }
async function writeText(root: string, relative: string, value: string): Promise<void> { await writeBytes(root, relative, new TextEncoder().encode(value)); }
async function writeBytes(root: string, relative: string, bytes: Uint8Array): Promise<void> { await writeMirrorFile(root, relative, bytes); }
function delay(ms: number): Promise<void> { return new Promise((resolve) => setTimeout(resolve, ms)); }
function delayOrAbort(ms: number, signal: AbortSignal): Promise<boolean> {
  if (signal.aborted) return Promise.resolve(false);
  return new Promise((resolve) => {
    const timer = setTimeout(() => { signal.removeEventListener("abort", abort); resolve(true); }, ms);
    const abort = (): void => { clearTimeout(timer); signal.removeEventListener("abort", abort); resolve(false); };
    signal.addEventListener("abort", abort, { once: true });
  });
}
async function sha256Hex(bytes: Uint8Array): Promise<string> {
  const input = bytes.slice().buffer as ArrayBuffer;
  const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", input));
  return [...digest].map((byte) => byte.toString(16).padStart(2, "0")).join("");
}
class PageClassificationError extends Error {
  override name = "PageClassificationError";
  constructor(
    readonly disposition: Retry | Blocked,
    readonly maxRetries: number,
    readonly retryAfterMs: number,
    readonly retryable: boolean,
  ) {
    super(disposition.type === "blocked" ? `page blocked: ${disposition.challenge}` : `page requires retry: ${disposition.reason}`);
  }
  retryDelay(attempt: number): number {
    if (this.disposition.type === "retry" && this.disposition.reason === "rate_limited") return this.retryAfterMs;
    if (this.disposition.type === "blocked") return this.retryAfterMs;
    return Math.min(8_000, 1_000 * 2 ** attempt);
  }
}
