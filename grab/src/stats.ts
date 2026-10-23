import * as fsSync from "node:fs";
import { is_system_error } from "./system_error.ts";
import type { ErrorKind } from "./errors.ts";
import { DatabaseSync, type SQLOutputValue } from "node:sqlite";

/** Keep end-of-run evidence bounded during pathological crawls. */
export const MAX_RECORDED_FAILURES = 100;

/** A failure retained for the end-of-run report. */
export interface Failure {
  readonly kind: ErrorKind;
  readonly url: string;
  readonly referer: string;
  readonly reason: string;
}

/** Copy of the live run counters used by progress reporting. */
export interface Progress {
  readonly pages: number;
  readonly page_paths: number;
  readonly pages_linked: number;
  readonly assets: number;
  readonly asset_skipped: number;
  readonly page_errors: number;
  readonly asset_errors: number;
  readonly skipped: number;
}

/** Final outcome returned by a site run. */
export interface RunResult<FinalizationSummary = unknown> {
  readonly progress: Progress;
  readonly out_dir: string;
  readonly failures: readonly Failure[];
  readonly finalization: FinalizationSummary | null;
}

/** Mutable counters for one site run. Snapshots and failure lists are copies. */
export class Stats {
  #pages = 0;
  #page_paths = 0;
  #pages_linked = 0;
  #assets = 0;
  #asset_skipped = 0;
  #page_errors = 0;
  #asset_errors = 0;
  #skipped = 0;
  #seen_path = new Set<string>();
  #failures: Failure[] = [];

  /** Count a written page and track unique query-stripped output paths. */
  record_page(path_key: string, deduped: boolean): void {
    this.#pages += 1;
    if (deduped) this.#pages_linked += 1;
    if (!this.#seen_path.has(path_key)) {
      this.#seen_path.add(path_key);
      this.#page_paths += 1;
    }
  }

  record_asset(): void {
    this.#assets += 1;
  }

  record_asset_skipped(): void {
    this.#asset_skipped += 1;
  }

  record_page_error(): void {
    this.#page_errors += 1;
  }

  record_asset_error(): void {
    this.#asset_errors += 1;
  }

  record_skipped(): void {
    this.#skipped += 1;
  }

