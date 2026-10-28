"""Run configuration for grab — the Python port of ``src/config.rs``.

``Config`` is the full set of knobs for a clone run. It mirrors the Rust struct
field for field (same names in snake_case, same defaults), so a reader can diff
this file against ``src/config.rs`` mechanically.

Representation choices worth knowing about:

* ``std::time::Duration`` becomes :class:`datetime.timedelta`. Values that Rust
  computes with ``as_millis`` are exposed through :func:`duration_ms`.
* ``urlx::Subdomains`` and ``urlx::DEFAULT_RESERVED`` stay owned by
  ``grab.urlx`` and are re-exported here, so the crawl scope has one spelling
  across the configuration and the URL layer.
* Sets become ``frozenset[str]``; the CLI replaces the whole set when
  ``--keep-media`` or ``--skip-ext`` changes it.

Command-line parsing lives in ``grab.cli``; this module owns the option model,
its defaults, the output-root precedence rules, and the config-derived evidence
strings that the resume database records.
"""

from __future__ import annotations

import hashlib
import os
from dataclasses import dataclass, field
from datetime import timedelta
from enum import StrEnum
from pathlib import Path

from grab.urlx import (
    DEFAULT_RESERVED as DEFAULT_RESERVED,
    ScopeConfig as ScopeConfig,
    Subdomains as Subdomains,
    SubdomainsAll as SubdomainsAll,
    SubdomainsNone as SubdomainsNone,
    SubdomainsSome as SubdomainsSome,
)

__all__ = [
    "ASSET_BACKOFF_CAP",
    "ASSET_WORKERS_PER_JOB",
    "BACKOFF_EXPONENT_CAP",
    "BROWSER_INFRA_REQUEUES",
    "BROWSER_REQUEUE_BACKOFF_CAP",
    "BROWSER_REQUEUE_EXPONENT_CAP",
    "CHECKPOINT_INTERVAL",
    "CHROMIUM_STATS_INTERVAL",
    "DEFAULT_ASSET_WORKERS",
    "DEFAULT_BROWSER_PAGES",
    "DEFAULT_RESERVED",
    "DEFAULT_USER_AGENT",
    "DEFAULT_WORKERS",
    "MAX_ASSET_RETRIES",
    "MIN_PAGE_BYTES",
    "PAGE_RENDER_RETRIES",
    "POOL_MAX_IDLE_PER_HOST",
    "RATE_LIMIT_INITIAL_BACKOFF",
    "RATE_LIMIT_MAX_BACKOFF",
    "RATE_LIMIT_REQUEUES",
    "RETRY_BAN_MULTIPLIER",
    "SHUTDOWN_GATE_POLL",
    "TAB_START_JITTER",
    "WORKER_POLL_INTERVAL",
    "Config",
    "ConfigError",
    "Subdomains",
    "SubdomainsAll",
    "SubdomainsNone",
    "SubdomainsSome",
    "Traversal",
    "default_accept_exts",
    "default_out_dir",
    "duration_ms",
    "media_exts",
    "resolve_browser_cache_root",
    "resolve_output_root",
]

DEFAULT_WORKERS: int = 4
DEFAULT_ASSET_WORKERS: int = 8
DEFAULT_BROWSER_PAGES: int = 2
ASSET_WORKERS_PER_JOB: int = 4
# Shadowdriver performs its own bounded tab-transport ramp. Adding a
# per-render random delay above that ramp prevents a configured 32/64-page
# pool from ever reaching its requested live-tab concurrency on short pages.
TAB_START_JITTER: timedelta = timedelta(0)

class ConfigError(Exception):
    """A configuration value could not be resolved.

    Mirrors the ``Err(String)`` halves of ``resolve_output_root`` and the other
    fallible helpers in ``src/config.rs``; the message is user-facing.
    """


class Traversal(StrEnum):
    """Page queue order (``config::Traversal``; src/config.rs:88)."""

    BFS = "bfs"
    DFS = "dfs"


# DefaultUserAgent is a current desktop Chrome UA, matching the browser we drive.
# Used by the asset fetcher and robots fetch so requests look like the browser.
DEFAULT_USER_AGENT: str = (
    "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 "
    "(KHTML, like Gecko) Chrome/152.0.0.0 Safari/537.36"
)

