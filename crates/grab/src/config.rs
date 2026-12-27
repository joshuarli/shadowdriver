use rustc_hash::FxHashSet;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::urlx;

pub const DEFAULT_WORKERS: usize = 4;
pub const DEFAULT_ASSET_WORKERS: usize = 8;
pub const DEFAULT_BROWSER_PAGES: usize = 2;
pub const ASSET_WORKERS_PER_JOB: usize = 4;
// Shadowdriver performs its own bounded tab-transport ramp. Adding a
// per-render random delay above that ramp prevents a configured 32/64-page
// pool from ever reaching its requested live-tab concurrency on short pages.
pub const TAB_START_JITTER: Duration = Duration::ZERO;

/// Config is the full set of knobs for a clone run.
#[derive(Debug, Clone)]
pub struct Config {
    pub out_dir: PathBuf,
    pub reserved: String,
    pub cookies: Option<PathBuf>,

    pub workers: usize,
    pub asset_workers: usize,
    pub browser_pages: usize,
    pub max_pages: usize,
    /// Whole-invocation cooperative deadline. Zero preserves the normal
    /// unlimited crawl behavior; a nonzero value is an operational/debugging
    /// budget shared by every site in the batch.
    pub max_runtime: Duration,
    pub max_depth: usize,
    pub traversal: Traversal,
    pub max_asset_bytes: u64,
    pub min_asset_bytes: u64,

    pub asset_same_domain: bool,
    pub accept_asset_exts: FxHashSet<String>,

    pub timeout: Duration,
    pub settle: Duration,
    pub render_timeout: Duration,
    pub scroll: bool,
    pub offline_reveal: bool,

    pub user_agent: String,
    /// Browser locale used for CDP emulation and Accept-Language.
    pub browser_locale: String,
    /// Browser timezone identifier used for CDP emulation.
    pub browser_timezone: String,
    pub subdomains: urlx::Subdomains,
    pub scope_prefix: String,
    pub exclude_paths: Vec<String>,

    pub respect_robots: bool,
    pub follow_sitemap: bool,
    pub headless: bool,
    pub keep_noscript: bool,

    pub resume: bool,
    pub update: bool,
    pub full_update: bool,
    pub refresh: bool,
    pub force: bool,
    pub persist: bool,

    pub strip_www: bool,
    pub sort_query: bool,

    pub crawl_up: bool,
    pub crawl_down: bool,
    pub crawl_same: bool,

    pub ban_threshold: u32,
    pub max_attempts: u32,

    pub single: bool,

    pub retry_failed: bool,

    pub http_only: bool,
    pub no_cdp_assets: bool,
    pub ignored_target_url_prefixes: Vec<String>,

