import { inspect } from "node:util";
import { is_system_error } from "./system_error.ts";
import * as fs from "node:fs/promises";
/** Process-level lifecycle for one or more independent site crawls. */
import { DatabaseSync } from "node:sqlite";
import { BrowserCommonOptions, BrowserError, BrowserOptions, Pool } from "shadowdriver";
import type { ChromiumStats } from "shadowdriver";
import type { CrawlConfig, CrawlResult } from "./cloner.ts";
import { Cloner } from "./cloner.ts";
import { positiveConcurrencyCount } from "./concurrency.ts";
import { CHROMIUM_STATS_INTERVAL } from "./config.ts";
import { BrowserAdmission, RuntimeBudget } from "./admission.ts";
import { mirrorPath, validateMirrorNamespace } from "./mirror_fs.ts";
import {
  current_site,
  init_process,
  LogMultiplexer,
  site_dispatch,
} from "./logging.ts";

const CHROMIUM_LOG_HEADER = [
  "timestamp_ms", "kind", "targets", "page_targets", "worker_targets", "active_tabs", "active_tabs_high_water",
  "cdp_live_connections", "cdp_live_connections_high_water", "cdp_tab_connections_created", "cdp_commands",
  "cdp_pending", "cdp_pending_high_water", "cdp_pending_lock_contentions", "cdp_pending_lock_wait_ns",
  "cdp_pending_lock_max_wait_ns", "cdp_handler_lock_contentions", "cdp_handler_lock_wait_ns",
  "cdp_handler_lock_max_wait_ns", "cdp_bytes_sent", "cdp_bytes_received", "cdp_largest_received_message_bytes",
  "cdp_write_queue_depth", "cdp_write_queue_high_water", "cdp_response_body_commands", "cdp_response_body_bytes",
  "cdp_response_body_in_flight", "cdp_response_body_in_flight_high_water", "cdp_json_parse_ns", "cdp_json_parse_max_ns",
  "cdp_command_timeouts", "cdp_dropped_responses", "cdp_dropped_events", "cdp_late_responses", "processes",
  "open_fds", "process_memory_reports", "process_memory_bytes", "process_rss_reports", "process_rss_bytes",
  "js_heap_used_bytes", "js_heap_total_bytes", "documents", "nodes", "js_event_listeners", "cpu_time_seconds",
  "cpu_delta_seconds", "cpu_percent", "process_type", "pid", "process_cpu_time_seconds", "process_rss_bytes",
  "target_id", "url", "heap_used_bytes", "heap_total_bytes",
].join("\t");
export interface CoordinatorOptions {
  readonly seeds: readonly string[];
  readonly crawl: CrawlConfig;
  readonly browser?: BrowserOptions;
  readonly cookiesFile?: string;
  readonly quiet?: boolean;
  readonly logLevel?: string | null;
  readonly resume?: boolean;
  readonly refresh?: boolean;
}

export class CoordinatorInterruptedError extends Error {
  readonly signal: "SIGINT" | "SIGTERM";

  constructor(signal: "SIGINT" | "SIGTERM") {
    super(signal === "SIGTERM" ? "Batch terminated by SIGTERM after shutdown" : "Batch interrupted by Ctrl-C after shutdown");
    this.name = "CoordinatorInterruptedError";
    this.signal = signal;
  }
}

/** Start one shared Chromium pool, run each site's isolated queues, then close it. */
export async function run(options: CoordinatorOptions): Promise<readonly CrawlResult[]> {
  const logger = init_process(options.logLevel === undefined ? {} : { log_level: options.logLevel }, options.quiet ?? false);
  const multiplexer = new LogMultiplexer();
  return await with_console_logging(logger, () => run_coordinated(options, logger, multiplexer));
}

