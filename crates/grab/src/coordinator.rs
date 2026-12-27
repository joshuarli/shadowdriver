//! Process-level orchestration for one or more independent website crawls.
//!
//! A `Cloner` remains deliberately site-local: it owns one output tree, one
//! scheduler/state database, and one set of workers. This module is the small
//! boundary that shares the one Chromium pool without merging that state.

use std::collections::BTreeMap;
use std::future::Future;
use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::pin::Pin;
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
use crate::control::{ControlReader, InteractionGate, dispatch_control};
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

type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
type CancelFuture = Pin<Box<dyn Future<Output = ()> + Send + 'static>>;

#[cfg(test)]
mod test_support {
    use super::*;
    use std::sync::MutexGuard;

    pub(crate) trait FakePool: Send + Sync {
        fn set_cookies_file(&self, path: PathBuf) -> BoxFuture<'_, Result<(), String>> {
            let _ = path;
            Box::pin(async { Ok(()) })
        }

        fn open_interactive_tab(&self, url: String) -> BoxFuture<'_, Result<(), String>> {
            let _ = url;
            Box::pin(async { Ok(()) })
        }

        fn terminate(&self) -> BoxFuture<'_, Result<(), String>> {
            Box::pin(async { Ok(()) })
        }

        fn force_terminate(&self) {}

        fn make_cloner(&self, request: ClonerRequest) -> Box<dyn FakeCloner>;
    }

    pub(crate) struct ClonerRequest {
        pub(crate) site_index: usize,
        pub(crate) seed: Url,
        pub(crate) cfg: Config,
        pub(crate) runtime_budget: Arc<RuntimeBudget>,
        pub(crate) events: Option<Arc<EventWriter>>,
        pub(crate) interaction: Option<Arc<InteractionGate>>,
        pub(crate) attached: bool,
    }

    pub(crate) trait FakeCloner: Send {
        fn run<'a>(&'a mut self) -> BoxFuture<'a, Result<RunResult, String>>;
    }

    pub(crate) trait FakeLog: Send + Sync {
        fn register_site(&self, path: PathBuf) -> BoxFuture<'_, Result<(), String>> {
            let _ = path;
            Box::pin(async { Ok(()) })
        }

        fn close_site(&self, path: PathBuf) -> BoxFuture<'_, Result<(), String>> {
            let _ = path;
            Box::pin(async { Ok(()) })
        }

        fn shutdown(&self) -> BoxFuture<'_, Result<(), String>> {
            Box::pin(async { Ok(()) })
        }
    }

    pub(crate) trait FakeTelemetry: Send + Sync {
        fn complete_site(&self, site_index: usize) -> BoxFuture<'_, Result<(), String>> {
            let _ = site_index;
            Box::pin(async { Ok(()) })
        }

        fn shutdown(&self) -> BoxFuture<'_, Result<(), String>> {
            Box::pin(async { Ok(()) })
        }
    }

    pub(crate) trait FakeShutdown: Send + Sync {
        fn cancel(&self);
    }

    pub(crate) struct CancelToken {
        cancelled: AtomicBool,
        notify: runtime::sync::Notify,
    }

    impl CancelToken {
        pub(crate) fn new() -> Self {
            Self {
                cancelled: AtomicBool::new(false),
                notify: runtime::sync::Notify::new(),
            }
        }

        pub(crate) fn cancel(&self) {
            self.cancelled.store(true, Ordering::Release);
            self.notify.notify_waiters();
        }

        pub(crate) fn is_cancelled(&self) -> bool {
            self.cancelled.load(Ordering::Acquire)
        }

        pub(crate) async fn cancelled(&self) {
            loop {
                if self.cancelled.load(Ordering::Acquire) {
                    return;
                }
                let listener = self.notify.notified();
                if self.cancelled.load(Ordering::Acquire) {
                    return;
                }
                listener.await;
            }
        }
    }

    pub(crate) struct Hooks {
        pub(crate) create_pool: Arc<
            dyn Fn(
                    shadowdriver::BrowserOptions,
                ) -> BoxFuture<'static, Result<Arc<dyn FakePool>, String>>
                + Send
                + Sync,
        >,
        pub(crate) init_process: Arc<dyn Fn(&Config, bool) + Send + Sync>,
        pub(crate) create_log:
            Arc<dyn Fn() -> Result<Arc<dyn FakeLog>, String> + Send + Sync>,
        pub(crate) create_telemetry: Arc<
            dyn Fn(Arc<dyn FakePool>, Vec<TelemetryDestination>) -> Arc<dyn FakeTelemetry>
                + Send
                + Sync,
        >,
        pub(crate) install_shutdown: Arc<
            dyn Fn(Arc<dyn Fn(i32) + Send + Sync>) -> Result<Arc<dyn FakeShutdown>, ()>
                + Send
                + Sync,
        >,
        pub(crate) cancel: Option<Arc<CancelToken>>,
    }

    static TEST_LOCK: Mutex<()> = Mutex::new(());
    static TEST_HOOKS: Mutex<Option<Arc<Hooks>>> = Mutex::new(None);

    pub(crate) struct Scope {
        _guard: MutexGuard<'static, ()>,
    }

    impl Drop for Scope {
        fn drop(&mut self) {
            *TEST_HOOKS.lock().unwrap_or_else(|error| error.into_inner()) = None;
        }
    }

    pub(crate) fn install(hooks: Hooks) -> Scope {
        let guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        *TEST_HOOKS.lock().unwrap_or_else(|error| error.into_inner()) = Some(Arc::new(hooks));
        Scope { _guard: guard }
    }

    pub(crate) fn hooks() -> Option<Arc<Hooks>> {
        TEST_HOOKS
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }
}

enum PoolHandle {
    Real(Arc<shadowdriver::Pool>),
    #[cfg(test)]
    Test(Arc<dyn test_support::FakePool>),
}

impl Clone for PoolHandle {
    fn clone(&self) -> Self {
        match self {
            Self::Real(pool) => Self::Real(Arc::clone(pool)),
            #[cfg(test)]
            Self::Test(pool) => Self::Test(Arc::clone(pool)),
        }
    }
}

impl PoolHandle {
    async fn set_cookies_file(&self, path: &Path) -> Result<(), String> {
        match self {
            Self::Real(pool) => pool
                .set_cookies_file(path)
                .await
                .map_err(|error| error.to_string()),
            #[cfg(test)]
            Self::Test(pool) => pool.set_cookies_file(path.to_path_buf()).await,
        }
    }

