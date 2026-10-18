/** Run configuration and defaults for a grab invocation. */
import { sha256HexSync } from "shadowdriver";
import {
  DEFAULT_RESERVED,
  SubdomainsAll,
} from "./urlx.ts";
import type { ScopeConfig, Subdomains } from "./urlx.ts";
export { DEFAULT_RESERVED, SubdomainsAll, SubdomainsNone, SubdomainsSome } from "./urlx.ts";
export type { ScopeConfig, Subdomains };

export const DEFAULT_WORKERS = 4;
export const DEFAULT_ASSET_WORKERS = 8;
export const DEFAULT_BROWSER_PAGES = 2;
export const ASSET_WORKERS_PER_JOB = 4;
export const TAB_START_JITTER = 0;
export const DEFAULT_USER_AGENT = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/152.0.0.0 Safari/537.36";

const DEFAULT_ACCEPT_EXTS = [
  ".css", ".js", ".mjs", ".cjs", ".json", ".xml", ".csv", ".rss", ".atom", ".yml", ".yaml", ".wasm", ".png", ".jpg", ".jpeg", ".gif", ".svg", ".webp", ".avif", ".bmp", ".ico", ".tiff", ".tif", ".jxl", ".woff", ".woff2", ".ttf", ".otf", ".eot", ".pdf", ".txt", ".webmanifest",
  ".CSS", ".JS", ".MJS", ".CJS", ".JSON", ".XML", ".CSV", ".RSS", ".ATOM", ".YML", ".YAML", ".WASM", ".PNG", ".JPG", ".JPEG", ".GIF", ".SVG", ".WEBP", ".AVIF", ".BMP", ".ICO", ".TIFF", ".TIF", ".JXL", ".WOFF", ".WOFF2", ".TTF", ".OTF", ".EOT", ".PDF", ".TXT", ".WEBMANIFEST",
] as const;
const MEDIA_EXTS = [
  ".mp4", ".m4v", ".mov", ".avi", ".mkv", ".webm", ".flv", ".wmv", ".m3u8", ".ts", ".mp3", ".wav", ".flac", ".aac", ".ogg", ".oga",
  ".MP4", ".M4V", ".MOV", ".AVI", ".MKV", ".WEBM", ".FLV", ".WMV", ".M3U8", ".TS", ".MP3", ".WAV", ".FLAC", ".AAC", ".OGG", ".OGA",
] as const;
export function default_accept_exts(): ReadonlySet<string> { return new Set(DEFAULT_ACCEPT_EXTS); }
export function media_exts(): readonly string[] { return MEDIA_EXTS; }
export function duration_ms(value: number): number { return Math.trunc(value); }

export class ConfigError extends Error { override name = "ConfigError"; }
export enum Traversal { BFS = "bfs", DFS = "dfs" }

function env(name: string): string | undefined {
  try { return Deno.env.get(name); } catch { return undefined; }
}
export function default_out_dir(): string {
  const grabHome = env("GRAB_HOME");
  if (grabHome) return path_join(grabHome, ".grab");
  const home = env("HOME");
  return home ? path_join(home, ".grab") : ".";
}
export function resolve_output_root(explicit: string | null, grab_home: string | null, home: string | null): string {
  if (explicit !== null) {
    if (explicit === "") throw new ConfigError("--out directory must not be empty");
    return explicit;
  }
  if (grab_home !== null) {
    if (grab_home === "") throw new ConfigError("GRAB_HOME is set but empty; set it to a directory or unset it");
    return path_join(grab_home, ".grab");
  }
  if (home === null) throw new ConfigError("no output root: use --out, set GRAB_HOME, or set HOME");
  if (home === "") throw new ConfigError("HOME is set but empty; use --out or set GRAB_HOME");
  return path_join(home, ".grab");
}
export function resolve_browser_cache_root(home: string | null, current_dir: string): string {
  return path_join(home ?? current_dir, ".cache", "grab");
}

function path_join(...parts: string[]): string {
  const first = parts[0] ?? "";
  const absolute = first.startsWith("/");
  const stack: string[] = [];
  for (const part of parts) for (const segment of part.split("/")) {
    if (!segment || segment === ".") continue;
    if (segment === ".." && stack.length && stack.at(-1) !== "..") stack.pop();
    else if (segment !== ".." || !absolute) stack.push(segment);
  }
  const result = `${absolute ? "/" : ""}${stack.join("/")}`;
  return result || (absolute ? "/" : ".");
}

