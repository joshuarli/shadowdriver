#![allow(dead_code)]

mod asset;
mod auth;
mod check;
mod chromium_telemetry;
mod cloner;
mod config;
mod control;
mod coordinator;
mod diff;
mod errors;
mod events;
mod explain;
mod export;
mod finalize;
mod help;
mod http;
mod json;
mod logging;
mod mirror;
mod mirror_policy;
mod page;
mod required;
mod robots;
mod runtime;
mod seen;
mod site;
mod sitemap;
mod sitemap_listing;
mod stats;
mod status;
mod urlx;
mod verify;

use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

use lexopt::{Arg, prelude::*};
use url::Url;

use crate::config::{ASSET_WORKERS_PER_JOB, Config, Traversal};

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
        visual_only: bool,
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
    Export(PathBuf),
    Sitemap(String),
    Help {
        command: Option<String>,
    },
}

/// Chromium browser flags parsed from the command line.
#[derive(Debug, Clone)]
pub(crate) struct BrowserFlags {
    pub(crate) binary: Option<PathBuf>,
    pub(crate) profile_root: Option<PathBuf>,
    pub(crate) control_url: Option<String>,
    pub(crate) interactive: bool,
    pub(crate) events: Option<PathBuf>,
    pub(crate) control: Option<PathBuf>,
    pub(crate) stealth: bool,
    pub(crate) debug_trace_dir: Option<PathBuf>,
    pub(crate) extensions: Vec<PathBuf>,
    pub(crate) ublock: bool,
    pub(crate) preserve_native_extensions: bool,
}

impl Default for BrowserFlags {
    fn default() -> Self {
        BrowserFlags {
            binary: None,
            profile_root: None,
            control_url: None,
            interactive: false,
            events: None,
            control: None,
            stealth: true,
            debug_trace_dir: None,
            extensions: Vec::new(),
            ublock: true,
            preserve_native_extensions: false,
        }
    }
}

fn parse_int(value: &str, name: &str, maximum: u64) -> Result<u64, String> {
    if value.is_empty() {
        return Err(format!("{name}: cannot parse integer from empty string"));
    }
    let digits = value.strip_prefix('+').unwrap_or(value);
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(format!("{name}: invalid digit found in string"));
    }
    let parsed = digits
        .parse::<u128>()
        .map_err(|_| format!("{name}: number too large to fit in target type"))?;
    if parsed > maximum as u128 {
        return Err(format!("{name}: number too large to fit in target type"));
    }
    Ok(parsed as u64)
}

fn parse_nonzero_usize(parser: &mut lexopt::Parser, name: &str) -> Result<usize, String> {
    let value = parser
        .value()
        .map_err(|e| e.to_string())?
        .to_string_lossy()
        .to_string();
    let n = parse_int(&value, name, usize::MAX as u64)? as usize;
    if n == 0 {
        return Err(format!("{name} must be at least 1"));
    }
    Ok(n)
}

fn parse_u32(parser: &mut lexopt::Parser, name: &str) -> Result<u32, String> {
    let value = parser
        .value()
        .map_err(|e| e.to_string())?
        .to_string_lossy()
        .to_string();
    Ok(parse_int(&value, name, u32::MAX as u64)? as u32)
}

fn parse_usize(parser: &mut lexopt::Parser, name: &str) -> Result<usize, String> {
    let value = parser
        .value()
        .map_err(|e| e.to_string())?
        .to_string_lossy()
        .to_string();
    Ok(parse_int(&value, name, usize::MAX as u64)? as usize)
}

fn format_arg(arg: &Arg<'_>) -> String {
    match arg {
        Arg::Short(name) => format!("-{name}"),
        Arg::Long(name) => format!("--{name}"),
        Arg::Value(value) => value.to_string_lossy().into_owned(),
    }
}

fn parse_seconds(parser: &mut lexopt::Parser, name: &str) -> Result<Duration, String> {
    let value = parser
        .value()
        .map_err(|e| e.to_string())?
        .to_string_lossy()
        .to_string();
    let secs: f64 = value
        .parse()
        .map_err(|e| format!("{name}: {e}"))?;
    if !secs.is_finite() || secs < 0.0 {
        return Err(format!("{name} must be a finite non-negative number"));
    }
    if secs == 0.0 {
        return Ok(Duration::ZERO);
    }
    Duration::try_from_secs_f64(secs)
        .map_err(|_| format!("{name}: value is too large for a duration"))
}

#[derive(Clone, Copy)]
enum EndpointSource { Stdin, Bctl }

fn read_endpoint(input: impl std::io::Read) -> Result<String, String> {
    use std::io::BufRead;
    let mut value = String::new();
    std::io::BufReader::new(input.take(8193)).read_line(&mut value)
        .map_err(|_| "cannot read DevTools endpoint")?;
    let endpoint = value.trim_end_matches(['\r', '\n']);
    if value.len() > 8192 || endpoint.chars().any(char::is_whitespace)
        || !Url::parse(endpoint).is_ok_and(|url| url.has_host() && matches!(url.scheme(), "http" | "https" | "ws" | "wss"))
    {
        return Err("invalid or missing DevTools endpoint".into());
    }
    Ok(endpoint.to_owned())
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
    grab_home: Option<PathBuf>,
    home: Option<PathBuf>,
}

impl ParseEnvironment {
    fn current() -> Self {
        Self {
            grab_home: std::env::var_os("GRAB_HOME").map(PathBuf::from),
            home: std::env::var_os("HOME").map(PathBuf::from),
        }
    }
}

fn parse_config_from_with_env<I>(args: I, env: ParseEnvironment) -> Result<ParseResult, String>
where
    I: IntoIterator,
    I::Item: Into<OsString>,
{
    parse_with_endpoint(args, env, |source| match source {
        EndpointSource::Stdin => read_endpoint(std::io::stdin().lock()),
        EndpointSource::Bctl => {
            let endpoint = std::env::var("BCTL_CDP_URL").map_err(|_| "missing BCTL_CDP_URL")?;
            if endpoint.contains(['\r', '\n']) { return Err("invalid BCTL_CDP_URL".into()); }
            read_endpoint(endpoint.as_bytes())
        }
    })
}