    async fn open_interactive_tab(&self, url: &str) -> Result<(), String> {
        match self {
            Self::Real(pool) => pool
                .open_interactive_tab(url)
                .await
                .map_err(|error| error.to_string()),
            #[cfg(test)]
            Self::Test(pool) => pool.open_interactive_tab(url.to_string()).await,
        }
    }

    async fn terminate(&self) -> Result<(), String> {
        match self {
            Self::Real(pool) => {
                pool.terminate().await;
                Ok(())
            }
            #[cfg(test)]
            Self::Test(pool) => pool.terminate().await,
        }
    }

    fn force_terminate(&self) {
        match self {
            Self::Real(pool) => pool.force_terminate(),
            #[cfg(test)]
            Self::Test(pool) => pool.force_terminate(),
        }
    }
}

enum LogHandle {
    Real(Arc<logging::LogMultiplexer>),
    #[cfg(test)]
    Test(Arc<dyn test_support::FakeLog>),
}

impl LogHandle {
    async fn register_site(&self, path: PathBuf) -> Result<(), String> {
        match self {
            Self::Real(mux) => mux.register_site(path).await,
            #[cfg(test)]
            Self::Test(mux) => mux.register_site(path).await,
        }
    }

    async fn close_site(&self, path: PathBuf) -> Result<(), String> {
        match self {
            Self::Real(mux) => mux.close_site(path).await,
            #[cfg(test)]
            Self::Test(mux) => mux.close_site(path).await,
        }
    }

    async fn shutdown(&self) -> Result<(), String> {
        match self {
            Self::Real(mux) => mux.shutdown().await,
            #[cfg(test)]
            Self::Test(mux) => mux.shutdown().await,
        }
    }

    fn dispatch(&self, cfg: &Config, label: &str, path: PathBuf, quiet: bool) -> tracing::Dispatch {
        match self {
            Self::Real(mux) => {
                logging::site_dispatch(cfg, label, path, Arc::clone(mux), quiet)
            }
            #[cfg(test)]
            Self::Test(_) => tracing::Dispatch::none(),
        }
    }
}

enum TelemetryHandle {
    Real(Arc<ChromiumTelemetry>),
    #[cfg(test)]
    Test(Arc<dyn test_support::FakeTelemetry>),
}

impl Clone for TelemetryHandle {
    fn clone(&self) -> Self {
        match self {
            Self::Real(telemetry) => Self::Real(Arc::clone(telemetry)),
            #[cfg(test)]
            Self::Test(telemetry) => Self::Test(Arc::clone(telemetry)),
        }
    }
}

impl TelemetryHandle {
    async fn complete_site(&self, site_index: usize) -> Result<(), String> {
        match self {
            Self::Real(telemetry) => telemetry.complete_site(site_index).await,
            #[cfg(test)]
            Self::Test(telemetry) => telemetry.complete_site(site_index).await,
        }
    }

    async fn shutdown(&self) -> Result<(), String> {
        match self {
            Self::Real(telemetry) => telemetry.shutdown().await,
            #[cfg(test)]
            Self::Test(telemetry) => telemetry.shutdown().await,
        }
    }
}

enum ShutdownGuard {
    Real(runtime::signal::Shutdown),
    #[cfg(test)]
    Test(Arc<dyn test_support::FakeShutdown>),
}

impl ShutdownGuard {
    fn cancel(&mut self) {
        match self {
            Self::Real(shutdown) => shutdown.cancel(),
            #[cfg(test)]
            Self::Test(shutdown) => shutdown.cancel(),
        }
    }
}

enum SiteRunner {
    Real(Cloner),
    #[cfg(test)]
    Test(Box<dyn test_support::FakeCloner>),
}

impl SiteRunner {
    fn run<'a>(&'a mut self) -> BoxFuture<'a, Result<RunResult, String>> {
        match self {
            Self::Real(cloner) => {
                Box::pin(async move { cloner.run().await.map_err(|error| error.to_string()) })
            }
            #[cfg(test)]
            Self::Test(cloner) => cloner.run(),
        }
    }
}

#[cfg(not(test))]
fn has_test_hooks() -> bool {
    false
}

#[cfg(test)]
fn has_test_hooks() -> bool {
    test_support::hooks().is_some()
}

#[cfg(not(test))]
async fn make_pool(options: BrowserOptions) -> Result<PoolHandle, String> {
    shadowdriver::Pool::new(options)
        .await
        .map(|pool| PoolHandle::Real(Arc::new(pool)))
        .map_err(|error| error.to_string())
}

#[cfg(test)]
async fn make_pool(options: BrowserOptions) -> Result<PoolHandle, String> {
    if let Some(hooks) = test_support::hooks() {
        let pool = (hooks.create_pool)(options).await?;
        Ok(PoolHandle::Test(pool))
    } else {
        shadowdriver::Pool::new(options)
            .await
            .map(|pool| PoolHandle::Real(Arc::new(pool)))
            .map_err(|error| error.to_string())
    }
}

#[cfg(not(test))]
fn init_logging(cfg: &Config, quiet: bool) {
    logging::init_process(cfg, quiet);
}

#[cfg(test)]
fn init_logging(cfg: &Config, quiet: bool) {
    if let Some(hooks) = test_support::hooks() {
        (hooks.init_process)(cfg, quiet);
    } else {
        logging::init_process(cfg, quiet);
    }
}

#[cfg(not(test))]
fn make_log() -> Result<LogHandle, String> {
    logging::LogMultiplexer::new().map(LogHandle::Real)
}

#[cfg(test)]
fn make_log() -> Result<LogHandle, String> {
    if let Some(hooks) = test_support::hooks() {
        Ok(LogHandle::Test((hooks.create_log)()?))
    } else {
        logging::LogMultiplexer::new().map(LogHandle::Real)
    }
}

#[cfg(not(test))]
fn make_telemetry(pool: &PoolHandle, destinations: Vec<TelemetryDestination>) -> TelemetryHandle {
    match pool {
        PoolHandle::Real(pool) => {
            TelemetryHandle::Real(ChromiumTelemetry::start(Arc::clone(pool), destinations))
        }
    }
}

#[cfg(test)]
fn make_telemetry(pool: &PoolHandle, destinations: Vec<TelemetryDestination>) -> TelemetryHandle {
    match pool {
        PoolHandle::Real(pool) => {
            TelemetryHandle::Real(ChromiumTelemetry::start(Arc::clone(pool), destinations))
        }
        PoolHandle::Test(pool) => {
            let hooks = test_support::hooks().expect("coordinator test hooks");
            TelemetryHandle::Test((hooks.create_telemetry)(Arc::clone(pool), destinations))
        }
    }
}