export interface ConfigOptions {
  out_dir: string;
  reserved: string;
  cookies: string | null;
  workers: number;
  asset_workers: number;
  browser_pages: number;
  max_pages: number;
  max_runtime: number;
  max_depth: number;
  traversal: Traversal;
  max_asset_bytes: number;
  min_asset_bytes: number;
  asset_same_domain: boolean;
  accept_asset_exts: ReadonlySet<string>;
  timeout: number;
  settle: number;
  render_timeout: number;
  scroll: boolean;
  offline_reveal: boolean;
  user_agent: string;
  browser_locale: string;
  browser_timezone: string;
  subdomains: Subdomains;
  scope_prefix: string;
  exclude_paths: string[];
  respect_robots: boolean;
  follow_sitemap: boolean;
  headless: boolean;
  keep_noscript: boolean;
  resume: boolean;
  update: boolean;
  full_update: boolean;
  refresh: boolean;
  force: boolean;
  persist: boolean;
  strip_www: boolean;
  sort_query: boolean;
  crawl_up: boolean;
  crawl_down: boolean;
  crawl_same: boolean;
  ban_threshold: number;
  max_attempts: number;
  single: boolean;
  retry_failed: boolean;
  http_only: boolean;
  no_cdp_assets: boolean;
  ignored_target_url_prefixes: string[];
  log_level: string | null;
}

export class Config implements ConfigOptions {
  out_dir = default_out_dir();
  reserved = DEFAULT_RESERVED;
  cookies: string | null = null;
  workers = DEFAULT_WORKERS;
  asset_workers = DEFAULT_ASSET_WORKERS;
  browser_pages = DEFAULT_BROWSER_PAGES;
  max_pages = 0;
  max_runtime = 0;
  max_depth = 0;
  traversal = Traversal.BFS;
  max_asset_bytes = 512 << 20;
  min_asset_bytes = 0;
  asset_same_domain = false;
  accept_asset_exts: ReadonlySet<string> = default_accept_exts();
  timeout = 30_000;
  settle = 1_500;
  render_timeout = 120_000;
  scroll = true;
  offline_reveal = true;
  user_agent = DEFAULT_USER_AGENT;
  browser_locale = "en-US";
  browser_timezone = "America/Los_Angeles";
  subdomains: Subdomains = new SubdomainsAll();
  scope_prefix = "";
  exclude_paths: string[] = [];
  respect_robots = false;
  follow_sitemap = true;
  headless = true;
  keep_noscript = false;
  resume = true;
  update = false;
  full_update = false;
  refresh = false;
  force = false;
  persist = true;
  strip_www = true;
  sort_query = true;
  crawl_up = true;
  crawl_down = true;
  crawl_same = true;
  ban_threshold = 8;
  max_attempts = 0;
  single = false;
  retry_failed = false;
  http_only = false;
  no_cdp_assets = false;
  ignored_target_url_prefixes: string[] = ["/accounts"];
  log_level: string | null = null;