fn parse_with_endpoint<I>(args: I, env: ParseEnvironment, endpoint: impl FnOnce(EndpointSource) -> Result<String, String>) -> Result<ParseResult, String>
where
    I: IntoIterator,
    I::Item: Into<OsString>,
{
    let args: Vec<OsString> = args.into_iter().map(Into::into).collect();
    if args.is_empty() {
        return Ok(ParseResult::Help { command: None });
    }
    let mut cfg = Config::default();
    let mut quiet = false;
    let mut out_override = None;
    let mut browser_pages_set = false;
    let mut asset_workers_set = false;
    let mut user_agent_set = false;
    let mut flags = BrowserFlags::default();
    let mut source = None;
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
            Short('h') | Long("help") => return Ok(ParseResult::Help { command: None }),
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
                cfg.max_pages = parse_usize(&mut parser, "--max-pages")?;
            }
            Long("max-runtime") => {
                cfg.max_runtime = parse_seconds(&mut parser, "--max-runtime")?;
            }
            Short('d') | Long("max-depth") => {
                cfg.max_depth = parse_usize(&mut parser, "--max-depth")?;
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
                let megabytes = parse_usize(&mut parser, "--max-asset-mb")? as u128;
                cfg.max_asset_bytes = (megabytes * 1024 * 1024).min(u64::MAX as u128) as u64;
            }
            Long("min-asset-bytes") => {
                cfg.min_asset_bytes = parse_usize(&mut parser, "--min-asset-bytes")? as u64;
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
                let ext = format!(".{}", raw.strip_prefix('.').unwrap_or(&raw));
                cfg.accept_asset_exts.remove(&ext);
                cfg.accept_asset_exts.remove(&ext.to_uppercase());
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
            Long("subdomains") => match parser.optional_value() {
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
            },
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
            Long("interactive") => flags.interactive = true,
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
                cfg.ban_threshold = parse_u32(&mut parser, "--ban-threshold")?;
            }
            Long("max-attempts") => {
                cfg.max_attempts = parse_u32(&mut parser, "--max-attempts")?;
            }
            Long("binary") => {
                flags.binary = Some(PathBuf::from(parser.value().map_err(|e| e.to_string())?));
            }
            Long("profile-root") => {
                flags.profile_root =
                    Some(PathBuf::from(parser.value().map_err(|e| e.to_string())?));
            }
            Long("control-url") => {
                if source.is_some() { return Err("conflicting DevTools endpoint options".into()); }
                flags.control_url = Some(
                    parser
                        .value()
                        .map_err(|e| e.to_string())?
                        .to_string_lossy()
                        .to_string(),
                );
            }
            Long("control-url-stdin") => {
                if source.replace(EndpointSource::Stdin).is_some() || flags.control_url.is_some() {
                    return Err("conflicting DevTools endpoint options".into());
                }
            }
            Long("control-url-env") => {
                if source.replace(EndpointSource::Bctl).is_some() || flags.control_url.is_some() {
                    return Err("conflicting DevTools endpoint options".into());
                }
            }
            Long("events") => {
                flags.events = Some(PathBuf::from(parser.value().map_err(|e| e.to_string())?));
            }
            Long("control") => {
                flags.control = Some(PathBuf::from(parser.value().map_err(|e| e.to_string())?));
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
            Long("preserve-native-extensions") => flags.preserve_native_extensions = true,
            Value(val) => {
                // Diagnostic commands are positional subcommands; anything
                // else is the seed URL. Options may appear before or after it.
                let name = val.to_string_lossy().to_string();
                if website_args.is_empty() && name == "diff" {
                    let mut check = false;
                    let mut roots = Vec::with_capacity(2);
                    while let Some(arg) = parser.next().map_err(|e| e.to_string())? {
                        match arg {
                            Short('h') | Long("help") => {
                                return Ok(ParseResult::Help {
                                    command: Some("diff".into()),
                                });
                            }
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
                            Short('h') | Long("help") => {
                                return Ok(ParseResult::Help {
                                    command: Some("status".into()),
                                });
                            }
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
                    let mut visual_only = true;
                    while let Some(arg) = parser.next().map_err(|e| e.to_string())? {
                        match arg {
                            Short('h') | Long("help") => {
                                return Ok(ParseResult::Help {
                                    command: Some("check".into()),
                                });
                            }
                            Short('v') | Long("verbose") => verbose = true,
                            Long("include-remote-links") => include_remote_links = true,
                            Long("all-references") => visual_only = false,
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
                        visual_only,
                    });
                }
                if website_args.is_empty() && name == "explain" {
                    let mut values = Vec::with_capacity(2);
                    while let Some(arg) = parser.next().map_err(|e| e.to_string())? {
                        match arg {
                            Short('h') | Long("help") => {
                                return Ok(ParseResult::Help {
                                    command: Some("explain".into()),
                                });
                            }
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
                            Short('h') | Long("help") => {
                                return Ok(ParseResult::Help {
                                    command: Some("verify".into()),
                                });
                            }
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
                if website_args.is_empty() && (name == "export" || name == "sitemap") {
                    let expected = if name == "export" { "<rootdir> path" } else { "<website>" };
                    let mut target = None;
                    while let Some(arg) = parser.next().map_err(|e| e.to_string())? {
                        match arg {
                            Short('h') | Long("help") => {
                                return Ok(ParseResult::Help {
                                    command: Some(name.to_string()),
                                });
                            }
                            Value(value) if target.is_none() => target = Some(value),
                            arg => {
                                return Err(format!(
                                    "unexpected {name} argument '{}'",
                                    format_arg(&arg)
                                ));
                            }
                        }
                    }
                    let target = target.ok_or_else(|| format!("{name}: expected {expected}"))?;
                    return Ok(if name == "export" {
                        ParseResult::Export(PathBuf::from(target))
                    } else {
                        ParseResult::Sitemap(target.into_string().map_err(|value| {
                            format!("sitemap: website is not UTF-8: '{}'", value.to_string_lossy())
                        })?)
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
        cfg.user_agent = config::DEFAULT_USER_AGENT.to_string();
    }
    cfg.out_dir = crate::config::resolve_output_root(out_override, env.grab_home, env.home)?;
    if flags.interactive {
        cfg.headless = false;
    }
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
    if let Some(source) = source {
        if matches!(source, EndpointSource::Stdin) && flags.interactive {
            return Err("--control-url-stdin conflicts with --interactive".into());
        }
        flags.control_url = Some(endpoint(source)?);
    }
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
            visual_only,
        }) => {
            match check::check_with_options(&root, include_remote_links, visual_only) {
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
                    if let coordinator::RunError::Failed(message) = &error {
                        eprintln!("grab verify: {message}");
                        std::process::exit(1);
                    }
                    eprintln!("grab verify: interrupted");
                    error.exit();
                }
            }
            return;
        }
        Ok(ParseResult::Export(root)) => {
            let mut out = std::io::BufWriter::new(std::io::stdout().lock());
            if let Err(error) = export::export(&root, &mut out) {
                eprintln!("grab export: {error}");
                std::process::exit(1);
            }
            return;
        }
        Ok(ParseResult::Sitemap(website)) => {
            let mut out = std::io::BufWriter::new(std::io::stdout());
            match sitemap_listing::list(&website, &mut out).await {
                Ok(true) => {}
                Ok(false) => {
                    eprintln!("grab sitemap: incomplete; see the failed and truncated records");
                    std::process::exit(1);
                }
                Err(error) => {
                    eprintln!("grab sitemap: {error}");
                    std::process::exit(1);
                }
            }
            return;
        }
        Ok(ParseResult::Help { command }) => {
            match command {
                Some(command) => println!("{}", help::command_help(&command)),
                None => println!("{}", help::help()),
            }
            return;
        }
        Err(e) => {
            eprintln!("grab: {e}");
            eprintln!("Try 'grab --help' for usage.");
            std::process::exit(1);
        }
    };

    runtime::raise_open_file_limit();
    let plan = match coordinator::BatchPlan::build(seeds, cfg) {
        Ok(plan) => plan,
        Err(error) => {
            eprintln!("grab: {error}");
            std::process::exit(1);
        }
    };
    if let Err(error) = coordinator::run(plan, flags, quiet).await {
        error.exit();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_endpoint_is_bounded_and_errors_hide_input() {
        assert_eq!(read_endpoint(&b"http://fixture.localhost:9222\r\n"[..]).unwrap(), "http://fixture.localhost:9222");
        for invalid in ["", "private", "file:///private", "https://private/ bad", &format!("ws://private/{}", "x".repeat(8192))] {
            assert!(!read_endpoint(invalid.as_bytes()).unwrap_err().contains("private"));
        }
        for args in [
            &["--control-url-stdin", "--interactive", "https://example.com"][..],
            &["--control-url-env", "--control-url-stdin", "https://example.com"],
            &["--control-url-stdin", "--control-url", "private", "https://example.com"],
        ] {
            assert!(parse(args).is_err());
        }
    }

    fn env() -> ParseEnvironment {
        ParseEnvironment {
            grab_home: None,
            home: Some(PathBuf::from("/tmp/grab-home")),
        }
    }

    fn parse(args: &[&str]) -> Result<ParseResult, String> {
        parse_config_from_with_env(args.iter().map(|arg| OsString::from(*arg)), env())
    }

    #[test]
    fn bare_invocation_prints_primary_help() {
        assert!(matches!(parse(&[]).unwrap(), ParseResult::Help { command: None }));
        assert!(matches!(
            parse(&["--help"]).unwrap(),
            ParseResult::Help { command: None }
        ));
        assert!(matches!(
            parse(&["check", "--help"]).unwrap(),
            ParseResult::Help { command: Some(command) } if command == "check"
        ));
    }

    #[test]
    fn defaults_and_browser_flags_match_python() {
        let ParseResult::Run {
            seeds,
            cfg,
            browser,
            quiet,
        } = parse(&[
            "--jobs",
            "2",
            "--events",
            "/tmp/events.jsonl",
            "--control",
            "/tmp/control",
            "--no-ublock",
            "https://example.com",
        ])
        .unwrap()
        else {
            panic!("expected run");
        };
        assert_eq!(seeds.len(), 1);
        assert_eq!(cfg.workers, 2);
        assert_eq!(cfg.asset_workers, 8);
        assert_eq!(cfg.browser_pages, 2);
        assert_eq!(cfg.user_agent, config::DEFAULT_USER_AGENT);
        assert_eq!(cfg.out_dir, PathBuf::from("/tmp/grab-home/.grab"));
        assert_eq!(browser.events, Some(PathBuf::from("/tmp/events.jsonl")));
        assert_eq!(browser.control, Some(PathBuf::from("/tmp/control")));
        assert!(!browser.ublock);
        assert!(browser.stealth);
        assert!(!quiet);
    }

    #[test]
    fn interactive_forces_headed_browser_and_grab_home_appends_dot_grab() {
        let parsed = parse_config_from_with_env(
            ["--interactive", "--single", "https://example.test"]
                .into_iter()
                .map(OsString::from),
            ParseEnvironment {
                grab_home: Some(PathBuf::from("/tmp/grab-test")),
                home: Some(PathBuf::from("/tmp")),
            },
        )
        .unwrap();
        let ParseResult::Run { cfg, browser, .. } = parsed else {
            panic!("expected run");
        };
        assert!(browser.interactive);
        assert!(!cfg.headless);
        assert_eq!(cfg.out_dir, PathBuf::from("/tmp/grab-test/.grab"));
    }

    #[test]
    fn parser_errors_match_python_contract() {
        assert_eq!(
            parse(&["--timeout", "-1", "example.com"]).unwrap_err(),
            "--timeout must be a finite non-negative number"
        );
        assert_eq!(
            parse(&["--jobs", "0", "example.com"]).unwrap_err(),
            "--jobs must be at least 1"
        );
        assert_eq!(
            parse(&["--traversal", "sideways", "example.com"]).unwrap_err(),
            "--traversal must be bfs or dfs, got sideways"
        );
        assert_eq!(
            parse(&["--unknown", "example.com"]).unwrap_err(),
            "unexpected argument '--unknown'"
        );
        assert_eq!(
            parse(&["--full-update", "example.com"]).unwrap_err(),
            "--full-update requires --update"
        );
    }

    #[test]
    fn subcommands_parse_with_expected_fields() {
        assert!(matches!(
            parse(&["diff", "--check", "a", "b"]).unwrap(),
            ParseResult::Diff { check: true, .. }
        ));
        assert!(matches!(
            parse(&["status", "/root", "--cpu"]).unwrap(),
            ParseResult::Status(_, true)
        ));
        assert!(matches!(
            parse(&["check", "--all-references", "--include-remote-links", "-v", "/root"]).unwrap(),
            ParseResult::Check { verbose: true, include_remote_links: true, visual_only: false, .. }
        ));
        assert!(matches!(
            parse(&["verify", "/root", "--page", "index.html"]).unwrap(),
            ParseResult::Verify { page: Some(page), .. } if page == "index.html"
        ));
        assert!(parse(&["status"]).unwrap_err().contains("expected <rootdir>"));
    }

    fn test_env() -> ParseEnvironment {
        ParseEnvironment {
            grab_home: Some(PathBuf::from("/test/grab-home")),
            home: Some(PathBuf::from("/test/home")),
        }
    }

    fn parse_with_env(args: &[&str], env: ParseEnvironment) -> Result<ParseResult, String> {
        parse_config_from_with_env(args.iter().map(|arg| OsString::from(*arg)), env)
    }

    fn parse_test(args: &[&str]) -> Result<ParseResult, String> {
        parse_with_env(args, test_env())
    }

    fn usage_error_test(args: &[&str]) -> String {
        parse_test(args).unwrap_err()
    }

    fn run_test(args: &[&str]) -> (Vec<url::Url>, Config, BrowserFlags, bool) {
        match parse_test(args).unwrap() {
            ParseResult::Run {
                seeds,
                cfg,
                browser,
                quiet,
            } => (seeds, *cfg, browser, quiet),
            other => panic!("expected a run config, got {other:?}"),
        }
    }

    fn single_run(args: &[&str]) -> (url::Url, Config, BrowserFlags, bool) {
        let (mut seeds, cfg, browser, quiet) = run_test(args);
        assert_eq!(seeds.len(), 1, "single-site test helper");
        (seeds.remove(0), cfg, browser, quiet)
    }

    fn parse_run_test(args: &[&str]) -> (Vec<url::Url>, Config) {
        let (seeds, cfg, _, _) = run_test(args);
        (seeds, cfg)
    }

    #[test]
    fn test_help_does_not_require_url() {
        assert!(matches!(
            parse_test(&["--help"]).unwrap(),
            ParseResult::Help { command: None }
        ));
        assert!(matches!(
            parse_test(&["-h"]).unwrap(),
            ParseResult::Help { command: None }
        ));
        assert!(help::help().contains("-j, --jobs N"));
        assert!(help::help().contains(
            "grab check [--all-references] [--include-remote-links] [-v|--verbose] <rootdir>"
        ));
    }

    #[test]
    fn test_jobs_sets_all_worker_counts() {
        let (_, cfg, _, _) = single_run(&["-j", "7", "https://example.com"]);
        assert_eq!(
            (cfg.workers, cfg.asset_workers, cfg.browser_pages),
            (7, 28, 7)
        );
        let (_, cfg, _, _) = single_run(&["-j", "1", "https://example.com"]);
        assert_eq!(
            (cfg.workers, cfg.asset_workers, cfg.browser_pages),
            (1, 4, 1)
        );
    }

    #[test]
    fn test_jobs_overflow_is_checked() {
        assert_eq!(
            usage_error_test(&["-j", "18446744073709551615", "https://example.com"]),
            "--jobs 18446744073709551615 makes per-website asset worker count overflow"
        );
        assert_eq!(
            usage_error_test(&["-j", "18446744073709551616", "https://example.com"]),
            "--jobs: number too large to fit in target type"
        );
    }

    #[test]
    fn test_specific_worker_flags_can_override_jobs() {
        let (_, cfg, _, _) = single_run(&[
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
        assert_eq!(
            (cfg.workers, cfg.asset_workers, cfg.browser_pages),
            (3, 4, 2)
        );
        let (_, cfg, _, _) = single_run(&["--page-workers", "3", "https://example.com"]);
        assert_eq!(cfg.workers, 3);
    }

    #[test]
    fn test_explicit_browser_pages_survives_later_jobs() {
        let (_, cfg, _, _) =
            single_run(&["--browser-pages", "5", "-j", "7", "https://example.com"]);
        assert_eq!(cfg.workers, 7);
        assert_eq!(cfg.browser_pages, 5);
    }

    #[test]
    fn test_explicit_asset_workers_survives_later_jobs() {
        let (_, cfg, _, _) =
            single_run(&["--asset-workers", "5", "-j", "7", "https://example.com"]);
        assert_eq!(cfg.workers, 7);
        assert_eq!(cfg.asset_workers, 5);
        assert_eq!(cfg.browser_pages, 7);
    }

    #[test]
    fn test_parse_advertised_options() {
        let (seed, cfg, _, quiet) = single_run(&[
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
        assert_eq!(seed.to_string(), "https://example.com/");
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
    fn test_remaining_documented_options() {
        let (seed, cfg, _, _) = single_run(&[
            "--max-attempts",
            "4",
            "--ban-threshold",
            "0",
            "--single",
            "--retry-failed",
            "--http-only",
            "--no-strip-www",
            "--no-sort-query",
            "--no-crawl-up",
            "--no-crawl-down",
            "--no-crawl-same",
            "--min-asset-bytes",
            "64",
            "--locale",
            "de-DE",
            "--timezone",
            "Europe/Berlin",
            "--log-level",
            "warn",
            "example.com",
        ]);
        assert_eq!(seed.to_string(), "http://example.com/");
        assert_eq!(cfg.max_attempts, 4);
        assert_eq!(cfg.ban_threshold, 0);
        assert!(cfg.single);
        assert!(cfg.retry_failed);
        assert!(cfg.http_only);
        assert!(!cfg.strip_www);
        assert!(!cfg.sort_query);
        assert!(!cfg.crawl_up);
        assert!(!cfg.crawl_down);
        assert!(!cfg.crawl_same);
        assert_eq!(cfg.min_asset_bytes, 64);
        assert_eq!(cfg.browser_locale, "de-DE");
        assert_eq!(cfg.browser_timezone, "Europe/Berlin");
        assert_eq!(cfg.log_level.as_deref(), Some("warn"));
    }

    #[test]
    fn test_log_level_is_validated() {
        for level in ["trace", "debug", "info", "warn", "error"] {
            let (_, cfg, _, _) = single_run(&["--log-level", level, "https://example.com"]);
            assert_eq!(cfg.log_level.as_deref(), Some(level));
        }
        assert_eq!(
            usage_error_test(&["--log-level", "verbose", "https://example.com"]),
            "--log-level must be trace, debug, info, warn, or error, got verbose"
        );
    }

    #[test]
    fn test_exclude_and_extension_are_repeatable_and_ordered() {
        let (_, cfg, flags, _) = single_run(&[
            "--exclude",
            "/a",
            "--exclude",
            "/b",
            "--extension",
            "/tmp/a",
            "--extension",
            "/tmp/b",
            "https://example.com",
        ]);
        assert_eq!(cfg.exclude_paths, vec!["/a", "/b"]);
        assert_eq!(
            flags.extensions,
            vec![PathBuf::from("/tmp/a"), PathBuf::from("/tmp/b")]
        );
    }

    #[test]
    fn test_keep_media_and_skip_ext_edit_the_accept_set() {
        let (_, cfg, _, _) = single_run(&["--keep-media", "https://example.com"]);
        for ext in [".mp4", ".MP4", ".mp3"] {
            assert!(cfg.accept_asset_exts.contains(ext));
        }
        for ext in [".png", "png"] {
            let (_, cfg, _, _) = single_run(&["--skip-ext", ext, "https://example.com"]);
            assert!(!cfg.accept_asset_exts.contains(".png"));
            assert!(!cfg.accept_asset_exts.contains(".PNG"));
        }
        let (_, cfg, _, _) = single_run(&["--skip-ext", ".PNG", "https://example.com"]);
        assert!(!cfg.accept_asset_exts.contains(".PNG"));
        assert!(cfg.accept_asset_exts.contains(".png"));
    }

    #[test]
    fn test_update_options() {
        let (_, cfg, _, _) = single_run(&["--update", "--full-update", "https://example.com"]);
        assert!(cfg.update);
        assert!(cfg.full_update);
    }

    #[test]
    fn test_update_options_reject_invalid_combinations() {
        let cases: [&[&str]; 7] = [
            &["--full-update", "https://example.com"],
            &["--update", "--no-resume", "https://example.com"],
            &["--update", "--refresh", "https://example.com"],
            &["--update", "--force", "https://example.com"],
            &["--full-update", "--refresh", "https://example.com"],
            &["--full-update", "--force", "https://example.com"],
            &["--full-update", "--no-resume", "https://example.com"],
        ];
        for args in cases {
            assert!(parse_test(args).is_err(), "{args:?}");
        }
    }

    #[test]
    fn test_update_validation_messages_and_order() {
        assert_eq!(
            usage_error_test(&["--full-update", "https://example.com"]),
            "--full-update requires --update"
        );
        assert_eq!(
            usage_error_test(&["--full-update", "--refresh", "https://example.com"]),
            "--full-update requires --update"
        );
        assert_eq!(
            usage_error_test(&["--update", "--no-resume", "https://example.com"]),
            "--update requires resume state; remove --no-resume"
        );
        assert_eq!(
            usage_error_test(&["--update", "--refresh", "https://example.com"]),
            "--update cannot be combined with --refresh"
        );
        assert_eq!(
            usage_error_test(&["--update", "--force", "https://example.com"]),
            "--update cannot be combined with --force"
        );
    }

    #[test]
    fn test_output_root_errors_precede_update_validation() {
        let missing_env = ParseEnvironment {
            grab_home: None,
            home: None,
        };
        assert_eq!(
            usage_error_test_with_env(&["--full-update", "https://example.com"], missing_env),
            "no output root: use --out, set GRAB_HOME, or set HOME"
        );
        assert_eq!(
            usage_error_test(&["--full-update", "-o", "", "https://example.com"]),
            "--out directory must not be empty"
        );
    }

    fn usage_error_test_with_env(args: &[&str], env: ParseEnvironment) -> String {
        parse_with_env(args, env).unwrap_err()
    }

    #[test]
    fn test_out_precedence_in_the_parser() {
        let (_, cfg, _, _) = single_run(&["-o", "/explicit", "https://example.com"]);
        assert_eq!(cfg.out_dir, PathBuf::from("/explicit"));
        let (_, cfg, _, _) = single_run(&["https://example.com"]);
        assert_eq!(cfg.out_dir, PathBuf::from("/test/grab-home/.grab"));
        let fresh_env = ParseEnvironment {
            grab_home: None,
            home: Some(PathBuf::from("/home/user")),
        };
        let ParseResult::Run { cfg, .. } =
            parse_with_env(&["https://example.com"], fresh_env).unwrap()
        else {
            panic!("expected a run config");
        };
        assert_eq!(cfg.out_dir, PathBuf::from("/home/user/.grab"));
    }

    #[test]
    fn test_website_required_before_output_root_is_resolved() {
        assert_eq!(
            usage_error_test(&["--quiet"]),
            "at least one WEBSITE is required (try 'grab --help')"
        );
        let missing_env = ParseEnvironment {
            grab_home: None,
            home: None,
        };
        assert_eq!(
            usage_error_test_with_env(&["--quiet"], missing_env),
            "at least one WEBSITE is required (try 'grab --help')"
        );
    }

    #[test]
    fn test_bare_invocation_is_help() {
        assert!(matches!(
            parse_test(&[]).unwrap(),
            ParseResult::Help { command: None }
        ));
        let missing_env = ParseEnvironment {
            grab_home: None,
            home: None,
        };
        assert!(matches!(
            parse_with_env(&[], missing_env).unwrap(),
            ParseResult::Help { command: None }
        ));
    }

    #[test]
    fn test_subdomains_csv_list() {
        let (_, cfg, _, _) = single_run(&["--subdomains=foo,bar,baz.qux", "https://example.com"]);
        assert_eq!(
            cfg.subdomains,
            urlx::Subdomains::Some(vec![
                "foo".to_string(),
                "bar".to_string(),
                "baz.qux".to_string()
            ])
        );
    }

    #[test]
    fn test_subdomains_no_args_is_all() {
        let (_, cfg, _, _) = single_run(&["--subdomains", "https://example.com"]);
        assert_eq!(cfg.subdomains, urlx::Subdomains::All);
        let (_, cfg, _, _) = single_run(&["https://example.com"]);
        assert_eq!(cfg.subdomains, urlx::Subdomains::All);
    }

    #[test]
    fn test_subdomains_trims_and_drops_empty_entries() {
        let (_, cfg, _, _) = single_run(&["--subdomains=a, b ,,c", "https://example.com"]);
        assert_eq!(
            cfg.subdomains,
            urlx::Subdomains::Some(vec!["a".to_string(), "b".to_string(), "c".to_string()])
        );
        let (_, cfg, _, _) = single_run(&["--subdomains=", "https://example.com"]);
        assert_eq!(cfg.subdomains, urlx::Subdomains::All);
        let (_, cfg, _, _) = single_run(&["--subdomains=,", "https://example.com"]);
        assert_eq!(cfg.subdomains, urlx::Subdomains::All);
    }

    #[test]
    fn test_rejects_invalid_cli_values() {
        let cases: [(&[&str], &str); 15] = [
            (&["-j", "0", "https://example.com"], "--jobs"),
            (&["--jobs", "0", "https://example.com"], "--jobs"),
            (&["--workers", "0", "https://example.com"], "--workers"),
            (&["--page-workers", "0", "https://example.com"], "--page-workers"),
            (&["--asset-workers", "0", "https://example.com"], "--asset-workers"),
            (&["--browser-pages", "0", "https://example.com"], "--browser-pages"),
            (&["--timeout=-1", "https://example.com"], "--timeout"),
            (&["--max-runtime=-1", "https://example.com"], "--max-runtime"),
            (&["--traversal", "sideways", "https://example.com"], "--traversal"),
            (&["-p", "x", "https://example.com"], "--max-pages"),
            (&["-d", "-1", "https://example.com"], "--max-depth"),
            (&["--max-asset-mb", "x", "https://example.com"], "--max-asset-mb"),
            (&["--min-asset-bytes", "x", "https://example.com"], "--min-asset-bytes"),
            (&["--ban-threshold", "x", "https://example.com"], "--ban-threshold"),
            (&["--max-attempts", "x", "https://example.com"], "--max-attempts"),
        ];
        for (args, needle) in cases {
            let message = usage_error_test(args);
            assert!(message.contains(needle), "{args:?}: {message}");
        }
    }

    #[test]
    fn test_seconds_options_reject_non_finite_and_negative_values() {
        for option in ["--timeout", "--settle", "--render-timeout", "--max-runtime"] {
            for bad in ["nan", "inf", "-inf", "1e400"] {
                let message = usage_error_test(&[option, bad, "https://example.com"]);
                assert!(
                    message.contains("finite non-negative"),
                    "{option} {bad}: {message}"
                );
            }
            let message = usage_error_test(&[option, "-0.5", "https://example.com"]);
            assert!(message.contains("finite non-negative"), "{option}: {message}");
        }
        for (value, expected) in [("1e3", Duration::from_secs(1000)), (".5", Duration::from_millis(500))] {
            let (_, cfg, _, _) = single_run(&["--timeout", value, "https://example.com"]);
            assert_eq!(cfg.timeout, expected);
        }
    }

    #[test]
    fn test_max_asset_mb_is_bytes() {
        let (_, cfg, _, _) = single_run(&["--max-asset-mb", "0", "https://example.com"]);
        assert_eq!(cfg.max_asset_bytes, 0);
        let (_, cfg, _, _) = single_run(&["--max-asset-mb", "1", "https://example.com"]);
        assert_eq!(cfg.max_asset_bytes, 1024 * 1024);
    }

    #[test]
    fn test_user_agent_flag_tracking() {
        let (_, cfg, _, _) = single_run(&["https://example.com"]);
        assert_eq!(cfg.user_agent, config::DEFAULT_USER_AGENT);
        let (_, cfg, _, _) = single_run(&["--user-agent", "grab-test", "https://example.com"]);
        assert_eq!(cfg.user_agent, "grab-test");
        let (_, cfg, _, _) = single_run(&["--user-agent", "", "https://example.com"]);
        assert_eq!(cfg.user_agent, "");
    }

    #[test]
    fn test_multi_website_parser_retains_order_and_applies_interspersed_options_once() {
        let ParseResult::Run { seeds, cfg, .. } = parse_test(&[
            "-j4",
            "https://a.example",
            "--max-pages",
            "50",
            "https://b.example",
            "--max-depth",
            "3",
            "https://c.example",
        ])
        .unwrap()
        else {
            panic!("expected crawl parse result");
        };
        assert_eq!(
            seeds.iter().map(ToString::to_string).collect::<Vec<_>>(),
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
    fn test_multi_website_parser_reports_a_later_invalid_value_and_requires_one_site() {
        let message = usage_error_test(&["https://a.example", "not a website"]);
        assert!(message.contains("not a website"), "{message}");
        assert!(message.contains("invalid website"), "{message}");
        assert!(usage_error_test(&["--quiet"]).contains("at least one WEBSITE"));
    }

    #[test]
    fn test_parsing_affecting_options_apply_after_every_website_argument() {
        let cases: [(&[&str], &[&str]); 3] = [
            (
                &["--http-only", "a.example", "b.example"],
                &["a.example", "b.example", "--http-only"],
            ),
            (
                &["--no-strip-www", "https://www.example.com", "https://example.com"],
                &["https://www.example.com", "https://example.com", "--no-strip-www"],
            ),
            (
                &["--no-sort-query", "a.example/?b=2&a=1", "b.example"],
                &["a.example/?b=2&a=1", "b.example", "--no-sort-query"],
            ),
        ];
        for (before, after) in cases {
            let (before_seeds, before_cfg) = parse_run_test(before);
            let (after_seeds, after_cfg) = parse_run_test(after);
            assert_eq!(before_seeds, after_seeds);
            assert_eq!(before_cfg.http_only, after_cfg.http_only);
            assert_eq!(before_cfg.strip_www, after_cfg.strip_www);
            assert_eq!(before_cfg.sort_query, after_cfg.sort_query);
        }
    }

    #[test]
    fn test_website_canonicalization_follows_the_final_flags() {
        let (seeds, _) = parse_run_test(&[
            "--no-strip-www",
            "https://www.example.com",
            "https://example.com",
        ]);
        assert_eq!(
            seeds.iter().map(ToString::to_string).collect::<Vec<_>>(),
            vec!["https://www.example.com/", "https://example.com/"]
        );
        let (seeds, _) = parse_run_test(&["https://www.example.com", "https://example.com"]);
        assert_eq!(
            seeds.iter().map(ToString::to_string).collect::<Vec<_>>(),
            vec!["https://example.com/", "https://example.com/"]
        );
    }

    #[test]
    fn test_parse_browser_flags() {
        let (_, _, flags, _) = single_run(&[
            "--binary",
            "/tmp/chromium",
            "--profile-root",
            "/tmp/grab-profile",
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
            "--preserve-native-extensions",
            "https://example.com",
        ]);
        assert_eq!(flags.binary, Some(PathBuf::from("/tmp/chromium")));
        assert_eq!(flags.profile_root, Some(PathBuf::from("/tmp/grab-profile")));
        assert_eq!(flags.control_url.as_deref(), Some("http://127.0.0.1:9222"));
        assert!(!flags.stealth);
        assert_eq!(flags.debug_trace_dir, Some(PathBuf::from("/tmp/grab-trace")));
        assert_eq!(
            flags.extensions,
            vec![PathBuf::from("/tmp/ext-a"), PathBuf::from("/tmp/ext-b")]
        );
        assert!(!flags.ublock);
        assert!(flags.preserve_native_extensions);
    }

    #[test]
    fn test_unknown_option_is_rejected() {
        assert_eq!(
            usage_error_test(&["--no-such-flag", "https://example.com"]),
            "unexpected argument '--no-such-flag'"
        );
        assert_eq!(
            usage_error_test(&["-Z", "https://example.com"]),
            "unexpected argument '-Z'"
        );
    }

    #[test]
    fn test_attached_and_clustered_values() {
        let (_, cfg, _, _) = single_run(&["-j4", "https://example.com"]);
        assert_eq!(cfg.workers, 4);
        let (_, cfg, _, _) = single_run(&["-j=4", "https://example.com"]);
        assert_eq!(cfg.workers, 4);
        let (_, cfg, _, _) = single_run(&["-o/tmp/out", "https://example.com"]);
        assert_eq!(cfg.out_dir, PathBuf::from("/tmp/out"));
        let (_, cfg, _, _) = single_run(&["-o=/tmp/out", "https://example.com"]);
        assert_eq!(cfg.out_dir, PathBuf::from("/tmp/out"));
        let (_, cfg, _, _) = single_run(&["--out=/tmp/out", "https://example.com"]);
        assert_eq!(cfg.out_dir, PathBuf::from("/tmp/out"));
        let (_, cfg, _, _) = single_run(&["--out", "/tmp/out", "https://example.com"]);
        assert_eq!(cfg.out_dir, PathBuf::from("/tmp/out"));
    }

    #[test]
    fn test_clustered_short_flags() {
        let (_, cfg, _, quiet) = single_run(&["-fq", "https://example.com"]);
        assert!(cfg.force);
        assert!(quiet);
        let (_, cfg, _, quiet) = single_run(&["-qf", "https://example.com"]);
        assert!(cfg.force);
        assert!(quiet);
    }

    #[test]
    fn test_values_are_taken_even_when_they_look_like_options() {
        assert_eq!(
            usage_error_test(&["--timeout", "-1", "https://example.com"]),
            "--timeout must be a finite non-negative number"
        );
        let (_, cfg, _, _) = single_run(&["--user-agent", "--force", "https://example.com"]);
        assert_eq!(cfg.user_agent, "--force");
        assert!(!cfg.force);
    }

    #[test]
    fn test_double_dash_ends_option_parsing() {
        let (seed, cfg, _, _) = single_run(&["-q", "--", "https://example.com"]);
        assert_eq!(seed.to_string(), "https://example.com/");
        assert!(!cfg.respect_robots);
        let ParseResult::Run { seeds, cfg, .. } =
            parse_test(&["--", "--force", "https://example.com"]).unwrap()
        else {
            panic!("expected run");
        };
        assert!(!cfg.force);
        assert_eq!(seeds.len(), 2);
    }

    #[test]
    fn test_missing_values_and_unexpected_values() {
        assert_eq!(
            usage_error_test(&["--out"]),
            "missing argument for option '--out'"
        );
        assert_eq!(
            usage_error_test(&["-o"]),
            "missing argument for option '-o'"
        );
        assert_eq!(
            usage_error_test(&["-j"]),
            "missing argument for option '-j'"
        );
        assert_eq!(
            usage_error_test(&["--force=x", "https://example.com"]),
            "unexpected argument for option '--force': \"x\""
        );
        assert_eq!(
            usage_error_test(&["-f=x", "https://example.com"]),
            "unexpected argument for option '-f': \"x\""
        );
        assert_eq!(
            usage_error_test(&["-f=a\nb", "https://example.com"]),
            "unexpected argument for option '-f': \"a\\nb\""
        );
    }

    #[test]
    fn test_bare_dash_is_a_value() {
        assert!(matches!(
            parse_test(&["-"]).unwrap(),
            ParseResult::Run { .. }
        ));
        assert!(usage_error_test(&[""]).contains("invalid website ''"));
    }

    #[test]
    fn test_help_short_circuits_the_rest_of_the_command_line() {
        assert!(matches!(
            parse_test(&["--help", "--force", "not a website"]).unwrap(),
            ParseResult::Help { command: None }
        ));
        assert!(matches!(
            parse_test(&["-h", "extra"]).unwrap(),
            ParseResult::Help { command: None }
        ));
        assert_eq!(
            usage_error_test(&["--bogus", "--help"]),
            "unexpected argument '--bogus'"
        );
    }

    #[test]
    fn test_diff_parsing() {
        let ParseResult::Diff {
            root1,
            root2,
            check,
        } = parse_test(&["diff", "/tmp/a", "/tmp/b"]).unwrap()
        else {
            panic!("expected diff");
        };
        assert_eq!(root1, PathBuf::from("/tmp/a"));
        assert_eq!(root2, PathBuf::from("/tmp/b"));
        assert!(!check);
    }

    #[test]
    fn test_diff_check_parsing() {
        let ParseResult::Diff {
            root1,
            root2,
            check,
        } = parse_test(&["diff", "--check", "/tmp/a", "/tmp/b"]).unwrap()
        else {
            panic!("expected diff");
        };
        assert_eq!(root1, PathBuf::from("/tmp/a"));
        assert_eq!(root2, PathBuf::from("/tmp/b"));
        assert!(check);
    }

    #[test]
    fn test_diff_rejects_missing_or_extra_args() {
        assert_eq!(
            usage_error_test(&["diff", "/tmp/a"]),
            "diff: expected <root2> path"
        );
        assert_eq!(
            usage_error_test(&["diff"]),
            "diff: expected <root1> path"
        );
        assert_eq!(
            usage_error_test(&["diff", "/tmp/a", "/tmp/b", "/tmp/c"]),
            "diff: expected exactly two root paths"
        );
    }

    #[test]
    fn test_diff_rejects_options_it_does_not_know() {
        assert_eq!(
            usage_error_test(&["diff", "--verbose", "/tmp/a", "/tmp/b"]),
            "unexpected diff argument '--verbose'"
        );
    }

    #[test]
    fn test_check_parsing() {
        let ParseResult::Check {
            root,
            verbose,
            include_remote_links,
            visual_only,
        } = parse_test(&["check", "/tmp/site"]).unwrap()
        else {
            panic!("expected check");
        };
        assert_eq!(root, PathBuf::from("/tmp/site"));
        assert!(!verbose);
        assert!(!include_remote_links);
        assert!(visual_only);
        assert_eq!(
            usage_error_test(&["check"]),
            "check: expected <rootdir> path"
        );
        assert_eq!(
            usage_error_test(&["check", "/tmp/site", "/tmp/other"]),
            "unexpected check argument '/tmp/other'"
        );
        for flag in ["-v", "--verbose"] {
            let ParseResult::Check { verbose, .. } = parse_test(&["check", flag, "/tmp/site"]).unwrap()
            else {
                panic!("expected check");
            };
            assert!(verbose);
        }
        let ParseResult::Check {
            verbose,
            include_remote_links,
            ..
        } = parse_test(&["check", "--include-remote-links", "/tmp/site"]).unwrap()
        else {
            panic!("expected check");
        };
        assert!(!verbose);
        assert!(include_remote_links);
        let ParseResult::Check { visual_only, .. } =
            parse_test(&["check", "--all-references", "/tmp/site"]).unwrap()
        else {
            panic!("expected check");
        };
        assert!(!visual_only);
    }

    #[test]
    fn test_status_cpu_option() {
        for args in [
            &["status", "/tmp/site", "--cpu"][..],
            &["status", "--cpu", "/tmp/site"][..],
        ] {
            let ParseResult::Status(root, cpu) = parse_test(args).unwrap() else {
                panic!("expected status");
            };
            assert_eq!(root, PathBuf::from("/tmp/site"));
            assert!(cpu);
        }
        let ParseResult::Status(_, cpu) = parse_test(&["status", "/tmp/site"]).unwrap() else {
            panic!("expected status");
        };
        assert!(!cpu);
        assert_eq!(
            usage_error_test(&["status"]),
            "status: expected <rootdir> path"
        );
        assert_eq!(
            usage_error_test(&["status", "/tmp/a", "/tmp/b"]),
            "unexpected status argument '/tmp/b'"
        );
    }

    #[test]
    fn test_explain_parsing() {
        let ParseResult::Explain { root, target } =
            parse_test(&["explain", "/tmp/site", "https://example.test/path?b=2&a=1"]).unwrap()
        else {
            panic!("expected explain");
        };
        assert_eq!(root, PathBuf::from("/tmp/site"));
        assert_eq!(target, "https://example.test/path?b=2&a=1");
        assert_eq!(
            usage_error_test(&["explain", "/tmp/site"]),
            "explain: expected <rootdir> <url-or-key>"
        );
        assert_eq!(
            usage_error_test(&["explain", "/tmp/site", "a", "b"]),
            "explain: expected <rootdir> <url-or-key>"
        );
        assert_eq!(
            usage_error_test(&["explain", "--page", "/tmp/site", "key"]),
            "unexpected explain argument '--page'"
        );
    }

    #[test]
    fn test_verify_parsing_with_page_target() {
        let ParseResult::Verify { root, page } =
            parse_test(&["verify", "/tmp/site", "--page", "about/index.html"]).unwrap()
        else {
            panic!("expected verify");
        };
        assert_eq!(root, PathBuf::from("/tmp/site"));
        assert_eq!(page.as_deref(), Some("about/index.html"));
        let ParseResult::Verify { page, .. } = parse_test(&["verify", "/tmp/site"]).unwrap() else {
            panic!("expected verify");
        };
        assert_eq!(page, None);
        assert_eq!(
            usage_error_test(&["verify"]),
            "verify: expected <rootdir> path"
        );
        assert_eq!(
            usage_error_test(&["verify", "--page", "a", "--page", "b"]),
            "unexpected verify argument '--page'"
        );
    }

    #[test]
    fn test_subcommand_names_only_dispatch_as_the_first_positional() {
        let ParseResult::Run { seeds, .. } = parse_test(&["https://example.com", "diff"]).unwrap()
        else {
            panic!("expected run");
        };
        assert_eq!(seeds.len(), 2);
        assert!(
            usage_error_test(&["https://example.com", "not a website"])
                .starts_with("invalid website")
        );
    }

    #[test]
    fn test_subcommand_trailing_options_are_rejected() {
        assert_eq!(
            usage_error_test(&["status", "/tmp/site", "--verbose"]),
            "unexpected status argument '--verbose'"
        );
        assert_eq!(
            usage_error_test(&["status", "-q", "/tmp/site"]),
            "unexpected status argument '-q'"
        );
        assert_eq!(
            usage_error_test(&["check", "--cpu", "/tmp/site"]),
            "unexpected check argument '--cpu'"
        );
        assert_eq!(
            usage_error_test(&["diff", "-q", "/tmp/a", "/tmp/b"]),
            "unexpected diff argument '-q'"
        );
        assert_eq!(
            usage_error_test(&["verify", "/tmp/site", "--force"]),
            "unexpected verify argument '--force'"
        );
    }

    fn all_help_options() -> Vec<&'static help::Option> {
        let mut options = Vec::new();
        for (_, group) in help::OPTION_GROUPS {
            options.extend(group.iter());
        }
        for command in help::COMMANDS {
            options.extend(command.options.iter());
        }
        options
    }

    #[test]
    fn test_every_example_parses_with_the_real_parser() {
        let commands = std::iter::once(&help::CRAWL).chain(help::COMMANDS.iter());
        for command in commands {
            let mut words = command.example.split_whitespace();
            assert_eq!(words.next(), Some("grab"));
            let args: Vec<&str> = words.collect();
            let result = parse_test(&args).unwrap();
            match command.name {
                "" => assert!(matches!(result, ParseResult::Run { .. }), "{}", command.example),
                "diff" => assert!(matches!(result, ParseResult::Diff { .. }), "{}", command.example),
                "check" => assert!(matches!(result, ParseResult::Check { .. }), "{}", command.example),
                "status" => assert!(matches!(result, ParseResult::Status(..)), "{}", command.example),
                "explain" => assert!(matches!(result, ParseResult::Explain { .. }), "{}", command.example),
                "verify" => assert!(matches!(result, ParseResult::Verify { .. }), "{}", command.example),
                "export" => assert!(matches!(result, ParseResult::Export(..)), "{}", command.example),
                "sitemap" => assert!(matches!(result, ParseResult::Sitemap(..)), "{}", command.example),
                other => panic!("unexpected command {other}"),
            }
        }
    }

    #[test]
    fn test_declared_options_are_exactly_the_options_the_parser_matches() {
        let source = include_str!("main.rs");
        let long_re = regex_lite::Regex::new(r#"Long\("([^"]+)"\)"#).unwrap();
        let short_re = regex_lite::Regex::new(r"Short\('([^']+)'\)").unwrap();
        let parser_longs: std::collections::BTreeSet<String> = long_re
            .captures_iter(source)
            .map(|captures| captures[1].to_string())
            .collect();
        let parser_shorts: std::collections::BTreeSet<String> = short_re
            .captures_iter(source)
            .map(|captures| captures[1].to_string())
            .collect();
        let mut declared_longs = std::collections::BTreeSet::new();
        let mut declared_shorts = std::collections::BTreeSet::new();
        for option in all_help_options() {
            declared_longs.insert(option.long.to_string());
            for alias in option.aliases {
                declared_longs.insert((*alias).to_string());
            }
            if let Some(short) = option.short {
                declared_shorts.insert(short.to_string());
            }
        }
        assert_eq!(parser_longs, declared_longs);
        assert_eq!(parser_shorts, declared_shorts);
    }

    #[test]
    fn test_option_names_are_unique_within_each_scope() {
        let top_level: Vec<&help::Option> = help::OPTION_GROUPS
            .iter()
            .flat_map(|(_, options)| options.iter())
            .collect();
        let commands = help::COMMANDS.iter().map(|command| command.options.iter().collect::<Vec<_>>());
        for options in std::iter::once(top_level).chain(commands) {
            let longs: Vec<&str> = options
                .iter()
                .flat_map(|option| std::iter::once(option.long).chain(option.aliases.iter().copied()))
                .collect();
            let long_set: std::collections::BTreeSet<&str> = longs.iter().copied().collect();
            assert_eq!(longs.len(), long_set.len());
            let shorts: Vec<char> = options.iter().filter_map(|option| option.short).collect();
            let short_set: std::collections::BTreeSet<char> = shorts.iter().copied().collect();
            assert_eq!(shorts.len(), short_set.len());
        }
    }

    #[test]
    fn test_each_command_has_one_description_and_every_option_and_argument_has_help() {
        for command in std::iter::once(&help::CRAWL).chain(help::COMMANDS.iter()) {
            assert!(!command.summary.trim().is_empty());
            assert!(command.example.starts_with("grab"));
            assert!(command.arguments.iter().all(|argument| !argument.help.trim().is_empty()));
        }
        assert!(all_help_options().iter().all(|option| !option.help.trim().is_empty()));
        let names: std::collections::BTreeSet<&str> =
            help::COMMANDS.iter().map(|command| command.name).collect();
        assert_eq!(names.len(), help::COMMANDS.len());
    }

    #[test]
    fn test_every_documented_option_is_accepted_by_the_parser() {
        let samples: [(&str, &str); 13] = [
            ("N", "3"),
            ("SECS", "2"),
            ("DIR", "/tmp/x"),
            ("FILE", "/tmp/x"),
            ("PATH", "/tmp/x"),
            ("LEVEL", "info"),
            ("bfs|dfs", "dfs"),
            ("EXT", "iso"),
            ("UA", "agent"),
            ("LOCALE", "en-US"),
            ("ID", "UTC"),
            ("URL", "http://127.0.0.1:9222"),
            ("[=LIST]", ""),
        ];
        for (_, group) in help::OPTION_GROUPS {
            for option in *group {
                if option.long == "help" {
                    continue;
                }
                let mut args: Vec<String> = vec![format!("--{}", option.long)];
                if let Some(value) = option.value
                    && !value.starts_with("[=")
                {
                    args.push(
                        samples
                            .iter()
                            .find(|(name, _)| *name == value)
                            .map(|(_, sample)| (*sample).to_string())
                            .unwrap(),
                    );
                }
                if option.long == "full-update" {
                    args.push("--update".to_string());
                }
                args.push("https://example.com".to_string());
                let result = parse_with_endpoint(
                    args.into_iter().map(OsString::from),
                    test_env(),
                    |source| {
                        assert_eq!(option.long, match source {
                            EndpointSource::Stdin => "control-url-stdin",
                            EndpointSource::Bctl => "control-url-env",
                        });
                        read_endpoint(&b"http://127.0.0.1:9222\n"[..])
                    },
                );
                assert!(
                    matches!(result, Ok(ParseResult::Run { .. })),
                    "{}: {result:?}",
                    option.long
                );
            }
        }
    }

    #[test]
    fn test_primary_help_is_a_complete_reference_in_a_fixed_order() {
        let text = help::help();
        let markers = [
            "Usage: grab [OPTIONS] <WEBSITE>...",
            "\nArguments:\n",
            "\nOptions:\n",
            "\nAdvanced:\n",
            "\nBrowser options:\n",
            "\nCommands:\n",
            "\nEnvironment:\n",
            "\nExit codes:",
            "\nExamples:\n",
            "Maintained by Joshua Li: https://github.com/joshuarli/shadowdriver",
        ];
        let positions: Vec<usize> = markers.iter().map(|marker| text.find(marker).unwrap()).collect();
        let mut sorted = positions.clone();
        sorted.sort_unstable();
        assert_eq!(positions, sorted);
        for option in all_help_options() {
            assert!(text.contains(&format!("--{}", option.long)), "{}", option.long);
        }
        for command in help::COMMANDS {
            assert!(text.contains(&command.usage()), "{}", command.name);
            assert!(text.contains(command.summary), "{}", command.name);
            assert!(text.contains(command.example), "{}", command.name);
            for argument in command.arguments {
                assert!(text.contains(&argument.usage()), "{}", argument.name);
            }
        }
        assert!(text.contains(help::CRAWL.example));
        for (name, _) in help::ENVIRONMENT {
            assert!(text.contains(name), "{name}");
        }
    }

    #[test]
    fn test_primary_help_ends_with_the_footer_exactly_once() {
        let text = help::help();
        assert!(text.ends_with(help::FOOTER));
        let maintainer = "Maintained by Joshua Li: https://github.com/joshuarli/shadowdriver";
        assert_eq!(text.matches(maintainer).count(), 1);
        assert_eq!(text.matches("Procedure: ").count(), 1);
        assert!(text.contains("or its issue tracker."));
    }

    #[test]
    fn test_help_lists_each_common_option_once_not_per_command() {
        assert_eq!(help::help().matches("Show this help").count(), 1);
    }
}