#[cfg(not(test))]
fn install_shutdown(
    callback: Arc<dyn Fn(i32) + Send + Sync>,
) -> Result<ShutdownGuard, ()> {
    runtime::signal::install_shutdown_with(move |signum| callback(signum))
        .map(ShutdownGuard::Real)
}

#[cfg(test)]
fn install_shutdown(
    callback: Arc<dyn Fn(i32) + Send + Sync>,
) -> Result<ShutdownGuard, ()> {
    if let Some(hooks) = test_support::hooks() {
        (hooks.install_shutdown)(callback).map(ShutdownGuard::Test)
    } else {
        runtime::signal::install_shutdown_with(move |signum| callback(signum))
            .map(ShutdownGuard::Real)
    }
}

#[cfg(not(test))]
fn cancel_waiter() -> CancelFuture {
    Box::pin(std::future::pending())
}

#[cfg(test)]
fn cancel_waiter() -> CancelFuture {
    match test_support::hooks().and_then(|hooks| hooks.cancel.clone()) {
        Some(token) => Box::pin(async move { token.cancelled().await }),
        None => Box::pin(std::future::pending()),
    }
}

async fn race_cancel<T, F: Future<Output = T>>(future: F) -> Result<T, ()> {
    futures_lite::future::race(async { Some(future.await) }, async {
        cancel_waiter().await;
        None
    })
    .await
    .ok_or(())
}

#[allow(clippy::too_many_arguments)]
#[cfg(not(test))]
fn create_site_runner(
    pool: &PoolHandle,
    seed: Url,
    cfg: Config,
    runtime_budget: Arc<RuntimeBudget>,
    browser_admission: Arc<BrowserAdmission>,
    site_index: usize,
    auth_cookie_source: Option<Arc<BrowserCookieSource>>,
    events: Option<Arc<EventWriter>>,
    gate: Option<Arc<InteractionGate>>,
    attached: bool,
) -> SiteRunner {
    match pool {
        PoolHandle::Real(real_pool) => SiteRunner::Real(Cloner::with_context(
            seed,
            cfg,
            Arc::clone(real_pool),
            runtime_budget,
            browser_admission,
            site_index,
            auth_cookie_source,
            events,
            gate,
            attached,
        )),
    }
}

#[allow(clippy::too_many_arguments)]
#[cfg(test)]
fn create_site_runner(
    pool: &PoolHandle,
    seed: Url,
    cfg: Config,
    runtime_budget: Arc<RuntimeBudget>,
    browser_admission: Arc<BrowserAdmission>,
    site_index: usize,
    auth_cookie_source: Option<Arc<BrowserCookieSource>>,
    events: Option<Arc<EventWriter>>,
    gate: Option<Arc<InteractionGate>>,
    attached: bool,
) -> SiteRunner {
    match pool {
        PoolHandle::Real(real_pool) => SiteRunner::Real(Cloner::with_context(
            seed,
            cfg,
            Arc::clone(real_pool),
            runtime_budget,
            browser_admission,
            site_index,
            auth_cookie_source,
            events,
            gate,
            attached,
        )),
        PoolHandle::Test(fake_pool) => {
            let request = test_support::ClonerRequest {
                site_index,
                seed,
                cfg,
                runtime_budget,
                events,
                interaction: gate,
                attached,
            };
            SiteRunner::Test(fake_pool.make_cloner(request))
        }
    }
}

