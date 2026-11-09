"""Command-line entry point for ``grab [OPTIONS] <WEBSITE>...``.

Parsing is hand rolled rather than delegated to ``argparse`` because grab has
two behaviours argparse cannot express without fighting it:

* positional website values are retained until option parsing finishes, so
  URL-affecting flags (``--http-only``, ``--no-strip-www``, ``--no-sort-query``)
  apply uniformly no matter where they appear relative to a website;
* values are consumed from the following argument even when they look like
  options (``--timeout -1``), matching the ``lexopt`` tokenizer grab uses.

``_ArgParser`` is a direct port of that tokenizer's rules: ``--opt=value``,
``-o value``, ``-ovalue``, ``-o=value``, clustered short flags (``-fq``), and
``--`` ending option parsing.

Subcommands (``diff``, ``status``, ``check``, ``explain``, ``verify``) and the
crawl coordinator are imported lazily inside their dispatch branch, so
``grab --help`` does not import their runtime dependencies.
"""

from __future__ import annotations

import math
import os
import re
import sys
from collections.abc import Sequence
from dataclasses import dataclass, field
from datetime import timedelta
from pathlib import Path

from grab import whitespace
from grab.config import (
    ASSET_WORKERS_PER_JOB,
    Config,
    ConfigError,
    SubdomainsAll,
    SubdomainsSome,
    Traversal,
    media_exts,
    resolve_output_root,
)
from grab.urlx import Url, UrlxError, parse_seed

__all__ = [
    "HELP",
    "BrowserFlags",
    "Check",
    "Diff",
    "Explain",
    "Help",
    "ParseEnvironment",
    "ParseResult",
    "Run",
    "Status",
    "UsageError",
    "Verify",
    "main",
    "parse_config",
    "parse_config_from",
    "parse_config_from_with_env",
]

# Usage and help text, byte-for-byte the string printed by src/main.rs:36.
HELP = r"""Usage: grab [OPTIONS] <WEBSITE>...
       grab diff [--check] <root1> <root2>
       grab check [--all-references] [--include-remote-links] [-v|--verbose] <rootdir>
       grab status <rootdir> [--cpu]
       grab explain <rootdir> <url-or-key>
       grab verify <rootdir> [--page <url-or-local-path>]

Clone a website into a self-contained offline folder.

Options:
  -o, --out DIR              Output parent directory (default: $GRAB_HOME/.grab, else $HOME/.grab)
  -j, --jobs N               Per-website page workers/browser tabs; 4N asset workers (default: 4)
  -p, --max-pages N          Per-website page limit (0 means unlimited)
      --max-runtime SECS     Whole-invocation runtime budget (0 means unlimited)
  -d, --max-depth N          Per-website maximum crawl depth (0 means unlimited)
  -f, --force                Remove existing output folder before cloning
  -q, --quiet                Suppress per-file progress output
      --log-level LEVEL        Log filter: trace, debug, info, warn, error (default: info)
      --cookies FILE          Browser cookies, as JSON or Netscape cookie export
  -h, --help                 Show this help

Advanced:
      --workers N            Per-website page worker count (alias: --page-workers; default: 4)
      --asset-workers N      Per-website asset worker count (default: 8)
      --browser-pages N      Per-website browser tab count (default: 2)
      --traversal bfs|dfs    Page traversal order (default: bfs)
      --max-asset-mb N       Maximum asset size in MB (default: 512)
      --min-asset-bytes N   Skip fallback assets smaller than N bytes (default: 0, off)
      --keep-media           Do not skip bulky media/archive extensions
      --skip-ext EXT         Skip an additional asset extension
      --all-asset-hosts      Download assets from any host (default: on)
      --timeout SECS         HTTP timeout (default: 30)
      --settle SECS          Browser settle delay after load (default: 1.5)
      --render-timeout SECS  Browser render timeout (default: 120)
      --no-scroll            Skip auto-scrolling pages before capture
      --no-offline-reveal    Keep captured reveal/component states unchanged
      --http-only             Disable HTTPS; use plain HTTP for all requests
      --no-cdp-assets        Do not transfer browser-captured asset bodies; use HTTP fallback
      --user-agent UA        User-Agent for HTTP fetches
      --locale LOCALE        Browser locale (default: en-US)
      --timezone ID          Browser timezone ID (default: America/Los_Angeles)
      --subdomains[=LIST]    Include subdomains in crawl scope (default: all);
                              use --subdomains=x,y to limit to specific prefixes
      --scope-prefix PATH    Limit crawl to a path prefix
      --exclude PATH         Exclude a path prefix
      --robots               Respect robots.txt
      --no-sitemap           Do not seed URLs from sitemaps
      --headful
      --interactive           Open each seed in headed Chromium for manual login before crawling
      --keep-noscript        Preserve <noscript> content
      --no-resume            Start without loading resume state
      --update               Re-render previously captured HTML pages
      --full-update          Also refresh existing assets (requires --update)
      --retry-failed         Requeue all failed assets for download
      --refresh              Re-fetch even when output exists
      --single               Download only the seed page and its assets (no recursion)

Check options:
      --all-references       Include non-visual metadata and navigation references
      --include-remote-links  Count remote resource dependencies and navigation links

Browser options:
      --binary PATH          Chromium binary path
      --profile-root PATH    Managed Chromium profile root
      --control-url URL      Attach to an existing DevTools endpoint
      --events PATH          Write newline-delimited JSON crawl events
      --control PATH         Read resume/cancel commands from a FIFO or file
      --no-stealth           Disable Chromium stealth preload
      --debug-trace DIR      Write Chromium readiness/network traces and artifacts
      --extension PATH       Load an unpacked Chrome extension (repeatable)
      --no-ublock            Disable uBlock Origin (loaded by default)
      --preserve-native-extensions
                             Keep extensions supplied by the browser (for example Helium's uBlock)
"""

