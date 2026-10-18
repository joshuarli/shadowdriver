import {
  ASSET_WORKERS_PER_JOB,
  Config,
  ConfigError,
  Traversal,
  media_exts,
  resolve_output_root,
  SubdomainsAll,
  SubdomainsSome,
} from "./config.ts";
import { parse_seed, UrlxError } from "./urlx.ts";

/** User-facing usage text. */
export const HELP = String.raw`Usage: grab [OPTIONS] <WEBSITE>...
       grab diff [--check] <root1> <root2>
       grab check [--all-references] [--include-remote-links] [-v|--verbose] <rootdir>
       grab status <rootdir> [--cpu]
       grab explain <rootdir> <url-or-key>
       grab verify <rootdir> [--page LOCAL_PATH]

Clone a website into a self-contained offline folder.

Options:
  -o, --out DIR              Output parent directory (default: $GRAB_HOME/.grab, else $HOME/.grab)
  -j, --jobs N               Per-website page workers/browser tabs; 4N asset workers (default: 4)
  -p, --max-pages N          Per-website page limit (0 means unlimited)
  -d, --max-depth N          Per-website maximum crawl depth (0 means unlimited)
  -f, --force                Remove existing output folder before cloning
  -q, --quiet                Suppress routine progress output
      --max-runtime SECS     Stop the batch after this runtime budget
      --no-resume            Start with fresh crawl state
      --refresh              Re-fetch resources even when output exists
      --log-level LEVEL      trace, debug, info, warn, or error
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
      --exclude PATH         Exclude paths containing this substring
      --robots               Respect robots.txt
      --no-sitemap           Do not seed URLs from sitemaps
      --headful
      --keep-noscript        Preserve <noscript> content
      --update               Re-render previously captured HTML pages
      --full-update          Also refresh existing assets (requires --update)
      --retry-failed         Requeue all failed assets for download
      --single               Download only the seed page and its assets (no recursion)
      --debug-trace DIR      Write per-page browser diagnostics as JSON

Check options:
      --all-references       Include non-visual metadata and navigation references
      --include-remote-links  Count remote resource dependencies and navigation links

Browser options:
      --binary PATH          Chromium binary path
      --profile-root PATH    Managed Chromium profile root
      --control-url URL      Attach to an existing DevTools endpoint
      --no-stealth           Disable Chromium stealth preload
      --extension PATH       Load an unpacked Chrome extension (repeatable)
      --no-ublock            Disable uBlock Origin (loaded by default)
      --preserve-native-extensions
                             Keep extensions supplied by the browser (for example Helium's uBlock)

`;

const USIZE_MAX = (1n << 64n) - 1n;
const U32_MAX = (1n << 32n) - 1n;
const LOG_LEVELS = new Set(["trace", "debug", "info", "warn", "error"]);

export class UsageError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "UsageError";
  }
}

export interface BrowserFlags {
  binary: string | null;
  profile_root: string | null;
  control_url: string | null;
  stealth: boolean;
  debug_trace_dir: string | null;
  extensions: string[];
  ublock: boolean;
  preserve_native_extensions: boolean;
}

export function resolve_keep_browser_extensions(flags: BrowserFlags): boolean {
  if (!flags.ublock) return false;
  if (flags.preserve_native_extensions) return true;
  const binary = flags.binary?.toLowerCase();
  if (binary === undefined) return false;
  return binary.split(/[\\/]/).some((part) => part === "helium.app") || binary.split(/[\\/]/).at(-1) === "helium";
}

export interface ParseEnvironment {
  readonly grab_home?: string;
  readonly home?: string;
}

export interface Run {
  readonly kind: "run";
  readonly seeds: readonly ReturnType<typeof parse_seed>[];
  readonly cfg: Config;
  readonly browser: BrowserFlags;
  readonly quiet: boolean;
}

export interface Diff {
  readonly kind: "diff";
  readonly root1: string;
  readonly root2: string;
  readonly check: boolean;
}

export interface Check {
  readonly kind: "check";
  readonly root: string;
  readonly verbose: boolean;
  readonly include_remote_links: boolean;
  readonly visual_only: boolean;
}

export interface Status {
  readonly kind: "status";
  readonly root: string;
  readonly cpu: boolean;
}

export interface Explain {
  readonly kind: "explain";
  readonly root: string;
  readonly target: string;
}

export interface Verify {
  readonly kind: "verify";
  readonly root: string;
  readonly page: string | null;
}

export interface Help {
  readonly kind: "help";
}

