//! Process-level orchestration for one or more independent website crawls.
//!
//! A `Cloner` remains deliberately site-local: it owns one output tree, one
//! scheduler/state database, and one set of workers. This module is the small
//! boundary that shares the one Chromium pool without merging that state.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use shadowdriver::{
    BrowserBackend, BrowserCommonOptions, BrowserOptions, ChromiumBackendOptions,
    ChromiumStartupOptions, chromium_startup_environment,
};
use url::Url;

use crate::BrowserFlags;
use crate::auth::{BrowserCookieSource, CookiePool};
use crate::chromium_telemetry::{ChromiumTelemetry, TelemetryDestination};
use crate::cloner::{BrowserAdmission, Cloner, RuntimeBudget};
use crate::config::{Config, TAB_START_JITTER};
use crate::control::{ControlReader, InteractionGate};
use crate::events::{EventWriter, OUTCOME_CANCELLED, OUTCOME_FAILED, OUTCOME_INTERRUPTED, OUTCOME_SUCCEEDED};
use crate::logging;
use crate::runtime;
use crate::stats::{Progress, RunResult};

fn is_helium_binary(binary: Option<&Path>) -> bool {
    let Some(binary) = binary else {
        return false;
    };
    binary
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case("helium"))
        || binary
            .components()
            .filter_map(|part| part.as_os_str().to_str())
            .any(|part| part.eq_ignore_ascii_case("helium.app"))
}

pub(crate) fn preserve_native_extensions(flags: &BrowserFlags) -> bool {
    flags.ublock
        && (flags.preserve_native_extensions || is_helium_binary(flags.binary.as_deref()))
}

fn bctl_unsupported(
    flags: &BrowserFlags,
    http_only: bool,
    renderer_limit: bool,
) -> Vec<&'static str> {
    let mut unsupported = Vec::new();
    if renderer_limit {
        unsupported.push("SHADOWDRIVER_RENDERER_PROCESS_LIMIT");
    }
    if flags.interactive {
        unsupported.push("--interactive");
    }
    if !flags.extensions.is_empty() {
        unsupported.push("--extension");
    }
    if flags.profile_root.is_some() {
        unsupported.push("--profile-root");
    }
    if flags.preserve_native_extensions {
        unsupported.push("--preserve-native-extensions");
    }
    if !flags.ublock {
        unsupported.push("--no-ublock");
    }
    if http_only {
        unsupported.push("--http-only");
    }
    unsupported
}

/// One preflighted site in input order.
#[derive(Debug, Clone)]
pub struct SitePlan {
    pub input_index: usize,
    pub seed: Url,
    pub display_label: String,
    pub out_root: PathBuf,
    pub cfg: Config,
}

/// Checked process totals. Per-site configuration remains unchanged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AggregateConcurrency {
    pub page_workers: usize,
    pub asset_workers: usize,
    pub browser_pages: usize,
}

/// Immutable execution plan built before Chromium starts or `--force` can
/// remove any site directory.
#[derive(Debug, Clone)]
pub struct BatchPlan {
    pub sites: Vec<SitePlan>,
    pub totals: AggregateConcurrency,
}

impl BatchPlan {
    pub fn build(seeds: Vec<Url>, cfg: Config) -> Result<Self, String> {
        if seeds.is_empty() {
            return Err("at least one WEBSITE is required (try 'grab --help')".into());
        }
        let count = seeds.len();
        let totals = AggregateConcurrency {
            page_workers: checked_total(count, cfg.workers, "page workers")?,
            asset_workers: checked_total(count, cfg.asset_workers, "asset workers")?,
            browser_pages: checked_total(count, cfg.browser_pages, "browser pages")?,
        };

        let mut out_to_input = BTreeMap::<PathBuf, (usize, String)>::new();
        let mut sites = Vec::with_capacity(count);
        for (input_index, seed) in seeds.into_iter().enumerate() {
            let host = seed.host_str().unwrap_or("unknown").to_string();
            let out_root = cfg.host_dir(&host);
            let display_label = host.clone();
            if let Some((other_index, other_seed)) = out_to_input.get(&out_root) {
                return Err(format!(
                    "website arguments {} ({other_seed}) and {} ({}) map to the same output directory {}",
                    other_index + 1,
                    input_index + 1,
                    seed,
                    out_root.display(),
                ));
            }
            out_to_input.insert(out_root.clone(), (input_index, seed.to_string()));
            sites.push(SitePlan {
                input_index,
                seed,
                display_label,
                out_root,
                cfg: cfg.clone(),
            });
        }
        Ok(Self { sites, totals })
    }

    /// Validate every update target together, so no valid site starts while a
    /// later site is rejected. This runs before browser startup and force
    /// deletion.
    pub fn preflight(&self) -> Result<(), String> {
        let missing = self
            .sites
            .iter()
            .filter(|site| site.cfg.update)
            .filter_map(|site| {
                let state = site.out_root.join("_grab").join("state.db");
                (!state.is_file()).then(|| format!("{} ({})", site.seed, state.display()))
            })
            .collect::<Vec<_>>();
        if !missing.is_empty() {
            return Err(format!(
                "--update requires an existing state database for every website:\n  {}",
                missing.join("\n  ")
            ));
        }
        self.prepare_output_root()?;
        self.remove_forced_roots()
    }