# ``default_accept_exts`` returns the set of asset file extensions that grab
# downloads by default: images, fonts, stylesheets, scripts, data formats,
# and documents. Only extensions in this set are fetched; everything else
# (videos, audio, archives, installers, Flash, etc.) is left on the live web.
# Both lowercase and uppercase variants are included so runtime matching is a
# single O(1) hash lookup with no string allocation.
_DEFAULT_ACCEPT_EXTS: tuple[str, ...] = (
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
)

# ``media_exts`` returns video and audio extensions that --keep-media adds to
# the accept set. These are too large to download by default but users who are
# archiving media-heavy sites can opt in.
_MEDIA_EXTS: tuple[str, ...] = (
    ".mp4",
    ".m4v",
    ".mov",
    ".avi",
    ".mkv",
    ".webm",
    ".flv",
    ".wmv",
    ".m3u8",
    ".ts",
    ".mp3",
    ".wav",
    ".flac",
    ".aac",
    ".ogg",
    ".oga",
    ".MP4",
    ".M4V",
    ".MOV",
    ".AVI",
    ".MKV",
    ".WEBM",
    ".FLV",
    ".WMV",
    ".M3U8",
    ".TS",
    ".MP3",
    ".WAV",
    ".FLAC",
    ".AAC",
    ".OGG",
    ".OGA",
)


def default_accept_exts() -> frozenset[str]:
    """The default accept set (``default_accept_exts``; src/config.rs:104)."""
    return frozenset(_DEFAULT_ACCEPT_EXTS)


def media_exts() -> tuple[str, ...]:
    """Media extensions added by ``--keep-media`` (``media_exts``; src/config.rs:179)."""
    return _MEDIA_EXTS


def duration_ms(value: timedelta) -> int:
    """Milliseconds in ``value``, truncating — ``Duration::as_millis``."""
    return value // timedelta(milliseconds=1)


def default_out_dir() -> Path:
    """A non-fallible convenience output root for programmatic construction.

    Mirrors ``default_out_dir`` (src/config.rs:287): ``GRAB_HOME/.grab`` when
    ``GRAB_HOME`` is set and non-empty, else ``$HOME/.grab``, else nothing.
    Note that pathlib cannot represent the empty path Rust returns in that
    last case, so an unresolvable root yields ``Path()`` (``.``);
    command-line parsing always goes through :func:`resolve_output_root`,
    which reports a useful error instead.
    """
    home_dir = os.environ.get("GRAB_HOME")
    if home_dir:
        return Path(home_dir) / ".grab"
    home = os.environ.get("HOME")
    if home:
        return Path(home) / ".grab"
    return Path()


def resolve_output_root(
    explicit: str | Path | None,
    grab_home: str | Path | None,
    home: str | Path | None,
) -> Path:
    """Resolve the common parent directory for every mirror in an invocation.

    This intentionally accepts environment values from the caller so parser
    tests do not mutate process-global state. ``GRAB_HOME`` is an explicit
    operator setting: an empty value is an error rather than a surprising
    fallback. The ``.grab`` suffix is always appended, so ``GRAB_HOME`` behaves
    like an alternate ``HOME``. We also deliberately do not expand ``~`` in it.
    (``resolve_output_root``; src/config.rs:251.)
    """
    if explicit is not None:
        if _is_empty(explicit):
            raise ConfigError("--out directory must not be empty")
        return Path(explicit)
    if grab_home is not None:
        if _is_empty(grab_home):
            raise ConfigError("GRAB_HOME is set but empty; set it to a directory or unset it")
        return Path(grab_home) / ".grab"
    if home is None:
        raise ConfigError("no output root: use --out, set GRAB_HOME, or set HOME")
    if _is_empty(home):
        raise ConfigError("HOME is set but empty; use --out or set GRAB_HOME")
    return Path(home) / ".grab"