export type ParseResult = Run | Diff | Check | Status | Explain | Verify | Help;

type Arg =
  | { readonly kind: "short"; readonly name: string }
  | { readonly kind: "long"; readonly name: string }
  | { readonly kind: "value"; readonly value: string };

function format_arg(arg: Arg): string {
  switch (arg.kind) {
    case "short": return `-${arg.name}`;
    case "long": return `--${arg.name}`;
    case "value": return arg.value;
  }
}

function debug_str(value: string): string {
  let result = '"';
  for (const char of value) {
    const point = char.codePointAt(0)!;
    switch (char) {
      case '"': result += '\\"'; break;
      case "\\": result += "\\\\"; break;
      case "\n": result += "\\n"; break;
      case "\r": result += "\\r"; break;
      case "\t": result += "\\t"; break;
      default:
        result += point < 0x20 || point === 0x7f
          ? `\\u{${point.toString(16)}}`
          : char;
    }
  }
  return `${result}"`;
}

/** Tokenizer matching lexopt's option/value rules, including short clusters. */
class ArgParser {
  #index = 0;
  #pending: string | null = null;
  #shorts: { text: string; pos: number } | null = null;
  #last_option: string | null = null;
  #finished_opts = false;

  constructor(private readonly args: readonly string[]) {}