# Largest value of Rust's ``usize``/``u64``. grab parses option values into
# machine-sized integers and checks the one multiplication it performs, so both
# the accepted range and the overflow error are part of the CLI contract.
_USIZE_MAX = 2**64 - 1
_U32_MAX = 2**32 - 1

_LOG_LEVELS = frozenset({"trace", "debug", "info", "warn", "error"})

# Rust's `f64::from_str` grammar, which --timeout/--settle/--render-timeout and
# --max-runtime accept: an optional sign, then inf/infinity/nan or a decimal
# literal, with no surrounding whitespace (Python's `float()` is laxer).
# `[0-9]` rather than `\d`: the latter accepts any Unicode decimal digit, and
# `--timeout ٣` both parses here and is rejected by `f64::from_str`.
_FLOAT_RE = re.compile(
    r"[+-]?(?:inf(?:inity)?|nan|(?:[0-9]+|[0-9]+\.[0-9]*|\.[0-9]+)(?:[eE][+-]?[0-9]+)?)",
    re.IGNORECASE,
)


class UsageError(Exception):
    """A command-line parse or validation failure; the message is user-facing."""


@dataclass
class BrowserFlags:
    """Chromium browser flags parsed from the command line (src/main.rs:136)."""

    binary: Path | None = None
    profile_root: Path | None = None
    control_url: str | None = None
    interactive: bool = False
    events: Path | None = None
    control: Path | None = None
    stealth: bool = True
    debug_trace_dir: Path | None = None
    extensions: list[Path] = field(default_factory=list)
    ublock: bool = True
    preserve_native_extensions: bool = False


@dataclass(frozen=True, slots=True)
class ParseEnvironment:
    """Environment values the parser consults, injected for testability (src/main.rs:204)."""

    grab_home: str | None = None
    home: str | None = None

    @classmethod
    def current(cls) -> ParseEnvironment:
        """Read ``GRAB_HOME``/``HOME`` from the process environment."""
        return cls(grab_home=os.environ.get("GRAB_HOME"), home=os.environ.get("HOME"))