    pub log_level: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Traversal {
    Bfs,
    Dfs,
}

/// DefaultUserAgent is a current desktop Chrome UA, matching the browser we drive.
/// Used by the asset fetcher and robots fetch so requests look like the browser.
pub const DEFAULT_USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/152.0.0.0 Safari/537.36";

/// DefaultAcceptAssetExts returns the set of asset file extensions that grab
/// downloads by default: images, fonts, stylesheets, scripts, data formats,
/// and documents. Only extensions in this set are fetched; everything else
/// (videos, audio, archives, installers, Flash, etc.) is left on the live web.
/// Both lowercase and uppercase variants are included so runtime matching is a
/// single O(1) hash lookup with no string allocation.
pub fn default_accept_exts() -> FxHashSet<String> {
    [
        ".css",
        ".js",
        ".mjs",
        ".cjs",
        ".json",
        ".xml",
        ".csv",
        ".rss",
        ".atom",
        ".yml",
        ".yaml",
        ".wasm",
        ".png",
        ".jpg",
        ".jpeg",
        ".gif",
        ".svg",
        ".webp",
        ".avif",
        ".bmp",
        ".ico",
        ".tiff",
        ".tif",
        ".jxl",
        ".woff",
        ".woff2",
        ".ttf",
        ".otf",
        ".eot",
        ".pdf",
        ".txt",
        ".webmanifest",
        ".CSS",
        ".JS",
        ".MJS",
        ".CJS",
        ".JSON",
        ".XML",
        ".CSV",
        ".RSS",
        ".ATOM",
        ".YML",
        ".YAML",
        ".WASM",
        ".PNG",
        ".JPG",
        ".JPEG",
        ".GIF",
        ".SVG",
        ".WEBP",
        ".AVIF",
        ".BMP",
        ".ICO",
        ".TIFF",
        ".TIF",
        ".JXL",
        ".WOFF",
        ".WOFF2",
        ".TTF",
        ".OTF",
        ".EOT",
        ".PDF",
        ".TXT",
        ".WEBMANIFEST",
    ]
    .into_iter()
    .map(String::from)
    .collect()
}

/// MediaExts returns video and audio extensions that --keep-media adds to the
/// accept set. These are too large to download by default but users who are
/// archiving media-heavy sites can opt in.
pub fn media_exts() -> Vec<String> {
    [
        ".mp4", ".m4v", ".mov", ".avi", ".mkv", ".webm", ".flv", ".wmv", ".m3u8", ".ts", ".mp3",
        ".wav", ".flac", ".aac", ".ogg", ".oga", ".MP4", ".M4V", ".MOV", ".AVI", ".MKV", ".WEBM",
        ".FLV", ".WMV", ".M3U8", ".TS", ".MP3", ".WAV", ".FLAC", ".AAC", ".OGG", ".OGA",
    ]
    .into_iter()
    .map(String::from)
    .collect()
}

impl Default for Config {
    fn default() -> Self {
        Config {
            out_dir: default_out_dir(),
            reserved: urlx::DEFAULT_RESERVED.to_string(),
            cookies: None,
            workers: DEFAULT_WORKERS,
            asset_workers: DEFAULT_ASSET_WORKERS,
            browser_pages: DEFAULT_BROWSER_PAGES,
            max_pages: 0,
            max_runtime: Duration::ZERO,
            max_depth: 0,
            traversal: Traversal::Bfs,
            max_asset_bytes: 512 << 20,
            min_asset_bytes: 0,
            asset_same_domain: false,
            accept_asset_exts: default_accept_exts(),
            timeout: Duration::from_secs(30),
            settle: Duration::from_millis(1500),
            render_timeout: Duration::from_secs(120),
            scroll: true,
            offline_reveal: true,
            user_agent: DEFAULT_USER_AGENT.to_string(),
            browser_locale: "en-US".to_string(),
            browser_timezone: "America/Los_Angeles".to_string(),
            subdomains: urlx::Subdomains::All,
            scope_prefix: String::new(),
            exclude_paths: vec![],
            respect_robots: false,
            follow_sitemap: true,
            headless: true,
            keep_noscript: false,
            resume: true,
            update: false,
            full_update: false,
            refresh: false,
            force: false,
            persist: true,
            strip_www: true,
            sort_query: true,
            crawl_up: true,
            crawl_down: true,
            crawl_same: true,
            ban_threshold: 8,
            max_attempts: 0,
            single: false,
            retry_failed: false,
            http_only: false,
            no_cdp_assets: false,
            ignored_target_url_prefixes: vec!["/accounts".to_string()],
            log_level: None,
        }
    }
}

/// Resolve the common parent directory for every mirror in an invocation.
///
/// This intentionally accepts environment values from the caller so parser
/// tests do not mutate process-global state. `GRAB_HOME` is an explicit
/// operator setting: an empty value is an error rather than a surprising
/// fallback. The `.grab` suffix is always appended, so `GRAB_HOME` behaves
/// like an alternate `HOME`. We also deliberately do not expand `~` in it.
pub fn resolve_output_root(
    explicit: Option<PathBuf>,
    grab_home: Option<PathBuf>,
    home: Option<PathBuf>,
) -> Result<PathBuf, String> {
    if let Some(path) = explicit {
        if path.as_os_str().is_empty() {
            return Err("--out directory must not be empty".into());
        }
        return Ok(path);
    }
    if let Some(path) = grab_home {
        if path.as_os_str().is_empty() {
            return Err("GRAB_HOME is set but empty; set it to a directory or unset it".into());
        }
        return Ok(path.join(".grab"));
    }
    let Some(home) = home else {
        return Err("no output root: use --out, set GRAB_HOME, or set HOME".into());
    };
    if home.as_os_str().is_empty() {
        return Err("HOME is set but empty; use --out or set GRAB_HOME".into());
    }
    Ok(home.join(".grab"))
}

/// The native Chromium to start: `--binary`, then `SHADOWDRIVER_CHROMIUM_BINARY`,
/// then the platform default.
pub fn native_chromium_binary(flag: Option<&Path>) -> PathBuf {
    flag.map(Path::to_path_buf)
        .or_else(|| {
            std::env::var_os("SHADOWDRIVER_CHROMIUM_BINARY")
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        })
        .unwrap_or_else(|| PathBuf::from(shadowdriver::DEFAULT_CHROMIUM_BINARY))
}

/// Resolve the persistent Chromium cache independently from mirror output.
/// Changing `--out` or `GRAB_ROOT` must not unexpectedly select a new browser
/// profile. This preserves the pre-batch location under the user's cache.
pub fn resolve_browser_cache_root(home: Option<PathBuf>, current_dir: PathBuf) -> PathBuf {
    home.unwrap_or(current_dir).join(".cache").join("grab")
}

/// A non-fallible convenience value for programmatic `Config` construction.
/// Command-line parsing always calls `resolve_output_root` and therefore
/// reports a useful error if no output root can be determined.
fn default_out_dir() -> PathBuf {
    std::env::var_os("GRAB_HOME")
        .map(PathBuf::from)
        .filter(|path| !path.as_os_str().is_empty())
        .map(|grab_home| grab_home.join(".grab"))
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|path| !path.as_os_str().is_empty())
                .map(|home| home.join(".grab"))
        })
        .unwrap_or_default()
}