  next(): Arg | null {
    if (this.#pending !== null) {
      const value = this.#pending;
      this.#pending = null;
      throw new UsageError(`unexpected argument for option '${this.#last_option}': ${debug_str(value)}`);
    }
    if (this.#shorts !== null) {
      const { text, pos } = this.#shorts;
      if (pos < text.length) {
        const char = text[pos]!;
        if (char === "=" && pos > 1) {
          this.#shorts = null;
          throw new UsageError(
            `unexpected argument for option '${this.#last_option}': ${debug_str(text.slice(pos + 1))}`,
          );
        }
        this.#shorts = { text, pos: pos + 1 };
        this.#last_option = `-${char}`;
        return { kind: "short", name: char };
      }
      this.#shorts = null;
    }
    if (this.#finished_opts) return this.#next_value();
    if (this.#index >= this.args.length) return null;
    const token = this.args[this.#index++]!;
    if (token === "--") {
      this.#finished_opts = true;
      return this.next();
    }
    if (token.startsWith("--")) {
      const separator = token.indexOf("=");
      const name = separator < 0 ? token : token.slice(0, separator);
      if (separator >= 0) this.#pending = token.slice(separator + 1);
      this.#last_option = name;
      return { kind: "long", name: name.slice(2) };
    }
    if (token.length > 1 && token.startsWith("-")) {
      this.#shorts = { text: token, pos: 1 };
      return this.next();
    }
    return { kind: "value", value: token };
  }

  value(): string {
    const attached = this.optional_value();
    if (attached !== null) return attached;
    if (this.#index < this.args.length) return this.args[this.#index++]!;
    if (this.#last_option === null) throw new UsageError("missing argument");
    throw new UsageError(`missing argument for option '${this.#last_option}'`);
  }

  optional_value(): string | null {
    if (this.#pending !== null) {
      const value = this.#pending;
      this.#pending = null;
      return value;
    }
    if (this.#shorts !== null) {
      const { text, pos } = this.#shorts;
      this.#shorts = null;
      if (pos >= text.length) return null;
      return text.slice(text[pos] === "=" ? pos + 1 : pos);
    }
    return null;
  }

  #next_value(): Arg | null {
    if (this.#index >= this.args.length) return null;
    return { kind: "value", value: this.args[this.#index++]! };
  }
}

/** Parse Deno's command-line arguments against the current environment. */
export function parse_config(): ParseResult {
  return parse_config_from(Deno.args);
}

export function parse_config_from(args: readonly string[]): ParseResult {
  const env: ParseEnvironment = {
    ...(Deno.env.get("GRAB_HOME") === undefined ? {} : { grab_home: Deno.env.get("GRAB_HOME")! }),
    ...(Deno.env.get("HOME") === undefined ? {} : { home: Deno.env.get("HOME")! }),
  };
  return parse_config_from_with_env(args, env);
}

/** Parse an argument vector with explicit environment values for deterministic callers. */
export function parse_config_from_with_env(
  args: readonly string[],
  env: ParseEnvironment,
): ParseResult {
  const cfg = new Config();
  let quiet = false;
  let out_override: string | null = null;
  let browser_pages_set = false;
  let asset_workers_set = false;
  const flags: BrowserFlags = {
    binary: null,
    profile_root: null,
    control_url: null,
    stealth: true,
    debug_trace_dir: null,
    extensions: [],
    ublock: true,
    preserve_native_extensions: false,
  };
  const website_args: string[] = [];
  const parser = new ArgParser(args);

  for (let arg = parser.next(); arg !== null; arg = parser.next()) {
    if (arg.kind === "short") {
      switch (arg.name) {
        case "o": out_override = parser.value(); continue;
        case "h": return { kind: "help" };
        case "j": {
          const jobs = parse_nonzero_usize(parser, "--jobs");
          cfg.workers = jobs;
          if (!browser_pages_set) cfg.browser_pages = jobs;
          if (!asset_workers_set) {
            const workers = BigInt(jobs) * BigInt(ASSET_WORKERS_PER_JOB);
            if (workers > USIZE_MAX) throw new UsageError(`--jobs ${jobs} makes per-website asset worker count overflow`);
            cfg.asset_workers = Number(workers);
          }
          continue;
        }
        case "p": cfg.max_pages = parse_int(parser.value(), "--max-pages", USIZE_MAX); continue;
        case "d": cfg.max_depth = parse_int(parser.value(), "--max-depth", USIZE_MAX); continue;
        case "f": cfg.force = true; continue;
        case "q": quiet = true; continue;
        default: throw new UsageError(`unexpected argument '${format_arg(arg)}'`);
      }
    }
    if (arg.kind === "long") {
      switch (arg.name) {
        case "out": out_override = parser.value(); break;
        case "help": return { kind: "help" };
        case "jobs": {
          const jobs = parse_nonzero_usize(parser, "--jobs");
          cfg.workers = jobs;
          if (!browser_pages_set) cfg.browser_pages = jobs;
          if (!asset_workers_set) {
            const workers = BigInt(jobs) * BigInt(ASSET_WORKERS_PER_JOB);
            if (workers > USIZE_MAX) throw new UsageError(`--jobs ${jobs} makes per-website asset worker count overflow`);
            cfg.asset_workers = Number(workers);
          }
          break;
        }
        case "max-pages": cfg.max_pages = parse_int(parser.value(), "--max-pages", USIZE_MAX); break;
        case "max-runtime": cfg.max_runtime = parse_seconds(parser, "--max-runtime"); break;
        case "max-depth": cfg.max_depth = parse_int(parser.value(), "--max-depth", USIZE_MAX); break;
        case "force": cfg.force = true; break;
        case "quiet": quiet = true; break;
        case "log-level": {
          const level = parser.value();
          if (!LOG_LEVELS.has(level)) throw new UsageError(`--log-level must be trace, debug, info, warn, or error, got ${level}`);
          cfg.log_level = level;
          break;
        }
        case "cookies": cfg.cookies = parser.value(); break;
        case "workers": cfg.workers = parse_nonzero_usize(parser, "--workers"); break;
        case "page-workers": cfg.workers = parse_nonzero_usize(parser, "--page-workers"); break;
        case "asset-workers": cfg.asset_workers = parse_nonzero_usize(parser, "--asset-workers"); asset_workers_set = true; break;
        case "browser-pages": cfg.browser_pages = parse_nonzero_usize(parser, "--browser-pages"); browser_pages_set = true; break;
        case "traversal": {
          const value = parser.value();
          if (value !== "bfs" && value !== "dfs") throw new UsageError(`--traversal must be bfs or dfs, got ${value}`);
          cfg.traversal = value === "bfs" ? Traversal.BFS : Traversal.DFS;
          break;
        }
        case "max-asset-mb": cfg.max_asset_bytes = parse_int(parser.value(), "--max-asset-mb", USIZE_MAX) * 1024 * 1024; break;
        case "min-asset-bytes": cfg.min_asset_bytes = parse_int(parser.value(), "--min-asset-bytes", USIZE_MAX); break;
        case "keep-media": cfg.accept_asset_exts = new Set([...cfg.accept_asset_exts, ...media_exts()]); break;
        case "skip-ext": {
          const raw = parser.value();
          const next = new Set(cfg.accept_asset_exts);
          next.delete(raw);
          next.delete(raw.toUpperCase());
          cfg.accept_asset_exts = next;
          break;
        }
        case "all-asset-hosts": cfg.asset_same_domain = false; break;
        case "timeout": cfg.timeout = parse_seconds(parser, "--timeout"); break;
        case "settle": cfg.settle = parse_seconds(parser, "--settle"); break;
        case "render-timeout": cfg.render_timeout = parse_seconds(parser, "--render-timeout"); break;
        case "no-scroll": cfg.scroll = false; break;
        case "no-offline-reveal": cfg.offline_reveal = false; break;
        case "user-agent": cfg.user_agent = parser.value(); break;
        case "locale": cfg.browser_locale = parser.value(); break;
        case "timezone": cfg.browser_timezone = parser.value(); break;
        case "subdomains": {
          const attached = parser.optional_value();
          if (attached === null) cfg.subdomains = new SubdomainsAll();
          else {
            const prefixes = attached.split(",").map(trim_whitespace).filter((item) => item !== "");
            cfg.subdomains = prefixes.length === 0 ? new SubdomainsAll() : new SubdomainsSome(prefixes);
          }
          break;
        }
        case "scope-prefix": cfg.scope_prefix = parser.value(); break;
        case "exclude": cfg.exclude_paths.push(parser.value()); break;
        case "robots": cfg.respect_robots = true; break;
        case "no-sitemap": cfg.follow_sitemap = false; break;
        case "headful": cfg.headless = false; break;
        case "keep-noscript": cfg.keep_noscript = true; break;
        case "no-resume": cfg.resume = false; break;
        case "update": cfg.update = true; break;
        case "full-update": cfg.full_update = true; break;
        case "retry-failed": cfg.retry_failed = true; break;
        case "refresh": cfg.refresh = true; break;
        case "single": cfg.single = true; break;
        case "http-only": cfg.http_only = true; break;
        case "no-cdp-assets": cfg.no_cdp_assets = true; break;
        case "no-strip-www": cfg.strip_www = false; break;
        case "no-sort-query": cfg.sort_query = false; break;
        case "no-crawl-up": cfg.crawl_up = false; break;
        case "no-crawl-down": cfg.crawl_down = false; break;
        case "no-crawl-same": cfg.crawl_same = false; break;
        case "ban-threshold": cfg.ban_threshold = parse_int(parser.value(), "--ban-threshold", U32_MAX); break;
        case "max-attempts": cfg.max_attempts = parse_int(parser.value(), "--max-attempts", U32_MAX); break;
        case "binary": flags.binary = parser.value(); break;
        case "profile-root": flags.profile_root = parser.value(); break;
        case "control-url": flags.control_url = parser.value(); break;
        case "no-stealth": flags.stealth = false; break;
        case "debug-trace": flags.debug_trace_dir = parser.value(); break;
        case "extension": flags.extensions.push(parser.value()); break;
        case "no-ublock": flags.ublock = false; break;
        case "preserve-native-extensions": flags.preserve_native_extensions = true; break;
        default: throw new UsageError(`unexpected argument '${format_arg(arg)}'`);
      }
      continue;
    }
    if (website_args.length === 0) {
      const subcommand = parse_subcommand(arg.value, parser);
      if (subcommand !== null) return subcommand;
    }
    website_args.push(arg.value);
  }

  if (website_args.length === 0) throw new UsageError("at least one WEBSITE is required (try 'grab --help')");
  cfg.out_dir = resolve_output_root(out_override, env.grab_home ?? null, env.home ?? null);
  if (cfg.full_update && !cfg.update) throw new UsageError("--full-update requires --update");
  if (cfg.update && !cfg.resume) throw new UsageError("--update requires resume state; remove --no-resume");
  if (cfg.update && cfg.refresh) throw new UsageError("--update cannot be combined with --refresh");
  if (cfg.update && cfg.force) throw new UsageError("--update cannot be combined with --force");
  const seeds = website_args.map((website) => parse_website_seed(website, cfg));
  return { kind: "run", seeds, cfg, browser: flags, quiet };
}

function parse_subcommand(command: string, parser: ArgParser): ParseResult | null {
  switch (command) {
    case "diff": {
      const roots: string[] = [];
      let check = false;
      for (let arg = parser.next(); arg !== null; arg = parser.next()) {
        if (arg.kind === "long" && arg.name === "check") check = true;
        else if (arg.kind === "value" && roots.length < 2) roots.push(arg.value);
        else if (arg.kind === "value") throw new UsageError("diff: expected exactly two root paths");
        else throw new UsageError(`unexpected diff argument '${format_arg(arg)}'`);
      }
      if (roots.length === 0) throw new UsageError("diff: expected <root1> path");
      if (roots.length < 2) throw new UsageError("diff: expected <root2> path");
      return { kind: "diff", root1: roots[0]!, root2: roots[1]!, check };
    }
    case "status": {
      let root: string | null = null;
      let cpu = false;
      for (let arg = parser.next(); arg !== null; arg = parser.next()) {
        if (arg.kind === "long" && arg.name === "cpu") cpu = true;
        else if (arg.kind === "value" && root === null) root = arg.value;
        else throw new UsageError(`unexpected status argument '${format_arg(arg)}'`);
      }
      if (root === null) throw new UsageError("status: expected <rootdir> path");
      return { kind: "status", root, cpu };
    }
    case "check": {
      let root: string | null = null;
      let verbose = false;
      let include_remote_links = false;
      let visual_only = true;
      for (let arg = parser.next(); arg !== null; arg = parser.next()) {
        if ((arg.kind === "short" && arg.name === "v") || (arg.kind === "long" && arg.name === "verbose")) verbose = true;
        else if (arg.kind === "long" && arg.name === "include-remote-links") include_remote_links = true;
        else if (arg.kind === "long" && arg.name === "all-references") visual_only = false;
        else if (arg.kind === "value" && root === null) root = arg.value;
        else throw new UsageError(`unexpected check argument '${format_arg(arg)}'`);
      }
      if (root === null) throw new UsageError("check: expected <rootdir> path");
      return { kind: "check", root, verbose, include_remote_links, visual_only };
    }
    case "explain": {
      const values: string[] = [];
      for (let arg = parser.next(); arg !== null; arg = parser.next()) {
        if (arg.kind !== "value") throw new UsageError(`unexpected explain argument '${format_arg(arg)}'`);
        if (values.length >= 2) throw new UsageError("explain: expected <rootdir> <url-or-key>");
        values.push(arg.value);
      }
      if (values.length !== 2) throw new UsageError("explain: expected <rootdir> <url-or-key>");
      return { kind: "explain", root: values[0]!, target: values[1]! };
    }
    case "verify": {
      let root: string | null = null;
      let page: string | null = null;
      for (let arg = parser.next(); arg !== null; arg = parser.next()) {
        if (arg.kind === "long" && arg.name === "page" && page === null) page = parser.value();
        else if (arg.kind === "value" && root === null) root = arg.value;
        else throw new UsageError(`unexpected verify argument '${format_arg(arg)}'`);
      }
      if (root === null) throw new UsageError("verify: expected <rootdir> path");
      return { kind: "verify", root, page };
    }
    default: return null;
  }
}

function parse_website_seed(website: string, cfg: Config): ReturnType<typeof parse_seed> {
  try {
    return parse_seed(website, cfg.sort_query, cfg.strip_www, cfg.http_only);
  } catch (error) {
    if (error instanceof UrlxError) throw new UsageError(`invalid website '${website}': ${error.message}`);
    throw error;
  }
}

function parse_nonzero_usize(parser: ArgParser, name: string): number {
  const count = parse_int(parser.value(), name, USIZE_MAX);
  if (count === 0) throw new UsageError(`${name} must be at least 1`);
  return count;
}

function parse_int(value: string, name: string, maximum: bigint): number {
  if (value === "") throw new UsageError(`${name}: cannot parse integer from empty string`);
  const digits = value.startsWith("+") ? value.slice(1) : value;
  if (!/^[0-9]+$/.test(digits)) throw new UsageError(`${name}: invalid digit found in string`);
  const parsed = BigInt(digits);
  if (parsed > maximum) throw new UsageError(`${name}: number too large to fit in target type`);
  return Number(parsed);
}

const FLOAT_RE = /^[+-]?(?:inf(?:inity)?|nan|(?:[0-9]+|[0-9]+\.[0-9]*|\.[0-9]+)(?:[eE][+-]?[0-9]+)?)$/i;

function parse_seconds(parser: ArgParser, name: string): number {
  const value = parser.value();
  if (value === "") throw new UsageError(`${name}: cannot parse float from empty string`);
  if (!FLOAT_RE.test(value)) throw new UsageError(`${name}: invalid float literal`);
  const seconds = Number(value);
  if (!Number.isFinite(seconds) || seconds < 0) throw new UsageError(`${name} must be a finite non-negative number`);
  const milliseconds = Math.trunc(seconds * 1000);
  if (!Number.isFinite(milliseconds)) throw new UsageError(`${name}: value is too large for a duration`);
  return milliseconds;
}

function trim_whitespace(value: string): string {
  return value.replace(/^\p{White_Space}+|\p{White_Space}+$/gu, "");
}
