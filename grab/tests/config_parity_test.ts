import {
  ASSET_BACKOFF_CAP,
  ASSET_WORKERS_PER_JOB,
  BACKOFF_EXPONENT_CAP,
  BROWSER_INFRA_REQUEUES,
  BROWSER_REQUEUE_BACKOFF_CAP,
  BROWSER_REQUEUE_EXPONENT_CAP,
  CHECKPOINT_INTERVAL,
  CHROMIUM_STATS_INTERVAL,
  Config,
  DEFAULT_ASSET_WORKERS,
  DEFAULT_BROWSER_PAGES,
  DEFAULT_USER_AGENT,
  DEFAULT_WORKERS,
  MAX_ASSET_RETRIES,
  MIN_PAGE_BYTES,
  PAGE_RENDER_RETRIES,
  POOL_MAX_IDLE_PER_HOST,
  RATE_LIMIT_INITIAL_BACKOFF,
  RATE_LIMIT_MAX_BACKOFF,
  RATE_LIMIT_REQUEUES,
  RETRY_BAN_MULTIPLIER,
  SHUTDOWN_GATE_POLL,
  TAB_START_JITTER,
  Traversal,
  WORKER_POLL_INTERVAL,
  default_accept_exts,
  duration_ms,
  media_exts,
} from "../src/config.ts";
import { equal } from "./support.ts";

Deno.test("configuration defaults match the Python reference model", () => {
  const config = new Config({ out_dir: "/test/output" });
  equal([
    config.reserved,
    config.cookies,
    config.workers,
    config.asset_workers,
    config.browser_pages,
    config.max_pages,
    config.max_runtime,
    config.max_depth,
    config.traversal,
    config.max_asset_bytes,
    config.min_asset_bytes,
    config.asset_same_domain,
    config.timeout,
    config.settle,
    config.render_timeout,
    config.scroll,
    config.offline_reveal,
    config.user_agent,
    config.browser_locale,
    config.browser_timezone,
    config.subdomains.kind,
    config.scope_prefix,
    config.exclude_paths,
    config.respect_robots,
    config.follow_sitemap,
    config.headless,
    config.keep_noscript,
    config.resume,
    config.update,
    config.full_update,
    config.refresh,
    config.force,
    config.persist,
    config.strip_www,
    config.sort_query,
    config.crawl_up,
    config.crawl_down,
    config.crawl_same,
    config.ban_threshold,
    config.max_attempts,
    config.single,
    config.retry_failed,
    config.http_only,
    config.no_cdp_assets,
    config.ignored_target_url_prefixes,
    config.log_level,
  ], [
    "_grab",
    null,
    4,
    8,
    2,
    0,
    0,
    0,
    Traversal.BFS,
    512 << 20,
    0,
    false,
    30_000,
    1_500,
    120_000,
    true,
    true,
    DEFAULT_USER_AGENT,
    "en-US",
    "America/Los_Angeles",
    "all",
    "",
    [],
    false,
    true,
    true,
    false,
    true,
    false,
    false,
    false,
    false,
    true,
    true,
    true,
    true,
    true,
    true,
    8,
    0,
    false,
    false,
    false,
    false,
    ["/accounts"],
    null,
  ]);
});

Deno.test("asset extension sets preserve defaults and media opt-in", () => {
  const accepted = default_accept_exts();
  const media = media_exts();
  equal([accepted.has(".png"), accepted.has(".CSS"), accepted.has(".mp4")], [true, true, false]);
  equal([media.includes(".mp4"), media.includes(".MP4"), media.some((extension) => accepted.has(extension))], [true, true, false]);
  equal(new Config().asset_same_domain, false);
});

Deno.test("configuration helpers preserve tuning constants and millisecond truncation", () => {
  equal([
    DEFAULT_WORKERS,
    DEFAULT_ASSET_WORKERS,
    DEFAULT_BROWSER_PAGES,
    ASSET_WORKERS_PER_JOB,
    TAB_START_JITTER,
    MIN_PAGE_BYTES,
    PAGE_RENDER_RETRIES,
    BROWSER_INFRA_REQUEUES,
    RATE_LIMIT_REQUEUES,
    CHECKPOINT_INTERVAL,
    CHROMIUM_STATS_INTERVAL,
    MAX_ASSET_RETRIES,
    WORKER_POLL_INTERVAL,
    SHUTDOWN_GATE_POLL,
    POOL_MAX_IDLE_PER_HOST,
    RATE_LIMIT_INITIAL_BACKOFF,
    RATE_LIMIT_MAX_BACKOFF,
    ASSET_BACKOFF_CAP,
    RETRY_BAN_MULTIPLIER,
    BACKOFF_EXPONENT_CAP,
    BROWSER_REQUEUE_BACKOFF_CAP,
    BROWSER_REQUEUE_EXPONENT_CAP,
  ], [
    4, 8, 2, 4, 0, 512, 3, 20, 3, 30_000, 5_000, 2, 100, 50, 2, 10_000, 120_000, 300_000, 3, 8, 30_000, 5,
  ]);
  equal([duration_ms(0), duration_ms(7_500), duration_ms(250), duration_ms(1.999)], [0, 7_500, 250, 1]);
});

Deno.test("configuration scope copies exclusions and hashes output-affecting options", () => {
  const config = new Config({
    out_dir: "/out",
    scope_prefix: "/docs",
    exclude_paths: ["/private"],
  });
  const scope = config.scope();
  equal([config.host_dir("example.com"), scope.subdomains.kind, scope.scope_prefix, scope.exclude_paths], [
    "/out/example.com", "all", "/docs", ["/private"],
  ]);
  equal(scope.exclude_paths === config.exclude_paths, false);
  const base = new Config({ out_dir: "/out" });
  equal([
    base.config_hash() !== new Config({ out_dir: "/out", workers: 5 }).config_hash(),
    base.config_hash() !== new Config({ out_dir: "/out", max_runtime: 1_000 }).config_hash(),
    base.capture_policy_hash() === new Config({ out_dir: "/elsewhere", workers: 9 }).capture_policy_hash(),
    base.capture_policy_hash() !== new Config({ out_dir: "/out", scroll: false }).capture_policy_hash(),
    base.capture_policy_hash() !== new Config({ out_dir: "/out", settle: 1_000 }).capture_policy_hash(),
  ], [true, true, true, true, true]);
});

Deno.test("configuration snapshots redact cookies and escape newline and backslash values", () => {
  const config = new Config({
    out_dir: "/out",
    cookies: "/private/token-bearing-cookies.txt",
    user_agent: "evil\nschema=forged\\path",
  });
  const snapshot = config.config_snapshot();
  equal([
    snapshot.includes("cookies_configured=true"),
    snapshot.includes("token-bearing-cookies"),
    snapshot.includes("schema=grab-config-v1"),
    snapshot.includes("max_runtime_ms=0"),
    snapshot.includes("settle_ms=1500"),
    snapshot.includes("subdomains=all"),
    snapshot.includes("ignored_target_url_prefixes=/accounts"),
    snapshot.includes("user_agent=evil\\nschema=forged\\\\path"),
  ], [true, false, true, true, true, true, true, true]);
  equal(config.config_hash(), new Config({
    out_dir: "/different",
    cookies: "/private/token-bearing-cookies.txt",
    user_agent: "evil\nschema=forged\\path",
  }).config_hash());
});