async fn unwind_startup(
    control: Option<Arc<ControlReader>>,
    mut control_join: Option<shadowdriver::rt::JoinHandle<()>>,
    telemetry: Option<TelemetryHandle>,
    pool: &PoolHandle,
    log_mux: Option<LogHandle>,
) {
    if let Some(reader) = &control {
        reader.stop();
    }
    if let Some(join) = control_join.take() {
        let _ = join.await;
    }
    drop(control);
    if let Some(telemetry) = telemetry
        && let Err(error) = telemetry.shutdown().await
    {
        tracing::error!("coordinator startup cleanup failed owner=telemetry: {error}");
    }
    if let Err(error) = pool.terminate().await {
        tracing::error!("coordinator startup cleanup failed owner=browser pool: {error}");
    }
    if let Some(log_mux) = log_mux
        && let Err(error) = log_mux.shutdown().await
    {
        tracing::error!("coordinator startup cleanup failed owner=log multiplexer: {error}");
    }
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
    init_logging(common_cfg, quiet);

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
    let chromium_startup = if flags.control_url.is_none() && !use_bctl && !has_test_hooks() {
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
    let pool = match make_pool(browser_opts).await {
        Ok(pool) => pool,
        Err(error) => {
            let message = format!("failed to start browser: {error}");
            finish_events(&mut events, &mut events_finished, OUTCOME_FAILED, &message);
            return Err(message);
        }
    };

    let runtime_budget = Arc::new(RuntimeBudget::new());
    let interrupted = Arc::new(AtomicBool::new(false));
    let received_signum = Arc::new(Mutex::new(None::<i32>));

    let auth_cookie_source = if flags.interactive || common_cfg.cookies.is_some() {
        match &pool {
            PoolHandle::Real(real_pool) => Some(Arc::new(BrowserCookieSource::new(
                Arc::clone(real_pool) as Arc<dyn CookiePool>,
                60.0,
            ))),
            #[cfg(test)]
            PoolHandle::Test(_) => None,
        }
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
                let _ = pool.terminate().await;
                return Err(message);
            }
        };
        reader.start();
        let reader = Arc::new(reader);
        control_join = Some(runtime::spawn(dispatch_control(
            Arc::clone(&reader),
            Arc::clone(&runtime_budget),
            gates.clone(),
        )));
        control = Some(reader);
    }

    if let Some(path) = common_cfg.cookies.as_deref() {
        match race_cancel(pool.set_cookies_file(path)).await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                let message = format!("failed to install cookies from {}: {error}", path.display());
                finish_events(&mut events, &mut events_finished, OUTCOME_FAILED, &message);
                unwind_startup(
                    control.take(),
                    control_join.take(),
                    None,
                    &pool,
                    None,
                )
                .await;
                return Err(message);
            }
            Err(()) => {
                finish_events(&mut events, &mut events_finished, OUTCOME_FAILED, "cancelled");
                unwind_startup(
                    control.take(),
                    control_join.take(),
                    None,
                    &pool,
                    None,
                )
                .await;
                return Err("cancelled".to_owned());
            }
        }
    }

    if flags.interactive {
        for site in &plan.sites {
            match race_cancel(pool.open_interactive_tab(site.seed.as_str())).await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => {
                    let message = format!(
                        "failed to open interactive tab for {}: {error}",
                        site.display_label
                    );
                    finish_events(&mut events, &mut events_finished, OUTCOME_FAILED, &message);
                    unwind_startup(
                        control.take(),
                        control_join.take(),
                        None,
                        &pool,
                        None,
                    )
                    .await;
                    return Err(message);
                }
                Err(()) => {
                    finish_events(&mut events, &mut events_finished, OUTCOME_FAILED, "cancelled");
                    unwind_startup(
                        control.take(),
                        control_join.take(),
                        None,
                        &pool,
                        None,
                    )
                    .await;
                    return Err("cancelled".to_owned());
                }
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
                unwind_startup(
                    control.take(),
                    control_join.take(),
                    None,
                    &pool,
                    None,
                )
                .await;
                return Err(message.to_string());
            }
        }
    }

    // No site dispatch exists before browser/cookie startup succeeds, so the
    // multiplexer cannot leak a background writer on an early startup error.
    let mux = match make_log() {
        Ok(mux) => mux,
        Err(error) => {
            let message = format!("{error}");
            finish_events(&mut events, &mut events_finished, OUTCOME_FAILED, &message);
            unwind_startup(control.take(), control_join.take(), None, &pool, None).await;
            return Err(error);
        }
    };
    for site in &plan.sites {
        let log_path = site.out_root.join("_grab").join("grab.log");
        match race_cancel(mux.register_site(log_path)).await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                let message = format!("{error}");
                finish_events(&mut events, &mut events_finished, OUTCOME_FAILED, &message);
                unwind_startup(
                    control.take(),
                    control_join.take(),
                    None,
                    &pool,
                    Some(mux),
                )
                .await;
                return Err(error);
            }
            Err(()) => {
                finish_events(&mut events, &mut events_finished, OUTCOME_FAILED, "cancelled");
                unwind_startup(
                    control.take(),
                    control_join.take(),
                    None,
                    &pool,
                    Some(mux),
                )
                .await;
                return Err("cancelled".to_owned());
            }
        }
    }

    // Chromium telemetry belongs to the shared browser process. It is the
    // only component that samples or writes Chromium resource evidence.
    let telemetry = make_telemetry(
        &pool,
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
    let interrupt_pool = pool.clone();
    let interrupt_budget = Arc::clone(&runtime_budget);
    let interrupted_by_signal = Arc::clone(&interrupted);
    let signal_signum = Arc::clone(&received_signum);
    let callback: Arc<dyn Fn(i32) + Send + Sync> = Arc::new(move |signum| {
        {
            let mut received = signal_signum.lock().unwrap();
            if received.is_none() {
                *received = Some(signum);
            }
        }
        interrupted_by_signal.store(true, Ordering::Release);
        interrupt_budget.interrupt();
        interrupt_pool.force_terminate();
    });
    let mut shutdown_guard = match install_shutdown(callback) {
        Ok(shutdown) => shutdown,
        Err(()) => {
            let message = "failed to install shutdown signal handlers";
            finish_events(&mut events, &mut events_finished, OUTCOME_FAILED, message);
            unwind_startup(
                control.take(),
                control_join.take(),
                Some(telemetry),
                &pool,
                Some(mux),
            )
            .await;
            return Err(message.into());
        }
    };
    let log_mux = mux;

    struct SiteCompletion {
        input_index: usize,
        label: String,
        log_path: PathBuf,
        result: Result<RunResult, String>,
    }

    let (completion_tx, completion_rx) = async_channel::unbounded();
    let mut site_tasks = runtime::task::JoinSet::new();
    let browser_admission = Arc::new(BrowserAdmission::new(plan.totals.browser_pages));
    for site in plan.sites.iter().cloned() {
        if !quiet {
            eprintln!("[{}] Starting: {}", site.display_label, site.seed);
        }
        let log_path = site.out_root.join("_grab").join("grab.log");
        let dispatch = log_mux.dispatch(&site.cfg, &site.display_label, log_path.clone(), quiet);
        let site_pool = pool.clone();
        let site_telemetry = telemetry.clone();
        let site_runtime_budget = Arc::clone(&runtime_budget);
        let site_browser_admission = Arc::clone(&browser_admission);
        let site_auth = auth_cookie_source.clone();
        let site_events = events.clone();
        let site_gate = gates.get(site.input_index).cloned().flatten();
        let site_attached = flags.control_url.is_some();
        let completion_tx = completion_tx.clone();
        let persist_stats = site.cfg.persist;
        tracing::dispatcher::with_default(&dispatch, || {
            site_tasks.spawn(async move {
                tracing::info!(site = %site.display_label, "site crawl started");
                let mut runner = create_site_runner(
                    &site_pool,
                    site.seed,
                    site.cfg,
                    site_runtime_budget,
                    site_browser_admission,
                    site.input_index,
                    site_auth,
                    site_events,
                    site_gate,
                    site_attached,
                );
                let mut result = runner.run().await;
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
        });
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
        let budget_pool = pool.clone();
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

    let mut results = Vec::with_capacity(plan.sites.len());
    let mut task_failures = Vec::new();
    let mut remaining = plan.sites.len();
    let mut cancelled_run = false;
    while remaining > 0 {
        match race_cancel(completion_rx.recv()).await {
            Ok(Ok(completion)) => {
                remaining -= 1;
                match completion.result {
                    Ok(result) => results.push((completion.input_index, completion.label, result)),
                    Err(error) => task_failures.push(format!("{}: {error}", completion.label)),
                }
            }
            Ok(Err(_)) => break,
            Err(()) => {
                cancelled_run = true;
                break;
            }
        }
    }
    if cancelled_run {
        finish_events(&mut events, &mut events_finished, OUTCOME_FAILED, "cancelled");
        site_tasks.cancel_all();
        site_tasks.aclose().await;
    } else {
        while let Some(joined) = site_tasks.join_next().await {
            if let Err(error) = joined {
                task_failures.push(format!("site task: {error}"));
            }
        }
    }
    shutdown_guard.cancel();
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
    for site in &plan.sites {
        let path = site.out_root.join("_grab").join("grab.log");
        if let Err(error) = log_mux.close_site(path).await {
            tracing::error!(
                "coordinator cleanup failed owner={}: {error}",
                site.display_label
            );
            task_failures.push(format!("{}: {error}", site.display_label));
        }
    }
    if let Err(error) = telemetry.shutdown().await {
        tracing::error!("coordinator cleanup failed owner=telemetry: {error}");
        task_failures.push(format!("telemetry: {error}"));
    }
    // No cloner owns this transition: fast sites cannot close the browser
    // while slower sites still hold the shared pool.
    if let Err(error) = pool.terminate().await {
        tracing::error!("coordinator cleanup failed owner=browser pool: {error}");
        task_failures.push(format!("browser pool: {error}"));
    }
    if let Err(error) = log_mux.shutdown().await {
        tracing::error!("coordinator cleanup failed owner=log multiplexer: {error}");
        task_failures.push(format!("log multiplexer: {error}"));
    }
    if cancelled_run {
        return Err("cancelled".to_owned());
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
        let signum = received_signum
            .lock()
            .unwrap()
            .unwrap_or(runtime::signal::SIGINT);
        if signum == runtime::signal::SIGTERM {
            eprintln!("Batch terminated by SIGTERM after durable shutdown");
            std::process::exit(143);
        }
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
    use crate::finalize::FinalizationSummary;
    use crate::urlx;
    use std::sync::atomic::AtomicUsize;
    use std::time::Duration;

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

    fn run_result(out_dir: &Path, pages: i64, assets: i64) -> RunResult {
        RunResult {
            progress: Progress {
                pages,
                assets,
                ..Progress::default()
            },
            out_dir: out_dir.to_string_lossy().to_string(),
            failures: Vec::new(),
            finalization: FinalizationSummary::default(),
            required_resources: None,
        }
    }

    fn plan_for(tmp: &Path) -> BatchPlan {
        let mut cfg = cfg();
        cfg.out_dir = tmp.to_path_buf();
        BatchPlan::build(seeds(&["example.com"]), cfg).unwrap()
    }

    fn read_event_lines(path: &Path) -> Vec<String> {
        std::fs::read_to_string(path)
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    struct EmptyLog;

    impl test_support::FakeLog for EmptyLog {}

    struct EmptyTelemetry;

    impl test_support::FakeTelemetry for EmptyTelemetry {}

    struct EmptyShutdown;

    impl test_support::FakeShutdown for EmptyShutdown {
        fn cancel(&self) {}
    }

    struct Event {
        set: AtomicBool,
        notify: runtime::sync::Notify,
    }

    impl Event {
        fn new() -> Self {
            Self {
                set: AtomicBool::new(false),
                notify: runtime::sync::Notify::new(),
            }
        }

        fn set(&self) {
            self.set.store(true, Ordering::Release);
            self.notify.notify_waiters();
        }

        async fn wait(&self) {
            loop {
                if self.set.load(Ordering::Acquire) {
                    return;
                }
                let listener = self.notify.notified();
                if self.set.load(Ordering::Acquire) {
                    return;
                }
                listener.await;
            }
        }
    }

    struct Gate {
        released: AtomicBool,
        notify: runtime::sync::Notify,
    }

    impl Gate {
        fn new() -> Self {
            Self {
                released: AtomicBool::new(false),
                notify: runtime::sync::Notify::new(),
            }
        }

        fn release(&self) {
            self.released.store(true, Ordering::Release);
            self.notify.notify_waiters();
        }

        async fn wait(&self) {
            loop {
                if self.released.load(Ordering::Acquire) {
                    return;
                }
                let listener = self.notify.notified();
                if self.released.load(Ordering::Acquire) {
                    return;
                }
                listener.await;
            }
        }
    }

    struct DropFlag(Arc<AtomicBool>);

    impl Drop for DropFlag {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Release);
        }
    }

    struct RecordingCloner {
        events: Option<Arc<EventWriter>>,
        out_dir: PathBuf,
    }

    impl test_support::FakeCloner for RecordingCloner {
        fn run<'a>(&'a mut self) -> BoxFuture<'a, Result<RunResult, String>> {
            let events = self.events.clone();
            let out_dir = self.out_dir.clone();
            Box::pin(async move {
                let events = events.expect("events writer");
                events.progress(1, 0, 2, 0, 0).unwrap();
                Ok(run_result(&out_dir, 1, 2))
            })
        }
    }

    struct RecordingPool;

    impl test_support::FakePool for RecordingPool {
        fn make_cloner(
            &self,
            request: test_support::ClonerRequest,
        ) -> Box<dyn test_support::FakeCloner> {
            Box::new(RecordingCloner {
                events: request.events,
                out_dir: request.cfg.out_dir,
            })
        }
    }

    struct WaitingCloner {
        budget: Arc<RuntimeBudget>,
        out_dir: PathBuf,
    }

    impl test_support::FakeCloner for WaitingCloner {
        fn run<'a>(&'a mut self) -> BoxFuture<'a, Result<RunResult, String>> {
            let budget = Arc::clone(&self.budget);
            let out_dir = self.out_dir.clone();
            Box::pin(async move {
                budget.cancelled().await;
                Ok(run_result(&out_dir, 0, 0))
            })
        }
    }

    struct WaitingPool;

    impl test_support::FakePool for WaitingPool {
        fn make_cloner(
            &self,
            request: test_support::ClonerRequest,
        ) -> Box<dyn test_support::FakeCloner> {
            Box::new(WaitingCloner {
                budget: request.runtime_budget,
                out_dir: request.cfg.out_dir,
            })
        }
    }

    #[test]
    fn test_coordinator_writes_started_progress_and_finished() {
        let tmp = TempRoot::new("events-started");
        std::fs::create_dir_all(tmp.path()).unwrap();
        let events_path = tmp.path().join("events.jsonl");
        let pool: Arc<dyn test_support::FakePool> = Arc::new(RecordingPool);
        let pool_hook = Arc::clone(&pool);
        let hooks = test_support::Hooks {
            create_pool: Arc::new(move |_| {
                let pool = Arc::clone(&pool_hook);
                Box::pin(async move { Ok(pool) })
            }),
            init_process: Arc::new(|_, _| {}),
            create_log: Arc::new(|| Ok(Arc::new(EmptyLog) as Arc<dyn test_support::FakeLog>)),
            create_telemetry: Arc::new(|_, _| {
                Arc::new(EmptyTelemetry) as Arc<dyn test_support::FakeTelemetry>
            }),
            install_shutdown: Arc::new(|_| {
                Ok(Arc::new(EmptyShutdown) as Arc<dyn test_support::FakeShutdown>)
            }),
            cancel: None,
        };
        let _scope = test_support::install(hooks);
        let flags = BrowserFlags {
            binary: Some(PathBuf::from("/fake/chromium")),
            control_url: Some("http://127.0.0.1:9".to_owned()),
            events: Some(events_path.clone()),
            ..BrowserFlags::default()
        };
        async_io::block_on(run(plan_for(tmp.path()), flags, true)).unwrap();
        let records = read_event_lines(&events_path);
        assert_eq!(
            records[0],
            format!(
                "{{\"type\":\"started\",\"version\":1,\"urls\":[\"https://example.com/\"],\"out\":\"{}\"}}",
                tmp.path().display()
            )
        );
        assert!(records.iter().any(|record| record
            == "{\"type\":\"progress\",\"pages_done\":1,\"pages_queued\":0,\"assets_done\":2,\"browser_failures\":0,\"rate_limit_waits\":0}"));
        let last = records.last().unwrap();
        assert!(last.contains("\"type\":\"finished\""));
        assert!(last.contains("\"outcome\":\"succeeded\""));
        assert_eq!(
            records
                .iter()
                .filter(|record| record.contains("\"type\":\"finished\""))
                .count(),
            1
        );
    }

    #[test]
    fn test_coordinator_reports_cancelled_after_control_command() {
        let tmp = TempRoot::new("events-cancel");
        std::fs::create_dir_all(tmp.path()).unwrap();
        let events_path = tmp.path().join("events.jsonl");
        let control_path = tmp.path().join("control");
        std::fs::write(&control_path, "cancel\n").unwrap();
        let pool: Arc<dyn test_support::FakePool> = Arc::new(WaitingPool);
        let pool_hook = Arc::clone(&pool);
        let hooks = test_support::Hooks {
            create_pool: Arc::new(move |_| {
                let pool = Arc::clone(&pool_hook);
                Box::pin(async move { Ok(pool) })
            }),
            init_process: Arc::new(|_, _| {}),
            create_log: Arc::new(|| Ok(Arc::new(EmptyLog) as Arc<dyn test_support::FakeLog>)),
            create_telemetry: Arc::new(|_, _| {
                Arc::new(EmptyTelemetry) as Arc<dyn test_support::FakeTelemetry>
            }),
            install_shutdown: Arc::new(|_| {
                Ok(Arc::new(EmptyShutdown) as Arc<dyn test_support::FakeShutdown>)
            }),
            cancel: None,
        };
        let _scope = test_support::install(hooks);
        let flags = BrowserFlags {
            binary: Some(PathBuf::from("/fake/chromium")),
            control_url: Some("http://127.0.0.1:9".to_owned()),
            events: Some(events_path.clone()),
            control: Some(control_path),
            ..BrowserFlags::default()
        };
        async_io::block_on(run(plan_for(tmp.path()), flags, true)).unwrap();
        let records = read_event_lines(&events_path);
        let last = records.last().unwrap();
        assert!(last.contains("\"type\":\"finished\""));
        assert!(last.contains("\"outcome\":\"cancelled\""));
        assert_eq!(
            records
                .iter()
                .filter(|record| record.contains("\"type\":\"finished\""))
                .count(),
            1
        );
    }

    struct LifecyclePool {
        terminated: Arc<AtomicUsize>,
        started: Arc<Event>,
        stopped: Arc<AtomicBool>,
        block_cookies: Option<Arc<Event>>,
    }

    impl test_support::FakePool for LifecyclePool {
        fn set_cookies_file(&self, _path: PathBuf) -> BoxFuture<'_, Result<(), String>> {
            if let Some(entered) = &self.block_cookies {
                let entered = Arc::clone(entered);
                Box::pin(async move {
                    entered.set();
                    std::future::pending::<Result<(), String>>().await
                })
            } else {
                Box::pin(async { Ok(()) })
            }
        }

        fn terminate(&self) -> BoxFuture<'_, Result<(), String>> {
            let terminated = Arc::clone(&self.terminated);
            Box::pin(async move {
                terminated.fetch_add(1, Ordering::AcqRel);
                Err("pool cleanup failed".to_owned())
            })
        }

        fn make_cloner(
            &self,
            _request: test_support::ClonerRequest,
        ) -> Box<dyn test_support::FakeCloner> {
            Box::new(BlockedCloner {
                started: Arc::clone(&self.started),
                stopped: Arc::clone(&self.stopped),
            })
        }
    }

    struct BlockedCloner {
        started: Arc<Event>,
        stopped: Arc<AtomicBool>,
    }

    impl test_support::FakeCloner for BlockedCloner {
        fn run<'a>(&'a mut self) -> BoxFuture<'a, Result<RunResult, String>> {
            let started = Arc::clone(&self.started);
            let stopped = Arc::clone(&self.stopped);
            Box::pin(async move {
                let _flag = DropFlag(stopped);
                started.set();
                std::future::pending::<Result<RunResult, String>>().await
            })
        }
    }

    struct LifecycleMux {
        closed: Arc<Mutex<Vec<PathBuf>>>,
        shutdowns: Arc<AtomicUsize>,
        close_entered: Arc<Event>,
        finish_close: Arc<Gate>,
        block_register: Option<Arc<Event>>,
    }

    impl test_support::FakeLog for LifecycleMux {
        fn register_site(&self, _path: PathBuf) -> BoxFuture<'_, Result<(), String>> {
            if let Some(entered) = &self.block_register {
                let entered = Arc::clone(entered);
                Box::pin(async move {
                    entered.set();
                    std::future::pending::<Result<(), String>>().await
                })
            } else {
                Box::pin(async { Ok(()) })
            }
        }

        fn close_site(&self, path: PathBuf) -> BoxFuture<'_, Result<(), String>> {
            let closed = Arc::clone(&self.closed);
            let close_entered = Arc::clone(&self.close_entered);
            let finish_close = Arc::clone(&self.finish_close);
            Box::pin(async move {
                close_entered.set();
                finish_close.wait().await;
                closed.lock().unwrap().push(path);
                Err("log cleanup failed".to_owned())
            })
        }

        fn shutdown(&self) -> BoxFuture<'_, Result<(), String>> {
            let shutdowns = Arc::clone(&self.shutdowns);
            Box::pin(async move {
                shutdowns.fetch_add(1, Ordering::AcqRel);
                Err("mux cleanup failed".to_owned())
            })
        }
    }

    struct LifecycleTelemetry {
        shutdowns: Arc<AtomicUsize>,
    }

    impl test_support::FakeTelemetry for LifecycleTelemetry {
        fn shutdown(&self) -> BoxFuture<'_, Result<(), String>> {
            let shutdowns = Arc::clone(&self.shutdowns);
            Box::pin(async move {
                shutdowns.fetch_add(1, Ordering::AcqRel);
                Err("telemetry cleanup failed".to_owned())
            })
        }
    }

    struct ShutdownState {
        cancelled: AtomicBool,
        done: AtomicBool,
    }

    impl test_support::FakeShutdown for ShutdownState {
        fn cancel(&self) {
            self.cancelled.store(true, Ordering::Release);
            self.done.store(true, Ordering::Release);
        }
    }

    #[test]
    fn test_external_cancellation_closes_every_owned_resource_once() {
        let tmp = TempRoot::new("lifecycle-cancel");
        std::fs::create_dir_all(tmp.path()).unwrap();
        let started = Arc::new(Event::new());
        let stopped = Arc::new(AtomicBool::new(false));
        let terminated = Arc::new(AtomicUsize::new(0));
        let closed = Arc::new(Mutex::new(Vec::new()));
        let mux_shutdowns = Arc::new(AtomicUsize::new(0));
        let close_entered = Arc::new(Event::new());
        let finish_close = Arc::new(Gate::new());
        let telemetry_shutdowns = Arc::new(AtomicUsize::new(0));
        let shutdown_state = Arc::new(ShutdownState {
            cancelled: AtomicBool::new(false),
            done: AtomicBool::new(false),
        });
        let cancel_token = Arc::new(test_support::CancelToken::new());
        let pool: Arc<dyn test_support::FakePool> = Arc::new(LifecyclePool {
            terminated: Arc::clone(&terminated),
            started: Arc::clone(&started),
            stopped: Arc::clone(&stopped),
            block_cookies: None,
        });
        let mux = Arc::new(LifecycleMux {
            closed: Arc::clone(&closed),
            shutdowns: Arc::clone(&mux_shutdowns),
            close_entered: Arc::clone(&close_entered),
            finish_close: Arc::clone(&finish_close),
            block_register: None,
        });
        let telemetry = Arc::new(LifecycleTelemetry {
            shutdowns: Arc::clone(&telemetry_shutdowns),
        });
        let pool_hook = Arc::clone(&pool);
        let mux_hook: Arc<dyn test_support::FakeLog> = mux.clone();
        let telemetry_hook: Arc<dyn test_support::FakeTelemetry> = telemetry.clone();
        let shutdown_hook: Arc<dyn test_support::FakeShutdown> = shutdown_state.clone();
        let hooks = test_support::Hooks {
            create_pool: Arc::new(move |_| {
                let pool = Arc::clone(&pool_hook);
                Box::pin(async move { Ok(pool) })
            }),
            init_process: Arc::new(|_, _| {}),
            create_log: Arc::new(move || Ok(Arc::clone(&mux_hook))),
            create_telemetry: Arc::new(move |_, _| Arc::clone(&telemetry_hook)),
            install_shutdown: Arc::new(move |_| Ok(Arc::clone(&shutdown_hook))),
            cancel: Some(Arc::clone(&cancel_token)),
        };
        let _scope = test_support::install(hooks);
        let mut plan_cfg = cfg();
        plan_cfg.out_dir = tmp.path().to_path_buf();
        plan_cfg.max_runtime = Duration::from_secs(3600);
        let plan = BatchPlan::build(seeds(&["example.com"]), plan_cfg).unwrap();
        let flags = BrowserFlags {
            binary: Some(PathBuf::from("/fake/chromium")),
            profile_root: Some(tmp.path().join("profile")),
            ..BrowserFlags::default()
        };
        let capture = runtime::capture::capture();
        let result = capture.with_events(|| {
            async_io::block_on(async {
                let token = Arc::clone(&cancel_token);
                let driver_started = Arc::clone(&started);
                let driver_close_entered = Arc::clone(&close_entered);
                let driver_finish_close = Arc::clone(&finish_close);
                let driver = async move {
                    driver_started.wait().await;
                    token.cancel();
                    driver_close_entered.wait().await;
                    token.cancel();
                    driver_finish_close.release();
                };
                let (result, ()) = futures_lite::future::zip(
                    run(plan, flags, true),
                    driver,
                )
                .await;
                result
            })
        });
        assert!(result.is_err());
        assert!(stopped.load(Ordering::Acquire));
        assert_eq!(
            *closed.lock().unwrap(),
            vec![
                tmp.path()
                    .join("example.com")
                    .join("_grab")
                    .join("grab.log")
            ]
        );
        assert_eq!(telemetry_shutdowns.load(Ordering::Acquire), 1);
        assert_eq!(terminated.load(Ordering::Acquire), 1);
        assert_eq!(mux_shutdowns.load(Ordering::Acquire), 1);
        assert!(shutdown_state.cancelled.load(Ordering::Acquire));
        for phrase in [
            "log cleanup failed",
            "telemetry cleanup failed",
            "pool cleanup failed",
            "mux cleanup failed",
        ] {
            assert!(
                capture
                    .messages()
                    .iter()
                    .any(|message| message.contains(phrase)),
                "missing {phrase} in {:?}",
                capture.messages()
            );
        }
    }

    #[test]
    fn test_cancellation_during_startup_unwinds_initialized_resources() {
        for stage in ["cookie installation", "log registration"] {
            let tmp = TempRoot::new("lifecycle-startup");
            std::fs::create_dir_all(tmp.path()).unwrap();
            let setup_entered = Arc::new(Event::new());
            let terminated = Arc::new(AtomicUsize::new(0));
            let mux_creations = Arc::new(AtomicUsize::new(0));
            let mux_shutdowns = Arc::new(AtomicUsize::new(0));
            let telemetry_shutdowns = Arc::new(AtomicUsize::new(0));
            let shutdown_state = Arc::new(ShutdownState {
                cancelled: AtomicBool::new(false),
                done: AtomicBool::new(false),
            });
            let cancel_token = Arc::new(test_support::CancelToken::new());
            let pool: Arc<dyn test_support::FakePool> = Arc::new(LifecyclePool {
                terminated: Arc::clone(&terminated),
                started: Arc::new(Event::new()),
                stopped: Arc::new(AtomicBool::new(false)),
                block_cookies: (stage == "cookie installation").then(|| Arc::clone(&setup_entered)),
            });
            let mux = Arc::new(LifecycleMux {
                closed: Arc::new(Mutex::new(Vec::new())),
                shutdowns: Arc::clone(&mux_shutdowns),
                close_entered: Arc::new(Event::new()),
                finish_close: Arc::new(Gate::new()),
                block_register: (stage == "log registration").then(|| Arc::clone(&setup_entered)),
            });
            let telemetry = Arc::new(LifecycleTelemetry {
                shutdowns: Arc::clone(&telemetry_shutdowns),
            });
            let pool_hook = Arc::clone(&pool);
            let mux_hook: Arc<dyn test_support::FakeLog> = mux.clone();
            let mux_creations_hook = Arc::clone(&mux_creations);
            let telemetry_hook: Arc<dyn test_support::FakeTelemetry> = telemetry.clone();
            let shutdown_hook: Arc<dyn test_support::FakeShutdown> = shutdown_state.clone();
            let hooks = test_support::Hooks {
                create_pool: Arc::new(move |_| {
                    let pool = Arc::clone(&pool_hook);
                    Box::pin(async move { Ok(pool) })
                }),
                init_process: Arc::new(|_, _| {}),
                create_log: Arc::new(move || {
                    mux_creations_hook.fetch_add(1, Ordering::AcqRel);
                    Ok(Arc::clone(&mux_hook))
                }),
                create_telemetry: Arc::new(move |_, _| Arc::clone(&telemetry_hook)),
                install_shutdown: Arc::new(move |_| Ok(Arc::clone(&shutdown_hook))),
                cancel: Some(Arc::clone(&cancel_token)),
            };
            let _scope = test_support::install(hooks);
            let mut plan_cfg = cfg();
            plan_cfg.out_dir = tmp.path().to_path_buf();
            if stage == "cookie installation" {
                plan_cfg.cookies = Some(tmp.path().join("cookies.json"));
            }
            let plan = BatchPlan::build(seeds(&["example.com"]), plan_cfg).unwrap();
            let flags = BrowserFlags {
                binary: Some(PathBuf::from("/fake/chromium")),
                profile_root: Some(tmp.path().join("profile")),
                ..BrowserFlags::default()
            };
            let capture = runtime::capture::capture();
            let result = capture.with_events(|| {
                async_io::block_on(async {
                    let token = Arc::clone(&cancel_token);
                    let driver_setup = Arc::clone(&setup_entered);
                    let driver = async move {
                        driver_setup.wait().await;
                        token.cancel();
                    };
                    let (result, ()) = futures_lite::future::zip(
                        run(plan, flags, true),
                        driver,
                    )
                    .await;
                    result
                })
            });
            assert!(result.is_err());
            assert_eq!(terminated.load(Ordering::Acquire), 1);
            let expected_mux = usize::from(stage == "log registration");
            assert_eq!(mux_creations.load(Ordering::Acquire), expected_mux);
            assert_eq!(mux_shutdowns.load(Ordering::Acquire), expected_mux);
            assert_eq!(telemetry_shutdowns.load(Ordering::Acquire), 0);
            assert!(!shutdown_state.done.load(Ordering::Acquire));
            assert!(
                capture
                    .messages()
                    .iter()
                    .any(|message| message.contains("pool cleanup failed")),
                "missing pool cleanup failure in {:?}",
                capture.messages()
            );
            if stage == "log registration" {
                assert!(
                    capture
                        .messages()
                        .iter()
                        .any(|message| message.contains("mux cleanup failed")),
                    "missing mux cleanup failure in {:?}",
                    capture.messages()
                );
            }
        }
    }

    struct RealShutdown(std::sync::Mutex<runtime::signal::Shutdown>);

    impl test_support::FakeShutdown for RealShutdown {
        fn cancel(&self) {
            if let Ok(mut shutdown) = self.0.lock() {
                shutdown.cancel();
            }
        }
    }

    struct SigtermCloner {
        budget: Arc<RuntimeBudget>,
        out_dir: PathBuf,
    }

    impl test_support::FakeCloner for SigtermCloner {
        fn run<'a>(&'a mut self) -> BoxFuture<'a, Result<RunResult, String>> {
            let budget = Arc::clone(&self.budget);
            let out_dir = self.out_dir.clone();
            Box::pin(async move {
                unsafe {
                    nix::libc::kill(nix::libc::getpid(), runtime::signal::SIGTERM);
                }
                budget.cancelled().await;
                Ok(run_result(&out_dir, 0, 0))
            })
        }
    }

    struct SigtermPool;

    impl test_support::FakePool for SigtermPool {
        fn make_cloner(
            &self,
            request: test_support::ClonerRequest,
        ) -> Box<dyn test_support::FakeCloner> {
            Box::new(SigtermCloner {
                budget: request.runtime_budget,
                out_dir: request.cfg.out_dir,
            })
        }
    }

    #[test]
    fn test_sigterm_child_exits_with_143_and_finishes_events() {
        if std::env::var_os("GRAB_SIGTERM_CHILD").is_some() {
            let dir = PathBuf::from(std::env::var("GRAB_SIGTERM_DIR").unwrap());
            let events_path = dir.join("events.jsonl");
            let pool: Arc<dyn test_support::FakePool> = Arc::new(SigtermPool);
            let pool_hook = Arc::clone(&pool);
            let hooks = test_support::Hooks {
                create_pool: Arc::new(move |_| {
                    let pool = Arc::clone(&pool_hook);
                    Box::pin(async move { Ok(pool) })
                }),
                init_process: Arc::new(|_, _| {}),
                create_log: Arc::new(|| {
                    Ok(Arc::new(EmptyLog) as Arc<dyn test_support::FakeLog>)
                }),
                create_telemetry: Arc::new(|_, _| {
                    Arc::new(EmptyTelemetry) as Arc<dyn test_support::FakeTelemetry>
                }),
                install_shutdown: Arc::new(|callback| {
                    runtime::signal::install_shutdown_with(move |signum| callback(signum))
                        .map(|shutdown| {
                            Arc::new(RealShutdown(std::sync::Mutex::new(shutdown)))
                                as Arc<dyn test_support::FakeShutdown>
                        })
                        .map_err(|_| ())
                }),
                cancel: None,
            };
            let _scope = test_support::install(hooks);
            let flags = BrowserFlags {
                binary: Some(PathBuf::from("/fake/chromium")),
                events: Some(events_path),
                ..BrowserFlags::default()
            };
            let _ = async_io::block_on(run(plan_for(&dir), flags, true));
            return;
        }
        let tmp = TempRoot::new("sigterm-child");
        std::fs::create_dir_all(tmp.path()).unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "coordinator::tests::test_sigterm_child_exits_with_143_and_finishes_events",
                "--nocapture",
            ])
            .env("GRAB_SIGTERM_CHILD", "1")
            .env("GRAB_SIGTERM_DIR", tmp.path())
            .output()
            .expect("spawn sigterm child");
        assert_eq!(output.status.code(), Some(143));
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("Batch terminated by SIGTERM after durable shutdown"),
            "{stderr}"
        );
        let records = read_event_lines(&tmp.path().join("events.jsonl"));
        let last = records.last().unwrap();
        assert!(last.contains("\"type\":\"finished\""), "{last}");
        assert!(last.contains("\"outcome\":\"interrupted\""), "{last}");
        assert!(last.contains("\"detail\":\"signal 15\""), "{last}");
    }
}
