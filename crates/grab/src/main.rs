#![allow(dead_code)]

mod asset;
mod check;
mod chromium_telemetry;
mod cloner;
mod config;
mod coordinator;
mod diff;
mod errors;
mod explain;
mod finalize;
mod http;
mod logging;
mod mirror_policy;
mod page;
mod robots;
mod runtime;
mod seen;
mod site;
mod sitemap;
mod stats;
mod status;
mod urlx;
mod verify;

use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

use lexopt::{Arg, prelude::*};
use url::Url;

use crate::config::{ASSET_WORKERS_PER_JOB, Config, DEFAULT_USER_AGENT, Traversal};

const HELP: &str = r#"Usage: grab [OPTIONS] <WEBSITE>...
       grab diff [--check] <root1> <root2>
       grab check [--include-remote-links] [-v|--verbose] <rootdir>
       grab status <rootdir> [--cpu]
       grab explain <rootdir> <url-or-key>
       grab verify <rootdir> [--page <url-or-local-path>]

Clone a website into a self-contained offline folder.

Options:
  -o, --out DIR              Output parent directory (default: GRAB_ROOT, else $HOME/.grab)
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
      --keep-noscript        Preserve <noscript> content
      --no-resume            Start without loading resume state
      --update               Re-render previously captured HTML pages
      --full-update          Also refresh existing assets (requires --update)
      --retry-failed         Requeue all failed assets for download
      --refresh              Re-fetch even when output exists
      --single               Download only the seed page and its assets (no recursion)

Check options:
      --include-remote-links  Count remote resource dependencies and navigation links

Browser options:
      --binary PATH          Chromium binary path
      --control-url URL      Attach to an existing DevTools endpoint
      --no-stealth           Disable Chromium stealth preload
      --debug-trace DIR      Write Chromium readiness/network traces and artifacts
      --extension PATH       Load an unpacked Chrome extension (repeatable)
      --no-ublock            Disable uBlock Origin (loaded by default)
"#;

#[derive(Debug)]
enum ParseResult {
    Run {
        seeds: Vec<Url>,
        cfg: Box<Config>,
        browser: BrowserFlags,
        quiet: bool,
    },
    Diff {
        root1: PathBuf,
        root2: PathBuf,
        check: bool,
    },
    Check {
        root: PathBuf,
        verbose: bool,
        include_remote_links: bool,
    },
    Status(PathBuf, bool),
    Explain {
        root: PathBuf,
        target: String,
    },
    Verify {
        root: PathBuf,
        page: Option<String>,
    },
    Help,
}

/// Chromium browser flags parsed from the command line.
#[derive(Debug, Clone)]
pub(crate) struct BrowserFlags {
    binary: Option<PathBuf>,
    control_url: Option<String>,
    stealth: bool,
    debug_trace_dir: Option<PathBuf>,
    extensions: Vec<PathBuf>,
    ublock: bool,
}

impl Default for BrowserFlags {
    fn default() -> Self {
        BrowserFlags {
            binary: None,
            control_url: None,
            stealth: true,
            debug_trace_dir: None,
            extensions: Vec::new(),
            ublock: true,
        }
    }
}

fn parse_nonzero_usize(parser: &mut lexopt::Parser, name: &str) -> Result<usize, String> {
    let n: usize = parser
        .value()
        .map_err(|e| e.to_string())?
        .to_string_lossy()
        .parse()
        .map_err(|e| format!("{name}: {e}"))?;
    if n == 0 {
        return Err(format!("{name} must be at least 1"));
    }
    Ok(n)
}

fn format_arg(arg: &Arg<'_>) -> String {
    match arg {
        Arg::Short(name) => format!("-{name}"),
        Arg::Long(name) => format!("--{name}"),
        Arg::Value(value) => value.to_string_lossy().into_owned(),
    }
}

fn parse_seconds(parser: &mut lexopt::Parser, name: &str) -> Result<Duration, String> {
    let secs: f64 = parser
        .value()
        .map_err(|e| e.to_string())?
        .to_string_lossy()
        .parse()
        .map_err(|e| format!("{name}: {e}"))?;
    if !secs.is_finite() || secs < 0.0 {
        return Err(format!("{name} must be a finite non-negative number"));
    }
    Ok(Duration::from_secs_f64(secs))
}

fn parse_config() -> Result<ParseResult, String> {
    parse_config_from_with_env(std::env::args_os().skip(1), ParseEnvironment::current())
}

fn parse_config_from<I>(args: I) -> Result<ParseResult, String>
where
    I: IntoIterator,
    I::Item: Into<std::ffi::OsString>,
{
    parse_config_from_with_env(args, ParseEnvironment::current())
}

#[derive(Debug, Clone, Default)]
struct ParseEnvironment {
    grab_root: Option<PathBuf>,
    home: Option<PathBuf>,
}

impl ParseEnvironment {
    fn current() -> Self {
        Self {
            grab_root: std::env::var_os("GRAB_ROOT").map(PathBuf::from),
            home: std::env::var_os("HOME").map(PathBuf::from),
        }
    }
}