@dataclass(frozen=True, slots=True)
class Run:
    """A crawl invocation: one or more seeds plus the full run configuration."""

    seeds: list[Url]
    cfg: Config
    browser: BrowserFlags
    quiet: bool


@dataclass(frozen=True, slots=True)
class Diff:
    """``grab diff [--check] <root1> <root2>``."""

    root1: Path
    root2: Path
    check: bool


@dataclass(frozen=True, slots=True)
class Check:
    """``grab check [--all-references] [--include-remote-links] [-v|--verbose] <rootdir>``."""

    root: Path
    verbose: bool
    include_remote_links: bool
    visual_only: bool = True


@dataclass(frozen=True, slots=True)
class Status:
    """``grab status <rootdir> [--cpu]``."""

    root: Path
    cpu: bool


@dataclass(frozen=True, slots=True)
class Explain:
    """``grab explain <rootdir> <url-or-key>``."""

    root: Path
    target: str


@dataclass(frozen=True, slots=True)
class Verify:
    """``grab verify <rootdir> [--page <url-or-local-path>]``."""

    root: Path
    page: str | None


@dataclass(frozen=True, slots=True)
class Help:
    """``grab --help``."""


type ParseResult = Run | Diff | Check | Status | Explain | Verify | Help


@dataclass(frozen=True, slots=True)
class _Short:
    """A short option, e.g. ``-q``."""

    name: str


@dataclass(frozen=True, slots=True)
class _Long:
    """A long option, e.g. ``--out`` (without the dashes)."""

    name: str


@dataclass(frozen=True, slots=True)
class _Value:
    """A positional argument."""

    value: str


type _Arg = _Short | _Long | _Value


def _format_arg(arg: _Arg) -> str:
    """Render an argument the way grab names it in errors (src/main.rs:171)."""
    match arg:
        case _Short(name):
            return f"-{name}"
        case _Long(name):
            return f"--{name}"
        case _Value(value):
            return value


def _debug_str(value: str) -> str:
    """Render a string the way Rust's ``{:?}`` does in lexopt's error text.

    Rust quotes with ``"`` and escapes ``\\``, ``"``, ``\\n``, ``\\r``, ``\\t``
    and every non-printable character as ``\\u{...}``; single quotes and
    printable non-ASCII characters pass through. ``str.isprintable`` is a close
    stand-in for Rust's ``char::is_printable`` — they differ only for exotic
    format and grapheme-extension codepoints.
    """
    out: list[str] = ['"']
    for char in value:
        match char:
            case '"':
                out.append('\\"')
            case "\\":
                out.append("\\\\")
            case "\n":
                out.append("\\n")
            case "\r":
                out.append("\\r")
            case "\t":
                out.append("\\t")
            case _ if char.isprintable():
                out.append(char)
            case _:
                out.append(f"\\u{{{ord(char):x}}}")
    out.append('"')
    return "".join(out)