  record_failure(failure: Failure): void {
    if (this.#failures.length < MAX_RECORDED_FAILURES) this.#failures.push(failure);
  }

  snapshot(): Progress {
    return {
      pages: this.#pages,
      page_paths: this.#page_paths,
      pages_linked: this.#pages_linked,
      assets: this.#assets,
      asset_skipped: this.#asset_skipped,
      page_errors: this.#page_errors,
      asset_errors: this.#asset_errors,
      skipped: this.#skipped,
    };
  }

  recorded_failures(): Failure[] {
    return [...this.#failures];
  }
}

interface QueueStats {
  seen: number;
  retry: number;
  failed: number;
  attempts: number;
  max_attempts: number;
}

interface CpuSnapshot {
  timestamp_ms: number;
  targets: number;
  page_targets: number;
  worker_targets: number;
  active_tabs: number;
  processes: number;
  open_fds: number;
  process_rss_bytes: number;
  js_heap_used_bytes: number;
  documents: number;
  nodes: number;
  js_event_listeners: number;
  cpu_time_seconds: number;
  cpu_delta_seconds: number;
  cpu_percent: number;
}

interface CpuSample {
  timestamp_ms: number;
  cpu_delta_seconds: number;
  cpu_percent: number;
}

interface CpuBucket {
  start_seconds: number;
  end_seconds: number;
  cpu_percent: number;
}

interface CpuSummary {
  samples: number;
  cpu_seconds: number;
  mean_percent: number;
  time_weighted_percent: number;
  median_percent: number;
  p90_percent: number;
  p95_percent: number;
  p99_percent: number;
  stddev_percent: number;
  coefficient_of_variation: number;
  max_to_mean: number;
  at_least_10_percent: number;
  at_least_50_percent: number;
  at_least_100_percent: number;
  buckets: CpuBucket[];
}

interface ChromiumSummary {
  snapshots: number;
  first_timestamp_ms: number | null;
  last_timestamp_ms: number | null;
  shutdown: CpuSnapshot;
  last_active: CpuSnapshot | null;
  peak: CpuSnapshot;
  cpu: CpuSummary;
}

const EMPTY_CPU: CpuSummary = {
  samples: 0,
  cpu_seconds: 0,
  mean_percent: 0,
  time_weighted_percent: 0,
  median_percent: 0,
  p90_percent: 0,
  p95_percent: 0,
  p99_percent: 0,
  stddev_percent: 0,
  coefficient_of_variation: 0,
  max_to_mean: 0,
  at_least_10_percent: 0,
  at_least_50_percent: 0,
  at_least_100_percent: 0,
  buckets: [],
};

function empty_cpu_snapshot(): CpuSnapshot {
  return {
    timestamp_ms: 0, targets: 0, page_targets: 0, worker_targets: 0, active_tabs: 0,
    processes: 0, open_fds: 0, process_rss_bytes: 0, js_heap_used_bytes: 0,
    documents: 0, nodes: 0, js_event_listeners: 0, cpu_time_seconds: 0,
    cpu_delta_seconds: 0, cpu_percent: 0,
  };
}

function empty_chromium(): ChromiumSummary {
  return {
    snapshots: 0, first_timestamp_ms: null, last_timestamp_ms: null,
    shutdown: empty_cpu_snapshot(), last_active: null,
    peak: empty_cpu_snapshot(), cpu: { ...EMPTY_CPU, buckets: [] },
  };
}

function empty_queue(): QueueStats {
  return { seen: 0, retry: 0, failed: 0, attempts: 0, max_attempts: 0 };
}

function sqlite_number(row: Record<string, SQLOutputValue> | undefined, key: string): number {
  const value = row?.[key];
  return typeof value === "number" || typeof value === "bigint" ? Number(value) : 0;
}

function sqlite_text(row: Record<string, SQLOutputValue> | undefined, key: string): string {
  const value = row?.[key];
  return typeof value === "string" || typeof value === "number" || typeof value === "bigint" ? String(value) : "";
}

function parse_u64(value: string): number | null {
  if (!/^\+?[0-9]+$/.test(value)) return null;
  const parsed = BigInt(value.startsWith("+") ? value.slice(1) : value);
  return parsed <= ((1n << 64n) - 1n) ? Number(parsed) : null;
}

function parse_f64(value: string): number | null {
  if (value.trim() !== value || value === "" || value.includes("_")) return null;
  if (!/^[+-]?(?:inf(?:inity)?|nan|(?:[0-9]+|[0-9]+\.[0-9]*|\.[0-9]+)(?:[eE][+-]?[0-9]+)?)$/i.test(value)) return null;
  const normalized = value.toLowerCase();
  if (normalized === "inf" || normalized === "+inf" || normalized === "infinity" || normalized === "+infinity") return Infinity;
  if (normalized === "-inf" || normalized === "-infinity") return -Infinity;
  if (normalized === "nan" || normalized === "+nan" || normalized === "-nan") return NaN;
  return Number(value);
}

function count_rows(database: DatabaseSync, table: "pages" | "assets"): Map<string, number> {
  const rows = database.prepare(`SELECT status,COUNT(*) AS count FROM ${table} GROUP BY status`).all();
  return new Map(rows.map((row) => [sqlite_text(row, "status"), sqlite_number(row, "count")]));
}

function queue_stats(database: DatabaseSync, table: "pages" | "assets"): QueueStats {
  const stats = empty_queue();
  const rows = database.prepare(`SELECT status,COUNT(*) AS count,COALESCE(SUM(attempts),0) AS attempts,
    COALESCE(MAX(attempts),0) AS max_attempts FROM ${table} GROUP BY status`).all();
  for (const row of rows) {
    const status = sqlite_text(row, "status");
    const count = sqlite_number(row, "count");
    if (status === "seen") stats.seen = count;
    else if (status === "retry") stats.retry = count;
    else if (status === "failed") stats.failed = count;
    stats.attempts += sqlite_number(row, "attempts");
    stats.max_attempts = Math.max(stats.max_attempts, sqlite_number(row, "max_attempts"));
  }
  return stats;
}

function format_duration(seconds: number): string {
  const total = !Number.isFinite(seconds) || seconds <= 0 ? 0 : Math.floor(seconds + 0.5);
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  const remaining = total % 60;
  if (hours > 0) return `${hours}h ${minutes}m ${remaining}s`;
  if (minutes > 0) return `${minutes}m ${remaining}s`;
  return `${remaining}s`;
}

function format_bytes(count: number): string {
  const units = ["B", "KiB", "MiB", "GiB"];
  let value = count;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) { value /= 1024; unit++; }
  return unit === 0 ? `${count} B` : `${value.toFixed(1)} ${units[unit]}`;
}

function read_status_log(path: string): {
  duration: number; pages: number; assets: number; fallback: number; fallback_original: number;
  browser_assets: number; first_page: number | null; last_page: number | null;
  first_asset: number | null; last_asset: number | null; sitemap: number | null;
  protocols: Map<string, number>;
} {
  const empty = () => ({ duration: 0, pages: 0, assets: 0, fallback: 0, fallback_original: 0,
    browser_assets: 0, first_page: null as number | null, last_page: null as number | null,
    first_asset: null as number | null, last_asset: null as number | null, sitemap: null as number | null,
    protocols: new Map<string, number>() });
  let text: string;
  try { text = fsSync.readFileSync(path, "utf8"); }
  catch (error) {
    if (is_system_error(error, "ENOENT")) throw new Error(`${path}: failed to read grab.log: ${error instanceof Error ? error.message : String(error)}`);
    throw new Error(`${path}: failed to read grab.log: ${error instanceof Error ? error.message : String(error)}`);
  }
  const lines = text.split("\n");
  if (lines.at(-1) === "") lines.pop();
  let current = empty();
  let latest = empty();
  let previous: number | null = null;
  for (const lineWithCr of lines) {
    const line = lineWithCr.endsWith("\r") ? lineWithCr.slice(0, -1) : lineWithCr;
    const match = /^\+([^s]+)s/.exec(line);
    const time = match === null ? null : parse_f64(match[1]!);
    if (time === null) continue;
    if (previous !== null && time < previous) { latest = current; current = empty(); }
    previous = time;
    current.duration = Math.max(current.duration, time);
    if (line.includes("INFO cloner::conn:")) {
      const version = /(?:^|\s)version=([^\s]+)/.exec(line)?.[1];
      if (version !== undefined) current.protocols.set(version, (current.protocols.get(version) ?? 0) + 1);
    }
    if (line.includes("sitemap:") && line.includes("URLs collected")) {
      const collected = line.split("sitemap:", 2)[1] ?? "";
      current.sitemap = parse_u64(collected.trim().split(/\s+/)[0] ?? "");
    }
    if (!line.includes("INFO cloner::progress:")) continue;
    if (line.includes("_grab/")) {
      current.assets++;
      current.first_asset ??= time;
      current.last_asset = time;
      if (line.includes("(fallback)") || line.includes("(fallback original)")) current.fallback++;
      if (line.includes("(fallback original)")) current.fallback_original++;
      if (!line.includes("(fallback)") && !line.includes("(fallback original)")) current.browser_assets++;
    } else {
      current.pages++;
      current.first_page ??= time;
      current.last_page = time;
    }
  }
  if (current.duration > 0 || previous !== null) latest = current;
  return latest;
}

function parse_chromium_log(path: string): ChromiumSummary | null {
  let text: string;
  try { text = fsSync.readFileSync(path, "utf8"); }
  catch (error) {
    if (is_system_error(error, "ENOENT")) return null;
    throw new Error(`${path}: failed to read chromium.log: ${error instanceof Error ? error.message : String(error)}`);
  }
  const lines = text.split("\n");
  if (lines.at(-1) === "") lines.pop();
  if (lines.length === 0) return empty_chromium();
  const columns = new Map<string, number>();
  lines[0]!.split("\t").forEach((name, index) => { if (!columns.has(name)) columns.set(name, index); });
  const summary = empty_chromium();
  const samples: CpuSample[] = [];
  const integer = (fields: string[], name: string): number | null => {
    const index = columns.get(name);
    return index === undefined || fields[index] === undefined || fields[index] === "" ? null : parse_u64(fields[index]!);
  };
  const float = (fields: string[], name: string): number | null => {
    const index = columns.get(name);
    return index === undefined || fields[index] === undefined || fields[index] === "" ? null : parse_f64(fields[index]!);
  };
  for (const line of lines.slice(1)) {
    const fields = line.split("\t");
    if (fields[columns.get("kind") ?? 1] !== "snapshot") continue;
    const timestamp = integer(fields, "timestamp_ms");
    if (timestamp === null) continue;
    const snapshot: CpuSnapshot = {
      timestamp_ms: timestamp,
      targets: integer(fields, "targets") ?? 0,
      page_targets: integer(fields, "page_targets") ?? 0,
      worker_targets: integer(fields, "worker_targets") ?? 0,
      active_tabs: integer(fields, "active_tabs") ?? 0,
      processes: integer(fields, "processes") ?? 0,
      open_fds: integer(fields, "open_fds") ?? 0,
      process_rss_bytes: integer(fields, "process_rss_bytes") ?? 0,
      js_heap_used_bytes: integer(fields, "js_heap_used_bytes") ?? 0,
      documents: integer(fields, "documents") ?? 0,
      nodes: integer(fields, "nodes") ?? 0,
      js_event_listeners: integer(fields, "js_event_listeners") ?? 0,
      cpu_time_seconds: float(fields, "cpu_time_seconds") ?? 0,
      cpu_delta_seconds: float(fields, "cpu_delta_seconds") ?? 0,
      cpu_percent: float(fields, "cpu_percent") ?? 0,
    };
    if (columns.has("cpu_percent")) samples.push({ timestamp_ms: timestamp, cpu_delta_seconds: snapshot.cpu_delta_seconds, cpu_percent: snapshot.cpu_percent });
    summary.snapshots++;
    summary.first_timestamp_ms ??= timestamp;
    summary.last_timestamp_ms = timestamp;
    summary.shutdown = snapshot;
    if (snapshot.active_tabs > 0) summary.last_active = snapshot;
    for (const key of Object.keys(summary.peak) as (keyof CpuSnapshot)[]) {
      if (key === "timestamp_ms") continue;
      summary.peak[key] = Math.max(summary.peak[key], snapshot[key]) as never;
    }
  }
  summary.cpu = summarize_cpu(samples);
  return summary;
}

function summarize_cpu(samples: readonly CpuSample[]): CpuSummary {
  if (samples.length === 0) return { ...EMPTY_CPU, buckets: [] };
  const values = samples.map((sample) => sample.cpu_percent).sort((left, right) => left - right);
  const mean = values.reduce((sum, value) => sum + value, 0) / values.length;
  const stddev = Math.sqrt(values.reduce((sum, value) => sum + (value - mean) ** 2, 0) / values.length);
  const percentile = (fraction: number): number => values[Math.min(Math.max(Math.ceil(values.length * fraction), 1) - 1, values.length - 1)]!;
  let cpuSeconds = 0;
  let weightedTime = 0;
  const first = samples[0]!.timestamp_ms;
  const buckets = new Map<number, { cpu: number; elapsed: number }>();
  for (let index = 1; index < samples.length; index++) {
    const previous = samples[index - 1]!;
    const current = samples[index]!;
    const elapsed = Math.max(current.timestamp_ms - previous.timestamp_ms, 0) / 1000;
    if (elapsed <= 0) continue;
    cpuSeconds += current.cpu_delta_seconds;
    weightedTime += elapsed;
    const bucket = Math.floor(Math.max(current.timestamp_ms - first, 0) / 30_000);
    const currentBucket = buckets.get(bucket) ?? { cpu: 0, elapsed: 0 };
    currentBucket.cpu += current.cpu_delta_seconds;
    currentBucket.elapsed += elapsed;
    buckets.set(bucket, currentBucket);
  }
  return {
    samples: values.length,
    cpu_seconds: cpuSeconds,
    mean_percent: mean,
    time_weighted_percent: weightedTime > 0 ? cpuSeconds / weightedTime * 100 : 0,
    median_percent: percentile(0.5), p90_percent: percentile(0.9), p95_percent: percentile(0.95), p99_percent: percentile(0.99),
    stddev_percent: stddev, coefficient_of_variation: mean > 0 ? stddev / mean : 0,
    max_to_mean: mean > 0 ? values.at(-1)! / mean : 0,
    at_least_10_percent: values.filter((value) => value >= 10).length,
    at_least_50_percent: values.filter((value) => value >= 50).length,
    at_least_100_percent: values.filter((value) => value >= 100).length,
    buckets: [...buckets].sort(([left], [right]) => left - right).map(([bucket, value]) => ({
      start_seconds: bucket * 30, end_seconds: (bucket + 1) * 30,
      cpu_percent: value.elapsed > 0 ? value.cpu / value.elapsed * 100 : 0,
    })),
  };
}

function read_telemetry_mode(path: string): string | null {
  try {
    const text = fsSync.readFileSync(path, "utf8");
    for (const line of text.split("\n")) if (line.startsWith("mode=")) {
      const mode = line.slice("mode=".length).replace(/\r$/, "");
      return mode === "single-site-process" || mode === "shared-process" ? mode : null;
    }
  } catch { return null; }
  return null;
}

function count_statuses(label: string, counts: ReadonlyMap<string, number>, statuses: readonly string[]): void {
  const rows = statuses.flatMap((status) => counts.has(status) ? [`${counts.get(status)} ${status}`] : []);
  console.log(`${label}: ${rows.length === 0 ? "none" : rows.join(", ")}`);
}

function print_retry(label: string, stats: QueueStats): void {
  console.log(`Retries (${label}): ${stats.retry} queued, ${stats.failed} failed; ${stats.attempts} recorded attempts (max ${stats.max_attempts})`);
  if (stats.seen > 0) console.log(`Pending (${label}): ${stats.seen} queued`);
}

function contributor_ids(value: string): string[] {
  const result: string[] = [];
  const matcher = /"id":"([^"]*)"/g;
  for (const match of value.matchAll(matcher)) result.push(match[1]!);
  return result;
}