def resolve_browser_cache_root(home: str | Path | None, current_dir: str | Path) -> Path:
    """Resolve the persistent Chromium cache independently from mirror output.

    Changing ``--out`` or ``GRAB_HOME`` must not unexpectedly select a new browser
    profile. This preserves the pre-batch location under the user's cache.
    (``resolve_browser_cache_root``; src/config.rs:280.)
    """
    return (Path(home) if home is not None else Path(current_dir)) / ".cache" / "grab"


def _is_empty(value: str | Path) -> bool:
    """Whether an explicitly supplied path value is empty.

    Rust's ``PathBuf`` distinguishes ``""`` (empty) from ``"."``; pathlib folds
    both onto ``Path(".")``, so only the string form can express emptiness.
    """
    return isinstance(value, str) and value == ""


@dataclass
class Config:
    """Config is the full set of knobs for a clone run (src/config.rs:19)."""

    out_dir: Path = field(default_factory=default_out_dir)
    reserved: str = DEFAULT_RESERVED
    cookies: Path | None = None

    workers: int = DEFAULT_WORKERS
    asset_workers: int = DEFAULT_ASSET_WORKERS
    browser_pages: int = DEFAULT_BROWSER_PAGES
    max_pages: int = 0
    # Whole-invocation cooperative deadline. Zero preserves the normal
    # unlimited crawl behavior; a nonzero value is an operational/debugging
    # budget shared by every site in the batch.
    max_runtime: timedelta = timedelta(0)
    max_depth: int = 0
    traversal: Traversal = Traversal.BFS
    max_asset_bytes: int = 512 << 20
    min_asset_bytes: int = 0

    asset_same_domain: bool = False
    accept_asset_exts: frozenset[str] = field(default_factory=default_accept_exts)

    timeout: timedelta = timedelta(seconds=30)
    settle: timedelta = timedelta(milliseconds=1500)
    render_timeout: timedelta = timedelta(seconds=120)
    scroll: bool = True
    offline_reveal: bool = True

    user_agent: str = DEFAULT_USER_AGENT
    # Browser locale used for CDP emulation and Accept-Language.
    browser_locale: str = "en-US"
    # Browser timezone identifier used for CDP emulation.
    browser_timezone: str = "America/Los_Angeles"
    subdomains: Subdomains = field(default_factory=SubdomainsAll)
    scope_prefix: str = ""
    exclude_paths: list[str] = field(default_factory=list)

    respect_robots: bool = False
    follow_sitemap: bool = True
    headless: bool = True
    keep_noscript: bool = False

    resume: bool = True
    update: bool = False
    full_update: bool = False
    refresh: bool = False
    force: bool = False
    persist: bool = True

    strip_www: bool = True
    sort_query: bool = True

    crawl_up: bool = True
    crawl_down: bool = True
    crawl_same: bool = True

    ban_threshold: int = 8
    max_attempts: int = 0

    single: bool = False

    retry_failed: bool = False

    http_only: bool = False
    no_cdp_assets: bool = False
    ignored_target_url_prefixes: list[str] = field(default_factory=lambda: ["/accounts"])

    log_level: str | None = None

    def host_dir(self, host: str) -> Path:
        """The mirror root for a seed host: ``<out_dir>/<host>`` (src/config.rs:302)."""
        return self.out_dir / host

    def scope(self) -> ScopeConfig:
        """Build the urlx scope config from the run config (src/config.rs:306)."""
        return ScopeConfig(
            subdomains=self.subdomains,
            scope_prefix=self.scope_prefix,
            exclude_paths=tuple(self.exclude_paths),
        )

    def config_snapshot(self) -> str:
        """Stable, inspectable configuration recorded for a crawl run.

        It names every output-affecting option while deliberately reducing
        cookie input to a boolean; cookie paths and contents, credentials, and
        tokens never enter the evidence database.
        (``Config::crawl_run_provenance``; src/config.rs:319.)
        """
        snapshot = [
            ("schema", "grab-config-v1"),
            ("cookies_configured", _bool_str(self.cookies is not None)),
            ("reserved", self.reserved),
            ("workers", str(self.workers)),
            ("asset_workers", str(self.asset_workers)),
            ("browser_pages", str(self.browser_pages)),
            ("max_pages", str(self.max_pages)),
            ("max_runtime_ms", str(duration_ms(self.max_runtime))),
            ("max_depth", str(self.max_depth)),
            ("traversal", str(self.traversal)),
            ("max_asset_bytes", str(self.max_asset_bytes)),
            ("min_asset_bytes", str(self.min_asset_bytes)),
            ("asset_same_domain", _bool_str(self.asset_same_domain)),
            ("accept_asset_exts", ",".join(sorted(self.accept_asset_exts))),
            ("timeout_ms", str(duration_ms(self.timeout))),
            ("settle_ms", str(duration_ms(self.settle))),
            ("render_timeout_ms", str(duration_ms(self.render_timeout))),
            ("scroll", _bool_str(self.scroll)),
            ("offline_reveal", _bool_str(self.offline_reveal)),
            ("user_agent", self.user_agent),
            ("browser_locale", self.browser_locale),
            ("browser_timezone", self.browser_timezone),
            ("subdomains", _subdomains_snapshot(self.subdomains)),
            ("scope_prefix", self.scope_prefix),
            ("exclude_paths", ",".join(sorted(self.exclude_paths))),
            ("respect_robots", _bool_str(self.respect_robots)),
            ("follow_sitemap", _bool_str(self.follow_sitemap)),
            ("headless", _bool_str(self.headless)),
            ("keep_noscript", _bool_str(self.keep_noscript)),
            ("resume", _bool_str(self.resume)),
            ("update", _bool_str(self.update)),
            ("full_update", _bool_str(self.full_update)),
            ("refresh", _bool_str(self.refresh)),
            ("force", _bool_str(self.force)),
            ("persist", _bool_str(self.persist)),
            ("strip_www", _bool_str(self.strip_www)),
            ("sort_query", _bool_str(self.sort_query)),
            ("crawl_up", _bool_str(self.crawl_up)),
            ("crawl_down", _bool_str(self.crawl_down)),
            ("crawl_same", _bool_str(self.crawl_same)),
            ("ban_threshold", str(self.ban_threshold)),
            ("max_attempts", str(self.max_attempts)),
            ("single", _bool_str(self.single)),
            ("retry_failed", _bool_str(self.retry_failed)),
            ("http_only", _bool_str(self.http_only)),
            ("no_cdp_assets", _bool_str(self.no_cdp_assets)),
            ("ignored_target_url_prefixes", ",".join(sorted(self.ignored_target_url_prefixes))),
        ]
        return "\n".join(f"{key}={_snapshot_value(value)}" for key, value in snapshot)

    def config_hash(self) -> str:
        """SHA-256 of :meth:`config_snapshot`, as recorded in crawl-run evidence."""
        return hashlib.sha256(self.config_snapshot().encode()).hexdigest()

    def capture_policy_hash(self) -> str:
        """Canonical identity for the grab-owned portion of a browser render.

        It intentionally excludes scheduler-only choices such as worker counts
        and output paths, while retaining every current option that changes
        browser capture or HTML rewrite behavior. (``Config::capture_policy_hash``;
        src/config.rs:397.)
        """
        snapshot = [
            ("schema", "grab-capture-policy-v1"),
            ("http_only", _bool_str(self.http_only)),
            ("user_agent", self.user_agent),
            ("browser_locale", self.browser_locale),
            ("browser_timezone", self.browser_timezone),
            ("headless", _bool_str(self.headless)),
            ("settle_ms", str(duration_ms(self.settle))),
            ("render_timeout_ms", str(duration_ms(self.render_timeout))),
            ("scroll", _bool_str(self.scroll)),
            ("offline_reveal", _bool_str(self.offline_reveal)),
            ("no_cdp_assets", _bool_str(self.no_cdp_assets)),
            ("keep_noscript", _bool_str(self.keep_noscript)),
            ("respect_robots", _bool_str(self.respect_robots)),
            ("strip_www", _bool_str(self.strip_www)),
            ("sort_query", _bool_str(self.sort_query)),
        ]
        text = "\n".join(f"{key}={_snapshot_value(value)}" for key, value in snapshot)
        return hashlib.sha256(text.encode()).hexdigest()