impl Config {
    /// HostDir returns the mirror root for a seed host: <out_dir>/<host>.
    pub fn host_dir(&self, host: &str) -> PathBuf {
        self.out_dir.join(host)
    }

    /// scope builds the urlx scope config from the run config.
    pub fn scope(&self) -> urlx::ScopeConfig {
        urlx::ScopeConfig {
            subdomains: self.subdomains.clone(),
            scope_prefix: self.scope_prefix.clone(),
            exclude_paths: self.exclude_paths.clone(),
        }
    }

    /// Stable, inspectable configuration recorded for a crawl run. It names
    /// every output-affecting option while deliberately reducing cookie input
    /// to a boolean; cookie paths and contents, credentials, and tokens never
    /// enter the evidence database.
    pub fn crawl_run_provenance(&self, seed: &url::Url) -> crate::seen::CrawlRunProvenance {
        let mut accept_asset_exts = self.accept_asset_exts.iter().cloned().collect::<Vec<_>>();
        accept_asset_exts.sort_unstable();
        let mut exclude_paths = self.exclude_paths.clone();
        exclude_paths.sort_unstable();
        let mut ignored_targets = self.ignored_target_url_prefixes.clone();
        ignored_targets.sort_unstable();
        let snapshot = [
            ("schema", "grab-config-v1".to_owned()),
            ("cookies_configured", self.cookies.is_some().to_string()),
            ("reserved", self.reserved.clone()),
            ("workers", self.workers.to_string()),
            ("asset_workers", self.asset_workers.to_string()),
            ("browser_pages", self.browser_pages.to_string()),
            ("max_pages", self.max_pages.to_string()),
            ("max_runtime_ms", self.max_runtime.as_millis().to_string()),
            ("max_depth", self.max_depth.to_string()),
            ("traversal", self.traversal.as_str().to_owned()),
            ("max_asset_bytes", self.max_asset_bytes.to_string()),
            ("min_asset_bytes", self.min_asset_bytes.to_string()),
            ("asset_same_domain", self.asset_same_domain.to_string()),
            ("accept_asset_exts", accept_asset_exts.join(",")),
            ("timeout_ms", self.timeout.as_millis().to_string()),
            ("settle_ms", self.settle.as_millis().to_string()),
            (
                "render_timeout_ms",
                self.render_timeout.as_millis().to_string(),
            ),
            ("scroll", self.scroll.to_string()),
            ("offline_reveal", self.offline_reveal.to_string()),
            ("user_agent", self.user_agent.clone()),
            ("browser_locale", self.browser_locale.clone()),
            ("browser_timezone", self.browser_timezone.clone()),
            ("subdomains", subdomains_snapshot(&self.subdomains)),
            ("scope_prefix", self.scope_prefix.clone()),
            ("exclude_paths", exclude_paths.join(",")),
            ("respect_robots", self.respect_robots.to_string()),
            ("follow_sitemap", self.follow_sitemap.to_string()),
            ("headless", self.headless.to_string()),
            ("keep_noscript", self.keep_noscript.to_string()),
            ("resume", self.resume.to_string()),
            ("update", self.update.to_string()),
            ("full_update", self.full_update.to_string()),
            ("refresh", self.refresh.to_string()),
            ("force", self.force.to_string()),
            ("persist", self.persist.to_string()),
            ("strip_www", self.strip_www.to_string()),
            ("sort_query", self.sort_query.to_string()),
            ("crawl_up", self.crawl_up.to_string()),
            ("crawl_down", self.crawl_down.to_string()),
            ("crawl_same", self.crawl_same.to_string()),
            ("ban_threshold", self.ban_threshold.to_string()),
            ("max_attempts", self.max_attempts.to_string()),
            ("single", self.single.to_string()),
            ("retry_failed", self.retry_failed.to_string()),
            ("http_only", self.http_only.to_string()),
            ("no_cdp_assets", self.no_cdp_assets.to_string()),
            ("ignored_target_url_prefixes", ignored_targets.join(",")),
        ]
        .into_iter()
        .map(|(key, value)| format!("{key}={}", snapshot_value(&value)))
        .collect::<Vec<_>>()
        .join("\n");
        let mut hash = Sha256::new();
        hash.update(snapshot.as_bytes());
        let config_hash = format!("{:x}", hash.finalize());
        crate::seen::CrawlRunProvenance {
            package_version: env!("CARGO_PKG_VERSION").to_owned(),
            config_hash,
            config_snapshot: snapshot,
            seed_origin: seed.origin().ascii_serialization(),
        }
    }