    fn prepare_output_root(&self) -> Result<(), String> {
        let root = &self.sites[0].cfg.out_dir;
        if root.exists() {
            if !root.is_dir() {
                return Err(format!(
                    "output root {} exists but is not a directory",
                    root.display()
                ));
            }
        } else {
            std::fs::create_dir_all(root).map_err(|error| {
                format!("could not create output root {}: {error}", root.display())
            })?;
        }
        Ok(())
    }

    fn remove_forced_roots(&self) -> Result<(), String> {
        for site in self.sites.iter().filter(|site| site.cfg.force) {
            match std::fs::remove_dir_all(&site.out_root) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(format!(
                        "could not remove forced output for {} at {}: {error}",
                        site.seed,
                        site.out_root.display()
                    ));
                }
            }
        }
        Ok(())
    }
}

fn checked_total(sites: usize, per_site: usize, name: &str) -> Result<usize, String> {
    sites.checked_mul(per_site).ok_or_else(|| {
        format!(
            "aggregate {name} overflow: {sites} websites × {per_site} per website does not fit usize"
        )
    })
}

/// Start one shared browser and every preflighted site task. This is the only
/// crawl path, including the one-site case, so lifecycle semantics cannot
/// diverge between single and multi-site invocations.
fn bctl_rejection(
    flags: &BrowserFlags,
    http_only: bool,
    environment_binary: bool,
    renderer_limit: bool,
) -> Option<String> {
    if flags.control_url.is_some() || flags.binary.is_some() || environment_binary {
        return None;
    }
    let unsupported = bctl_unsupported(flags, http_only, renderer_limit);
    if unsupported.is_empty() {
        return None;
    }
    Some(format!(
        "bctl cannot use {}; set SHADOWDRIVER_CHROMIUM_BINARY or --binary to use native Chromium",
        unsupported.join(", ")
    ))
}

