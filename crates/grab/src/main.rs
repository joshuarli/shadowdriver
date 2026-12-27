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
                flags.control_url = Some(
                    parser
                        .value()
                        .map_err(|e| e.to_string())?
                        .to_string_lossy()
                        .to_string(),
                );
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
                    eprintln!("grab verify: {error}");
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
}