function read_status(root: string, cpu: boolean): void {
  const statePath = `${root.replace(/\/$/, "")}/_grab/state.db`;
  try { if (!fsSync.statSync(statePath).isFile()) throw new Error(); }
  catch { throw new Error(`${root}: no state.db found at '${statePath}'`); }
  let database: DatabaseSync;
  try { database = new DatabaseSync(statePath, { readOnly: true }); }
  catch (error) { throw new Error(`${root}: failed to open state.db: ${String(error)}`); }
  try {
    const counts = new Map<string, Map<string, number>>([ ["page", new Map()], ["asset", new Map()] ]);
    for (const row of database.prepare("SELECT kind,status,COUNT(*) AS count FROM capture_manifest GROUP BY kind,status").all()) {
      const kind = sqlite_text(row, "kind");
      counts.get(kind)?.set(sqlite_text(row, "status"), sqlite_number(row, "count"));
    }
    const pages = counts.get("page")!;
    const assets = counts.get("asset")!;
    const pageQueue = queue_stats(database, "pages");
    const assetQueue = queue_stats(database, "assets");
    const workers = new Map<string, number>();
    for (const key of ["workers", "asset_workers", "asset_per_host", "browser_pages"]) {
      const row = database.prepare("SELECT value FROM meta WHERE key=?").get(key);
      if (row !== undefined) {
        const parsed = parse_u64(sqlite_text(row, "value"));
        if (parsed !== null) workers.set(key, parsed);
      }
    }
    const historyRow = (() => {
      try { return database.prepare(`SELECT COALESCE(SUM(status='completed'),0) AS completed,
        COALESCE(SUM(status='running'),0) AS active,COALESCE(SUM(status='interrupted'),0) AS interrupted,
        COALESCE(SUM(termination_reason='runtime-budget'),0) AS runtime_budget,COALESCE(SUM(pages),0) AS pages,
        COALESCE(SUM(assets),0) AS assets,COALESCE(SUM(page_errors),0) AS page_errors,
        COALESCE(SUM(asset_errors),0) AS asset_errors,COALESCE(SUM(skipped),0) AS skipped FROM crawl_runs`).get(); }
      catch (error) {
        if (!String(error).includes("termination_reason")) {
          if (String(error).includes("crawl_runs")) return undefined;
          throw error;
        }
        return database.prepare(`SELECT COALESCE(SUM(status='completed'),0) AS completed,
          COALESCE(SUM(status='running'),0) AS active,COALESCE(SUM(status='interrupted'),0) AS interrupted,
          0 AS runtime_budget,COALESCE(SUM(pages),0) AS pages,COALESCE(SUM(assets),0) AS assets,
          COALESCE(SUM(page_errors),0) AS page_errors,COALESCE(SUM(asset_errors),0) AS asset_errors,
          COALESCE(SUM(skipped),0) AS skipped FROM crawl_runs`).get();
      }
    })();
    const history = historyRow === undefined ? null : {
      completed: sqlite_number(historyRow, "completed"), active: sqlite_number(historyRow, "active"),
      interrupted: sqlite_number(historyRow, "interrupted"), runtime_budget: sqlite_number(historyRow, "runtime_budget"),
      pages: sqlite_number(historyRow, "pages"), assets: sqlite_number(historyRow, "assets"),
      page_errors: sqlite_number(historyRow, "page_errors"), asset_errors: sqlite_number(historyRow, "asset_errors"),
      skipped: sqlite_number(historyRow, "skipped"),
    };
    const evidence = (() => {
      try {
        const row = database.prepare(`SELECT COALESCE(SUM(kind='page'),0) AS page_attempts,
          COALESCE(SUM(kind='asset'),0) AS asset_attempts,COALESCE(SUM(outcome='failed'),0) AS failed,
          COALESCE(SUM(outcome='retry'),0) AS retries FROM capture_attempts`).get();
        const generations = database.prepare("SELECT COUNT(*) AS count FROM browser_sessions").get();
        return { page: sqlite_number(row, "page_attempts"), asset: sqlite_number(row, "asset_attempts"),
          failed: sqlite_number(row, "failed"), retries: sqlite_number(row, "retries"), generations: sqlite_number(generations, "count") };
      } catch (error) {
        if (String(error).includes("capture_attempts")) return { page: 0, asset: 0, failed: 0, retries: 0, generations: 0 };
        throw error;
      }
    })();
    const sitePolicy = (() => {
      try {
        const row = database.prepare(`SELECT site_policy_hash,policy_contributors_json FROM capture_attempts
          WHERE kind='page' AND site_policy_hash!='' ORDER BY id DESC LIMIT 1`).get();
        if (row === undefined) return null;
        const platforms = database.prepare(`SELECT DISTINCT platform FROM platform_detections
          WHERE run_id=(SELECT MAX(id) FROM crawl_runs) ORDER BY platform`).all().map((entry) => sqlite_text(entry, "platform"));
        return { hash: sqlite_text(row, "site_policy_hash"), contributors: contributor_ids(sqlite_text(row, "policy_contributors_json")), platforms };
      } catch (error) {
        if (String(error).includes("capture_attempts")) return null;
        throw error;
      }
    })();
    const verification = (() => {
      try {
        const row = database.prepare(`SELECT v.status,v.pages_checked,v.pages_passed,v.pages_failed,b.generation,b.product
          FROM verification_runs v LEFT JOIN browser_sessions b ON b.id=v.browser_session_id ORDER BY v.id DESC LIMIT 1`).get();
        if (row === undefined || sqlite_text(row, "product") === "") return null;
        const failures = database.prepare(`SELECT COUNT(*) AS count FROM verification_pages p
          JOIN verification_runs v ON v.id=p.verification_run_id WHERE v.id=(SELECT MAX(id) FROM verification_runs)
          AND p.failure_kind='external_request'`).get();
        return { status: sqlite_text(row, "status"), checked: sqlite_number(row, "pages_checked"),
          passed: sqlite_number(row, "pages_passed"), failed: sqlite_number(row, "pages_failed"),
          generation: row.generation === null ? null : sqlite_number(row, "generation"), product: sqlite_text(row, "product"),
          external: sqlite_number(failures, "count") };
      } catch { return null; }
    })();
    const log = read_status_log(`${root.replace(/\/$/, "")}/_grab/grab.log`);
    let finalization: Record<string, number | boolean> | null = null;
    try {
      const integrity = fsSync.readFileSync(`${root.replace(/\/$/, "")}/_grab/diagnostics/integrity.json`, "utf8");
      const fieldNumber = (key: string): number => {
        const found = new RegExp(`"${key}":([0-9]+)`).exec(integrity)?.[1];
        return found === undefined ? 0 : Number(found);
      };
      const clean = /"integrity_clean":\s*(true|false)/.exec(integrity)?.[1];
      if (clean !== undefined) finalization = {
        images_converted: fieldNumber("images_converted"), images_kept_original: fieldNumber("images_kept_original"),
        images_skipped: fieldNumber("images_skipped"), bytes_saved: fieldNumber("bytes_saved"),
        broken_local_references: fieldNumber("broken_local_references"),
        remote_resource_dependencies: fieldNumber("remote_resource_dependencies"), integrity_clean: clean === "true",
      };
    } catch (error) { if (!(is_system_error(error, "ENOENT"))) throw error; }
    const chromium = cpu ? parse_chromium_log(`${root.replace(/\/$/, "")}/_grab/chromium.log`) : null;
    const telemetryMode = cpu ? read_telemetry_mode(`${root.replace(/\/$/, "")}/_grab/chromium-telemetry.meta`) : null;
    console.log(`Crawl status: ${root}`);
    const workerParts = [workers.has("workers") ? `${workers.get("workers")} page` : "",
      workers.has("asset_workers") ? `${workers.get("asset_workers")} asset` : "",
      workers.has("asset_per_host") ? `${workers.get("asset_per_host")} per host` : "",
      workers.has("browser_pages") ? `${workers.get("browser_pages")} browser pages` : ""].filter(Boolean);
    if (workerParts.length > 0) console.log(`Workers: ${workerParts.join(", ")}`);
    if (history !== null && (history.completed > 0 || history.active > 0 || history.interrupted > 0)) {
      console.log(`Crawl runs: ${history.completed} completed, ${history.active} active, ${history.interrupted} interrupted`);
      if (history.runtime_budget > 0) console.log(`Bounded runs: ${history.runtime_budget} stopped by runtime budget (partial mirrors were not finalized)`);
      console.log(`Cumulative run work: ${history.pages} pages, ${history.assets} assets, ${history.skipped} skipped, ${history.page_errors} page errors, ${history.asset_errors} asset errors`);
    }
    if (evidence.page > 0 || evidence.asset > 0 || evidence.generations > 0) {
      console.log(`Capture evidence: ${evidence.page} page attempts, ${evidence.asset} asset attempts, ${evidence.generations} browser generations`);
      if (evidence.failed > 0 || evidence.retries > 0) console.log(`Attempt outcomes: ${evidence.failed} failed, ${evidence.retries} retry records`);
    }
    if (sitePolicy !== null) {
      console.log(`Site policy: ${sitePolicy.hash}`);
      if (sitePolicy.contributors.length > 0) console.log(`Policy contributors: ${sitePolicy.contributors.join(", ")}`);
      if (sitePolicy.platforms.length > 0) console.log(`Detected platforms: ${sitePolicy.platforms.join(", ")}`);
    }
    if (verification !== null) {
      console.log(`Latest verification: ${verification.status} — ${verification.checked} checked, ${verification.passed} passed, ${verification.failed} failed, ${verification.external} external dependency failure${verification.external === 1 ? "" : "s"}`);
      if (verification.generation !== null) console.log(`Verification browser: generation ${verification.generation}${verification.product ? ` (${verification.product})` : ""}`);
    }
    count_statuses("Pages", pages, ["visited", "failed", "not_found", "skipped"]);
    count_statuses("Assets", assets, ["done", "failed", "skipped"]);
    print_retry("pages", pageQueue);
    print_retry("assets", assetQueue);
    if (finalization !== null) {
      console.log(`Finalization: ${finalization.images_converted} converted, ${finalization.images_kept_original} kept, ${finalization.images_skipped} skipped, ${finalization.bytes_saved} bytes saved`);
      if (finalization.integrity_clean) console.log("Integrity: clean — 0 broken local refs, 0 remote resource dependencies");
      else console.log(`Integrity: incomplete — ${finalization.broken_local_references} broken local refs, ${finalization.remote_resource_dependencies} remote resource dependencies`);
    }
    console.log(`Latest run: ${format_duration(log.duration)}`);
    if (log.first_page !== null && log.last_page !== null) console.log(`Page completions: ${log.pages} over ${format_duration(log.last_page - log.first_page)}`);
    if (log.first_asset !== null && log.last_asset !== null) console.log(`Asset completions: ${log.assets} over ${format_duration(log.last_asset - log.first_asset)}`);
    if (log.fallback > 0 || log.browser_assets > 0) console.log(`Asset sources: ${log.browser_assets} browser-captured, ${log.fallback} HTTP fallback (${log.fallback_original} fallback original)`);
    if (log.protocols.size > 0) console.log(`HTTP fallback protocols: ${[...log.protocols].map(([protocol, hosts]) => `${protocol} (${hosts} hosts)`).join(", ")}`);
    if (log.last_page !== null && log.last_asset !== null && log.last_asset > log.last_page) console.log(`Asset tail after last page: ${format_duration(log.last_asset - log.last_page)}`);
    if (log.sitemap !== null) console.log(`Sitemap URLs collected: ${log.sitemap}`);
    if (chromium !== null) print_chromium(chromium, telemetryMode);
  } finally {
    database.close();
  }
}