class _ArgParser:
    """The ``lexopt`` argument stream (src/main.rs:236).

    ``next()`` yields tokens; the caller decides — by calling :meth:`value` or
    :meth:`optional_value` — whether the option it just saw consumes the value
    that follows.
    """

    def __init__(self, args: Sequence[str]) -> None:
        self._args = list(args)
        self._index = 0
        # A value attached with ``=`` that its option did not consume. lexopt
        # reports it on the *next* ``next()`` call, so the error names the
        # option it was attached to.
        self._pending: str | None = None
        # Remaining characters of a ``-abc`` cluster and our offset into them.
        self._shorts: tuple[str, int] | None = None
        self._last_option: str | None = None
        self._finished_opts = False

    def next(self) -> _Arg | None:
        """Return the next token, or ``None`` when the arguments are exhausted."""
        if self._pending is not None:
            value, self._pending = self._pending, None
            raise UsageError(
                f"unexpected argument for option '{self._last_option}': {_debug_str(value)}"
            )
        if self._shorts is not None:
            text, pos = self._shorts
            if pos < len(text):
                char = text[pos]
                if char == "=" and pos > 1:
                    # ``-f=x``: the flag took no value, so the rest is unexpected.
                    self._shorts = None
                    raise UsageError(
                        f"unexpected argument for option '{self._last_option}': "
                        f"{_debug_str(text[pos + 1 :])}"
                    )
                self._shorts = (text, pos + 1)
                self._last_option = f"-{char}"
                return _Short(char)
            self._shorts = None
        if self._finished_opts:
            if self._index >= len(self._args):
                return None
            self._index += 1
            return _Value(self._args[self._index - 1])
        if self._index >= len(self._args):
            return None
        arg = self._args[self._index]
        self._index += 1
        if arg == "--":
            self._finished_opts = True
            return self.next()
        if arg.startswith("--"):
            name, separator, attached = arg.partition("=")
            if separator:
                self._pending = attached
                arg = name
            self._last_option = arg
            return _Long(arg[2:])
        if len(arg) > 1 and arg.startswith("-"):
            self._shorts = (arg, 1)
            return self.next()
        return _Value(arg)

    def value(self) -> str:
        """Consume this option's value, even if it looks like another option."""
        attached = self.optional_value()
        if attached is not None:
            return attached
        if self._index < len(self._args):
            self._index += 1
            return self._args[self._index - 1]
        if self._last_option is None:
            raise UsageError("missing argument")
        raise UsageError(f"missing argument for option '{self._last_option}'")

    def optional_value(self) -> str | None:
        """Consume a value only if one is attached with ``=`` (or ``--subdomains``)."""
        if self._pending is not None:
            value, self._pending = self._pending, None
            return value
        if self._shorts is not None:
            text, pos = self._shorts
            self._shorts = None
            if pos >= len(text):
                return None
            if text[pos] == "=":
                pos += 1
            return text[pos:]
        return None


def parse_config() -> ParseResult:
    """Parse ``sys.argv[1:]`` (src/main.rs:192)."""
    return parse_config_from(sys.argv[1:])


def parse_config_from(args: Sequence[str]) -> ParseResult:
    """Parse ``args`` against the process environment (src/main.rs:196)."""
    return parse_config_from_with_env(args, ParseEnvironment.current())