    /// Canonical identity for the grab-owned portion of a browser render. It
    /// intentionally excludes scheduler-only choices such as worker counts
    /// and output paths, while retaining every current option that changes
    /// browser capture or HTML rewrite behavior.
    pub fn capture_policy_hash(&self) -> String {
        let snapshot = [
            ("schema", "grab-capture-policy-v1".to_owned()),
            ("http_only", self.http_only.to_string()),
            ("user_agent", self.user_agent.clone()),
            ("browser_locale", self.browser_locale.clone()),
            ("browser_timezone", self.browser_timezone.clone()),
            ("headless", self.headless.to_string()),
            ("settle_ms", self.settle.as_millis().to_string()),
            (
                "render_timeout_ms",
                self.render_timeout.as_millis().to_string(),
            ),
            ("scroll", self.scroll.to_string()),
            ("offline_reveal", self.offline_reveal.to_string()),
            ("no_cdp_assets", self.no_cdp_assets.to_string()),
            ("keep_noscript", self.keep_noscript.to_string()),
            ("respect_robots", self.respect_robots.to_string()),
            ("strip_www", self.strip_www.to_string()),
            ("sort_query", self.sort_query.to_string()),
        ]
        .into_iter()
        .map(|(key, value)| format!("{key}={}", snapshot_value(&value)))
        .collect::<Vec<_>>()
        .join("\n");
        let mut hash = Sha256::new();
        hash.update(snapshot.as_bytes());
        format!("{:x}", hash.finalize())
    }
}