async function run_coordinated(
  options: CoordinatorOptions,
  logger: ReturnType<typeof init_process>,
  multiplexer: LogMultiplexer,
): Promise<readonly CrawlResult[]> {
  if (options.seeds.length === 0) throw new TypeError("at least one website is required");
  const outputRoot = options.crawl.outDir ?? options.crawl.out_dir;
  if (!outputRoot) throw new TypeError("crawl output directory is required");
  const reserved = validateMirrorNamespace(options.crawl.reserved ?? "_grab");
  const baseOptions = options.browser ?? new BrowserOptions();
  const pagesPerSite = positiveConcurrencyCount(
    "browser_pages",
    options.crawl.browserPages ?? options.crawl.browser_pages ?? baseOptions.common.workers,
  );
  const pageWorkers = positiveConcurrencyCount("workers", options.crawl.workers ?? 4);
  const assetWorkers = positiveConcurrencyCount("asset_workers", options.crawl.assetWorkers ?? options.crawl.asset_workers ?? 8);
  const poolWorkers = pagesPerSite * options.seeds.length;
  if (!Number.isSafeInteger(poolWorkers)) throw new RangeError("shared browser worker count must be a positive safe integer");
  console.info(
    `batch crawl concurrency: websites=${options.seeds.length} page_workers_per_website=${pageWorkers} ` +
      `page_workers_total=${pageWorkers * options.seeds.length} asset_workers_per_website=${assetWorkers} ` +
      `asset_workers_total=${assetWorkers * options.seeds.length} browser_pages_per_website=${pagesPerSite} ` +
      `browser_pages_total=${poolWorkers}`,
  );
  console.info(
    `Crawling ${options.seeds.length} website(s): ${pageWorkers} page workers/site ` +
      `(${pageWorkers * options.seeds.length} total), ${assetWorkers} asset workers/site ` +
      `(${assetWorkers * options.seeds.length} total), ${pagesPerSite} browser pages/site (${poolWorkers} total)`,
  );
  const browserAdmission = new BrowserAdmission(poolWorkers);
  const runtimeBudget = new RuntimeBudget();
  const roots = new Set<string>();
  for (const seed of options.seeds) {
    const host = new URL(seed).hostname.toLowerCase();
    const root = `${outputRoot.replace(/\/$/, "")}/${host}`;
    if (roots.has(root)) throw new TypeError(`website seeds share output directory: ${host}`);
    roots.add(root);
  }
  await fs.mkdir(outputRoot, { recursive: true });
  const batchStarted = Date.now();
  if (options.crawl.persist !== false && options.crawl.retry_failed !== true &&
    (options.resume === false || options.refresh === true)) {
    for (const root of roots) await reset_state(root, reserved);
  }

  const browserOptions = new BrowserOptions(new BrowserCommonOptions({ ...baseOptions.common, workers: poolWorkers }), baseOptions.backend);
  const pool = await Pool.create(browserOptions).catch((error: unknown) => {
    throw new Error(`failed to start browser: ${error instanceof Error ? error.message : String(error)}`);
  });
  let primaryError: unknown;
  let failed = false;
  let results: readonly CrawlResult[] | undefined;
  let telemetry: ChromiumTelemetry | undefined;
  let runtimeBudgetTimer: ReturnType<typeof setTimeout> | undefined;
  let removeShutdownHandlers = () => {};
  try {
    if (options.cookiesFile !== undefined) {
      try {
        await pool.set_cookies_file(options.cookiesFile);
      } catch (error) {
        throw new Error(`failed to install cookies from ${options.cookiesFile}: ${error instanceof Error ? error.message : String(error)}`);
      }
    }
    const shutdown = install_shutdown_handlers(pool, runtimeBudget);
    removeShutdownHandlers = shutdown.remove;
    const sites = options.seeds.map((seed, index) => {
      const host = new URL(seed).hostname.toLowerCase();
      const siteRoot = `${outputRoot.replace(/\/$/, "")}/${host}`;
      return { seed, index, siteRoot };
    });
    const previousRunIds = new Map<string, number>();
    const siteLogs = new Map<number, string>();
    for (const site of sites) {
      await fs.mkdir(site.siteRoot, { recursive: true });
      previousRunIds.set(site.siteRoot, await latest_run_id(site.siteRoot, reserved));
      const path = await mirrorPath(site.siteRoot, `${reserved}/grab.log`, true);
      await multiplexer.register_site(path);
      siteLogs.set(site.index, path);
    }
    telemetry = await ChromiumTelemetry.start(pool, sites.map((site) => ({ index: site.index, root: site.siteRoot, reserved })));
    const runs = sites.map((site) => {
      const config = {
        ...options.crawl,
        max_runtime: remaining_runtime(options.crawl.max_runtime ?? 0, batchStarted),
        outDir: site.siteRoot,
        out_dir: site.siteRoot,
      };
      const dispatch = site_dispatch(
        logger,
        new URL(site.seed).hostname.toLowerCase(),
        siteLogs.get(site.index)!,
        multiplexer,
        options.quiet ?? false,
      );
      return dispatch.run(async () => {
        console.info(`Starting: ${site.seed}`);
        console.info(`site crawl started site=${new URL(site.seed).hostname.toLowerCase()}`);
        try {
          return await new Cloner(site.seed, config, pool, {
            browserAdmission,
            siteIndex: site.index,
            cancellation: runtimeBudget.signal,
          }).run();
        } finally {
          try {
            await telemetry?.complete_site(site.index);
          } finally {
            await multiplexer.close_site(siteLogs.get(site.index)!);
          }
        }
      });
    });
    const maxRuntime = options.crawl.max_runtime ?? 0;
    if (maxRuntime > 0) {
      runtimeBudgetTimer = setTimeout(() => runtimeBudget.cancel(), Math.max(1, remaining_runtime(maxRuntime, batchStarted)));
    }
    const completed = await Promise.allSettled(runs);
    if (runtimeBudgetTimer !== undefined) clearTimeout(runtimeBudgetTimer);
    runtimeBudgetTimer = undefined;
    await telemetry.shutdown();
    telemetry = undefined;
    const failedRun = completed.find((result) => result.status === "rejected");
    const receivedSignal = shutdown.signal();
    if (failedRun?.status === "rejected") throw failedRun.reason;
    results = completed.map((result) => {
      if (result.status === "rejected") throw result.reason;
      return result.value;
    });
    for (const result of results) {
      await record_run_page_errors(
        result.outDir,
        reserved,
        previousRunIds.get(result.outDir) ?? 0,
        receivedSignal === null ? result.termination_reason : "interrupted",
      );
    }
    if (receivedSignal !== null) throw new CoordinatorInterruptedError(receivedSignal);
  } catch (error) {
    primaryError = error;
    failed = true;
  } finally {
    removeShutdownHandlers();
    if (runtimeBudgetTimer !== undefined) clearTimeout(runtimeBudgetTimer);
    if (telemetry !== undefined) {
      try { await telemetry.shutdown(); }
      catch (error) {
        const message = `coordinator cleanup failed owner=Chromium telemetry: ${error instanceof Error ? error.message : String(error)}`;
        console.error(message);
        if (!failed) {
          primaryError = new Error(message);
          failed = true;
        }
      }
    }
    try {
      await pool.terminate();
    } catch (error) {
      const message = `coordinator cleanup failed owner=browser pool: ${error instanceof Error ? error.message : String(error)}`;
      console.error(message);
      if (!failed) {
        primaryError = new Error(message);
        failed = true;
      }
    }
    try {
      await multiplexer.shutdown();
    } catch (error) {
      const message = `coordinator cleanup failed owner=site log multiplexer: ${error instanceof Error ? error.message : String(error)}`;
      console.error(message);
      if (!failed) {
        primaryError = new Error(message);
        failed = true;
      }
    }
  }
  if (failed) throw primaryError;
  if (results === undefined) throw new Error("coordinator completed without results");
  return results;
}