def parse_config_from_with_env(args: Sequence[str], env: ParseEnvironment) -> ParseResult:
    """Parse ``args``, resolving the output root from ``env`` (src/main.rs:219)."""
    cfg = Config()
    quiet = False
    out_override: str | None = None
    browser_pages_set = False
    asset_workers_set = False
    flags = BrowserFlags()
    # Keep website arguments raw until every option has been parsed. URL
    # canonicalization is affected by --http-only, --no-strip-www, and
    # --no-sort-query, all of which may legally occur after a website.
    website_args: list[str] = []

    parser = _ArgParser(args)
    while (arg := parser.next()) is not None:
        match arg:
            case _Short("o") | _Long("out"):
                out_override = parser.value()
            case _Short("h") | _Long("help"):
                return Help()
            case _Short("j") | _Long("jobs"):
                jobs = _parse_nonzero_usize(parser, "--jobs")
                cfg.workers = jobs
                if not browser_pages_set:
                    cfg.browser_pages = jobs
                if not asset_workers_set:
                    asset_workers = jobs * ASSET_WORKERS_PER_JOB
                    if asset_workers > _USIZE_MAX:
                        raise UsageError(
                            f"--jobs {jobs} makes per-website asset worker count overflow"
                        )
                    cfg.asset_workers = asset_workers
            case _Short("p") | _Long("max-pages"):
                cfg.max_pages = _parse_int(parser.value(), "--max-pages", _USIZE_MAX)
            case _Long("max-runtime"):
                cfg.max_runtime = _parse_seconds(parser, "--max-runtime")
            case _Short("d") | _Long("max-depth"):
                cfg.max_depth = _parse_int(parser.value(), "--max-depth", _USIZE_MAX)
            case _Short("f") | _Long("force"):
                cfg.force = True
            case _Short("q") | _Long("quiet"):
                quiet = True
            case _Long("log-level"):
                level = parser.value()
                if level not in _LOG_LEVELS:
                    raise UsageError(
                        "--log-level must be trace, debug, info, warn, or error, "
                        f"got {level}"
                    )
                cfg.log_level = level
            case _Long("cookies"):
                cfg.cookies = Path(parser.value())
            case _Long("workers"):
                cfg.workers = _parse_nonzero_usize(parser, "--workers")
            case _Long("page-workers"):
                cfg.workers = _parse_nonzero_usize(parser, "--page-workers")
            case _Long("asset-workers"):
                cfg.asset_workers = _parse_nonzero_usize(parser, "--asset-workers")
                asset_workers_set = True
            case _Long("browser-pages"):
                cfg.browser_pages = _parse_nonzero_usize(parser, "--browser-pages")
                browser_pages_set = True
            case _Long("traversal"):
                traversal = parser.value()
                if traversal not in ("bfs", "dfs"):
                    raise UsageError(f"--traversal must be bfs or dfs, got {traversal}")
                cfg.traversal = Traversal(traversal)
            case _Long("max-asset-mb"):
                megabytes = _parse_int(parser.value(), "--max-asset-mb", _USIZE_MAX)
                cfg.max_asset_bytes = megabytes * 1024 * 1024
            case _Long("min-asset-bytes"):
                cfg.min_asset_bytes = _parse_int(parser.value(), "--min-asset-bytes", _USIZE_MAX)
            case _Long("keep-media"):
                cfg.accept_asset_exts = cfg.accept_asset_exts | set(media_exts())
            case _Long("skip-ext"):
                raw = parser.value()
                cfg.accept_asset_exts = cfg.accept_asset_exts - {raw, raw.upper()}
            case _Long("all-asset-hosts"):
                cfg.asset_same_domain = False
            case _Long("timeout"):
                cfg.timeout = _parse_seconds(parser, "--timeout")
            case _Long("settle"):
                cfg.settle = _parse_seconds(parser, "--settle")
            case _Long("render-timeout"):
                cfg.render_timeout = _parse_seconds(parser, "--render-timeout")
            case _Long("no-scroll"):
                cfg.scroll = False
            case _Long("no-offline-reveal"):
                cfg.offline_reveal = False
            case _Long("user-agent"):
                cfg.user_agent = parser.value()
            case _Long("locale"):
                cfg.browser_locale = parser.value()
            case _Long("timezone"):
                cfg.browser_timezone = parser.value()
            case _Long("subdomains"):
                # optional_value() only returns a value when written as
                # --subdomains=foo,bar (concatenated with =). Bare
                # --subdomains means all subdomains.
                attached = parser.optional_value()
                if attached is None:
                    cfg.subdomains = SubdomainsAll()
                else:
                    prefixes = tuple(
                        trimmed
                        for part in attached.split(",")
                        if (trimmed := whitespace.trim(part)) != ""
                    )
                    cfg.subdomains = SubdomainsSome(prefixes) if prefixes else SubdomainsAll()
            case _Long("scope-prefix"):
                cfg.scope_prefix = parser.value()
            case _Long("exclude"):
                cfg.exclude_paths.append(parser.value())
            case _Long("robots"):
                cfg.respect_robots = True
            case _Long("no-sitemap"):
                cfg.follow_sitemap = False
            case _Long("headful"):
                cfg.headless = False
            case _Long("interactive"):
                flags.interactive = True
            case _Long("keep-noscript"):
                cfg.keep_noscript = True
            case _Long("no-resume"):
                cfg.resume = False
            case _Long("update"):
                cfg.update = True
            case _Long("full-update"):
                cfg.full_update = True
            case _Long("retry-failed"):
                cfg.retry_failed = True
            case _Long("refresh"):
                cfg.refresh = True
            case _Long("single"):
                cfg.single = True
            case _Long("http-only"):
                cfg.http_only = True
            case _Long("no-cdp-assets"):
                cfg.no_cdp_assets = True
            case _Long("no-strip-www"):
                cfg.strip_www = False
            case _Long("no-sort-query"):
                cfg.sort_query = False
            case _Long("no-crawl-up"):
                cfg.crawl_up = False
            case _Long("no-crawl-down"):
                cfg.crawl_down = False
            case _Long("no-crawl-same"):
                cfg.crawl_same = False
            case _Long("ban-threshold"):
                cfg.ban_threshold = _parse_int(parser.value(), "--ban-threshold", _U32_MAX)
            case _Long("max-attempts"):
                cfg.max_attempts = _parse_int(parser.value(), "--max-attempts", _U32_MAX)
            case _Long("binary"):
                flags.binary = Path(parser.value())
            case _Long("profile-root"):
                flags.profile_root = Path(parser.value())
            case _Long("control-url"):
                flags.control_url = parser.value()
            case _Long("events"):
                flags.events = Path(parser.value())
            case _Long("control"):
                flags.control = Path(parser.value())
            case _Long("no-stealth"):
                flags.stealth = False
            case _Long("debug-trace"):
                flags.debug_trace_dir = Path(parser.value())
            case _Long("extension"):
                flags.extensions.append(Path(parser.value()))
            case _Long("no-ublock"):
                flags.ublock = False
            case _Long("preserve-native-extensions"):
                flags.preserve_native_extensions = True
            case _Value(value) if not website_args:
                # Diagnostic commands are positional subcommands; anything
                # else is the seed URL. Options may appear before or after it.
                subcommand = _parse_subcommand(value, parser)
                if subcommand is not None:
                    return subcommand
                website_args.append(value)
            case _Value(value):
                website_args.append(value)
            case _:
                raise UsageError(f"unexpected argument '{_format_arg(arg)}'")

    if not website_args:
        raise UsageError("at least one WEBSITE is required (try 'grab --help')")
    cfg.out_dir = resolve_output_root(out_override, env.grab_home, env.home)
    if flags.interactive:
        cfg.headless = False
    if cfg.full_update and not cfg.update:
        raise UsageError("--full-update requires --update")
    if cfg.update and not cfg.resume:
        raise UsageError("--update requires resume state; remove --no-resume")
    if cfg.update and cfg.refresh:
        raise UsageError("--update cannot be combined with --refresh")
    if cfg.update and cfg.force:
        raise UsageError("--update cannot be combined with --force")
    seeds = [_parse_seed(website, cfg) for website in website_args]
    return Run(seeds=seeds, cfg=cfg, browser=flags, quiet=quiet)