def _subdomains_snapshot(value: Subdomains) -> str:
    """Provenance form of a :data:`Subdomains` value (src/config.rs:441)."""
    match value:
        case SubdomainsNone():
            return "none"
        case SubdomainsAll():
            return "all"
        case SubdomainsSome(prefixes):
            return "some:" + ",".join(sorted(prefixes))


def _bool_str(value: bool) -> str:
    """Rust's ``bool::to_string`` — ``true``/``false``, never Python's ``True``/``False``."""
    return "true" if value else "false"


def _snapshot_value(value: str) -> str:
    """Escape newlines and backslashes so the snapshot stays one key per line."""
    return value.replace("\\", "\\\\").replace("\n", "\\n")


# Minimum HTML bytes for a successful page render. Pages with fewer bytes
# are treated as render failures and retried (up to PAGE_RENDER_RETRIES).
MIN_PAGE_BYTES: int = 512

# Max render attempts per page (1 initial + 3 retries). Each retry is
# preceded by exponential backoff.
PAGE_RENDER_RETRIES: int = 3

# Max requeues after browser infrastructure failures (CDP websocket drops,
# disconnects, command timeouts) before the page is marked permanently
# failed. Requeue backoff grows from 1s to 30s across these attempts.
BROWSER_INFRA_REQUEUES: int = 20