pub async fn run(plan: BatchPlan, flags: BrowserFlags, quiet: bool) -> Result<(), String> {
    let environment_binary = std::env::var_os("SHADOWDRIVER_CHROMIUM_BINARY")
        .is_some_and(|value| !value.is_empty());
    let renderer_limit = std::env::var_os("SHADOWDRIVER_RENDERER_PROCESS_LIMIT")
        .is_some_and(|value| !value.is_empty());
    if let Some(error) = bctl_rejection(
        &flags,
        plan.sites[0].cfg.http_only,
        environment_binary,
        renderer_limit,
    ) {
        return Err(error);
    }
    let use_bctl = flags.control_url.is_none()
        && flags.binary.is_none()
        && !environment_binary;
    if flags.interactive && !std::io::stdin().is_terminal() {
        return Err("--interactive requires a terminal on standard input".into());
    }
    let common_cfg = &plan.sites[0].cfg;
    let mut events = match flags.events.as_deref() {
        Some(path) => Some(Arc::new(
            EventWriter::open(path).map_err(|error| {
                format!("could not open events file {}: {error}", path.display())
            })?,
        )),
        None => None,
    };
    let mut events_finished = false;
    let finish_events = |events: &mut Option<Arc<EventWriter>>, finished: &mut bool, outcome: &str, detail: &str| {
        if *finished {
            return;
        }
        *finished = true;
        if let Some(writer) = events.as_ref() {
            if let Err(error) = writer.finished(outcome, detail) {
                tracing::warn!("could not write final event: {error}");
            }
            if let Err(error) = writer.close() {
                tracing::warn!("could not close events file: {error}");
            }
        }
    };
    if let Some(writer) = events.as_ref() {
        let urls: Vec<String> = plan.sites.iter().map(|site| site.seed.to_string()).collect();
        writer.started(&urls, &common_cfg.out_dir).map_err(|error| {
            format!(
                "could not write events file {}: {error}",
                flags
                    .events
                    .as_deref()
                    .map(|path| path.display().to_string())
                    .unwrap_or_default()
            )
        })?;
    }
    if let Err(error) = plan.preflight() {
        finish_events(&mut events, &mut events_finished, OUTCOME_FAILED, &error);
        return Err(error);
    }
    logging::init_process(common_cfg, quiet);

    tracing::info!(
        websites = plan.sites.len(),
        page_workers_per_website = common_cfg.workers,
        page_workers_total = plan.totals.page_workers,
        asset_workers_per_website = common_cfg.asset_workers,
        asset_workers_total = plan.totals.asset_workers,
        browser_pages_per_website = common_cfg.browser_pages,
        browser_pages_total = plan.totals.browser_pages,
        "batch crawl concurrency",
    );
    eprintln!(
        "Crawling {} website(s): {} page workers/site ({} total), {} asset workers/site ({} total), {} browser pages/site ({} total)",
        plan.sites.len(),
        common_cfg.workers,
        plan.totals.page_workers,
        common_cfg.asset_workers,
        plan.totals.asset_workers,
        common_cfg.browser_pages,
        plan.totals.browser_pages,
    );

    // The executor must be sized before either the pool or any site task is
    // created. A user-provided value remains an intentional operator override.
    if std::env::var_os("GRAB_THREADS").is_none() {
        unsafe {
            std::env::set_var("GRAB_THREADS", plan.totals.page_workers.to_string());
        }
    }

    let cache_dir = crate::config::resolve_browser_cache_root(
        std::env::var_os("HOME").map(PathBuf::from),
        std::env::current_dir().unwrap_or_default(),
    );
    let profile_root = flags
        .profile_root
        .clone()
        .unwrap_or_else(|| cache_dir.join("profile-chromium"));
    let keep_browser_extensions = preserve_native_extensions(&flags);
    let chromium_startup = if flags.control_url.is_none() && !use_bctl {
        let mut options = ChromiumStartupOptions::new(profile_root.clone());
        if let Some(binary) = &flags.binary {
            options.binary = binary.clone();
        }
        options.headless = common_cfg.headless;
        options.http_only = common_cfg.http_only;
        options.ublock = flags.ublock && !keep_browser_extensions;
        options.keep_browser_extensions = keep_browser_extensions;
        options.extensions = flags.extensions.clone();
        Some(chromium_startup_environment(options).await?)
    } else {
        None
    };
    let backend_binary = if let Some(environment) = &chromium_startup {
        environment.binary.clone()
    } else if use_bctl {
        PathBuf::new()
    } else {
        flags
            .binary
            .clone()
            .unwrap_or_else(shadowdriver::default_chromium_binary)
    };
    let backend_profile = if let Some(environment) = &chromium_startup {
        environment.profile_dir.clone()
    } else if use_bctl {
        PathBuf::new()
    } else {
        profile_root
    };
    let backend_extensions = chromium_startup
        .as_ref()
        .map(|environment| environment.extensions.clone())
        .unwrap_or_default();

    let browser_opts = BrowserOptions {
        common: BrowserCommonOptions {
            native_compatibility: shadowdriver::NativeCompatibilityMode::Disabled,
            instrumentation: shadowdriver::BrowserInstrumentation::InstrumentedCapture,
            identity_mode: shadowdriver::BrowserIdentityMode::Emulated,
            headless: common_cfg.headless,
            workers: plan.totals.browser_pages,
            settle: common_cfg.settle,
            render_timeout: common_cfg.render_timeout,
            scroll: common_cfg.scroll,
            locale: common_cfg.browser_locale.clone(),
            timezone_id: common_cfg.browser_timezone.clone(),
            load_deferred_before_frames: true,
            document_start_hooks: Vec::new(),
            pre_capture_hooks: Vec::new(),
            http_only: common_cfg.http_only,
            collect_assets: !common_cfg.no_cdp_assets,
            body_concurrency_per_tab: 1,
            ignored_target_url_prefixes: common_cfg.ignored_target_url_prefixes.clone(),
            tab_jitter: TAB_START_JITTER,
            visual_stability: shadowdriver::VisualStabilityMode::LayoutOnly,
            visual_stability_tolerance_bytes: 0,
        },
        backend: ChromiumBackendOptions {
            backend: Some(if use_bctl {
                BrowserBackend::Bctl
            } else {
                BrowserBackend::Native
            }),
            binary: backend_binary,
            profile_dir: backend_profile,
            control_url: flags.control_url.clone(),
            fresh_browser: true,
            stealth: flags.stealth,
            debug_trace_dir: flags.debug_trace_dir,
            user_agent: common_cfg.user_agent.clone(),
            extensions: backend_extensions,
            startup_environment: chromium_startup,
        },
    };
    let pool = Arc::new(match shadowdriver::Pool::new(browser_opts).await {
        Ok(pool) => pool,
        Err(error) => {
            let message = format!("failed to start browser: {error}");
            finish_events(&mut events, &mut events_finished, OUTCOME_FAILED, &message);
            return Err(message);
        }
    });

    let runtime_budget = Arc::new(RuntimeBudget::new());
    let interrupted = Arc::new(AtomicBool::new(false));
    let received_signum = Arc::new(Mutex::new(None::<i32>));

    if let Some(path) = common_cfg.cookies.as_deref() {
        if let Err(error) = pool.set_cookies_file(path).await {
            let message = format!("failed to install cookies from {}: {error}", path.display());
            finish_events(&mut events, &mut events_finished, OUTCOME_FAILED, &message);
            pool.terminate().await;
            return Err(message);
        }
    }

    if flags.interactive {
        for site in &plan.sites {
            if let Err(error) = pool.open_interactive_tab(site.seed.as_str()).await {
                let message = format!(
                    "failed to open interactive tab for {}: {error}",
                    site.display_label
                );
                finish_events(&mut events, &mut events_finished, OUTCOME_FAILED, &message);
                pool.terminate().await;
                return Err(message);
            }
            eprintln!(
                "[{}] Log in or complete any browser challenge, then press Enter here to start crawling.",
                site.display_label
            );
            let _ = std::io::stderr().flush();
            let mut line = String::new();
            if std::io::stdin().lock().read_line(&mut line).is_err() || line.is_empty() {
                let message = "interactive authentication cancelled (stdin closed)";
                finish_events(&mut events, &mut events_finished, OUTCOME_FAILED, message);
                pool.terminate().await;
                return Err(message.to_string());
            }
        }
    }

    let auth_cookie_source = if flags.interactive || common_cfg.cookies.is_some() {
        Some(Arc::new(BrowserCookieSource::new(
            Arc::clone(&pool) as Arc<dyn CookiePool>,
            60.0,
        )))
    } else {
        None
    };

    let interaction_enabled =
        events.is_some() && flags.control_url.is_some() && flags.control.is_some();
    let gates: Vec<Option<Arc<InteractionGate>>> = (0..plan.sites.len())
        .map(|_| {
            if interaction_enabled {
                events
                    .as_ref()
                    .map(|writer| Arc::new(InteractionGate::new(Arc::clone(writer))))
            } else {
                None
            }
        })
        .collect();

    let mut control: Option<Arc<ControlReader>> = None;
    let mut control_join = None;
    if let Some(path) = flags.control.as_deref() {
        let mut reader = match ControlReader::new(path) {
            Ok(reader) => reader,
            Err(error) => {
                let message = format!(
                    "could not open control channel {}: {error}",
                    path.display()
                );
                finish_events(&mut events, &mut events_finished, OUTCOME_FAILED, &message);
                pool.terminate().await;
                return Err(message);
            }
        };
        reader.start();
        let reader = Arc::new(reader);
        let task_reader = Arc::clone(&reader);
        let budget = Arc::clone(&runtime_budget);
        let gates_for_control = gates.clone();
        control_join = Some(runtime::spawn(async move {
            while let Some(command) = task_reader.next_command().await {
                match command.as_str() {
                    "resume" => {
                        let mut resumed = false;
                        for gate in &gates_for_control {
                            if let Some(gate) = gate
                                && gate.resume()
                            {
                                resumed = true;
                            }
                        }
                        if !resumed {
                            tracing::info!("control: resume ignored; no crawl is paused");
                        }
                    }
                    "cancel" => {
                        tracing::info!("control: cancel requested");
                        budget.operator_cancel();
                    }
                    other => {
                        tracing::warn!("control: unknown command {:?}; ignoring", other);
                    }
                }
            }
        }));
        control = Some(reader);
    }

    // No site dispatch exists before browser/cookie startup succeeds, so the
    // multiplexer cannot leak a background writer on an early startup error.
    let log_mux = logging::LogMultiplexer::new()?;
    for site in &plan.sites {
        let log_path = site.out_root.join("_grab").join("grab.log");
        if let Err(error) = log_mux.register_site(log_path).await {
            let message = format!("{error}");
            finish_events(&mut events, &mut events_finished, OUTCOME_FAILED, &message);
            pool.terminate().await;
            let _ = log_mux.shutdown().await;
            return Err(error);
        }
    }

    // Chromium telemetry belongs to the shared browser process. It is the
    // only component that samples or writes Chromium resource evidence.
    let telemetry = ChromiumTelemetry::start(
        Arc::clone(&pool),
        plan.sites
            .iter()
            .filter(|site| site.cfg.persist)
            .map(|site| TelemetryDestination {
                site_index: site.input_index,
                state_path: site.out_root.join("_grab").join("state.db"),
            })
            .collect(),
    );

    // The handler is process-global; install it once before site tasks start
    // so a process-global registration conflict is an actionable startup
    // error instead of a silently ignored detached-task failure.
    let interrupt_pool = Arc::clone(&pool);
    let interrupt_budget = Arc::clone(&runtime_budget);
    let interrupted_by_signal = Arc::clone(&interrupted);
    let signal_signum = Arc::clone(&received_signum);
    let _interrupt = match runtime::signal::install_ctrl_c_with(move || {
        {
            let mut signum = signal_signum.lock().unwrap();
            if signum.is_none() {
                *signum = Some(2);
            }
        }
        interrupted_by_signal.store(true, Ordering::Release);
        interrupt_budget.interrupt();
        interrupt_pool.force_terminate();
    }) {
        Ok(interrupt) => interrupt,
        Err(()) => {
            let message = "failed to install shutdown signal handlers";
            finish_events(&mut events, &mut events_finished, OUTCOME_FAILED, message);
            let _ = telemetry.shutdown().await;
            pool.terminate().await;
            let _ = log_mux.shutdown().await;
            return Err(message.into());
        }
    };

    struct SiteCompletion {
        input_index: usize,
        label: String,
        log_path: PathBuf,
        result: Result<RunResult, String>,
    }

    let (completion_tx, completion_rx) = async_channel::unbounded();
    let mut joins = Vec::with_capacity(plan.sites.len());
    let browser_admission = Arc::new(BrowserAdmission::new(plan.totals.browser_pages));
    for site in plan.sites.iter().cloned() {
        if !quiet {
            eprintln!("[{}] Starting: {}", site.display_label, site.seed);
        }
        let log_path = site.out_root.join("_grab").join("grab.log");
        let dispatch = logging::site_dispatch(
            &site.cfg,
            &site.display_label,
            log_path.clone(),
            Arc::clone(&log_mux),
            quiet,
        );
        let site_pool = Arc::clone(&pool);
        let site_telemetry = Arc::clone(&telemetry);
        let site_runtime_budget = Arc::clone(&runtime_budget);
        let site_browser_admission = Arc::clone(&browser_admission);
        let site_auth = auth_cookie_source.clone();
        let site_events = events.clone();
        let site_gate = gates.get(site.input_index).cloned().flatten();
        let site_attached = flags.control_url.is_some();
        let completion_tx = completion_tx.clone();
        let persist_stats = site.cfg.persist;
        joins.push((
            site.input_index,
            site.display_label.clone(),
            tracing::dispatcher::with_default(&dispatch, || {
                runtime::spawn(async move {
                    tracing::info!(site = %site.display_label, "site crawl started");
                    let mut cloner = Cloner::with_context(
                        site.seed,
                        site.cfg,
                        site_pool,
                        site_runtime_budget,
                        site_browser_admission,
                        site.input_index,
                        site_auth,
                        site_events,
                        site_gate,
                        site_attached,
                    );
                    let mut result = cloner.run().await.map_err(|error| error.to_string());
                    if persist_stats
                        && let Err(error) = site_telemetry.complete_site(site.input_index).await
                    {
                        result = Err(match result {
                            Ok(_) => error,
                            Err(site_error) => format!("{site_error}; telemetry: {error}"),
                        });
                    }
                    let _ = completion_tx
                        .send(SiteCompletion {
                            input_index: site.input_index,
                            label: site.display_label,
                            log_path,
                            result,
                        })
                        .await;
                })
            }),
        ));
    }
    drop(completion_tx);

    // This starts after Chromium/cookie startup and after every site task has
    // been dispatched. It is intentionally batch-wide: per-site limits remain
    // unchanged, while a bounded experiment ends as one coherent invocation.
    let (runtime_budget_done_tx, runtime_budget_join) = if common_cfg.max_runtime.is_zero() {
        (None, None)
    } else {
        let (runtime_budget_done_tx, runtime_budget_done_rx) = std::sync::mpsc::channel();
        let budget = Arc::clone(&runtime_budget);
        let budget_pool = Arc::clone(&pool);
        let duration = common_cfg.max_runtime;
        (
            Some(runtime_budget_done_tx),
            Some(std::thread::spawn(move || {
                if matches!(
                    runtime_budget_done_rx.recv_timeout(duration),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                ) {
                    tracing::warn!(runtime_seconds = duration.as_secs_f64(), "runtime budget expired; stopping batch cooperatively");
                    budget.cancel();
                    // The deadline applies to the whole invocation. A live
                    // navigation may not yield to its site task promptly, so
                    // stop the one shared process after publishing the
                    // resumable cancellation signal. Normal coordinator
                    // shutdown still joins telemetry, logs, and site tasks.
                    budget_pool.force_terminate();
                }
            })),
        )
    };

    let mut results = Vec::with_capacity(joins.len());
    let mut task_failures = Vec::new();
    let mut closed_logs = BTreeSet::new();
    while let Ok(completion) = completion_rx.recv().await {
        if let Err(error) = log_mux.close_site(completion.log_path.clone()).await {
            task_failures.push(format!("{}: {error}", completion.label));
        }
        closed_logs.insert(completion.log_path);
        match completion.result {
            Ok(result) => results.push((completion.input_index, completion.label, result)),
            Err(error) => task_failures.push(format!("{}: {error}", completion.label)),
        }
    }
    for (_input_index, label, join) in joins {
        if let Err(error) = join.await {
            task_failures.push(format!("{label}: {error}"));
        }
    }
    for site in &plan.sites {
        let path = site.out_root.join("_grab").join("grab.log");
        if !closed_logs.contains(&path)
            && let Err(error) = log_mux.close_site(path).await
        {
            task_failures.push(format!("{}: {error}", site.display_label));
        }
    }
    if let Some(runtime_budget_done_tx) = runtime_budget_done_tx {
        let _ = runtime_budget_done_tx.send(());
    }
    if let Some(runtime_budget_join) = runtime_budget_join
        && runtime_budget_join.join().is_err()
    {
        task_failures.push("runtime budget supervisor panicked".to_string());
    }
    if let Some(reader) = &control {
        reader.stop();
    }
    if let Some(join) = control_join
        && let Err(error) = join.await
    {
        task_failures.push(format!("control: {error}"));
    }
    drop(control);
    if let Err(error) = telemetry.shutdown().await {
        task_failures.push(format!("telemetry: {error}"));
    }
    // No cloner owns this transition: fast sites cannot close the browser
    // while slower sites still hold the shared pool.
    pool.terminate().await;
    if let Err(error) = log_mux.shutdown().await {
        task_failures.push(format!("log multiplexer: {error}"));
    }

    results.sort_by_key(|(index, _, _)| *index);
    let aggregate = print_results(&results);
    if interrupted.load(Ordering::Acquire) {
        let signum = received_signum.lock().unwrap().unwrap_or(2);
        finish_events(
            &mut events,
            &mut events_finished,
            OUTCOME_INTERRUPTED,
            &format!("signal {signum}"),
        );
    } else if runtime_budget.termination_reason() == Some("cancelled") {
        finish_events(
            &mut events,
            &mut events_finished,
            OUTCOME_CANCELLED,
            "cancel requested on the control channel",
        );
    } else if let Err(error) = &aggregate {
        finish_events(&mut events, &mut events_finished, OUTCOME_FAILED, error);
    } else if !task_failures.is_empty() {
        finish_events(
            &mut events,
            &mut events_finished,
            OUTCOME_FAILED,
            &task_failures.join("; "),
        );
    } else {
        finish_events(
            &mut events,
            &mut events_finished,
            OUTCOME_SUCCEEDED,
            "crawl completed",
        );
    }
    let aggregate = match aggregate {
        Ok(aggregate) => aggregate,
        Err(error) => {
            eprintln!(
                "Batch: {} requested, {} successful, {} infrastructure-failed; aggregate totals unavailable: {error}",
                plan.sites.len(),
                results.len(),
                task_failures.len(),
            );
            return Err(error);
        }
    };
    eprintln!(
        "Batch: {} requested, {} successful, {} infrastructure-failed, {} pages, {} assets, {} skipped, {} page errors, {} asset errors, {} clean integrity report(s), {} incomplete",
        plan.sites.len(),
        results.len(),
        task_failures.len(),
        aggregate.pages,
        aggregate.assets,
        aggregate.asset_skipped,
        aggregate.page_errors,
        aggregate.asset_errors,
        aggregate.integrity_clean,
        aggregate.integrity_incomplete
    );
    if interrupted.load(Ordering::Acquire) {
        eprintln!("Batch interrupted by Ctrl-C after durable shutdown");
        std::process::exit(130);
    }
    if !task_failures.is_empty() {
        Err(format!(
            "site task failures:\n  {}",
            task_failures.join("\n  ")
        ))
    } else {
        Ok(())
    }
}