def _parse_subcommand(command: str, parser: _ArgParser) -> ParseResult | None:
    """Parse a diagnostic subcommand, or ``None`` when ``command`` is a website.

    The subcommand owns the rest of the argument stream, exactly as in
    src/main.rs:479-602; anything it does not recognise is an error there.
    """
    match command:
        case "diff":
            roots: list[Path] = []
            check = False
            while (arg := parser.next()) is not None:
                match arg:
                    case _Long("check"):
                        check = True
                    case _Value(value) if len(roots) < 2:
                        roots.append(Path(value))
                    case _Value():
                        raise UsageError("diff: expected exactly two root paths")
                    case _:
                        raise UsageError(f"unexpected diff argument '{_format_arg(arg)}'")
            if not roots:
                raise UsageError("diff: expected <root1> path")
            if len(roots) < 2:
                raise UsageError("diff: expected <root2> path")
            return Diff(root1=roots[0], root2=roots[1], check=check)
        case "status":
            root: Path | None = None
            cpu = False
            while (arg := parser.next()) is not None:
                match arg:
                    case _Long("cpu"):
                        cpu = True
                    case _Value(value) if root is None:
                        root = Path(value)
                    case _:
                        raise UsageError(f"unexpected status argument '{_format_arg(arg)}'")
            if root is None:
                raise UsageError("status: expected <rootdir> path")
            return Status(root=root, cpu=cpu)
        case "check":
            root = None
            verbose = False
            include_remote_links = False
            visual_only = True
            while (arg := parser.next()) is not None:
                match arg:
                    case _Short("v") | _Long("verbose"):
                        verbose = True
                    case _Long("include-remote-links"):
                        include_remote_links = True
                    case _Long("all-references"):
                        visual_only = False
                    case _Value(value) if root is None:
                        root = Path(value)
                    case _:
                        raise UsageError(f"unexpected check argument '{_format_arg(arg)}'")
            if root is None:
                raise UsageError("check: expected <rootdir> path")
            return Check(
                root=root,
                verbose=verbose,
                include_remote_links=include_remote_links,
                visual_only=visual_only,
            )
        case "explain":
            values: list[str] = []
            while (arg := parser.next()) is not None:
                match arg:
                    case _Value(value) if len(values) < 2:
                        values.append(value)
                    case _Value():
                        raise UsageError("explain: expected <rootdir> <url-or-key>")
                    case _:
                        raise UsageError(f"unexpected explain argument '{_format_arg(arg)}'")
            if len(values) != 2:
                raise UsageError("explain: expected <rootdir> <url-or-key>")
            return Explain(root=Path(values[0]), target=values[1])
        case "verify":
            root = None
            page: str | None = None
            while (arg := parser.next()) is not None:
                match arg:
                    case _Long("page") if page is None:
                        page = parser.value()
                    case _Value(value) if root is None:
                        root = Path(value)
                    case _:
                        raise UsageError(f"unexpected verify argument '{_format_arg(arg)}'")
            if root is None:
                raise UsageError("verify: expected <rootdir> path")
            return Verify(root=root, page=page)
        case _:
            return None