function print_chromium(summary: ChromiumSummary, mode: string | null): void {
  const last = summary.last_timestamp_ms;
  if (last === null) return;
  const duration = (summary.first_timestamp_ms === null ? 0 : Math.max(last - summary.first_timestamp_ms, 0)) / 1000;
  const finalLabel = mode === "shared-process" ? "final recorded shared-process sample" : "shutdown";
  const active = summary.last_active;
  console.log(`Chromium log: ${summary.snapshots} snapshots over ${format_duration(duration)}`);
  console.log(`Chromium targets: peak ${summary.peak.targets} total (${summary.peak.page_targets} pages, ${summary.peak.worker_targets} workers), last active ${active?.targets ?? 0} total (${active?.page_targets ?? 0} pages, ${active?.worker_targets ?? 0} workers); ${finalLabel} ${summary.shutdown.targets} total`);
  console.log(`Chromium memory: peak ${format_bytes(summary.peak.process_rss_bytes)} RSS, ${format_bytes(summary.peak.js_heap_used_bytes)} JS heap; last active ${format_bytes(active?.process_rss_bytes ?? 0)} RSS, ${format_bytes(active?.js_heap_used_bytes ?? 0)} JS heap`);
  console.log(`Chromium CPU: last active ${(active?.cpu_percent ?? 0).toFixed(1)}% (${(active?.cpu_delta_seconds ?? 0).toFixed(2)}s CPU / interval), peak ${summary.peak.cpu_percent.toFixed(1)}%, cumulative ${summary.cpu.cpu_seconds.toFixed(1)}s`);
  const cpu = summary.cpu;
  if (cpu.samples > 0) {
    console.log(`Chromium CPU distribution: ${cpu.samples} samples, weighted average ${cpu.time_weighted_percent.toFixed(1)}%, mean ${cpu.mean_percent.toFixed(1)}%, median ${cpu.median_percent.toFixed(1)}%, p90 ${cpu.p90_percent.toFixed(1)}%, p95 ${cpu.p95_percent.toFixed(1)}%, p99 ${cpu.p99_percent.toFixed(1)}%, stddev ${cpu.stddev_percent.toFixed(1)}%, CV ${cpu.coefficient_of_variation.toFixed(2)}, max/mean ${cpu.max_to_mean.toFixed(1)}x`);
    console.log(`Chromium CPU bursts: ${cpu.at_least_10_percent} samples >=10%, ${cpu.at_least_50_percent} >=50%, ${cpu.at_least_100_percent} >=100%`);
    for (const bucket of cpu.buckets) console.log(`Chromium CPU bucket: ${bucket.start_seconds.toFixed(0)}s-${bucket.end_seconds.toFixed(0)}s ${bucket.cpu_percent.toFixed(1)}%`);
  }
  console.log(`Chromium processes: peak ${summary.peak.processes}, last active ${active?.processes ?? 0}; active tabs: peak ${summary.peak.active_tabs}, last active ${active?.active_tabs ?? 0}`);
  console.log(`Chromium open file descriptors: peak ${summary.peak.open_fds}, last active ${active?.open_fds ?? 0}`);
  console.log(`Chromium DOM: peak ${summary.peak.documents} documents, ${summary.peak.nodes} nodes, ${summary.peak.js_event_listeners} event listeners; last active ${active?.documents ?? 0} documents, ${active?.nodes ?? 0} nodes, ${active?.js_event_listeners ?? 0} event listeners`);
}

export function status_command(root: string, cpu = false): void {
  read_status(root, cpu);
}