#[derive(Default)]
struct AggregateResult {
    pages: i64,
    assets: i64,
    asset_skipped: i64,
    page_errors: i64,
    asset_errors: i64,
    integrity_clean: usize,
    integrity_incomplete: usize,
}

fn print_results(results: &[(usize, String, RunResult)]) -> Result<AggregateResult, String> {
    let mut aggregate = AggregateResult::default();
    for (_, label, result) in results {
        print_site_result(label, result);
        let Progress {
            pages,
            assets,
            asset_skipped,
            page_errors,
            asset_errors,
            ..
        } = result.progress;
        aggregate.pages = checked_add(aggregate.pages, pages, "pages")?;
        aggregate.assets = checked_add(aggregate.assets, assets, "assets")?;
        aggregate.asset_skipped =
            checked_add(aggregate.asset_skipped, asset_skipped, "skipped assets")?;
        aggregate.page_errors = checked_add(aggregate.page_errors, page_errors, "page errors")?;
        aggregate.asset_errors = checked_add(aggregate.asset_errors, asset_errors, "asset errors")?;
        if result.finalization.integrity_clean {
            aggregate.integrity_clean = aggregate
                .integrity_clean
                .checked_add(1)
                .ok_or_else(|| "aggregate clean integrity report count overflow".to_string())?;
        } else {
            aggregate.integrity_incomplete = aggregate
                .integrity_incomplete
                .checked_add(1)
                .ok_or_else(|| {
                    "aggregate incomplete integrity report count overflow".to_string()
                })?;
        }
    }
    Ok(aggregate)
}