def _parse_seed(website: str, cfg: Config) -> Url:
    """Canonicalize a website argument (``urlx::parse_seed``; src/urlx.rs:46)."""
    try:
        return parse_seed(
            website,
            sort_query=cfg.sort_query,
            strip_www=cfg.strip_www,
            http_only=cfg.http_only,
        )
    except UrlxError as error:  # mirrors `Result<_, String>` (src/main.rs:635)
        raise UsageError(f"invalid website '{website}': {error}") from error


def _parse_nonzero_usize(parser: _ArgParser, name: str) -> int:
    """Parse a ``usize`` option value that must be at least 1 (src/main.rs:158)."""
    count = _parse_int(parser.value(), name, _USIZE_MAX)
    if count == 0:
        raise UsageError(f"{name} must be at least 1")
    return count


def _parse_int(value: str, name: str, maximum: int) -> int:
    """Parse an unsigned integer option value, reporting Rust's parse errors.

    Rust's ``usize::from_str`` accepts one leading ``+`` and ASCII digits only,
    so ``"+"`` and ``"-1"`` are invalid digits (not empty/negative) and
    non-ASCII digits are rejected; Rust's own parse errors at src/main.rs:158.
    """
    if value == "":
        raise UsageError(f"{name}: cannot parse integer from empty string")
    digits = value.removeprefix("+")
    if not digits.isascii() or not digits.isdigit():
        raise UsageError(f"{name}: invalid digit found in string")
    parsed = int(digits)
    if parsed > maximum:
        raise UsageError(f"{name}: number too large to fit in target type")
    return parsed