fn parse_config_from_with_env<I>(args: I, env: ParseEnvironment) -> Result<ParseResult, String>
where
    I: IntoIterator,
    I::Item: Into<OsString>,
{
    let mut cfg = Config::default();
    let mut quiet = false;
    let mut out_override = None;
    let mut browser_pages_set = false;
    let mut asset_workers_set = false;
    let mut user_agent_set = false;
    let mut flags = BrowserFlags::default();
    // Keep website arguments raw until every option has been parsed. URL
    // canonicalization is affected by --http-only, --no-strip-www, and
    // --no-sort-query, all of which may legally occur after a website.
    let mut website_args = Vec::<OsString>::new();

    let mut parser = lexopt::Parser::from_args(args);
    while let Some(arg) = parser.next().map_err(|e| e.to_string())? {
        match arg {
            Short('o') | Long("out") => {
                out_override = Some(PathBuf::from(parser.value().map_err(|e| e.to_string())?));
            }
            Short('h') | Long("help") => return Ok(ParseResult::Help),
            Short('j') | Long("jobs") => {
                let jobs = parse_nonzero_usize(&mut parser, "--jobs")?;
                cfg.workers = jobs;
                if !browser_pages_set {
                    cfg.browser_pages = jobs;
                }
                if !asset_workers_set {
                    cfg.asset_workers =
                        jobs.checked_mul(ASSET_WORKERS_PER_JOB).ok_or_else(|| {
                            format!("--jobs {jobs} makes per-website asset worker count overflow")
                        })?;
                }
            }
            Short('p') | Long("max-pages") => {
                cfg.max_pages = parser
                    .value()
                    .map_err(|e| e.to_string())?
                    .to_string_lossy()
                    .parse()
                    .map_err(|e| format!("--max-pages: {e}"))?;
            }
            Long("max-runtime") => {
                cfg.max_runtime = parse_seconds(&mut parser, "--max-runtime")?;
            }
            Short('d') | Long("max-depth") => {
                cfg.max_depth = parser
                    .value()
                    .map_err(|e| e.to_string())?
                    .to_string_lossy()
                    .parse()
                    .map_err(|e| format!("--max-depth: {e}"))?;
            }
            Short('f') | Long("force") => cfg.force = true,
            Short('q') | Long("quiet") => quiet = true,
            Long("log-level") => {
                let level = parser
                    .value()
                    .map_err(|e| e.to_string())?
                    .to_string_lossy()
                    .to_string();
                match level.as_str() {
                    "trace" | "debug" | "info" | "warn" | "error" => {
                        cfg.log_level = Some(level);
                    }
                    other => {
                        return Err(format!(
                            "--log-level must be trace, debug, info, warn, or error, got {other}"
                        ));
                    }
                }
            }
            Long("cookies") => {
                cfg.cookies = Some(PathBuf::from(parser.value().map_err(|e| e.to_string())?));
            }
            Long("workers") => {
                cfg.workers = parse_nonzero_usize(&mut parser, "--workers")?;
            }
            Long("page-workers") => {
                cfg.workers = parse_nonzero_usize(&mut parser, "--page-workers")?;
            }
            Long("asset-workers") => {
                cfg.asset_workers = parse_nonzero_usize(&mut parser, "--asset-workers")?;
                asset_workers_set = true;
            }
            Long("browser-pages") => {
                cfg.browser_pages = parse_nonzero_usize(&mut parser, "--browser-pages")?;
                browser_pages_set = true;
            }
            Long("traversal") => {
                let v = parser.value().map_err(|e| e.to_string())?;
                cfg.traversal = match v.to_string_lossy().as_ref() {
                    "bfs" => Traversal::Bfs,
                    "dfs" => Traversal::Dfs,
                    other => return Err(format!("--traversal must be bfs or dfs, got {other}")),
                };
            }
            Long("max-asset-mb") => {
                let mb: u64 = parser
                    .value()
                    .map_err(|e| e.to_string())?
                    .to_string_lossy()
                    .parse()
                    .map_err(|e| format!("--max-asset-mb: {e}"))?;
                cfg.max_asset_bytes = mb * 1024 * 1024;
            }
            Long("min-asset-bytes") => {
                cfg.min_asset_bytes = parser
                    .value()
                    .map_err(|e| e.to_string())?
                    .to_string_lossy()
                    .parse()
                    .map_err(|e| format!("--min-asset-bytes: {e}"))?;
            }
            Long("keep-media") => {
                for ext in crate::config::media_exts() {
                    cfg.accept_asset_exts.insert(ext);
                }
            }
            Long("skip-ext") => {
                let raw = parser
                    .value()
                    .map_err(|e| e.to_string())?
                    .to_string_lossy()
                    .to_string();
                cfg.accept_asset_exts.remove(&raw);
                cfg.accept_asset_exts.remove(&raw.to_uppercase());
            }
            Long("all-asset-hosts") => cfg.asset_same_domain = false,
            Long("timeout") => {
                cfg.timeout = parse_seconds(&mut parser, "--timeout")?;
            }
            Long("settle") => {
                cfg.settle = parse_seconds(&mut parser, "--settle")?;
            }
            Long("render-timeout") => {
                cfg.render_timeout = parse_seconds(&mut parser, "--render-timeout")?;
            }
            Long("no-scroll") => cfg.scroll = false,
            Long("no-offline-reveal") => cfg.offline_reveal = false,
            Long("user-agent") => {
                cfg.user_agent = parser
                    .value()
                    .map_err(|e| e.to_string())?
                    .to_string_lossy()
                    .to_string();
                user_agent_set = true;
            }
            Long("locale") => {
                cfg.browser_locale = parser
                    .value()
                    .map_err(|e| e.to_string())?
                    .to_string_lossy()
                    .to_string();
            }
            Long("timezone") => {
                cfg.browser_timezone = parser
                    .value()
                    .map_err(|e| e.to_string())?
                    .to_string_lossy()
                    .to_string();
            }
            Long("subdomains") => {
                // optional_value() only returns a value when written as
                // --subdomains=foo,bar (concatenated with =).  Bare
                // --subdomains means all subdomains.
                match parser.optional_value() {
                    Some(v) => {
                        let list: Vec<String> = v
                            .to_string_lossy()
                            .split(',')
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                            .collect();
                        cfg.subdomains = if list.is_empty() {
                            urlx::Subdomains::All
                        } else {
                            urlx::Subdomains::Some(list)
                        };
                    }
                    None => {
                        cfg.subdomains = urlx::Subdomains::All;
                    }
                }
            }
            Long("scope-prefix") => {
                cfg.scope_prefix = parser
                    .value()
                    .map_err(|e| e.to_string())?
                    .to_string_lossy()
                    .to_string();
            }
            Long("exclude") => {
                cfg.exclude_paths.push(
                    parser
                        .value()
                        .map_err(|e| e.to_string())?
                        .to_string_lossy()
                        .to_string(),
                );
            }
            Long("robots") => cfg.respect_robots = true,
            Long("no-sitemap") => cfg.follow_sitemap = false,
            Long("headful") => cfg.headless = false,
            Long("keep-noscript") => cfg.keep_noscript = true,
            Long("no-resume") => cfg.resume = false,
            Long("update") => cfg.update = true,
            Long("full-update") => cfg.full_update = true,
            Long("retry-failed") => cfg.retry_failed = true,
            Long("refresh") => cfg.refresh = true,
            Long("single") => cfg.single = true,
            Long("http-only") => cfg.http_only = true,
            Long("no-cdp-assets") => cfg.no_cdp_assets = true,
            Long("no-strip-www") => cfg.strip_www = false,
            Long("no-sort-query") => cfg.sort_query = false,
            Long("no-crawl-up") => cfg.crawl_up = false,
            Long("no-crawl-down") => cfg.crawl_down = false,
            Long("no-crawl-same") => cfg.crawl_same = false,
            Long("ban-threshold") => {
                cfg.ban_threshold = parser
                    .value()
                    .map_err(|e| e.to_string())?
                    .to_string_lossy()
                    .parse()
                    .map_err(|e| format!("--ban-threshold: {e}"))?;
            }
            Long("max-attempts") => {
                cfg.max_attempts = parser
                    .value()
                    .map_err(|e| e.to_string())?
                    .to_string_lossy()
                    .parse()
                    .map_err(|e| format!("--max-attempts: {e}"))?;
            }
            Long("binary") => {
                flags.binary = Some(PathBuf::from(parser.value().map_err(|e| e.to_string())?));
            }
            Long("control-url") => {
                flags.control_url = Some(
                    parser
                        .value()
                        .map_err(|e| e.to_string())?
                        .to_string_lossy()
                        .to_string(),
                );
            }
            Long("no-stealth") => flags.stealth = false,
            Long("debug-trace") => {
                flags.debug_trace_dir =
                    Some(PathBuf::from(parser.value().map_err(|e| e.to_string())?));
            }
            Long("extension") => {
                flags
                    .extensions
                    .push(PathBuf::from(parser.value().map_err(|e| e.to_string())?));
            }
            Long("no-ublock") => flags.ublock = false,
            Value(val) => {
                // Diagnostic commands are positional subcommands; anything
                // else is the seed URL. Options may appear before or after it.
                let name = val.to_string_lossy();
                if website_args.is_empty() && name == "diff" {
                    let mut check = false;
                    let mut roots = Vec::with_capacity(2);
                    while let Some(arg) = parser.next().map_err(|e| e.to_string())? {
                        match arg {
                            Long("check") => check = true,
                            Value(root) if roots.len() < 2 => roots.push(PathBuf::from(root)),
                            Value(_) => return Err("diff: expected exactly two root paths".into()),
                            arg => {
                                return Err(format!(
                                    "unexpected diff argument '{}'",
                                    format_arg(&arg)
                                ));
                            }
                        }
                    }
                    let mut roots = roots.into_iter();
                    let root1 = roots.next().ok_or("diff: expected <root1> path")?;
                    let root2 = roots.next().ok_or("diff: expected <root2> path")?;
                    return Ok(ParseResult::Diff {
                        root1,
                        root2,
                        check,
                    });
                }
                if website_args.is_empty() && name == "status" {
                    let mut root = None;
                    let mut cpu = false;
                    while let Some(arg) = parser.next().map_err(|e| e.to_string())? {
                        match arg {
                            Long("cpu") => cpu = true,
                            Value(value) if root.is_none() => root = Some(value),
                            arg => {
                                return Err(format!(
                                    "unexpected status argument '{}'",
                                    format_arg(&arg)
                                ));
                            }
                        }
                    }
                    let root = root.ok_or("status: expected <rootdir> path")?;
                    return Ok(ParseResult::Status(PathBuf::from(root), cpu));
                }
                if website_args.is_empty() && name == "check" {
                    let mut root = None;
                    let mut verbose = false;
                    let mut include_remote_links = false;
                    while let Some(arg) = parser.next().map_err(|e| e.to_string())? {
                        match arg {
                            Short('v') | Long("verbose") => verbose = true,
                            Long("include-remote-links") => include_remote_links = true,
                            Value(value) if root.is_none() => root = Some(value),
                            arg => {
                                return Err(format!(
                                    "unexpected check argument '{}'",
                                    format_arg(&arg)
                                ));
                            }
                        }
                    }
                    let root = root.ok_or("check: expected <rootdir> path")?;
                    return Ok(ParseResult::Check {
                        root: PathBuf::from(root),
                        verbose,
                        include_remote_links,
                    });
                }
                if website_args.is_empty() && name == "explain" {
                    let mut values = Vec::with_capacity(2);
                    while let Some(arg) = parser.next().map_err(|e| e.to_string())? {
                        match arg {
                            Value(value) if values.len() < 2 => values.push(value),
                            Value(_) => {
                                return Err("explain: expected <rootdir> <url-or-key>".into());
                            }
                            arg => {
                                return Err(format!(
                                    "unexpected explain argument '{}'",
                                    format_arg(&arg)
                                ));
                            }
                        }
                    }
                    if values.len() != 2 {
                        return Err("explain: expected <rootdir> <url-or-key>".into());
                    }
                    return Ok(ParseResult::Explain {
                        root: PathBuf::from(&values[0]),
                        target: values[1].to_string_lossy().to_string(),
                    });
                }
                if website_args.is_empty() && name == "verify" {
                    let mut root = None;
                    let mut page = None;
                    while let Some(arg) = parser.next().map_err(|e| e.to_string())? {
                        match arg {
                            Long("page") if page.is_none() => {
                                page = Some(
                                    parser
                                        .value()
                                        .map_err(|error| error.to_string())?
                                        .to_string_lossy()
                                        .to_string(),
                                );
                            }
                            Value(value) if root.is_none() => root = Some(value),
                            arg => {
                                return Err(format!(
                                    "unexpected verify argument '{}'",
                                    format_arg(&arg)
                                ));
                            }
                        }
                    }
                    let root = root.ok_or("verify: expected <rootdir> path")?;
                    return Ok(ParseResult::Verify {
                        root: PathBuf::from(root),
                        page,
                    });
                }
                website_args.push(val);
            }
            arg => {
                return Err(format!("unexpected argument '{}'", format_arg(&arg)));
            }
        }
    }

    if website_args.is_empty() {
        return Err("at least one WEBSITE is required (try 'grab --help')".into());
    }
    if !user_agent_set {
        cfg.user_agent = DEFAULT_USER_AGENT.to_string();
    }
    cfg.out_dir = crate::config::resolve_output_root(out_override, env.grab_root, env.home)?;
    if cfg.full_update && !cfg.update {
        return Err("--full-update requires --update".into());
    }
    if cfg.update && !cfg.resume {
        return Err("--update requires resume state; remove --no-resume".into());
    }
    if cfg.update && cfg.refresh {
        return Err("--update cannot be combined with --refresh".into());
    }
    if cfg.update && cfg.force {
        return Err("--update cannot be combined with --force".into());
    }
    let seeds = website_args
        .into_iter()
        .map(|value| {
            let website = value.to_string_lossy();
            urlx::parse_seed(&website, cfg.sort_query, cfg.strip_www, cfg.http_only)
                .map_err(|error| format!("invalid website '{website}': {error}"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(ParseResult::Run {
        seeds,
        cfg: Box::new(cfg),
        browser: flags,
        quiet,
    })
}

fn main() {
    async_io::block_on(async_main());
}

async fn async_main() {
    let (seeds, cfg, flags, quiet) = match parse_config() {
        Ok(ParseResult::Run {
            seeds,
            cfg,
            browser,
            quiet,
        }) => (seeds, *cfg, browser, quiet),
        Ok(ParseResult::Diff {
            root1,
            root2,
            check,
        }) => {
            match diff::diff(&root1, &root2) {
                Ok(result) => {
                    diff::print_diff(&result);
                    if check && !result.is_empty() {
                        std::process::exit(1);
                    }
                }
                Err(e) => {
                    eprintln!("grab diff: {e}");
                    std::process::exit(1);
                }
            }
            return;
        }
        Ok(ParseResult::Status(root, cpu)) => {
            match status::status(&root, cpu) {
                Ok(report) => status::print_status(&report),
                Err(e) => {
                    eprintln!("grab status: {e}");
                    std::process::exit(1);
                }
            }
            return;
        }
        Ok(ParseResult::Check {
            root,
            verbose,
            include_remote_links,
        }) => {
            match check::check_with_options(&root, include_remote_links) {
                Ok(report) => {
                    let failed = report.has_findings();
                    check::print_check(&report, verbose);
                    if failed {
                        std::process::exit(1);
                    }
                }
                Err(error) => {
                    eprintln!("grab check: {error}");
                    std::process::exit(1);
                }
            }
            return;
        }
        Ok(ParseResult::Explain { root, target }) => {
            match explain::explain(&root, &target) {
                Ok(report) => explain::print_explain(&report),
                Err(e) => {
                    eprintln!("grab explain: {e}");
                    std::process::exit(1);
                }
            }
            return;
        }
        Ok(ParseResult::Verify { root, page }) => {
            match verify::verify(&root, page.as_deref()).await {
                Ok(report) => {
                    let failed = report.pages_failed;
                    verify::print_verification(&report);
                    if failed > 0 {
                        std::process::exit(1);
                    }
                }
                Err(error) => {
                    eprintln!("grab verify: {error}");
                    std::process::exit(1);
                }
            }
            return;
        }
        Ok(ParseResult::Help) => {
            println!("{HELP}");
            return;
        }
        Err(e) => {
            eprintln!("grab: {e}");
            eprintln!("Try 'grab --help' for usage.");
            std::process::exit(1);
        }
    };

    let plan = match coordinator::BatchPlan::build(seeds, cfg) {
        Ok(plan) => plan,
        Err(error) => {
            eprintln!("grab: {error}");
            std::process::exit(1);
        }
    };
    if let Err(error) = coordinator::run(plan, flags, quiet).await {
        eprintln!("grab: {error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_environment() -> ParseEnvironment {
        ParseEnvironment {
            grab_root: Some(PathBuf::from("/test/grab-root")),
            home: Some(PathBuf::from("/test/home")),
        }
    }

    fn run(args: &[&str]) -> (Url, Config, BrowserFlags, bool) {
        match parse_config_from_with_env(args, test_environment()).unwrap() {
            ParseResult::Run {
                mut seeds,
                cfg,
                browser,
                quiet,
            } => {
                assert_eq!(seeds.len(), 1, "single-site test helper");
                (seeds.remove(0), *cfg, browser, quiet)
            }
            other => panic!("expected run config, got {:?}", other),
        }
    }

    fn parse_run(args: &[&str]) -> (Vec<Url>, Config) {
        match parse_config_from_with_env(args, test_environment()).unwrap() {
            ParseResult::Run { seeds, cfg, .. } => (seeds, *cfg),
            other => panic!("expected run config, got {other:?}"),
        }
    }

    #[test]
    fn test_help_does_not_require_url() {
        assert!(matches!(
            parse_config_from(["--help"]).unwrap(),
            ParseResult::Help
        ));
        assert!(matches!(
            parse_config_from(["-h"]).unwrap(),
            ParseResult::Help
        ));
        assert!(HELP.contains("-j, --jobs N"));
        assert!(HELP.contains("grab check [--include-remote-links] [-v|--verbose] <rootdir>"));
    }

    #[test]
    fn test_jobs_sets_all_worker_counts() {
        let (_, cfg, _, _) = run(&["-j", "7", "https://example.com"]);
        assert_eq!(cfg.workers, 7);
        assert_eq!(cfg.asset_workers, 28);
        assert_eq!(cfg.browser_pages, 7);

        let (_, cfg, _, _) = run(&["-j", "1", "https://example.com"]);
        assert_eq!(cfg.workers, 1);
        assert_eq!(cfg.asset_workers, 4);
        assert_eq!(cfg.browser_pages, 1);
    }

    #[test]
    fn test_specific_worker_flags_can_override_jobs() {
        let (_, cfg, _, _) = run(&[
            "-j",
            "7",
            "--workers",
            "3",
            "--asset-workers",
            "4",
            "--browser-pages",
            "2",
            "https://example.com",
        ]);
        assert_eq!(cfg.workers, 3);
        assert_eq!(cfg.asset_workers, 4);
        assert_eq!(cfg.browser_pages, 2);

        let (_, cfg, _, _) = run(&["--page-workers", "3", "https://example.com"]);
        assert_eq!(cfg.workers, 3);
    }

    #[test]
    fn test_explicit_browser_pages_survives_later_jobs() {
        let (_, cfg, _, _) = run(&["--browser-pages", "5", "-j", "7", "https://example.com"]);
        assert_eq!(cfg.workers, 7);
        assert_eq!(cfg.browser_pages, 5);
    }

    #[test]
    fn test_explicit_asset_workers_survives_later_jobs() {
        let (_, cfg, _, _) = run(&["--asset-workers", "5", "-j", "7", "https://example.com"]);
        assert_eq!(cfg.workers, 7);
        assert_eq!(cfg.asset_workers, 5);
        assert_eq!(cfg.browser_pages, 7);
    }

    #[test]
    fn test_parse_advertised_options() {
        let (seed, cfg, _, quiet) = run(&[
            "-o",
            "/tmp/grab-out",
            "-p",
            "12",
            "--max-runtime",
            "7.5",
            "-d",
            "3",
            "-f",
            "-q",
            "--workers",
            "5",
            "--asset-workers",
            "6",
            "--browser-pages",
            "4",
            "--traversal",
            "dfs",
            "--max-asset-mb",
            "9",
            "--keep-media",
            "--skip-ext",
            ".foo",
            "--all-asset-hosts",
            "--timeout",
            "2.5",
            "--settle",
            "0.25",
            "--render-timeout",
            "9",
            "--no-scroll",
            "--no-offline-reveal",
            "--no-cdp-assets",
            "--cookies",
            "/tmp/cookies.txt",
            "--user-agent",
            "grab-test",
            "--subdomains",
            "--scope-prefix",
            "/docs",
            "--exclude",
            "/private",
            "--robots",
            "--no-sitemap",
            "--headful",
            "--keep-noscript",
            "--no-resume",
            "--refresh",
            "example.com",
        ]);

        assert_eq!(seed.as_str(), "https://example.com/");
        assert_eq!(cfg.out_dir, PathBuf::from("/tmp/grab-out"));
        assert_eq!(cfg.max_pages, 12);
        assert_eq!(cfg.max_runtime, Duration::from_millis(7500));
        assert_eq!(cfg.max_depth, 3);
        assert!(cfg.force);
        assert!(quiet);
        assert_eq!(cfg.workers, 5);
        assert_eq!(cfg.asset_workers, 6);
        assert_eq!(cfg.browser_pages, 4);
        assert_eq!(cfg.traversal, Traversal::Dfs);
        assert_eq!(cfg.max_asset_bytes, 9 * 1024 * 1024);
        assert!(cfg.accept_asset_exts.contains(".png"));
        assert!(cfg.accept_asset_exts.contains(".mp4"));
        assert!(!cfg.accept_asset_exts.contains(".foo"));
        assert!(!cfg.asset_same_domain);
        assert_eq!(cfg.timeout, Duration::from_millis(2500));
        assert_eq!(cfg.settle, Duration::from_millis(250));
        assert_eq!(cfg.render_timeout, Duration::from_secs(9));
        assert!(!cfg.scroll);
        assert!(!cfg.offline_reveal);
        assert!(cfg.no_cdp_assets);
        assert_eq!(cfg.cookies, Some(PathBuf::from("/tmp/cookies.txt")));
        assert_eq!(cfg.user_agent, "grab-test");
        assert_eq!(cfg.subdomains, urlx::Subdomains::All);
        assert_eq!(cfg.scope_prefix, "/docs");
        assert_eq!(cfg.exclude_paths, vec!["/private"]);
        assert!(cfg.respect_robots);
        assert!(!cfg.follow_sitemap);
        assert!(!cfg.headless);
        assert!(cfg.keep_noscript);
        assert!(!cfg.resume);
        assert!(cfg.refresh);
    }

    #[test]
    fn test_update_options() {
        let (_, cfg, _, _) = run(&["--update", "--full-update", "https://example.com"]);
        assert!(cfg.update);
        assert!(cfg.full_update);
    }

    #[test]
    fn test_update_options_reject_invalid_combinations() {
        for args in [
            vec!["--full-update", "https://example.com"],
            vec!["--update", "--no-resume", "https://example.com"],
            vec!["--update", "--refresh", "https://example.com"],
            vec!["--update", "--force", "https://example.com"],
        ] {
            assert!(parse_config_from(args).is_err());
        }
    }

    #[test]
    fn test_subdomains_csv_list() {
        let (_, cfg, _, _) = run(&["--subdomains=foo,bar,baz.qux", "https://example.com"]);
        assert_eq!(
            cfg.subdomains,
            urlx::Subdomains::Some(vec!["foo".into(), "bar".into(), "baz.qux".into()])
        );
    }

    #[test]
    fn test_subdomains_no_args_is_all() {
        // --subdomains with no value means all subdomains.
        let (_, cfg, _, _) = run(&["--subdomains", "https://example.com"]);
        assert_eq!(cfg.subdomains, urlx::Subdomains::All);

        // Default (no --subdomains flag) is also All.
        let (_, cfg, _, _) = run(&["https://example.com"]);
        assert_eq!(cfg.subdomains, urlx::Subdomains::All);
    }

    #[test]
    fn test_rejects_invalid_cli_values() {
        assert!(
            parse_config_from(["-j", "0", "https://example.com"])
                .unwrap_err()
                .contains("--jobs")
        );
        assert!(
            parse_config_from(["--timeout=-1", "https://example.com"])
                .unwrap_err()
                .contains("--timeout")
        );
        assert!(
            parse_config_from(["--max-runtime=-1", "https://example.com"])
                .unwrap_err()
                .contains("--max-runtime")
        );
        assert!(
            parse_config_from(["--traversal", "sideways", "https://example.com"])
                .unwrap_err()
                .contains("--traversal")
        );
    }

    #[test]
    fn multi_website_parser_retains_order_and_applies_interspersed_options_once() {
        let parsed = parse_config_from([
            "-j4",
            "https://a.example",
            "--max-pages",
            "50",
            "https://b.example",
            "--max-depth",
            "3",
            "https://c.example",
        ])
        .unwrap();
        let ParseResult::Run { seeds, cfg, .. } = parsed else {
            panic!("expected crawl parse result");
        };
        assert_eq!(
            seeds.iter().map(Url::as_str).collect::<Vec<_>>(),
            vec![
                "https://a.example/",
                "https://b.example/",
                "https://c.example/"
            ]
        );
        assert_eq!(cfg.workers, 4);
        assert_eq!(cfg.browser_pages, 4);
        assert_eq!(cfg.asset_workers, 16);
        assert_eq!(cfg.max_pages, 50);
        assert_eq!(cfg.max_depth, 3);
    }

    #[test]
    fn multi_website_parser_reports_a_later_invalid_value_and_requires_one_site() {
        let error = parse_config_from(["https://a.example", "not a website"]).unwrap_err();
        assert!(error.contains("not a website"));
        assert!(error.contains("invalid website"));
        let no_args: [&str; 0] = [];
        assert!(
            parse_config_from(no_args)
                .unwrap_err()
                .contains("at least one WEBSITE")
        );
    }

    #[test]
    fn parsing_affecting_options_apply_after_every_website_argument() {
        let cases = [
            (
                ["--http-only", "a.example", "b.example"].as_slice(),
                ["a.example", "b.example", "--http-only"].as_slice(),
            ),
            (
                [
                    "--no-strip-www",
                    "https://www.example.com",
                    "https://example.com",
                ]
                .as_slice(),
                [
                    "https://www.example.com",
                    "https://example.com",
                    "--no-strip-www",
                ]
                .as_slice(),
            ),
            (
                ["--no-sort-query", "a.example/?b=2&a=1", "b.example"].as_slice(),
                ["a.example/?b=2&a=1", "b.example", "--no-sort-query"].as_slice(),
            ),
        ];
        for (before, after) in cases {
            let (before_seeds, before_cfg) = parse_run(before);
            let (after_seeds, after_cfg) = parse_run(after);
            assert_eq!(
                before_seeds, after_seeds,
                "option position changed parsed seeds"
            );
            assert_eq!(before_cfg.http_only, after_cfg.http_only);
            assert_eq!(before_cfg.strip_www, after_cfg.strip_www);
            assert_eq!(before_cfg.sort_query, after_cfg.sort_query);
        }
    }

    #[test]
    fn collision_decisions_use_final_www_canonicalization_setting() {
        let (default_seeds, default_cfg) =
            parse_run(&["https://www.example.com", "https://example.com"]);
        assert!(crate::coordinator::BatchPlan::build(default_seeds, default_cfg).is_err());

        let (late_flag_seeds, late_flag_cfg) = parse_run(&[
            "https://www.example.com",
            "https://example.com",
            "--no-strip-www",
        ]);
        assert!(crate::coordinator::BatchPlan::build(late_flag_seeds, late_flag_cfg).is_ok());
    }

    #[test]
    fn test_requires_url() {
        let no_args: [&str; 0] = [];
        assert!(parse_config_from(no_args).is_err());
    }

    #[test]
    fn test_parse_browser_flags() {
        let (_, _, flags, _) = run(&[
            "--binary",
            "/tmp/chromium",
            "--control-url",
            "http://127.0.0.1:9222",
            "--no-stealth",
            "--debug-trace",
            "/tmp/grab-trace",
            "--extension",
            "/tmp/ext-a",
            "--extension",
            "/tmp/ext-b",
            "--no-ublock",
            "https://example.com",
        ]);
        assert_eq!(
            flags.binary.as_deref(),
            Some(std::path::Path::new("/tmp/chromium"))
        );
        assert_eq!(flags.control_url.as_deref(), Some("http://127.0.0.1:9222"));
        assert!(!flags.stealth);
        assert_eq!(
            flags.debug_trace_dir.as_deref(),
            Some(std::path::Path::new("/tmp/grab-trace"))
        );
        assert_eq!(
            flags.extensions,
            vec![PathBuf::from("/tmp/ext-a"), PathBuf::from("/tmp/ext-b")]
        );
        assert!(!flags.ublock);
    }

    #[test]
    fn test_browser_flags_default() {
        let (_, _, flags, _) = run(&["https://example.com"]);
        assert!(flags.stealth);
        assert!(flags.ublock);
        assert!(flags.binary.is_none());
        assert_eq!(flags.extensions, Vec::<PathBuf>::new());
    }

    #[test]
    fn test_unknown_option_is_rejected() {
        assert!(parse_config_from(["--no-such-flag", "https://example.com"]).is_err());
    }

    /// Single-page smoke test: crawl example.com with Chromium, verify
    /// output written and state.db created. Requires Chromium and network.
    /// Run with: cargo test -- --ignored
    #[test]
    #[ignore]
    fn test_smoke_chromium_example_com() {
        async_io::block_on(async {
            use shadowdriver::{
                BrowserCommonOptions, BrowserOptions, ChromiumBackendOptions,
                DEFAULT_CHROMIUM_BINARY,
            };

            let out = std::env::temp_dir().join("grab-smoke-test");
            let _ = std::fs::remove_dir_all(&out);

            let cfg = Config {
                out_dir: out.clone(),
                max_pages: 1,
                workers: 1,
                browser_pages: 1,
                asset_workers: 1,
                follow_sitemap: false,
                respect_robots: false,
                resume: true,
                persist: true,
                ..Config::default()
            };

            let browser_opts = BrowserOptions {
                common: BrowserCommonOptions {
                    native_compatibility: shadowdriver::NativeCompatibilityMode::Disabled,
                    instrumentation: shadowdriver::BrowserInstrumentation::InstrumentedCapture,
                    identity_mode: shadowdriver::BrowserIdentityMode::Emulated,
                    headless: true,
                    workers: 1,
                    settle: std::time::Duration::from_secs(1),
                    render_timeout: std::time::Duration::from_secs(30),
                    scroll: false,
                    locale: "en-US".to_string(),
                    timezone_id: "America/Los_Angeles".to_string(),
                    load_deferred_before_frames: true,
                    document_start_hooks: Vec::new(),
                    pre_capture_hooks: Vec::new(),
                    http_only: false,
                    collect_assets: true,
                    body_concurrency_per_tab: 1,
                    ignored_target_url_prefixes: vec!["/accounts".to_string()],
                    tab_jitter: crate::config::TAB_START_JITTER,
                    visual_stability: shadowdriver::VisualStabilityMode::LayoutOnly,
                    visual_stability_tolerance_bytes: 0,
                },
                backend: ChromiumBackendOptions {
                    backend: None,
                    binary: std::path::PathBuf::from(DEFAULT_CHROMIUM_BINARY),
                    profile_dir: out.join("profile"),
                    control_url: None,
                    fresh_browser: true,
                    stealth: false,
                    debug_trace_dir: None,
                    user_agent: DEFAULT_USER_AGENT.to_string(),
                    extensions: Vec::new(),
                    startup_environment: None,
                },
            };

            let pool = shadowdriver::Pool::new(browser_opts)
                .await
                .expect("start browser pool");

            let seed = urlx::parse_seed("example.com", true, true, false).expect("parse seed");
            let mut cloner = crate::cloner::Cloner::new(seed, cfg, std::sync::Arc::new(pool));
            let result = cloner.run().await.expect("run example crawl");

            let host_dir = out.join("example.com");
            assert_eq!(
                result.progress.page_errors, 0,
                "expected no page errors, got failures: {:?}",
                result.failures
            );
            assert!(
                result.progress.pages >= 1,
                "expected at least 1 page written"
            );
            assert!(host_dir.join("index.html").exists(), "expected index.html");
            assert!(
                host_dir.join("_grab").join("state.db").exists(),
                "expected state.db"
            );

            let _ = std::fs::remove_dir_all(&out);
        });
    }

    #[test]
    fn test_diff_parsing() {
        let result = parse_config_from(["diff", "/tmp/a", "/tmp/b"]).unwrap();
        let (r1, r2, check) = match result {
            ParseResult::Diff {
                root1,
                root2,
                check,
            } => (root1, root2, check),
            _ => panic!("expected Diff, got {:?}", result),
        };
        assert_eq!(r1, PathBuf::from("/tmp/a"));
        assert_eq!(r2, PathBuf::from("/tmp/b"));
        assert!(!check);
    }

    #[test]
    fn test_diff_check_parsing() {
        let result = parse_config_from(["diff", "--check", "/tmp/a", "/tmp/b"]).unwrap();
        let (r1, r2, check) = match result {
            ParseResult::Diff {
                root1,
                root2,
                check,
            } => (root1, root2, check),
            _ => panic!("expected Diff, got {:?}", result),
        };
        assert_eq!(r1, PathBuf::from("/tmp/a"));
        assert_eq!(r2, PathBuf::from("/tmp/b"));
        assert!(check);
    }

    #[test]
    fn test_check_parsing() {
        let result = parse_config_from(["check", "/tmp/site"]).unwrap();
        match result {
            ParseResult::Check {
                root,
                verbose,
                include_remote_links,
            } => {
                assert_eq!(root, PathBuf::from("/tmp/site"));
                assert!(!verbose);
                assert!(!include_remote_links);
            }
            other => panic!("expected Check, got {:?}", other),
        }
        assert!(parse_config_from(["check"]).is_err());
        assert!(parse_config_from(["check", "/tmp/site", "/tmp/other"]).is_err());
        let result = parse_config_from(["check", "-v", "/tmp/site"]).unwrap();
        match result {
            ParseResult::Check {
                root,
                verbose,
                include_remote_links,
            } => {
                assert_eq!(root, PathBuf::from("/tmp/site"));
                assert!(verbose);
                assert!(!include_remote_links);
            }
            other => panic!("expected verbose Check, got {:?}", other),
        }
        let result = parse_config_from(["check", "--verbose", "/tmp/site"]).unwrap();
        assert!(matches!(result, ParseResult::Check { verbose: true, .. }));
        let result = parse_config_from(["check", "--include-remote-links", "/tmp/site"]).unwrap();
        assert!(matches!(
            result,
            ParseResult::Check {
                include_remote_links: true,
                ..
            }
        ));
    }

    #[test]
    fn test_diff_rejects_missing_args() {
        let err = parse_config_from(["diff", "/tmp/a"]).unwrap_err();
        assert!(
            err.contains("root2") || err.contains("expected"),
            "got: {err}"
        );
    }

    #[test]
    fn test_status_cpu_option() {
        let result = parse_config_from(["status", "/tmp/site", "--cpu"]).unwrap();
        match result {
            ParseResult::Status(root, cpu) => {
                assert_eq!(root, PathBuf::from("/tmp/site"));
                assert!(cpu);
            }
            other => panic!("expected Status, got {:?}", other),
        }

        let result = parse_config_from(["status", "--cpu", "/tmp/site"]).unwrap();
        match result {
            ParseResult::Status(_, cpu) => assert!(cpu),
            other => panic!("expected Status, got {:?}", other),
        }
    }

    #[test]
    fn test_explain_parsing() {
        let result =
            parse_config_from(["explain", "/tmp/site", "https://example.test/path?b=2&a=1"])
                .unwrap();
        match result {
            ParseResult::Explain { root, target } => {
                assert_eq!(root, PathBuf::from("/tmp/site"));
                assert_eq!(target, "https://example.test/path?b=2&a=1");
            }
            other => panic!("expected Explain, got {other:?}"),
        }
    }

    #[test]
    fn test_verify_parsing_with_page_target() {
        let result =
            parse_config_from(["verify", "/tmp/site", "--page", "about/index.html"]).unwrap();
        match result {
            ParseResult::Verify { root, page } => {
                assert_eq!(root, PathBuf::from("/tmp/site"));
                assert_eq!(page.as_deref(), Some("about/index.html"));
            }
            other => panic!("expected Verify, got {other:?}"),
        }
    }
}