fn checked_add(total: i64, value: i64, label: &str) -> Result<i64, String> {
    total
        .checked_add(value)
        .ok_or_else(|| format!("aggregate {label} overflow"))
}

fn print_site_result(label: &str, result: &RunResult) {
    let progress = &result.progress;
    eprintln!(
        "[{label}] Done: {} pages ({} paths, {} linked), {} assets, {} skipped, {} page errors, {} asset errors",
        progress.pages,
        progress.page_paths,
        progress.pages_linked,
        progress.assets,
        progress.asset_skipped,
        progress.page_errors,
        progress.asset_errors
    );
    let finalization = &result.finalization;
    eprintln!(
        "[{label}] Images: {} converted, {} kept, {} skipped, {} → {} bytes ({:.1}% saved)",
        finalization.images_converted,
        finalization.images_kept_original,
        finalization.images_skipped,
        finalization.bytes_before,
        finalization.bytes_after,
        finalization.percent_saved()
    );
    if finalization.integrity_clean {
        eprintln!(
            "[{label}] Integrity: clean — 0 broken local refs, 0 remote resource dependencies"
        );
    } else {
        eprintln!(
            "[{label}] Integrity: incomplete — {} broken local refs, {} remote resource dependencies",
            finalization.broken_local_references, finalization.remote_resource_dependencies
        );
        if !finalization.report_path.is_empty() {
            eprintln!("[{label}] Integrity report: {}", finalization.report_path);
        }
    }
    if let Some(required_resources) = &result.required_resources {
        eprintln!(
            "[{label}] Required resources: {}",
            required_resources.describe()
        );
        for url in &required_resources.missing_samples {
            eprintln!("[{label}]   missing: {url}");
        }
    }
    if !result.failures.is_empty() {
        eprintln!("[{label}] Failures:");
        for failure in &result.failures {
            eprintln!("  {}: {} — {}", failure.kind, failure.url, failure.reason);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::urlx;

    fn cfg() -> Config {
        Config {
            out_dir: PathBuf::from("/mirrors"),
            ..Config::default()
        }
    }

    fn seeds(values: &[&str]) -> Vec<Url> {
        values
            .iter()
            .map(|value| urlx::parse_seed(value, true, true, false).unwrap())
            .collect()
    }

    struct TempRoot(PathBuf);

    impl TempRoot {
        fn new(label: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "grab-coordinator-{label}-{}-{}",
                std::process::id(),
                fastrand::u64(..)
            ));
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn test_helium_binary_uses_browser_owned_extensions() {
        assert!(is_helium_binary(Some(Path::new(
            "/Applications/Helium.app/Contents/MacOS/Helium"
        ))));
        assert!(is_helium_binary(Some(Path::new("/tmp/helium"))));
        assert!(!is_helium_binary(Some(Path::new(
            "/Applications/Chromium.app/Contents/MacOS/Chromium"
        ))));
        assert!(!is_helium_binary(None));

        let helium = BrowserFlags {
            binary: Some(PathBuf::from("/Applications/Helium.app/Contents/MacOS/Helium")),
            ..BrowserFlags::default()
        };
        assert!(preserve_native_extensions(&helium));
        assert!(!preserve_native_extensions(&BrowserFlags {
            ublock: false,
            ..helium.clone()
        }));
        assert!(!preserve_native_extensions(&BrowserFlags {
            preserve_native_extensions: true,
            ublock: false,
            ..BrowserFlags::default()
        }));
        assert!(!preserve_native_extensions(&BrowserFlags {
            binary: Some(PathBuf::from("/tmp/chromium")),
            ..BrowserFlags::default()
        }));
        assert!(preserve_native_extensions(&BrowserFlags {
            preserve_native_extensions: true,
            ..BrowserFlags::default()
        }));
    }

    #[test]
    fn test_plans_checked_per_website_totals_in_input_order() {
        let mut cfg = cfg();
        cfg.workers = 7;
        cfg.browser_pages = 7;
        cfg.asset_workers = 28;
        let plan = BatchPlan::build(seeds(&["a.example", "b.example", "c.example"]), cfg).unwrap();
        assert_eq!(
            plan.totals,
            AggregateConcurrency {
                page_workers: 21,
                browser_pages: 21,
                asset_workers: 84
            }
        );
        assert_eq!(
            plan.sites
                .iter()
                .map(|site| site.seed.host_str().unwrap())
                .collect::<Vec<_>>(),
            vec!["a.example", "b.example", "c.example"]
        );
        assert!(plan.sites.iter().all(|site| site.cfg.workers == 7
            && site.cfg.browser_pages == 7
            && site.cfg.asset_workers == 28));
        assert_eq!(
            plan.sites
                .iter()
                .map(|site| site.input_index)
                .collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
    }

    #[test]
    fn test_explicit_worker_overrides_remain_per_website() {
        let mut cfg = cfg();
        cfg.workers = 16;
        cfg.browser_pages = 4;
        cfg.asset_workers = 9;
        let plan = BatchPlan::build(seeds(&["a.example", "b.example"]), cfg).unwrap();
        assert_eq!(
            plan.totals,
            AggregateConcurrency {
                page_workers: 32,
                browser_pages: 8,
                asset_workers: 18,
            }
        );
        assert!(plan.sites.iter().all(|site| {
            site.cfg.workers == 16 && site.cfg.browser_pages == 4 && site.cfg.asset_workers == 9
        }));
    }

    #[test]
    fn test_rejects_an_empty_seed_list() {
        let error = BatchPlan::build(Vec::new(), cfg()).unwrap_err();
        assert!(error.contains("at least one WEBSITE is required"));
    }

    #[test]
    fn test_rejects_overflow_and_output_collisions() {
        let mut overflow = cfg();
        overflow.workers = usize::MAX;
        assert!(
            BatchPlan::build(seeds(&["a.example", "b.example"]), overflow)
                .unwrap_err()
                .contains("overflow")
        );
        assert!(
            BatchPlan::build(
                seeds(&["https://example.com/a", "http://www.example.com/b"]),
                cfg()
            )
            .unwrap_err()
            .contains("same output directory")
        );
    }

    #[test]
    fn test_update_preflight_lists_every_missing_state_database() {
        let tmp = TempRoot::new("update-missing");
        let mut cfg = cfg();
        cfg.update = true;
        cfg.out_dir = tmp.path().join("mirrors");
        let plan = BatchPlan::build(seeds(&["a.example", "b.example"]), cfg).unwrap();
        let error = plan.preflight().unwrap_err();
        assert!(error.contains("a.example"));
        assert!(error.contains("b.example"));
        assert!(error.contains("state.db"));
    }

    #[test]
    fn test_force_preflight_removes_only_noncolliding_planned_roots() {
        let tmp = TempRoot::new("force-preflight");
        let root = tmp.path().join("mirrors");
        let sentinel = root.join("example.com").join("sentinel");
        std::fs::create_dir_all(sentinel.parent().unwrap()).unwrap();
        std::fs::write(&sentinel, "stale").unwrap();
        let mut cfg = cfg();
        cfg.out_dir = root;
        cfg.force = true;
        let plan = BatchPlan::build(seeds(&["example.com"]), cfg).unwrap();
        plan.preflight().unwrap();
        assert!(!sentinel.exists());
    }

    #[test]
    fn test_collision_prevents_force_preflight_from_touching_output() {
        let tmp = TempRoot::new("force-collision");
        let root = tmp.path().join("mirrors");
        let sentinel = root.join("example.com").join("sentinel");
        std::fs::create_dir_all(sentinel.parent().unwrap()).unwrap();
        std::fs::write(&sentinel, "keep").unwrap();
        let mut cfg = cfg();
        cfg.out_dir = root;
        cfg.force = true;
        assert!(
            BatchPlan::build(
                seeds(&["https://example.com/a", "http://www.example.com/b"]),
                cfg
            )
            .unwrap_err()
            .contains("same output directory")
        );
        assert!(sentinel.exists());
    }

    #[test]
    fn test_preflight_creates_the_output_root_when_absent() {
        let tmp = TempRoot::new("preflight-create");
        let root = tmp.path().join("mirrors");
        let mut cfg = cfg();
        cfg.out_dir = root.clone();
        let plan = BatchPlan::build(seeds(&["example.com"]), cfg).unwrap();
        plan.preflight().unwrap();
        assert!(root.is_dir());
    }

    #[test]
    fn test_preflight_rejects_an_output_root_that_is_a_file() {
        let tmp = TempRoot::new("preflight-file");
        std::fs::create_dir_all(tmp.path()).unwrap();
        let root = tmp.path().join("mirrors");
        std::fs::write(&root, "not a directory").unwrap();
        let mut cfg = cfg();
        cfg.out_dir = root;
        let plan = BatchPlan::build(seeds(&["example.com"]), cfg).unwrap();
        assert!(
            plan.preflight()
                .unwrap_err()
                .contains("exists but is not a directory")
        );
    }

    #[test]
    fn test_update_preflight_passes_when_every_state_database_exists() {
        let tmp = TempRoot::new("update-present");
        let root = tmp.path().join("mirrors");
        for host in ["a.example", "b.example"] {
            let state = root.join(host).join("_grab");
            std::fs::create_dir_all(&state).unwrap();
            std::fs::write(state.join("state.db"), b"").unwrap();
        }
        let mut cfg = cfg();
        cfg.update = true;
        cfg.out_dir = root;
        let plan = BatchPlan::build(seeds(&["a.example", "b.example"]), cfg).unwrap();
        plan.preflight().unwrap();
    }

    #[test]
    fn test_force_removal_is_skipped_without_the_flag() {
        let tmp = TempRoot::new("no-force");
        let root = tmp.path().join("mirrors");
        let sentinel = root.join("example.com").join("sentinel");
        std::fs::create_dir_all(sentinel.parent().unwrap()).unwrap();
        std::fs::write(&sentinel, "keep").unwrap();
        let mut cfg = cfg();
        cfg.out_dir = root;
        let plan = BatchPlan::build(seeds(&["example.com"]), cfg).unwrap();
        plan.preflight().unwrap();
        assert!(sentinel.exists());
    }

    #[test]
    fn test_collision_decisions_use_final_www_canonicalization_setting() {
        assert!(
            BatchPlan::build(
                seeds(&["https://example.com/a", "http://www.example.com/b"]),
                cfg()
            )
            .unwrap_err()
            .contains("same output directory")
        );
        let unstripped: Vec<Url> = ["https://example.com/a", "http://www.example.com/b"]
            .iter()
            .map(|value| urlx::parse_seed(value, true, false, false).unwrap())
            .collect();
        let mut cfg = cfg();
        cfg.strip_www = false;
        let plan = BatchPlan::build(unstripped, cfg).unwrap();
        assert_eq!(
            plan.sites
                .iter()
                .map(|site| site.out_root.file_name().unwrap().to_string_lossy().to_string())
                .collect::<Vec<_>>(),
            vec!["example.com", "www.example.com"]
        );
    }

    #[test]
    fn test_bctl_rejects_host_only_flags_before_start() {
        let cases: Vec<(BrowserFlags, bool, &str)> = vec![
            (
                BrowserFlags {
                    interactive: true,
                    ..BrowserFlags::default()
                },
                false,
                "--interactive",
            ),
            (
                BrowserFlags {
                    extensions: vec![PathBuf::from("/host/extension")],
                    ..BrowserFlags::default()
                },
                false,
                "--extension",
            ),
            (
                BrowserFlags {
                    profile_root: Some(PathBuf::from("/host/profile")),
                    ..BrowserFlags::default()
                },
                false,
                "--profile-root",
            ),
            (
                BrowserFlags {
                    preserve_native_extensions: true,
                    ..BrowserFlags::default()
                },
                false,
                "--preserve-native-extensions",
            ),
            (
                BrowserFlags {
                    ublock: false,
                    ..BrowserFlags::default()
                },
                false,
                "--no-ublock",
            ),
            (BrowserFlags::default(), true, "--http-only"),
        ];
        for (flags, http_only, option) in cases {
            let error = bctl_rejection(&flags, http_only, false, false)
                .expect("bctl must reject the host-only option");
            assert!(error.contains(option));
            assert!(error.contains("SHADOWDRIVER_CHROMIUM_BINARY"));
        }
        assert!(bctl_rejection(&BrowserFlags::default(), false, false, false).is_none());
    }

    #[test]
    fn test_bctl_rejects_renderer_process_limit() {
        let error = bctl_rejection(&BrowserFlags::default(), false, false, true)
            .expect("bctl must reject the renderer process limit");
        assert!(error.contains("SHADOWDRIVER_RENDERER_PROCESS_LIMIT"));
    }
}