def _parse_seconds(parser: _ArgParser, name: str) -> timedelta:
    """Parse a floating-point seconds option value (src/main.rs:179)."""
    value = parser.value()
    if value == "":
        raise UsageError(f"{name}: cannot parse float from empty string")
    if not _FLOAT_RE.fullmatch(value):
        raise UsageError(f"{name}: invalid float literal")
    seconds = float(value)
    if not math.isfinite(seconds) or seconds < 0.0:
        raise UsageError(f"{name} must be a finite non-negative number")
    try:
        return timedelta(seconds=seconds)
    except OverflowError as error:
        # Rust panics in `Duration::from_secs_f64` here; grab reports instead.
        raise UsageError(f"{name}: value is too large for a duration") from error


def main(argv: Sequence[str] | None = None) -> int:
    """Run the grab CLI. Returns the process exit code."""
    args = list(sys.argv[1:]) if argv is None else list(argv)
    try:
        result = parse_config_from_with_env(args, ParseEnvironment.current())
    except (UsageError, ConfigError) as error:
        print(f"grab: {error}", file=sys.stderr)
        print("Try 'grab --help' for usage.", file=sys.stderr)
        return 1
    return _dispatch(result)


def _dispatch(result: ParseResult) -> int:
    """Run a parsed invocation, mapping failures onto exit codes (src/main.rs:650)."""
    match result:
        case Help():
            print(HELP)
            return 0
        case Diff(root1=root1, root2=root2, check=check):
            from grab import diff

            try:
                report = diff.diff(root1, root2)
            except Exception as error:  # mirrors `Result<_, String>`
                return _report_subcommand_error("grab diff", error)
            diff.print_diff(report)
            return 1 if check and not report.is_empty() else 0
        case Status(root=root, cpu=cpu):
            from grab import status

            try:
                report = status.status(root, cpu)
            except Exception as error:
                return _report_subcommand_error("grab status", error)
            status.print_status(report)
            return 0
        case Check(
            root=root,
            verbose=verbose,
            include_remote_links=include_remote_links,
            visual_only=visual_only,
        ):
            from grab import check

            try:
                report = check.check_with_options(root, include_remote_links, visual_only)
            except Exception as error:
                return _report_subcommand_error("grab check", error)
            failed = report.has_findings()
            check.print_check(report, verbose)
            return 1 if failed else 0
        case Explain(root=root, target=target):
            from grab import explain

            try:
                report = explain.explain(root, target)
            except Exception as error:
                return _report_subcommand_error("grab explain", error)
            explain.print_explain(report)
            return 0
        case Verify(root=root, page=page):
            from grab.runtime import run

            return run(_verify(root, page))
        case Run(seeds=seeds, cfg=cfg, browser=flags, quiet=quiet):
            from grab.runtime import raise_open_file_limit, run

            raise_open_file_limit()
            return run(_run(seeds, cfg, flags, quiet))


async def _verify(root: Path, page: str | None) -> int:
    from grab import verify

    try:
        report = await verify.verify(root, page)
    except Exception as error:  # mirrors `Result<_, String>`
        return _report_subcommand_error("grab verify", error)
    failed = report.pages_failed
    verify.print_verification(report)
    return 1 if failed > 0 else 0


async def _run(seeds: list[Url], cfg: Config, flags: BrowserFlags, quiet: bool) -> int:
    from grab import coordinator

    try:
        plan = coordinator.BatchPlan.build(seeds, cfg)
    except Exception as error:  # mirrors `Result<_, String>`
        return _report_subcommand_error("grab", error)
    try:
        await coordinator.run(plan, flags, quiet)
    except Exception as error:
        return _report_subcommand_error("grab", error)
    return 0


def _report_subcommand_error(prefix: str, error: Exception) -> int:
    """Print a command failure to stderr and return the failure exit code."""
    print(f"{prefix}: {error}", file=sys.stderr)
    return 1


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