impl Traversal {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Bfs => "bfs",
            Self::Dfs => "dfs",
        }
    }
}

fn snapshot_value(value: &str) -> String {
    value.replace('\\', "\\\\").replace('\n', "\\n")
}

fn subdomains_snapshot(value: &urlx::Subdomains) -> String {
    match value {
        urlx::Subdomains::None => "none".to_owned(),
        urlx::Subdomains::All => "all".to_owned(),
        urlx::Subdomains::Some(values) => {
            let mut values = values.clone();
            values.sort_unstable();
            format!("some:{}", values.join(","))
        }
    }
}

/// Minimum HTML bytes for a successful page render. Pages with fewer bytes
/// are treated as render failures and retried (up to PAGE_RENDER_RETRIES).
pub const MIN_PAGE_BYTES: usize = 512;

/// Max render attempts per page (1 initial + 3 retries). Each retry is
/// preceded by exponential backoff.
pub const PAGE_RENDER_RETRIES: u32 = 3;

/// Max requeues after browser infrastructure failures (CDP websocket drops,
/// disconnects, command timeouts) before the page is marked permanently
/// failed. Requeue backoff grows from 1s to 30s across these attempts.
pub const BROWSER_INFRA_REQUEUES: u32 = 20;

/// Max whole-page retry cycles after an explicit server rate limit. Each
/// cycle already performs `PAGE_RENDER_RETRIES + 1` origin-gated renders.
/// Once exhausted the page is left failed for a later `--resume`, rather
/// than allowing one origin to keep a completed crawl alive indefinitely.
pub const RATE_LIMIT_REQUEUES: u32 = 3;

/// WAL checkpoint save interval for resume state. Progress is written to
/// state.db at this cadence so an interrupted crawl can resume without
/// re-fetching already-visited pages.
pub const CHECKPOINT_INTERVAL: Duration = Duration::from_secs(30);
pub const CHROMIUM_STATS_INTERVAL: Duration = Duration::from_secs(5);

/// Max async requeues for a transient asset download error before the asset
/// is marked permanently failed. Each requeue is spaced by exponential
/// backoff (see `backoff` in download.rs).
pub const MAX_ASSET_RETRIES: u32 = 2;

/// Sleep duration when a worker's MPSC channel is empty. Prevents busy-wait
/// spinning while allowing the shutdown goroutine to acquire the mutex.
pub const WORKER_POLL_INTERVAL: Duration = Duration::from_millis(100);

/// Poll interval for the shutdown gate watcher that waits for crawl start
/// before checking work completion.
pub const SHUTDOWN_GATE_POLL: Duration = Duration::from_millis(50);

/// Max individual failure records retained before we stop collecting new
/// entries. Prevents unbounded memory growth on large crawls.
pub const MAX_RECORDED_FAILURES: usize = 100;

/// Max idle keep-alive connections per host in hyper's connection pool.
pub const POOL_MAX_IDLE_PER_HOST: usize = 2;

/// Initial per-host backoff after the first 429/503/TCP-Connect response.
/// Doubles with each consecutive setback up to RATE_LIMIT_MAX_BACKOFF.
pub const RATE_LIMIT_INITIAL_BACKOFF: Duration = Duration::from_secs(10);

/// Maximum per-host setback duration regardless of consecutive error count.
pub const RATE_LIMIT_MAX_BACKOFF: Duration = Duration::from_secs(120);