interface TelemetrySite {
  readonly index: number;
  readonly root: string;
  readonly reserved: string;
}

class ChromiumTelemetry {
  readonly #pool: Pool;
  readonly #mode: string;
  readonly #active: Map<number, TelemetrySite>;
  readonly #previousCpu = new Map<number, number>();
  #lastSampleAt = performance.now();
  #tail: Promise<void> = Promise.resolve();
  #failure: unknown;
  #failed = false;
  #timer: ReturnType<typeof setInterval> | undefined;
  #closed = false;

  private constructor(pool: Pool, sites: readonly TelemetrySite[]) {
    this.#pool = pool;
    this.#mode = sites.length > 1 ? "shared-process" : "single-site-process";
    this.#active = new Map(sites.map((site) => [site.index, site]));
  }

  static async start(pool: Pool, sites: readonly TelemetrySite[]): Promise<ChromiumTelemetry> {
    const telemetry = new ChromiumTelemetry(pool, sites);
    await telemetry.#enqueue(() => telemetry.#sample());
    telemetry.#timer = setInterval(() => {
      void telemetry.#enqueue(() => telemetry.#sample()).catch(() => {
        telemetry.#clearTimer();
      });
    }, CHROMIUM_STATS_INTERVAL);
    return telemetry;
  }

  async complete_site(index: number): Promise<void> {
    await this.#enqueue(async () => {
      if (!this.#active.has(index)) return;
      await this.#sample();
      this.#active.delete(index);
    });
  }

  async shutdown(): Promise<void> {
    if (this.#closed) {
      await this.#tail;
      if (this.#failed) throw this.#failure;
      return;
    }
    this.#closed = true;
    this.#clearTimer();
    await this.#enqueue(() => this.#sample());
    this.#active.clear();
  }

  #clearTimer(): void {
    if (this.#timer !== undefined) {
      clearInterval(this.#timer);
      this.#timer = undefined;
    }
  }

  #enqueue(work: () => Promise<void>): Promise<void> {
    const operation = this.#tail.then(async () => {
      if (this.#failed) throw this.#failure;
      await work();
    });
    this.#tail = operation.catch((error: unknown) => {
      if (!this.#failed) {
        this.#failed = true;
        this.#failure = error;
      }
    });
    return operation;
  }

  async #sample(): Promise<void> {
    if (this.#active.size === 0) return;
    let stats: ChromiumStats | undefined;
    try { stats = await this.#pool.chromium_stats(); }
    catch (error) {
      if (error instanceof BrowserError && error.kind === "pool_closed") return;
      throw error;
    }
    if (stats === undefined) return;
    const now = performance.now();
    const elapsedSeconds = (now - this.#lastSampleAt) / 1000;
    const cpu = cpu_sample(stats, this.#previousCpu, elapsedSeconds);
    this.#lastSampleAt = now;
    const timestamp = Date.now();
    for (const site of this.#active.values()) {
      await append_chromium_stats(site, stats, timestamp, cpu, this.#mode);
    }
  }
}

function cpu_sample(stats: ChromiumStats, previous: Map<number, number>, elapsedSeconds: number): readonly [number, number, number] {
  let cpuTime = 0;
  let cpuDelta = 0;
  for (const process of stats.processes) {
    const current = process.cpu_time_seconds;
    if (current === undefined) continue;
    cpuTime += current;
    const prior = previous.get(process.pid);
    if (prior !== undefined && current >= prior) cpuDelta += current - prior;
    previous.set(process.pid, current);
  }
  const cpuPercent = elapsedSeconds > 0 && Number.isFinite(elapsedSeconds) ? cpuDelta / elapsedSeconds * 100 : 0;
  return [cpuTime, cpuDelta, cpuPercent];
}

async function append_chromium_stats(
  site: TelemetrySite,
  stats: ChromiumStats,
  timestamp: number,
  cpu: readonly [number, number, number],
  mode: string,
): Promise<void> {
  const relative = `${site.reserved}/chromium.log`;
  const path = await mirrorPath(site.root, relative, true);
  let headerNeeded = false;
  try {
    const info = await fs.lstat(path);
    if (info.isSymbolicLink() || !info.isFile()) throw new Error(`unsafe telemetry path ${path}`);
  } catch (error) {
    if (!(is_system_error(error, "ENOENT"))) throw error;
    headerNeeded = true;
  }
  const metadataPath = await mirrorPath(site.root, `${site.reserved}/chromium-telemetry.meta`, true);
  await fs.writeFile(metadataPath, `mode=${mode}\n`);
  const fields = stats.cdp as unknown as Record<string, number>;
  const total = (field: "memory_bytes" | "rss_bytes" | "cpu_time_seconds") =>
    stats.processes.reduce((sum, process) => sum + (typeof process[field] === "number" ? process[field]! : 0), 0);
  const present = (field: "memory_bytes" | "rss_bytes") => stats.processes.filter((process) => process[field] !== undefined).length;
  const sumTabs = (field: "heap_used_bytes" | "heap_total_bytes" | "documents" | "nodes" | "js_event_listeners") =>
    stats.tabs.reduce((sum, tab) => sum + (typeof tab[field] === "number" ? tab[field]! : 0), 0);
  const scalar = [
    timestamp, "snapshot", stats.target_count, stats.page_target_count, stats.worker_target_count,
    stats.active_tab_count, stats.active_tab_high_water, fields.live_connections, fields.live_connections_high_water,
    fields.tab_connections_created, fields.commands_started, fields.pending_commands, fields.pending_commands_high_water,
    fields.pending_lock_contentions, fields.pending_lock_wait_ns, fields.pending_lock_max_wait_ns,
    fields.handler_lock_contentions, fields.handler_lock_wait_ns, fields.handler_lock_max_wait_ns,
    fields.bytes_sent, fields.bytes_received, fields.largest_received_message_bytes, fields.write_queue_depth,
    fields.write_queue_high_water, fields.response_body_commands, fields.response_body_bytes, fields.response_body_in_flight,
    fields.response_body_in_flight_high_water, fields.json_parse_ns, fields.json_parse_max_ns, fields.commands_timed_out,
    fields.dropped_responses, fields.dropped_events, fields.late_responses, stats.processes.length,
    stats.open_fd_count ?? "", present("memory_bytes"), total("memory_bytes"), present("rss_bytes"), total("rss_bytes"),
    sumTabs("heap_used_bytes"), sumTabs("heap_total_bytes"), sumTabs("documents"), sumTabs("nodes"),
    sumTabs("js_event_listeners"), cpu[0], cpu[1], cpu[2],
  ].map((value) => String(value ?? 0));
  const rows = [
    [...scalar, ...Array(8).fill("")].join("\t"),
    ...stats.processes.map((process) => [timestamp, "process", ...Array(46).fill(""), clean_tsv(process.process_type),
      process.pid, process.cpu_time_seconds ?? "", process.rss_bytes ?? "", ...Array(4).fill("")].join("\t")),
    ...stats.tabs.map((tab) => [timestamp, "tab", ...Array(50).fill(""), clean_tsv(tab.target_id), clean_tsv(tab.url),
      tab.heap_used_bytes ?? "", tab.heap_total_bytes ?? ""].join("\t")),
  ].join("\n") + "\n";
  const file = await fs.open(path, "a");
  try {
    const output = new TextEncoder().encode(`${headerNeeded ? `${CHROMIUM_LOG_HEADER}\n` : ""}${rows}`);
    let offset = 0;
    while (offset < output.length) offset += (await file.write(output.subarray(offset))).bytesWritten;
    await file.sync();
  } finally { await file.close(); }
}

function clean_tsv(value: string): string { return value.replace(/[\t\r\n]/g, " "); }

async function latest_run_id(siteRoot: string, reserved: string): Promise<number> {
  const path = await mirrorPath(siteRoot, `${reserved}/state.db`);
  try { if (!(await fs.stat(path)).isFile()) return 0; }
  catch (error) { if (is_system_error(error, "ENOENT")) return 0; throw error; }
  const database = new DatabaseSync(path, { readOnly: true });
  try {
    const row = database.prepare("SELECT COALESCE(MAX(id),0) AS id FROM crawl_runs").get();
    const value = row?.id;
    return typeof value === "number" || typeof value === "bigint" ? Number(value) : 0;
  } finally { database.close(); }
}

function install_shutdown_handlers(pool: Pool, runtimeBudget: RuntimeBudget): {
  signal: () => "SIGINT" | "SIGTERM" | null;
  remove: () => void;
} {
  let received: "SIGINT" | "SIGTERM" | null = null;
  const onInterrupt = (signal: "SIGINT" | "SIGTERM") => () => {
    if (received !== null) return;
    received = signal;
    runtimeBudget.interrupt();
    pool.force_terminate();
  };
  const onInterruptInt = onInterrupt("SIGINT");
  const onInterruptTerm = onInterrupt("SIGTERM");
  process.on("SIGINT", onInterruptInt);
  try {
    process.on("SIGTERM", onInterruptTerm);
  } catch (error) {
    process.off("SIGINT", onInterruptInt);
    throw error;
  }
  return {
    signal: () => received,
    remove: () => {
      process.off("SIGINT", onInterruptInt);
      process.off("SIGTERM", onInterruptTerm);
    },
  };
}

async function reset_state(siteRoot: string, reserved: string): Promise<void> {
  await fs.mkdir(siteRoot, { recursive: true });
  for (const suffix of ["", "-wal", "-shm", "-journal"]) {
    const local = `${reserved}/state.db${suffix}`;
    const path = await mirrorPath(siteRoot, local, true);
    try {
      const info = await fs.lstat(path);
      if (info.isSymbolicLink() || !info.isFile()) throw new Error(`unsafe state path ${path}`);
      await fs.rm(path);
    } catch (error) {
      if (!(is_system_error(error, "ENOENT"))) throw error;
    }
  }
}

async function record_run_page_errors(
  siteRoot: string,
  reserved: string,
  previousRunId: number,
  terminationReason: CrawlResult["termination_reason"],
): Promise<void> {
  const statePath = await mirrorPath(siteRoot, `${reserved}/state.db`);
  try { if (!(await fs.stat(statePath)).isFile()) return; }
  catch (error) { if (is_system_error(error, "ENOENT")) return; throw error; }
  const database = new DatabaseSync(statePath);
  try {
    with_state_transaction(database, () => {
      const row = database.prepare("SELECT MAX(id) AS id FROM crawl_runs").get();
      const value = row?.id;
      const runId = typeof value === "number" || typeof value === "bigint" ? Number(value) : 0;
      if (runId <= previousRunId) return;
      const count = database.prepare(`SELECT COUNT(*) AS count FROM capture_attempts attempt
        WHERE attempt.run_id=? AND attempt.kind='page'
          AND attempt.id=(SELECT MAX(latest.id) FROM capture_attempts latest
            WHERE latest.run_id=attempt.run_id AND latest.kind=attempt.kind AND latest.key=attempt.key)
          AND (attempt.outcome IN ('not_found','rejected') OR
            (attempt.outcome='failed' AND attempt.failure_reason!='site cancelled'))`).get(runId);
      const errors = count?.count;
      database.prepare(`UPDATE capture_attempts SET finished_at=strftime('%Y-%m-%dT%H:%M:%fZ','now'),
        outcome='failed',failure_reason='site cancelled' WHERE run_id=? AND finished_at IS NULL`).run(runId);
      database.prepare("UPDATE crawl_runs SET page_errors=?,termination_reason=? WHERE id=?")
        .run(typeof errors === "number" || typeof errors === "bigint" ? Number(errors) : 0, terminationReason ?? "", runId);
    });
  } finally { database.close(); }
}

function with_state_transaction<T>(database: DatabaseSync, update: () => T): T {
  database.exec("BEGIN IMMEDIATE");
  try {
    const result = update();
    database.exec("COMMIT");
    return result;
  } catch (error) {
    try { database.exec("ROLLBACK"); }
    catch (cleanupError) { throw new AggregateError([error, cleanupError], "state update and rollback failed"); }
    throw error;
  }
}

function remaining_runtime(maxRuntime: number, batchStarted: number): number {
  if (maxRuntime <= 0) return 0;
  return Math.max(1, maxRuntime - (Date.now() - batchStarted));
}

async function with_console_logging<T>(
  logger: ReturnType<typeof init_process>,
  run: () => Promise<T>,
): Promise<T> {
  const original = {
    log: console.log,
    info: console.info,
    warn: console.warn,
    error: console.error,
    debug: console.debug,
    trace: console.trace,
  };
  const levels = { log: 20, info: 20, warn: 30, error: 40, debug: 10, trace: 5 } as const;
  const wrap = (method: keyof typeof original) => (...values: unknown[]) => {
    const level = levels[method];
    const detail = values.at(-1) instanceof Error ? values.at(-1) : undefined;
    const messageValues = detail === undefined ? values : values.slice(0, -1);
    const message = messageValues.map((value) => typeof value === "string" ? value : inspect(value)).join(" ");
    if (current_site() !== null) {
      logger.log(level, "grab.cloner", message, detail);
    } else {
      logger.log(level, "grab.cloner", message, detail);
    }
  };
  const restore = () => {
    console.log = original.log;
    console.info = original.info;
    console.warn = original.warn;
    console.error = original.error;
    console.debug = original.debug;
    console.trace = original.trace;
  };
  console.log = wrap("log");
  console.info = wrap("info");
  console.warn = wrap("warn");
  console.error = wrap("error");
  console.debug = wrap("debug");
  console.trace = wrap("trace");
  try {
    return await run();
  } finally {
    restore();
  }
}