# Max whole-page retry cycles after an explicit server rate limit. Each
# cycle already performs `PAGE_RENDER_RETRIES + 1` origin-gated renders.
# Once exhausted the page is left failed for a later `--resume`, rather
# than allowing one origin to keep a completed crawl alive indefinitely.
RATE_LIMIT_REQUEUES: int = 3

# WAL checkpoint save interval for resume state. Progress is written to
# state.db at this cadence so an interrupted crawl can resume without
# re-fetching already-visited pages.
CHECKPOINT_INTERVAL: timedelta = timedelta(seconds=30)
CHROMIUM_STATS_INTERVAL: timedelta = timedelta(seconds=5)

# Max async requeues for a transient asset download error before the asset
# is marked permanently failed. Each requeue is spaced by exponential
# backoff (see `backoff` in download.rs).
MAX_ASSET_RETRIES: int = 2

# Sleep duration when a worker's MPSC channel is empty. Prevents busy-wait
# spinning while allowing the shutdown goroutine to acquire the mutex.
WORKER_POLL_INTERVAL: timedelta = timedelta(milliseconds=100)

# Poll interval for the shutdown gate watcher that waits for crawl start
# before checking work completion.
SHUTDOWN_GATE_POLL: timedelta = timedelta(milliseconds=50)

# Max idle keep-alive connections per host in hyper's connection pool.
POOL_MAX_IDLE_PER_HOST: int = 2

# Initial per-host backoff after the first 429/503/TCP-Connect response.
# Doubles with each consecutive setback up to RATE_LIMIT_MAX_BACKOFF.
RATE_LIMIT_INITIAL_BACKOFF: timedelta = timedelta(seconds=10)

# Maximum per-host setback duration regardless of consecutive error count.
RATE_LIMIT_MAX_BACKOFF: timedelta = timedelta(seconds=120)

# Exponential-backoff cap for asset retry requeues. Attempt 1 = 1s,
# attempt 2 = 2s, etc., capped here. Up to 50% jitter is applied.
ASSET_BACKOFF_CAP: timedelta = timedelta(seconds=300)

# Multiplier applied to ban_threshold when running with --retry-failed.
# Retry runs should tolerate more consecutive setbacks before permanently
# banning a host, since the crawl is already complete and only assets
# remain.
RETRY_BAN_MULTIPLIER: int = 3

# Backoff exponent cap — 2^n up to this n, i.e. 2^8 = 256s.
BACKOFF_EXPONENT_CAP: int = 8

# Browser-requeue backoff cap. After a browser crash/restart, pages are
# requeued with exponential delay from 1s up to this cap.
BROWSER_REQUEUE_BACKOFF_CAP: timedelta = timedelta(seconds=30)

# Browser-requeue exponent cap — 2^n up to this n, i.e. 2^5 = 32s
# (clamped by BROWSER_REQUEUE_BACKOFF_CAP to 30s).
BROWSER_REQUEUE_EXPONENT_CAP: int = 5