/// Exponential-backoff cap for asset retry requeues. Attempt 1 = 1s,
/// attempt 2 = 2s, etc., capped here. ±25% jitter is applied.
pub const ASSET_BACKOFF_CAP: Duration = Duration::from_secs(300);

/// Multiplier applied to ban_threshold when running with --retry-failed.
/// Retry runs should tolerate more consecutive setbacks before permanently
/// banning a host, since the crawl is already complete and only assets
/// remain.
pub const RETRY_BAN_MULTIPLIER: u32 = 3;

/// Backoff exponent cap — 2^n up to this n, i.e. 2^8 = 256s.
pub const BACKOFF_EXPONENT_CAP: u32 = 8;

/// Browser-requeue backoff cap. After a browser crash/restart, pages are
/// requeued with exponential delay from 1s up to this cap.
pub const BROWSER_REQUEUE_BACKOFF_CAP: Duration = Duration::from_secs(30);

/// Browser-requeue exponent cap — 2^n up to this n, i.e. 2^5 = 32s
/// (clamped by BROWSER_REQUEUE_BACKOFF_CAP to 30s).
pub const BROWSER_REQUEUE_EXPONENT_CAP: u32 = 5;

/// Chunk size for concurrent sitemap XML fetches. Batches HTTP requests
/// when fetching sitemap files (both index and leaf) to limit parallelism.
pub const SITEMAP_FETCH_CHUNK: usize = 8;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_root_precedence_is_injected_and_deterministic() {
        assert_eq!(
            resolve_output_root(
                Some(PathBuf::from("/explicit")),
                Some(PathBuf::from("/grab-root")),
                Some(PathBuf::from("/home/user")),
            )
            .unwrap(),
            PathBuf::from("/explicit")
        );
        assert_eq!(
            resolve_output_root(
                None,
                Some(PathBuf::from("~/not-expanded")),
                Some(PathBuf::from("/home/user")),
            )
            .unwrap(),
            PathBuf::from("~/not-expanded/.grab")
        );
        assert_eq!(
            resolve_output_root(None, None, Some(PathBuf::from("/home/user"))).unwrap(),
            PathBuf::from("/home/user/.grab")
        );
    }

    #[test]
    fn output_root_reports_missing_or_empty_inputs() {
        assert_eq!(
            resolve_output_root(None, Some(PathBuf::new()), Some(PathBuf::from("/home")))
                .unwrap_err(),
            "GRAB_HOME is set but empty; set it to a directory or unset it"
        );
        assert_eq!(
            resolve_output_root(None, None, None).unwrap_err(),
            "no output root: use --out, set GRAB_HOME, or set HOME"
        );
        assert_eq!(
            resolve_output_root(Some(PathBuf::new()), Some(PathBuf::from("/grab-home")), Some(PathBuf::from("/home")))
                .unwrap_err(),
            "--out directory must not be empty"
        );
        assert_eq!(
            resolve_output_root(None, None, Some(PathBuf::new())).unwrap_err(),
            "HOME is set but empty; use --out or set GRAB_HOME"
        );
    }

    #[test]
    fn grab_home_is_not_shell_expanded() {
        assert_eq!(
            resolve_output_root(None, Some(PathBuf::from("~")), Some(PathBuf::from("/home/user")))
                .unwrap(),
            PathBuf::from("~/.grab")
        );
        assert_eq!(
            resolve_output_root(None, Some(PathBuf::from("$HOME")), None).unwrap(),
            PathBuf::from("$HOME/.grab")
        );
    }

    #[test]
    fn browser_cache_root_does_not_follow_mirror_output_root() {
        assert_eq!(
            resolve_browser_cache_root(Some(PathBuf::from("/home/user")), PathBuf::from("/cwd")),
            PathBuf::from("/home/user/.cache/grab")
        );
        assert_eq!(
            resolve_browser_cache_root(None, PathBuf::from("/cwd")),
            PathBuf::from("/cwd/.cache/grab")
        );
    }

    #[test]
    fn test_default_downloads_all_host_assets() {
        let cfg = Config::default();
        assert!(
            !cfg.asset_same_domain,
            "asset_same_domain must default to false so external assets \
             (e.g. CDN images) are downloaded and rewritten — otherwise \
             the cloned site is not self-contained"
        );
    }

    #[test]
    fn test_accept_and_media_extension_sets() {
        let exts = default_accept_exts();
        assert!(exts.contains(".png"));
        assert!(exts.contains(".CSS"));
        assert!(!exts.contains(".mp4"));
        let media = media_exts();
        assert!(media.iter().all(|ext| !exts.contains(ext)));
        assert!(media.contains(&".mp4".to_string()));
        assert!(media.contains(&".MP4".to_string()));
    }

    #[test]
    fn crawl_run_provenance_is_stable_and_never_records_cookie_path() {
        let seed = url::Url::parse("https://example.test/path").unwrap();
        let mut left = Config::default();
        left.cookies = Some(PathBuf::from("/private/token-bearing-cookies.txt"));
        let right = left.clone();
        let left = left.crawl_run_provenance(&seed);
        let right = right.crawl_run_provenance(&seed);
        assert_eq!(left, right);
        assert_eq!(left.config_hash, right.config_hash);
        assert!(left.config_snapshot.contains("cookies_configured=true"));
        assert!(!left.config_snapshot.contains("token-bearing-cookies"));
        assert!(left.config_snapshot.contains("schema=grab-config-v1"));
        assert!(left.config_snapshot.contains("max_runtime_ms=0"));
        assert!(left.config_snapshot.contains("settle_ms=1500"));
        assert!(left.config_snapshot.contains("subdomains=all"));
        assert!(
            left.config_snapshot
                .contains("ignored_target_url_prefixes=/accounts")
        );
        assert_eq!(left.seed_origin, "https://example.test");
    }

    #[test]
    fn test_config_hash_follows_output_affecting_options() {
        let seed = url::Url::parse("https://example.test/").unwrap();
        let base = Config::default().crawl_run_provenance(&seed).config_hash;
        let mut workers = Config::default();
        workers.workers = 5;
        assert_ne!(base, workers.crawl_run_provenance(&seed).config_hash);
        let mut max_runtime = Config::default();
        max_runtime.max_runtime = Duration::from_secs(1);
        assert_ne!(base, max_runtime.crawl_run_provenance(&seed).config_hash);
        let mut subdomains = Config::default();
        subdomains.subdomains = urlx::Subdomains::Some(vec!["a".to_string()]);
        assert_ne!(base, subdomains.crawl_run_provenance(&seed).config_hash);
    }

    #[test]
    fn test_capture_policy_hash_excludes_scheduler_choices() {
        let base = Config::default();
        let mut scheduler = Config::default();
        scheduler.workers = 9;
        scheduler.out_dir = PathBuf::from("/elsewhere");
        assert_eq!(base.capture_policy_hash(), scheduler.capture_policy_hash());
        let mut scroll = Config::default();
        scroll.scroll = false;
        assert_ne!(base.capture_policy_hash(), scroll.capture_policy_hash());
        let mut settle = Config::default();
        settle.settle = Duration::from_secs(1);
        assert_ne!(base.capture_policy_hash(), settle.capture_policy_hash());
    }

    #[test]
    fn test_snapshot_escapes_newlines_and_backslashes() {
        let mut cfg = Config::default();
        cfg.user_agent = "evil\nschema=forged\\path".to_string();
        let seed = url::Url::parse("https://example.test/").unwrap();
        let snapshot = cfg.crawl_run_provenance(&seed).config_snapshot;
        assert!(snapshot.contains("user_agent=evil\\nschema=forged\\\\path"));
        assert!(!snapshot.split("user_agent=").nth(1).unwrap().split('\n').next().unwrap().contains('\n'));
    }
}