  constructor(options: Partial<ConfigOptions> = {}) {
    Object.assign(this, options);
    this.exclude_paths = [...this.exclude_paths];
    this.ignored_target_url_prefixes = [...this.ignored_target_url_prefixes];
    this.accept_asset_exts = new Set(this.accept_asset_exts);
  }
  host_dir(host: string): string { return path_join(this.out_dir, host); }
  scope(): ScopeConfig { return { subdomains: this.subdomains, scope_prefix: this.scope_prefix, exclude_paths: [...this.exclude_paths] }; }
  config_snapshot(): string {
    const rows: [string, string][] = [
      ["schema", "grab-config-v1"], ["cookies_configured", bool(this.cookies !== null)], ["reserved", this.reserved],
      ["workers", str(this.workers)], ["asset_workers", str(this.asset_workers)], ["browser_pages", str(this.browser_pages)], ["max_pages", str(this.max_pages)], ["max_runtime_ms", str(duration_ms(this.max_runtime))], ["max_depth", str(this.max_depth)], ["traversal", str(this.traversal)], ["max_asset_bytes", str(this.max_asset_bytes)], ["min_asset_bytes", str(this.min_asset_bytes)], ["asset_same_domain", bool(this.asset_same_domain)], ["accept_asset_exts", [...this.accept_asset_exts].sort().join(",")], ["timeout_ms", str(duration_ms(this.timeout))], ["settle_ms", str(duration_ms(this.settle))], ["render_timeout_ms", str(duration_ms(this.render_timeout))], ["scroll", bool(this.scroll)], ["offline_reveal", bool(this.offline_reveal)], ["user_agent", this.user_agent], ["browser_locale", this.browser_locale], ["browser_timezone", this.browser_timezone], ["subdomains", subdomains_snapshot(this.subdomains)], ["scope_prefix", this.scope_prefix], ["exclude_paths", [...this.exclude_paths].sort().join(",")], ["respect_robots", bool(this.respect_robots)], ["follow_sitemap", bool(this.follow_sitemap)], ["headless", bool(this.headless)], ["keep_noscript", bool(this.keep_noscript)], ["resume", bool(this.resume)], ["update", bool(this.update)], ["full_update", bool(this.full_update)], ["refresh", bool(this.refresh)], ["force", bool(this.force)], ["persist", bool(this.persist)], ["strip_www", bool(this.strip_www)], ["sort_query", bool(this.sort_query)], ["crawl_up", bool(this.crawl_up)], ["crawl_down", bool(this.crawl_down)], ["crawl_same", bool(this.crawl_same)], ["ban_threshold", str(this.ban_threshold)], ["max_attempts", str(this.max_attempts)], ["single", bool(this.single)], ["retry_failed", bool(this.retry_failed)], ["http_only", bool(this.http_only)], ["no_cdp_assets", bool(this.no_cdp_assets)], ["ignored_target_url_prefixes", [...this.ignored_target_url_prefixes].sort().join(",")],
    ];
    return snapshot(rows);
  }
  config_hash(): string { return sha256(this.config_snapshot()); }
  capture_policy_hash(): string {
    return sha256(snapshot([
      ["schema", "grab-capture-policy-v1"], ["http_only", bool(this.http_only)], ["user_agent", this.user_agent], ["browser_locale", this.browser_locale], ["browser_timezone", this.browser_timezone], ["headless", bool(this.headless)], ["settle_ms", str(duration_ms(this.settle))], ["render_timeout_ms", str(duration_ms(this.render_timeout))], ["scroll", bool(this.scroll)], ["offline_reveal", bool(this.offline_reveal)], ["no_cdp_assets", bool(this.no_cdp_assets)], ["keep_noscript", bool(this.keep_noscript)], ["respect_robots", bool(this.respect_robots)], ["strip_www", bool(this.strip_www)], ["sort_query", bool(this.sort_query)],
    ]));
  }
}
function str(value: string | number): string { return String(value); }
function bool(value: boolean): string { return value ? "true" : "false"; }
function subdomains_snapshot(value: Subdomains): string {
  if (value.kind === "none") return "none";
  if (value.kind === "all") return "all";
  return `some:${[...value.prefixes].sort().join(",")}`;
}
function escape_value(value: string): string { return value.replaceAll("\\", "\\\\").replaceAll("\n", "\\n"); }
function snapshot(rows: readonly [string, string][]): string { return rows.map(([key, value]) => `${key}=${escape_value(value)}`).join("\n"); }
function sha256(value: string): string { return sha256HexSync(value); }

export const MIN_PAGE_BYTES = 512;
export const PAGE_RENDER_RETRIES = 3;
export const BROWSER_INFRA_REQUEUES = 20;
export const RATE_LIMIT_REQUEUES = 3;
export const CHECKPOINT_INTERVAL = 30_000;
export const CHROMIUM_STATS_INTERVAL = 5_000;
export const MAX_ASSET_RETRIES = 2;
export const WORKER_POLL_INTERVAL = 100;
export const SHUTDOWN_GATE_POLL = 50;
export const POOL_MAX_IDLE_PER_HOST = 2;
export const RATE_LIMIT_INITIAL_BACKOFF = 10_000;
export const RATE_LIMIT_MAX_BACKOFF = 120_000;
export const ASSET_BACKOFF_CAP = 300_000;
export const RETRY_BAN_MULTIPLIER = 3;
export const BACKOFF_EXPONENT_CAP = 8;
export const BROWSER_REQUEUE_BACKOFF_CAP = 30_000;
export const BROWSER_REQUEUE_EXPONENT_CAP = 5;
