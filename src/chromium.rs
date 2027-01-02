use std::future::Future;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::rt;
use crate::rt::sync::Semaphore;
use base64::Engine as _;
use event_listener::Event;
use futures_lite::StreamExt;
use miniserde::json;
use rustc_hash::{FxHashMap, FxHashSet};
use shadowdriver_cdp_protocol::RawEvent as CdpRawEvent;
// Protocol domains, addressed by the names the generated crate uses. Commands
// and events come from here; nothing in this file spells a CDP method as a
// string literal.
use shadowdriver_cdp_protocol::{
    browser, emulation, fetch, memory, network, page, runtime, system_info, target,
};
use crate::url::Url;

use crate::cdp::subscriptions::{ObserverScope, SubscriptionConfig};
use crate::cdp::{
    CdpMetricsRegistry, CdpTransportMetrics, Connection, ConnectionOptions, ConnectionRole, Session,
};
use crate::process::{self, cleanup_chromium_profile};
use crate::{
    ActiveNetworkSnapshot, BodyOmission, BodyOmissionReason, BrowserCommonOptions, BrowserError, BrowserLaunchPolicy,
    BrowserSessionProvenance, CaptureComponentProvenance, ChromiumLiveStats, ChromiumProcessStats,
    ChromiumStats, ChromiumTabStartupStats, ChromiumTabStats, CollectedResponse,
    ExtensionProvenance, HiddenContentBounds, HookPhase, NetworkObservation, PageFingerprint,
    ReadinessReason, ReadinessSnapshot, RenderDiagnostics, RenderFailure, RenderPolicy,
    RenderRequest, RenderResult, RenderStage, ResponseHeader, ResponseMetadata, ScriptHook,
    StageTiming, StylesheetSnapshot, VisualStabilityMode,
};

/// Connection-level CDP failures.
///
/// The taxonomy belongs to the generated protocol crate — the transport
/// produces it, and the browser layer only classifies it — so it is re-exported
/// here rather than re-declared, and the same type flows into `crawler.rs`.
pub(crate) use shadowdriver_cdp_protocol::{CdpError, CdpErrorKind};

const MAX_CDP_BODY_BYTES: u64 = 512 * 1024 * 1024;
// Chromium handles many independent page targets well, but a large burst of
// Network.getResponseBody commands can starve its DevTools response loop.
// Keep page concurrency independent from this bounded byte-extraction stage.
const MAX_CONCURRENT_RESPONSE_BODY_READS: usize = 4;
/// Includes active reads and workers waiting on the shared body-read limiter.
/// This bounds retained capture work before a task is spawned for each network
/// event; exceeding it fails the render instead of silently omitting a body.
const MAX_PENDING_RESPONSE_BODY_CAPTURES_PER_TAB: usize = 64;
// Chromium's target startup is more burst-sensitive than independent page
// work. Keep target startup capped separately from page-worker concurrency.
const DEFAULT_CONCURRENT_TAB_STARTUPS: usize = 8;
const TRANSIENT_DOCUMENT_RENDER_ATTEMPTS: usize = 3;
const BODY_DRAIN_MAX_WAIT: Duration = Duration::from_secs(60);
const STARTUP_POLL: Duration = Duration::from_secs(15);
const STARTUP_LIMIT: Duration = Duration::from_secs(60);
const NETWORK_IDLE: Duration = Duration::from_millis(200);
const NETWORK_IDLE_MAX_WAIT: Duration = Duration::from_secs(5);
const DOCUMENT_REPLACEMENT_MAX_WAIT: Duration = Duration::from_secs(15);
const DOCUMENT_REPLACEMENT_POLL: Duration = Duration::from_millis(50);
const NETWORK_REQUEST_MAX_AGE: Duration = Duration::from_secs(10);
const MAX_TRACE_EVENTS: usize = 1000;
const LOCK_WARN_AFTER: Duration = Duration::from_millis(50);
const MAX_HOOK_RESULT_BYTES: usize = 16 * 1024;
const MAX_NETWORK_OBSERVATIONS: usize = 4096;
const MAX_BODY_OMISSIONS: usize = 256;
const MAX_BODY_OMISSION_DETAIL_BYTES: usize = 256;
const MAX_FINGERPRINT_TEXT_BYTES: usize = 256 * 1024;

fn tab_startup_concurrency(workers: usize) -> usize {
    let default = default_tab_startup_concurrency(workers);
    std::env::var("SHADOWDRIVER_TAB_STARTUP_CONCURRENCY")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .filter(|value| *value > 0)
        .map(|value| value.min(workers.max(1)))
        .unwrap_or(default)
}

fn default_tab_startup_concurrency(workers: usize) -> usize {
    workers.clamp(1, DEFAULT_CONCURRENT_TAB_STARTUPS)
}

fn atomic_high_water(counter: &AtomicU64, value: u64) {
    let mut current = counter.load(Ordering::Relaxed);
    while value > current {
        match counter.compare_exchange_weak(current, value, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return,
            Err(observed) => current = observed,
        }
    }
}

fn atomic_usize_high_water(counter: &AtomicUsize, value: usize) {
    let mut current = counter.load(Ordering::Relaxed);
    while value > current {
        match counter.compare_exchange_weak(current, value, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return,
            Err(observed) => current = observed,
        }
    }
}

struct TabStartupMetrics {
    concurrency_limit: usize,
    started: AtomicU64,
    completed: AtomicU64,
    failed: AtomicU64,
    in_flight: AtomicU64,
    in_flight_high_water: AtomicU64,
    queue_wait_ns: AtomicU64,
    queue_wait_max_ns: AtomicU64,
    queue_wait_count: AtomicU64,
    target_create_ns: AtomicU64,
    target_create_max_ns: AtomicU64,
    target_create_count: AtomicU64,
    websocket_connect_ns: AtomicU64,
    websocket_connect_max_ns: AtomicU64,
    websocket_connect_count: AtomicU64,
    target_attach_ns: AtomicU64,
    target_attach_max_ns: AtomicU64,
    target_attach_count: AtomicU64,
    target_preparation_ns: AtomicU64,
    target_preparation_max_ns: AtomicU64,
    target_preparation_count: AtomicU64,
}

impl TabStartupMetrics {
    fn new(concurrency_limit: usize) -> Self {
        Self {
            concurrency_limit,
            started: AtomicU64::new(0),
            completed: AtomicU64::new(0),
            failed: AtomicU64::new(0),
            in_flight: AtomicU64::new(0),
            in_flight_high_water: AtomicU64::new(0),
            queue_wait_ns: AtomicU64::new(0),
            queue_wait_max_ns: AtomicU64::new(0),
            queue_wait_count: AtomicU64::new(0),
            target_create_ns: AtomicU64::new(0),
            target_create_max_ns: AtomicU64::new(0),
            target_create_count: AtomicU64::new(0),
            websocket_connect_ns: AtomicU64::new(0),
            websocket_connect_max_ns: AtomicU64::new(0),
            websocket_connect_count: AtomicU64::new(0),
            target_attach_ns: AtomicU64::new(0),
            target_attach_max_ns: AtomicU64::new(0),
            target_attach_count: AtomicU64::new(0),
            target_preparation_ns: AtomicU64::new(0),
            target_preparation_max_ns: AtomicU64::new(0),
            target_preparation_count: AtomicU64::new(0),
        }
    }

    fn start(self: &Arc<Self>) -> TabStartupGuard {
        self.started.fetch_add(1, Ordering::Relaxed);
        let in_flight = self.in_flight.fetch_add(1, Ordering::AcqRel) + 1;
        atomic_high_water(&self.in_flight_high_water, in_flight);
        TabStartupGuard {
            metrics: Arc::clone(self),
            completed: false,
        }
    }

    fn record(elapsed: Duration, total: &AtomicU64, max: &AtomicU64, count: &AtomicU64) {
        let elapsed = elapsed.as_nanos().min(u128::from(u64::MAX)) as u64;
        total.fetch_add(elapsed, Ordering::Relaxed);
        atomic_high_water(max, elapsed);
        count.fetch_add(1, Ordering::Relaxed);
    }

    fn snapshot(&self) -> ChromiumTabStartupStats {
        ChromiumTabStartupStats {
            concurrency_limit: self.concurrency_limit,
            started: self.started.load(Ordering::Acquire),
            completed: self.completed.load(Ordering::Acquire),
            failed: self.failed.load(Ordering::Acquire),
            in_flight: self.in_flight.load(Ordering::Acquire),
            in_flight_high_water: self.in_flight_high_water.load(Ordering::Acquire),
            queue_wait_ns: self.queue_wait_ns.load(Ordering::Acquire),
            queue_wait_max_ns: self.queue_wait_max_ns.load(Ordering::Acquire),
            queue_wait_count: self.queue_wait_count.load(Ordering::Acquire),
            target_create_ns: self.target_create_ns.load(Ordering::Acquire),
            target_create_max_ns: self.target_create_max_ns.load(Ordering::Acquire),
            target_create_count: self.target_create_count.load(Ordering::Acquire),
            websocket_connect_ns: self.websocket_connect_ns.load(Ordering::Acquire),
            websocket_connect_max_ns: self.websocket_connect_max_ns.load(Ordering::Acquire),
            websocket_connect_count: self.websocket_connect_count.load(Ordering::Acquire),
            target_attach_ns: self.target_attach_ns.load(Ordering::Acquire),
            target_attach_max_ns: self.target_attach_max_ns.load(Ordering::Acquire),
            target_attach_count: self.target_attach_count.load(Ordering::Acquire),
            target_preparation_ns: self.target_preparation_ns.load(Ordering::Acquire),
            target_preparation_max_ns: self.target_preparation_max_ns.load(Ordering::Acquire),
            target_preparation_count: self.target_preparation_count.load(Ordering::Acquire),
        }
    }
}

struct TabStartupGuard {
    metrics: Arc<TabStartupMetrics>,
    completed: bool,
}

impl TabStartupGuard {
    fn complete(&mut self) {
        self.completed = true;
    }

    fn queue_wait(&self, elapsed: Duration) {
        TabStartupMetrics::record(
            elapsed,
            &self.metrics.queue_wait_ns,
            &self.metrics.queue_wait_max_ns,
            &self.metrics.queue_wait_count,
        );
    }

    fn target_create(&self, elapsed: Duration) {
        TabStartupMetrics::record(
            elapsed,
            &self.metrics.target_create_ns,
            &self.metrics.target_create_max_ns,
            &self.metrics.target_create_count,
        );
    }

    fn websocket_connect(&self, elapsed: Duration) {
        TabStartupMetrics::record(
            elapsed,
            &self.metrics.websocket_connect_ns,
            &self.metrics.websocket_connect_max_ns,
            &self.metrics.websocket_connect_count,
        );
    }

    fn target_attach(&self, elapsed: Duration) {
        TabStartupMetrics::record(
            elapsed,
            &self.metrics.target_attach_ns,
            &self.metrics.target_attach_max_ns,
            &self.metrics.target_attach_count,
        );
    }

    fn target_preparation(&self, elapsed: Duration) {
        TabStartupMetrics::record(
            elapsed,
            &self.metrics.target_preparation_ns,
            &self.metrics.target_preparation_max_ns,
            &self.metrics.target_preparation_count,
        );
    }
}

/// Per-render bookkeeping for HTTP(S) requests aborted by a caller-supplied
/// generic network policy. We retain a bounded sample and a total so an
/// offline verifier can make blocked egress a hard failure without risking
/// unbounded memory on an adversarial page.
#[derive(Default)]
struct BlockedNetworkRequests {
    observations: Mutex<Vec<NetworkObservation>>,
    total: AtomicUsize,
    truncated: AtomicBool,
}

impl BlockedNetworkRequests {
    fn record(&self, url: String, resource_type: String) {
        let index = self.total.fetch_add(1, Ordering::Relaxed);
        if index >= MAX_NETWORK_OBSERVATIONS {
            self.truncated.store(true, Ordering::Relaxed);
            return;
        }
        lock_named(&self.observations, "render.blocked_network_requests").push(
            NetworkObservation {
                url,
                resource_type,
                status: None,
                failed: true,
                failure_reason: "blocked by render network policy".to_owned(),
                from_cache: false,
                body_collected: false,
            },
        );
    }
}

fn normalized_http_origin(value: &str) -> Option<String> {
    Url::parse(value).ok()?.http_origin()
}

/// Enable `Fetch` interception for every HTTP(S) request in `session_id`.
///
/// Both schemes are intercepted at the `Request` stage: the handler decides per
/// request whether to continue or fail it, so the pattern set is exactly the
/// surface the render network policy acts on.
/// The render state a child target has to be given explicitly.
///
/// Every domain override here is scoped to a session: a target attached from a
/// parent session does not inherit the parent's User-Agent, locale, timezone,
/// or auto-attach policy. Without this, sub-document requests from an iframe or
/// worker carry the raw headless identity.
struct ChildSessionSetup {
    worker_target: bool,
    identity_mode: crate::BrowserIdentityMode,
    user_agent: String,
    locale: String,
    timezone_id: String,
    stealth: bool,
    has_network_request_policy: bool,
    load_deferred_before_frames: bool,
}

async fn prepare_child_session(
    sessions: &Mutex<FxHashSet<String>>,
    conn: &Connection,
    child_session: &str,
    setup: &ChildSessionSetup,
    document_start_hooks: &[ScriptHook],
) -> Result<(), BrowserError> {
    if setup.worker_target {
        return prepare_service_worker_session(sessions, conn, child_session, setup).await;
    }
    let session = conn.session(child_session);
    run_child_setup_command(
        sessions,
        child_session,
        "Page.enable",
        page::methods::Enable::default().send(&session),
    )
    .await?;
    run_child_setup_command(
        sessions,
        child_session,
        "Runtime.enable",
        runtime::methods::Enable::default().send(&session),
    )
    .await?;
    run_child_setup_command(
        sessions,
        child_session,
        "Network.enable",
        network::methods::Enable::default().send(&session),
    )
    .await?;
    if setup.has_network_request_policy {
        run_child_setup_command(
            sessions,
            child_session,
            "Fetch.enable",
            enable_http_request_interception(conn, child_session),
        )
        .await?;
    }
    if setup.identity_mode == crate::BrowserIdentityMode::Emulated {
        run_child_setup_command(
            sessions,
            child_session,
            "Network.setUserAgentOverride",
            network::methods::SetUserAgentOverride::new(setup.user_agent.as_str())
                .with_accept_language(setup.locale.as_str())
                .with_platform("MacIntel")
                .send(&session),
        )
        .await?;
        run_child_setup_command(
            sessions,
            child_session,
            "Emulation.setTimezoneOverride",
            emulation::methods::SetTimezoneOverride::new(setup.timezone_id.as_str())
                .send(&session),
        )
        .await?;
        run_child_setup_command(
            sessions,
            child_session,
            "Emulation.setLocaleOverride",
            async {
                let result = emulation::methods::SetLocaleOverride::default()
                    .with_locale(setup.locale.as_str())
                    .send(&session)
                    .await;
                match result {
                    Err(error) if locale_already_overridden(&error) => Ok(()),
                    result => result.map(|_| ()),
                }
            },
        )
        .await?;
    }
    run_child_setup_command(
        sessions,
        child_session,
        "Target.setAutoAttach",
        target::methods::SetAutoAttach::new(
            true,
            setup.load_deferred_before_frames || setup.has_network_request_policy,
        )
        .send(&session),
    )
    .await?;
    run_child_setup_command(
        sessions,
        child_session,
        "Page.addScriptToEvaluateOnNewDocument",
        page::methods::AddScriptToEvaluateOnNewDocument::new(crate::document_start_js())
            .send(&session),
    )
    .await?;
    for hook in document_start_hooks {
        run_child_setup_command(
            sessions,
            child_session,
            "Page.addScriptToEvaluateOnNewDocument",
            page::methods::AddScriptToEvaluateOnNewDocument::new(&hook.source).send(&session),
        )
        .await?;
    }
    if setup.identity_mode == crate::BrowserIdentityMode::Emulated && setup.stealth {
        run_child_setup_command(
            sessions,
            child_session,
            "Page.addScriptToEvaluateOnNewDocument",
            page::methods::AddScriptToEvaluateOnNewDocument::new(chromium_stealth_js())
                .send(&session),
        )
        .await?;
    }
    run_child_setup_command(
        sessions,
        child_session,
        "Runtime.runIfWaitingForDebugger",
        runtime::methods::RunIfWaitingForDebugger::default().send(&session),
    )
    .await?;
    Ok(())
}

/// Whether another tab already set the locale of this renderer process.
///
/// Chromium keeps one locale override per process, and frames of one site in
/// several tabs share a process. Every tab of a pool asks for the same locale.
/// The protocol gives this answer no code of its own.
fn locale_already_overridden(error: &CdpError) -> bool {
    error.kind() == CdpErrorKind::Protocol
        && error.message() == "Another locale override is already in effect"
}

/// Whether `error` only means the child target is already gone.
///
/// A detach the render has observed drops the session from `sessions` and
/// fails later commands before they reach the browser. A detach still in
/// flight surfaces as Chromium's rejection of the unknown session or target.
/// Either way the child can make no further requests, so setup stops
/// successfully instead of failing the render.
fn child_session_gone(
    sessions: &Mutex<FxHashSet<String>>,
    child_session: &str,
    error: &CdpError,
) -> bool {
    if !lock_named(sessions, "render.sessions").contains(child_session) {
        return true;
    }
    match error.kind() {
        CdpErrorKind::SessionClosed | CdpErrorKind::Closed => true,
        CdpErrorKind::Protocol => {
            let message = error.message().to_lowercase();
            message.contains("no session with given id")
                || message.contains("no target with given id")
        }
        _ => false,
    }
}

fn child_setup_error(
    child_session: &str,
    context: &'static str,
    error: CdpError,
) -> BrowserError {
    let code = error.code();
    let message = format!("child target {child_session} setup failed during {context}: {error}");
    match error.kind() {
        CdpErrorKind::Protocol
        | CdpErrorKind::Decode
        | CdpErrorKind::Unsupported
        | CdpErrorKind::SessionClosed => {
            BrowserError::Protocol {
                backend: "chromium",
                message,
                code,
            }
        }
        _ => BrowserError::ConnectionDead {
            backend: "chromium",
            message,
        },
    }
}

async fn run_child_setup_command<T>(
    sessions: &Mutex<FxHashSet<String>>,
    child_session: &str,
    context: &'static str,
    send: impl Future<Output = Result<T, CdpError>>,
) -> Result<(), BrowserError> {
    match send.await {
        Ok(_) => Ok(()),
        Err(error) if child_session_gone(sessions, child_session, &error) => Ok(()),
        Err(error) => Err(child_setup_error(child_session, context, error)),
    }
}

async fn prepare_service_worker_session(
    sessions: &Mutex<FxHashSet<String>>,
    conn: &Connection,
    child_session: &str,
    setup: &ChildSessionSetup,
) -> Result<(), BrowserError> {
    let session = conn.session(child_session);
    if setup.has_network_request_policy {
        run_child_setup_command(
            sessions,
            child_session,
            "Fetch.enable",
            enable_http_request_interception(conn, child_session),
        )
        .await?;
    }
    let identity_setup = async {
        if setup.identity_mode == crate::BrowserIdentityMode::Emulated {
            run_child_setup_command(
                sessions,
                child_session,
                "Network.setUserAgentOverride",
                network::methods::SetUserAgentOverride::new(setup.user_agent.as_str())
                    .with_accept_language(setup.locale.as_str())
                    .with_platform("MacIntel")
                    .send(&session),
            )
            .await?;
        }
        Ok::<(), BrowserError>(())
    };
    let configuration = rt::try_join4(
        run_child_setup_command(
            sessions,
            child_session,
            "Runtime.enable",
            runtime::methods::Enable::default().send(&session),
        ),
        run_child_setup_command(
            sessions,
            child_session,
            "Network.enable",
            network::methods::Enable::default().send(&session),
        ),
        identity_setup,
        run_child_setup_command(
            sessions,
            child_session,
            "Target.setAutoAttach",
            target::methods::SetAutoAttach::new(
                true,
                setup.load_deferred_before_frames || setup.has_network_request_policy,
            )
            .send(&session),
        ),
    );
    let release = run_child_setup_command(
        sessions,
        child_session,
        "Runtime.runIfWaitingForDebugger",
        runtime::methods::RunIfWaitingForDebugger::default().send(&session),
    );
    let (configuration, release) = futures_lite::future::zip(configuration, release).await;
    configuration?;
    release?;
    Ok(())
}

async fn enable_http_request_interception(
    conn: &Connection,
    session_id: &str,
) -> Result<(), CdpError> {
    let patterns = vec![
        http_request_pattern("http://*/*"),
        http_request_pattern("https://*/*"),
    ];
    fetch::methods::Enable::new()
        .with_patterns(patterns)
        .send(&conn.session(session_id))
        .await
        .map(|_| ())
}

fn http_request_pattern(url_pattern: &str) -> fetch::types::RequestPattern {
    fetch::types::RequestPattern {
        url_pattern: Some(url_pattern.to_owned()),
        resource_type: None,
        request_stage: Some(fetch::types::RequestStage::Request),
    }
}

/// The trace fields one `Network.*` event contributes.
///
/// The four recorded events have four different payload types, so this is the
/// common shape the trace writer reads; a handler fills only what its event
/// carries.
struct NetworkTraceFields<'a> {
    request_id: &'a str,
    resource_type: Option<&'a str>,
    error_text: Option<&'a str>,
    url: Option<&'a str>,
    mime_type: Option<&'a str>,
    status: Option<u64>,
    /// Whether this event's resource type is `Document`, which is the trace's
    /// record that the root document started loading.
    is_document: bool,
}

fn record_stage(diagnostics: &mut RenderDiagnostics, stage: RenderStage, started: Instant) {
    diagnostics.stage_timings.push(StageTiming {
        stage,
        elapsed_ms: started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
    });
}

fn hooks_for_phase(hooks: &[ScriptHook], phase: HookPhase) -> Vec<ScriptHook> {
    hooks
        .iter()
        .filter(|hook| hook.phase == phase)
        .cloned()
        .collect()
}

async fn execute_hook(
    conn: &CdpConnection,
    session_id: &str,
    hook: &ScriptHook,
    diagnostics: &mut RenderDiagnostics,
) -> Result<(), BrowserError> {
    let started = Instant::now();
    let source_hash = hook.source_hash();
    let result = eval_string_await(conn, session_id, &hook.source).await;
    match result {
        Ok(value) => {
            let (result, result_truncated) = bounded_diagnostic_text(&value, MAX_HOOK_RESULT_BYTES);
            diagnostics.hook_results.push(crate::HookResult {
                id: hook.id.clone(),
                phase: hook.phase,
                source_hash,
                elapsed_ms: started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
                outcome: "success".to_owned(),
                result,
                result_truncated,
                error: String::new(),
            });
            Ok(())
        }
        Err(error) => {
            let browser_error = chromium_protocol_error(error);
            diagnostics.hook_results.push(crate::HookResult {
                id: hook.id.clone(),
                phase: hook.phase,
                source_hash,
                elapsed_ms: started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
                outcome: if hook.failure_policy == crate::HookFailurePolicy::FailRender {
                    "failed_render".to_owned()
                } else {
                    "continued".to_owned()
                },
                result: String::new(),
                result_truncated: false,
                error: browser_error.to_string(),
            });
            if hook.failure_policy == crate::HookFailurePolicy::FailRender {
                Err(browser_error)
            } else {
                Ok(())
            }
        }
    }
}

async fn install_document_start_hook(
    conn: &CdpConnection,
    session_id: &str,
    hook: &ScriptHook,
    diagnostics: &mut RenderDiagnostics,
) -> Result<(), BrowserError> {
    let started = Instant::now();
    let source_hash = hook.source_hash();
    let result = page::methods::AddScriptToEvaluateOnNewDocument::new(&hook.source)
        .send(&conn.session(session_id))
        .await;
    match result {
        Ok(_) => {
            diagnostics.hook_results.push(crate::HookResult {
                id: hook.id.clone(),
                phase: hook.phase,
                source_hash,
                elapsed_ms: started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
                outcome: "installed".to_owned(),
                result: String::new(),
                result_truncated: false,
                error: String::new(),
            });
            Ok(())
        }
        Err(error) => {
            let browser_error = chromium_protocol_error(error);
            diagnostics.hook_results.push(crate::HookResult {
                id: hook.id.clone(),
                phase: hook.phase,
                source_hash,
                elapsed_ms: started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
                outcome: if hook.failure_policy == crate::HookFailurePolicy::FailRender {
                    "failed_render".to_owned()
                } else {
                    "continued".to_owned()
                },
                result: String::new(),
                result_truncated: false,
                error: browser_error.to_string(),
            });
            if hook.failure_policy == crate::HookFailurePolicy::FailRender {
                Err(browser_error)
            } else {
                Ok(())
            }
        }
    }
}

fn bounded_diagnostic_text(value: &str, limit: usize) -> (String, bool) {
    if value.len() <= limit {
        return (value.to_owned(), false);
    }
    let mut end = limit;
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    (format!("{}…[truncated]", &value[..end]), true)
}

fn lock_named<'a, T>(mutex: &'a Mutex<T>, name: &str) -> MutexGuard<'a, T> {
    let started = Instant::now();
    let guard = match mutex.try_lock() {
        Ok(guard) => guard,
        Err(std::sync::TryLockError::WouldBlock) => {
            tracing::warn!(target: "shadowdriver::chromium::lock", lock = name, "synchronous mutex is contended");
            mutex.lock().unwrap()
        }
        Err(std::sync::TryLockError::Poisoned(_)) => mutex.lock().unwrap(),
    };
    let waited = started.elapsed();
    if waited >= LOCK_WARN_AFTER {
        tracing::warn!(target: "shadowdriver::chromium::lock", lock = name, waited_ms = waited.as_millis(), "synchronous mutex acquisition was delayed");
    }
    guard
}

async fn lock_async_named<'a, T>(
    mutex: &'a crate::rt::sync::AsyncMutex<T>,
    name: &str,
) -> async_lock::MutexGuard<'a, T> {
    let started = Instant::now();
    let guard = mutex.lock().await;
    let waited = started.elapsed();
    if waited >= LOCK_WARN_AFTER {
        tracing::warn!(target: "shadowdriver::chromium::lock", lock = name, waited_ms = waited.as_millis(), "async mutex acquisition was delayed");
    }
    guard
}

#[derive(Debug, Clone)]
pub struct Options {
    pub backend: Option<crate::BrowserBackend>,
    pub common: BrowserCommonOptions,
    pub binary: PathBuf,
    pub profile_dir: PathBuf,
    pub control_url: Option<String>,
    pub fresh_browser: bool,
    pub extensions: Vec<PathBuf>,
    pub stealth: bool,
    pub debug_trace_dir: Option<PathBuf>,
    pub user_agent: String,
    pub startup_environment: Option<ChromiumStartupEnvironment>,
}

/// Inputs for constructing the same managed Chromium launch used by `Pool`.
/// `profile_root` is converted to the stable `profile` child directory used
/// for browser state and process ownership files.
#[derive(Debug, Clone)]
pub struct ChromiumStartupOptions {
    pub native_compatibility: crate::NativeCompatibilityMode,
    pub binary: PathBuf,
    pub profile_root: PathBuf,
    pub headless: bool,
    pub http_only: bool,
    pub identity_mode: crate::BrowserIdentityMode,
    pub ublock: bool,
    /// Keep extensions supplied by the browser itself, such as Helium's
    /// built-in uBlock Origin. This is distinct from loading an unpacked
    /// extension: an empty unpacked-extension list normally disables all
    /// extensions for a clean Chromium profile.
    pub keep_browser_extensions: bool,
    pub extensions: Vec<PathBuf>,
}

impl ChromiumStartupOptions {
    pub fn new(profile_root: PathBuf) -> Self {
        ChromiumStartupOptions {
            binary: crate::default_chromium_binary(),
            profile_root,
            headless: true,
            http_only: false,
            native_compatibility: crate::NativeCompatibilityMode::Disabled,
            identity_mode: crate::BrowserIdentityMode::Emulated,
            ublock: true,
            keep_browser_extensions: false,
            extensions: Vec::new(),
        }
    }
}

/// Resolve the Chromium executable without making callers know about the host
/// operating system. An explicit environment override wins, followed by
/// conventional application locations and finally a small PATH search.
/// The search never returns Google Chrome.
pub fn default_chromium_binary() -> PathBuf {
    if let Some(path) =
        std::env::var_os("SHADOWDRIVER_CHROMIUM_BINARY").filter(|path| !path.is_empty())
    {
        return PathBuf::from(path);
    }

    #[cfg(target_os = "macos")]
    let candidates = [
        crate::DEFAULT_CHROMIUM_BINARY,
        "/Applications/Helium.app/Contents/MacOS/Helium",
        "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
    ];
    #[cfg(target_os = "linux")]
    let candidates = [
        "/usr/bin/chromium",
        "/usr/bin/chromium-browser",
        "/usr/local/bin/helium",
        "/snap/bin/chromium",
    ];
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    let candidates = [crate::DEFAULT_CHROMIUM_BINARY];

    for candidate in candidates {
        let path = Path::new(candidate);
        if is_executable_file(path) {
            return path.to_path_buf();
        }
    }

    for name in [
        "chromium",
        "chromium-browser",
        "helium",
        "microsoft-edge",
    ] {
        if let Some(path) = find_on_path(name) {
            return path;
        }
    }

    PathBuf::from(crate::DEFAULT_CHROMIUM_BINARY)
}

fn find_on_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for directory in std::env::split_paths(&path) {
        if directory.as_os_str().is_empty() {
            continue;
        }
        let candidate = directory.join(name);
        if is_executable_file(&candidate) {
            return Some(candidate);
        }
    }
    None
}

#[cfg(unix)]
fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt as _;

    path.is_file()
        && path
            .metadata()
            .is_ok_and(|metadata| metadata.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable_file(path: &Path) -> bool {
    path.is_file()
}

/// The fully resolved launch environment used by shadowdriver's Chromium
/// process. This is useful to external comparison or debugging tools that
/// need to launch a browser with exactly the same keychain, profile, and
/// extension behavior as `Pool`.
#[derive(Debug, Clone)]
pub struct ChromiumStartupEnvironment {
    pub native_compatibility: crate::NativeCompatibilityMode,
    pub binary: PathBuf,
    pub profile_dir: PathBuf,
    pub port: u16,
    pub headless: bool,
    pub http_only: bool,
    pub identity_mode: crate::BrowserIdentityMode,
    pub extensions: Vec<PathBuf>,
    pub keep_browser_extensions: bool,
    pub args: Vec<String>,
}

impl ChromiumStartupEnvironment {
    pub fn spawn(&self) -> Result<Child, String> {
        process::terminate_profile_processes(&self.profile_dir);
        cleanup_chromium_profile(&self.profile_dir);
        let child = launch_chromium_with_args(&self.binary, &self.profile_dir, &self.args)?;
        process::save_browser_pid(&self.profile_dir, child.id());
        Ok(child)
    }

    pub async fn wait_for_devtools(&self, timeout: Duration) -> Result<String, String> {
        let websocket = poll_devtools(self.port, &self.profile_dir, timeout).await?;
        let conn = CdpConnection::connect(&websocket).await?;
        settle_extensions(
            &conn,
            &self.profile_dir,
            &self.extensions,
            self.keep_browser_extensions,
        )
        .await?;
        save_devtools_port(&self.profile_dir, self.port);
        Ok(websocket)
    }

    pub fn control_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }
}

/// Resolve the managed profile, ephemeral DevTools port, and optional uBlock
/// extension used by shadowdriver's managed Chromium launch.
pub async fn chromium_startup_environment(
    options: ChromiumStartupOptions,
) -> Result<ChromiumStartupEnvironment, String> {
    let profile_dir = managed_profile_dir(&options.profile_root)?;
    let mut extensions = options.extensions;
    if options.ublock && !options.keep_browser_extensions {
        let ublock = crate::ensure_ublock_origin()
            .await
            .map_err(|error| format!("prepare uBlock Origin: {error}"))?;
        extensions.insert(0, ublock);
    }
    let port = process::free_port()?;
    let mut args = chromium_args(
        &profile_dir,
        port,
        options.headless,
        options.http_only,
        &extensions,
        options.keep_browser_extensions,
        options.identity_mode,
        false,
    );
    apply_native_compatibility(
        &mut args,
        options.identity_mode,
        options.native_compatibility,
    )?;
    Ok(ChromiumStartupEnvironment {
        native_compatibility: options.native_compatibility,
        binary: options.binary,
        profile_dir,
        port,
        headless: options.headless,
        http_only: options.http_only,
        identity_mode: options.identity_mode,
        extensions,
        keep_browser_extensions: options.keep_browser_extensions,
        args,
    })
}

const CAPTURE_VIEWPORT_WIDTH: u64 = 1920;

async fn populate_browser_provenance(
    state: &mut BrowserState,
    opts: &Options,
    generation: u64,
) -> Result<(), String> {
    let conn = state
        .conn
        .as_ref()
        .ok_or_else(|| "browser provenance requested without a CDP connection".to_owned())?;
    validate_existing_launch(opts)?;
    verify_native_compatibility(conn, opts.common.native_compatibility).await?;
    let viewport_height = if opts.common.headless { 947 } else { 1080 };
    let launch_policy = BrowserLaunchPolicy {
        instrumentation: opts.common.instrumentation,
        headless: opts.common.headless,
        http_only: opts.common.http_only,
        identity_mode: opts.common.identity_mode,
        native_compatibility: opts.common.native_compatibility,
        stealth: opts.common.identity_mode == crate::BrowserIdentityMode::Emulated && opts.stealth,
        user_agent: if opts.common.identity_mode == crate::BrowserIdentityMode::Emulated {
            opts.user_agent.clone()
        } else {
            String::new()
        },
        locale: if opts.common.identity_mode == crate::BrowserIdentityMode::Emulated {
            opts.common.locale.clone()
        } else {
            String::new()
        },
        timezone_id: if opts.common.identity_mode == crate::BrowserIdentityMode::Emulated {
            opts.common.timezone_id.clone()
        } else {
            String::new()
        },
        load_deferred_before_frames: opts.common.load_deferred_before_frames,
        collect_assets: opts.common.collect_assets,
        viewport_width: CAPTURE_VIEWPORT_WIDTH,
        viewport_height,
    };
    let extensions = opts
        .extensions
        .iter()
        .map(ExtensionProvenance::from_directory)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("configured extension provenance: {error}"))?;
    state.provenance = Some(
        browser_provenance_for_connection(
            conn,
            generation,
            &launch_policy,
            extensions,
            capture_component_provenance(opts),
        )
        .await?,
    );
    if let Some(provenance) = &mut state.provenance {
        provenance.launch_policy_verified = opts.control_url.is_none();
    }
    state.generation = generation;
    Ok(())
}

pub(crate) async fn browser_provenance_for_connection(
    conn: &CdpConnection,
    generation: u64,
    launch_policy: &BrowserLaunchPolicy,
    mut extensions: Vec<ExtensionProvenance>,
    mut capture_components: Vec<CaptureComponentProvenance>,
) -> Result<BrowserSessionProvenance, String> {
    let version = browser::methods::GetVersion::default()
        .send(conn.transport())
        .await
        .map_err(|error| format!("Browser.getVersion for provenance: {error}"))?;
    let product = required_browser_version_field(&version.product, "product")?;
    let revision = required_browser_version_field(&version.revision, "revision")?;
    let protocol_version =
        required_browser_version_field(&version.protocol_version, "protocolVersion")?;
    let user_agent = required_browser_version_field(&version.user_agent, "userAgent")?;
    let js_version = required_browser_version_field(&version.js_version, "jsVersion")?;

    extensions.sort_by(|left, right| {
        (&left.name, &left.version, &left.content_hash).cmp(&(
            &right.name,
            &right.version,
            &right.content_hash,
        ))
    });

    capture_components.sort_by(|left, right| left.name.cmp(&right.name));
    let observed_extension_ids = observed_extension_ids(conn).await?;
    let launch_policy_hash = launch_policy.stable_hash();
    let capture_build_hash = BrowserSessionProvenance::capture_build_hash_for(
        launch_policy,
        &extensions,
        &capture_components,
    );
    Ok(BrowserSessionProvenance {
        instrumentation: launch_policy.instrumentation,
        native_compatibility: launch_policy.native_compatibility,
        launch_policy_verified: false,
        generation,
        product,
        revision,
        protocol_version,
        user_agent,
        js_version,
        headless: launch_policy.headless,
        identity_mode: launch_policy.identity_mode,
        viewport_width: launch_policy.viewport_width,
        viewport_height: launch_policy.viewport_height,
        locale: (!launch_policy.locale.is_empty()).then(|| launch_policy.locale.clone()),
        timezone: (!launch_policy.timezone_id.is_empty())
            .then(|| launch_policy.timezone_id.clone()),
        launch_policy_hash,
        capture_build_hash,
        extensions,
        capture_components,
        observed_extension_ids,
    })
}

/// `Browser.getVersion` fields are required by the schema, but the schema does
/// not say they are non-empty. Provenance records them verbatim, so an empty
/// one is still a failure — reported in the same words it always was.
fn required_browser_version_field(value: &str, field: &str) -> Result<String, String> {
    (!value.is_empty())
        .then(|| value.to_owned())
        .ok_or_else(|| format!("Browser.getVersion missing non-empty {field}"))
}

fn capture_component_provenance(opts: &Options) -> Vec<CaptureComponentProvenance> {
    let mut components = vec![
        CaptureComponentProvenance::from_bytes(
            "document-start",
            crate::document_start_js().as_bytes(),
        ),
        CaptureComponentProvenance::from_bytes(
            "force-lazy-load",
            crate::force_lazy_load_js().as_bytes(),
        ),
        CaptureComponentProvenance::from_bytes("preload-assets", preload_assets_js().as_bytes()),
        CaptureComponentProvenance::from_bytes(
            "pre-capture-fixups",
            crate::pre_capture_fixups_js().as_bytes(),
        ),
        CaptureComponentProvenance::from_bytes(
            "final-readiness",
            crate::final_readiness_js().as_bytes(),
        ),
        CaptureComponentProvenance::from_bytes("auto-scroll", auto_scroll_js().as_bytes()),
    ];
    if opts.common.identity_mode == crate::BrowserIdentityMode::Emulated && opts.stealth {
        components.push(CaptureComponentProvenance::from_bytes(
            "chromium-stealth",
            chromium_stealth_js().as_bytes(),
        ));
    }
    components.sort_by(|left, right| left.name.cmp(&right.name));
    components
}

async fn observed_extension_ids(conn: &CdpConnection) -> Result<Vec<String>, String> {
    let targets = target::methods::GetTargets::default()
        .send(conn.transport())
        .await
        .map_err(|error| format!("Target.getTargets for extension provenance: {error}"))?;
    let mut ids = FxHashSet::default();
    for target in &targets.target_infos {
        let Ok(url) = Url::parse(&target.url) else {
            continue;
        };
        if url.scheme() == "chrome-extension"
            && let Some(host) = url.host_str()
        {
            ids.insert(host);
        }
    }
    let mut ids = ids.into_iter().collect::<Vec<_>>();
    ids.sort_unstable();
    Ok(ids)
}

type PoolTermination = Arc<crate::rt::sync::AsyncMutex<Option<rt::JoinHandle<()>>>>;

pub struct Pool {
    bctl: Mutex<Option<crate::backend::BctlSession>>,
    opts: Options,
    sem: Arc<Semaphore>,
    get_body_sem: Arc<Semaphore>,
    tab_connect_sem: Arc<Semaphore>,
    tab_close_sem: Arc<Semaphore>,
    tab_startup_metrics: Arc<TabStartupMetrics>,
    cdp_metrics: Arc<CdpMetricsRegistry>,
    active_tabs: Arc<crate::rt::sync::AsyncMutex<Vec<TabHandle>>>,
    active_tab_high_water: Arc<AtomicUsize>,
    state: Arc<crate::rt::sync::AsyncMutex<BrowserState>>,
    termination: Mutex<Option<PoolTermination>>,
    /// Immutable snapshots, recorded once per process generation. Renders
    /// retain only the generation number to avoid copying provenance vectors
    /// on every page.
    provenance_by_generation: Mutex<FxHashMap<u64, BrowserSessionProvenance>>,
    active: AtomicUsize,
    terminated: AtomicBool,
    emergency: Arc<EmergencyTermination>,
}

struct EmergencyTermination {
    pid: AtomicU32,
    owns_browser: AtomicBool,
    /// An emergency browser kill cannot await normal pool teardown, but must
    /// still prevent in-flight renders from replacing the killed process.
    stopping: AtomicBool,
}

#[derive(Clone)]
struct TabHandle {
    target_id: String,
    session_id: String,
    conn: CdpConnection,
    metrics: Arc<Mutex<Option<ChromiumTabStats>>>,
}

struct BrowserState {
    conn: Option<CdpConnection>,
    browser_ws_url: String,
    child: Option<process::BrowserChild>,
    /// HTTP or ws control URL used to reconnect the WebSocket without
    /// relaunching the browser process. For a managed browser this is
    /// `http://127.0.0.1:{port}`; for `--control-url` it's the user-provided
    /// URL.
    control_url: String,
    /// Whether this pool owns the browser process. true when we launched it
    /// ourselves; false when connected to an existing browser (--control-url
    /// or multi-process sharing). Only the owner terminates the process on
    /// shutdown.
    owns_browser: bool,
    /// Logical Chromium-process identity scoped to this pool. This remains
    /// stable across a WebSocket reconnect and advances only when we attach
    /// to a different DevTools browser endpoint or launch a replacement.
    generation: u64,
    provenance: Option<BrowserSessionProvenance>,
}

impl Pool {
    pub async fn new(mut opts: Options) -> Result<Self, String> {
        if opts.common.instrumentation == crate::BrowserInstrumentation::Passive {
            return Err("Pool rendering requires instrumented capture; use CrawlerSession for passive automation".into());
        }
        if let Some(environment) = &opts.startup_environment
            && (environment.identity_mode != opts.common.identity_mode
                || environment.native_compatibility != opts.common.native_compatibility)
        {
            return Err(format!(
                "Chromium startup identity mode ({}) does not match pool identity mode ({})",
                environment.identity_mode.as_str(),
                opts.common.identity_mode.as_str(),
            ));
        }
        let mut owned_bctl = None;
        let backend = crate::BrowserBackend::resolve(
            opts.backend.or(opts
                .startup_environment
                .is_some()
                .then_some(crate::BrowserBackend::Native)),
            Some(&opts.binary),
        );
        if opts.control_url.is_none() && backend == crate::BrowserBackend::Bctl {
            if let Some(message) = crate::backend::unsupported_options(&[
                ("a host binary", !opts.binary.as_os_str().is_empty()),
                ("a host startup environment", opts.startup_environment.is_some()),
                ("a host profile directory", !opts.profile_dir.as_os_str().is_empty()),
                ("host extensions", !opts.extensions.is_empty()),
                ("http_only", opts.common.http_only),
                (crate::backend::RENDERER_PROCESS_LIMIT_ENV, crate::backend::renderer_process_limit_set()),
                (
                    "native_compatibility",
                    opts.common.native_compatibility != crate::NativeCompatibilityMode::Disabled,
                ),
            ]) {
                return Err(message);
            }
            let headless = opts.common.headless;
            let (session, url) = rt::spawn_blocking(move || crate::backend::BctlSession::start(headless))
                .await
                .map_err(|_| "bctl startup task failed".to_string())??;
            owned_bctl = Some(session);
            opts.control_url = Some(url);
        }
        apply_native_compatibility(
            &mut Vec::new(),
            opts.common.identity_mode,
            opts.common.native_compatibility,
        )?;
        if opts.binary.as_os_str().is_empty() && owned_bctl.is_none() && opts.control_url.is_none() {
            opts.binary = crate::default_chromium_binary();
        }
        let cdp_metrics = Arc::new(CdpMetricsRegistry::default());
        let mut state = if let Some(control_url) = &opts.control_url {
            let browser_ws_url = resolve_browser_ws_url(control_url).await?;
            let conn = CdpConnection::connect_with_metrics(
                &browser_ws_url,
                Arc::clone(&cdp_metrics),
                ConnectionRole::BrowserControl,
            )
            .await?;
            if !opts.extensions.is_empty() {
                require_extension_target(&conn, &opts.profile_dir, &opts.extensions).await?;
            }
            BrowserState {
                conn: Some(conn),
                browser_ws_url,
                child: None,
                control_url: control_url.clone(),
                owns_browser: false,
                generation: 0,
                provenance: None,
            }
        } else {
            if let Some(environment) = &opts.startup_environment {
                opts.binary = environment.binary.clone();
                opts.profile_dir = environment.profile_dir.clone();
                opts.extensions = environment.extensions.clone();
            } else {
                opts.profile_dir = managed_profile_dir(&opts.profile_dir)?;
            }
            if opts.fresh_browser {
                launch_managed_browser(&opts, &cdp_metrics).await?
            } else {
                validate_existing_launch(&opts)?;
                // Try to connect to an already-running browser. Retry a few
                // times to handle the race where another process is mid-launch
                // and hasn't written the devtools-port file yet.
                let mut state_opt = None;
                for attempt in 0..4 {
                    if attempt > 0 {
                        rt::sleep(Duration::from_millis(800)).await;
                    }
                    if let Some(s) =
                        try_connect_existing(&opts.profile_dir, &opts.extensions, &cdp_metrics)
                            .await
                    {
                        state_opt = Some(s);
                        break;
                    }
                }
                match state_opt {
                    Some(state) => state,
                    None => {
                        // No existing browser found after retries. Clean up any
                        // stale processes and launch our own.
                        process::terminate_profile_processes(&opts.profile_dir);
                        match launch_managed_browser(&opts, &cdp_metrics).await {
                            Ok(state) => state,
                            Err(e) => {
                                // Final fallback: another process may have
                                // beaten us to it despite our checks.
                                validate_existing_launch(&opts)?;
                                if let Some(state) = try_connect_existing(
                                    &opts.profile_dir,
                                    &opts.extensions,
                                    &cdp_metrics,
                                )
                                .await
                                {
                                    tracing::info!(
                                        "connected to browser launched by another process after our launch attempt failed"
                                    );
                                    state
                                } else {
                                    return Err(e);
                                }
                            }
                        }
                    }
                }
            }
        };
        populate_browser_provenance(&mut state, &opts, 1).await?;

        let emergency_pid = state
            .child
            .as_ref()
            .map(process::BrowserChild::id)
            .unwrap_or_default();
        let emergency_owns_browser = state.owns_browser;
        let initial_provenance = state
            .provenance
            .clone()
            .ok_or_else(|| "initial Chromium provenance was not recorded".to_owned())?;
        let mut provenance_by_generation = FxHashMap::default();
        provenance_by_generation.insert(initial_provenance.generation, initial_provenance);
        let tab_startup_concurrency = tab_startup_concurrency(opts.common.workers);
        let pool = Pool {
            bctl: Mutex::new(owned_bctl),
            sem: Arc::new(Semaphore::new(opts.common.workers)),
            get_body_sem: Arc::new(Semaphore::new(
                opts.common
                    .workers
                    .clamp(1, MAX_CONCURRENT_RESPONSE_BODY_READS),
            )),
            tab_connect_sem: Arc::new(Semaphore::new(tab_startup_concurrency)),
            tab_close_sem: Arc::new(Semaphore::new(1)),
            tab_startup_metrics: Arc::new(TabStartupMetrics::new(tab_startup_concurrency)),
            cdp_metrics,
            active_tabs: Arc::new(crate::rt::sync::AsyncMutex::new(Vec::new())),
            active_tab_high_water: Arc::new(AtomicUsize::new(0)),
            state: Arc::new(crate::rt::sync::AsyncMutex::new(state)),
            termination: Mutex::new(None),
            provenance_by_generation: Mutex::new(provenance_by_generation),
            active: AtomicUsize::new(0),
            terminated: AtomicBool::new(false),
            emergency: Arc::new(EmergencyTermination {
                pid: AtomicU32::new(emergency_pid),
                owns_browser: AtomicBool::new(emergency_owns_browser),
                stopping: AtomicBool::new(false),
            }),
            opts,
        };
        pool.deny_downloads().await;
        Ok(pool)
    }

    pub(crate) fn default_render_policy(&self) -> RenderPolicy {
        RenderPolicy::from_common(&self.opts.common)
    }

    pub async fn render(&self, url: &str) -> Result<RenderResult, BrowserError> {
        let request = RenderRequest::new(url, self.default_render_policy());
        self.render_with(request)
            .await
            .map_err(|failure| failure.error)
    }

    pub async fn render_with(&self, request: RenderRequest) -> Result<RenderResult, RenderFailure> {
        if crate::backend::host_file_url(&request.url) && self.bctl.lock().unwrap().is_some() {
            return Err(RenderFailure {
                error: BrowserError::Backend { backend: "bctl", message: crate::backend::FILE_URL_ERROR.into() },
                browser_generation: None,
                diagnostics: RenderDiagnostics::default(),
            });
        }
        let trace = DebugTrace::new(&request.url, self.opts.debug_trace_dir.clone());
        trace.set_phase("render_queued");
        let mut diagnostics = RenderDiagnostics {
            render_policy_hash: request.policy.stable_hash(),
            ..RenderDiagnostics::default()
        };
        let mut browser_generation = None;
        let result = match rt::timeout(
            request.policy.render_timeout,
            Box::pin(self.render_inner(
                &request.url,
                &request.policy,
                &mut diagnostics,
                &mut browser_generation,
                &trace,
            )),
        )
        .await
        {
            Ok(result) => result,
            Err(_) => {
                trace.record_timeout();
                Err(BrowserError::Timeout {
                    backend: "chromium",
                    timeout: request.policy.render_timeout,
                })
            }
        };
        match result {
            Ok(mut result) => {
                result.diagnostics = diagnostics;
                Ok(result)
            }
            Err(error) => {
                trace.write(&error.to_string());
                Err(RenderFailure {
                    error,
                    browser_generation,
                    diagnostics,
                })
            }
        }
    }

    pub async fn provenance(&self) -> Result<BrowserSessionProvenance, BrowserError> {
        let _ = self.connection().await?;
        let state = lock_async_named(&self.state, "pool.state").await;
        state
            .provenance
            .clone()
            .ok_or_else(|| BrowserError::Backend {
                backend: "chromium",
                message: "connected Chromium has no provenance snapshot".into(),
            })
    }

    pub fn provenance_for_generation(&self, generation: u64) -> Option<BrowserSessionProvenance> {
        lock_named(
            &self.provenance_by_generation,
            "pool.provenance_by_generation",
        )
        .get(&generation)
        .cloned()
    }

    fn remember_browser_provenance(&self, state: &BrowserState) {
        if let Some(provenance) = state.provenance.clone() {
            lock_named(
                &self.provenance_by_generation,
                "pool.provenance_by_generation",
            )
            .insert(provenance.generation, provenance);
        }
    }

    /// Open a normal Chromium tab for an operator to finish login or a challenge.
    /// The target stays open while the pool crawls, preserving the browser
    /// context instead of copying cookies to another Chromium process.
    pub async fn open_interactive_tab(&self, url: &str) -> Result<(), BrowserError> {
        let conn = self.connection().await?;
        target::methods::CreateTarget::new(url)
            .send(conn.transport())
            .await
            .map_err(chromium_protocol_error)?;
        Ok(())
    }

    /// Read the browser's current cookie jar for an explicitly authenticated
    /// caller. Never persist this value to grab's crawl state or diagnostics.
    pub async fn cookies_json(&self) -> Result<String, BrowserError> {
        let conn = self.connection().await?;
        let policy = self.default_render_policy();
        let mut diagnostics = RenderDiagnostics::default();
        let tab = self.create_tab(&conn, &policy, &mut diagnostics).await?;
        let cleanup = TabCleanupGuard::new(
            Arc::clone(&self.active_tabs),
            conn,
            tab.target_id.clone(),
            Arc::clone(&self.tab_close_sem),
        );
        #[allow(deprecated)]
        let response = network::methods::GetAllCookies::new()
            .send(&tab.conn.session(&tab.session_id))
            .await
            .map_err(chromium_protocol_error);
        cleanup.cleanup().await;
        let cookies = response?.cookies;
        deser_json::to_string(&cookies).map_err(|error| BrowserError::Backend {
            backend: "chromium",
            message: format!("encode Chromium cookies: {error}"),
        })
    }

    pub async fn set_cookies(&self, cookies: json::Value) -> Result<(), BrowserError> {
        let conn = self.connection().await?;
        let policy = self.default_render_policy();
        let mut diagnostics = RenderDiagnostics::default();
        let tab = self.create_tab(&conn, &policy, &mut diagnostics).await?;
        let cleanup = TabCleanupGuard::new(
            Arc::clone(&self.active_tabs),
            conn,
            tab.target_id.clone(),
            Arc::clone(&self.tab_close_sem),
        );
        let result = set_cookies_command(&tab.conn, &tab.session_id, cookies)
            .await
            .map_err(chromium_protocol_error);
        cleanup.cleanup().await;
        result
    }

    pub fn force_terminate(&self) {
        self.emergency.stopping.store(true, Ordering::SeqCst);
        if self.emergency.owns_browser.swap(false, Ordering::AcqRel) {
            let pid = self.emergency.pid.load(Ordering::Acquire);
            process::force_terminate_profile_processes(&self.opts.profile_dir, pid);
            cleanup_chromium_profile(&self.opts.profile_dir);
        }
    }

    pub async fn stats(&self) -> Result<ChromiumStats, BrowserError> {
        let conn = self.connection().await?;
        let targets = target::methods::GetTargets::default()
            .send(conn.transport())
            .await
            .map_err(chromium_protocol_error)?;
        let processes = system_info::methods::GetProcessInfo::default()
            .send(conn.transport())
            .await
            .map_err(chromium_protocol_error)?;

        let target_infos = &targets.target_infos;
        let mut page_target_count = 0;
        let mut worker_target_count = 0;
        for target in target_infos {
            match target.type_.as_str() {
                "page" => page_target_count += 1,
                "worker" | "service_worker" | "shared_worker" => worker_target_count += 1,
                _ => {}
            }
        }

        let active_tabs = lock_async_named(&self.active_tabs, "pool.active_tabs")
            .await
            .clone();
        let mut tabs = Vec::with_capacity(active_tabs.len());
        for tab in &active_tabs {
            let url = target_infos
                .iter()
                .find(|target| target.target_id.as_str() == tab.target_id)
                .map(|target| target.url.as_str())
                .unwrap_or("")
                .to_string();
            let metrics = lock_named(&tab.metrics, "tab.metrics").clone();
            tabs.push(metrics.unwrap_or(ChromiumTabStats {
                target_id: tab.target_id.clone(),
                url,
                heap_used_bytes: None,
                heap_total_bytes: None,
                documents: None,
                nodes: None,
                js_event_listeners: None,
            }));
        }

        let process_stats = processes
            .process_info
            .iter()
            .map(|process| {
                let pid = u32::try_from(process.id).unwrap_or_default();
                ChromiumProcessStats {
                    process_type: process.type_.clone(),
                    pid: u64::try_from(process.id).unwrap_or_default(),
                    // The protocol describes no memory field on `ProcessInfo`,
                    // so no Chromium reports one here; resident size is read
                    // from the OS instead (`rss_bytes`).
                    memory_bytes: None,
                    cpu_time_seconds: process::process_cpu_time_seconds(pid)
                        .or(Some(process.cpu_time)),
                    rss_bytes: process::process_rss_bytes(pid),
                }
            })
            .collect();

        Ok(ChromiumStats {
            target_count: target_infos.len(),
            page_target_count,
            worker_target_count,
            active_tab_count: active_tabs.len(),
            active_tab_high_water: self.active_tab_high_water.load(Ordering::Acquire),
            tab_startup: self.tab_startup_metrics.snapshot(),
            cdp: self.cdp_metrics.snapshot(),
            open_fd_count: process::open_fd_count(),
            processes: process_stats,
            tabs,
        })
    }

    pub(crate) async fn live_stats(&self) -> ChromiumLiveStats {
        let active_tab_count = lock_async_named(&self.active_tabs, "pool.active_tabs")
            .await
            .len();
        let browser_pid = {
            let state = lock_async_named(&self.state, "pool.state").await;
            state.child.as_ref().map(process::BrowserChild::id)
        };
        let browser_pids = browser_pid
            .map(process::process_tree_pids)
            .unwrap_or_default();
        let browser_process_cpu = browser_pids
            .iter()
            .filter_map(|pid| process::process_cpu_time_seconds(*pid))
            .collect::<Vec<_>>();
        let browser_process_rss = browser_pids
            .iter()
            .filter_map(|pid| process::process_rss_bytes(*pid))
            .collect::<Vec<_>>();
        ChromiumLiveStats {
            active_tab_count,
            active_tab_high_water: self.active_tab_high_water.load(Ordering::Acquire),
            tab_startup: self.tab_startup_metrics.snapshot(),
            cdp: self.cdp_metrics.snapshot(),
            browser_pid,
            browser_cpu_seconds: browser_pid.and_then(process::process_cpu_time_seconds),
            browser_rss_bytes: browser_pid.and_then(process::process_rss_bytes),
            browser_process_count: browser_pids.len(),
            browser_process_cpu_seconds: (!browser_process_cpu.is_empty())
                .then(|| browser_process_cpu.into_iter().sum()),
            browser_process_rss_bytes: (!browser_process_rss.is_empty())
                .then(|| browser_process_rss.into_iter().sum()),
        }
    }

    async fn render_inner(
        &self,
        url: &str,
        policy: &RenderPolicy,
        diagnostics: &mut RenderDiagnostics,
        observed_generation: &mut Option<u64>,
        trace: &DebugTrace,
    ) -> Result<RenderResult, BrowserError> {
        let jitter_ms = self.opts.common.tab_jitter.as_millis();
        if jitter_ms > 0 {
            rt::sleep(Duration::from_millis(fastrand::u64(..=jitter_ms as u64))).await;
        }

        let acquisition_started = Instant::now();
        trace.set_phase("browser_acquisition");
        let _permit = self
            .sem
            .acquire()
            .await
            .map_err(|_| BrowserError::PoolClosed)?;
        let _active = ActiveRenderGuard::new(&self.active, url);

        let render = async {
            let (conn, browser_generation) = self.connection_with_provenance().await?;
            *observed_generation = Some(browser_generation);
            record_stage(
                diagnostics,
                RenderStage::BrowserAcquisition,
                acquisition_started,
            );

            for attempt in 0..TRANSIENT_DOCUMENT_RENDER_ATTEMPTS {
                let creation_started = Instant::now();
                trace.set_phase("target_creation");
                let tab = self.create_tab(&conn, policy, diagnostics).await;
                record_stage(diagnostics, RenderStage::TargetCreation, creation_started);
                let tab = tab?;
                trace.bind_tab(&tab);
                let cleanup = TabCleanupGuard::new(
                    Arc::clone(&self.active_tabs),
                    conn.clone(),
                    tab.target_id.clone(),
                    Arc::clone(&self.tab_close_sem),
                );
                let tab_conn = &tab.conn;
                let result = Box::pin(self.render_target(
                    tab_conn,
                    &tab.session_id,
                    url,
                    browser_generation,
                    policy,
                    diagnostics,
                    trace,
                ))
                .await;
                if !tab_conn.is_dead() {
                    let session = tab_conn.session(&tab.session_id);
                    let heap = runtime::methods::GetHeapUsage::default()
                        .send(&session)
                        .await;
                    let metrics = match heap {
                        Ok(heap) => {
                            match memory::methods::GetDomCounters::default()
                                .send(&session)
                                .await
                            {
                                Ok(dom) => Some(ChromiumTabStats {
                                    target_id: tab.target_id.clone(),
                                    url: result
                                        .as_ref()
                                        .map(|capture| capture.final_url.clone())
                                        .unwrap_or_else(|_| url.to_string()),
                                    heap_used_bytes: whole_u64(heap.used_size),
                                    heap_total_bytes: whole_u64(heap.total_size),
                                    documents: u64::try_from(dom.documents).ok(),
                                    nodes: u64::try_from(dom.nodes).ok(),
                                    js_event_listeners: u64::try_from(dom.js_event_listeners).ok(),
                                }),
                                Err(error) => {
                                    tracing::debug!(%error, "Chromium tab metrics unavailable");
                                    None
                                }
                            }
                        }
                        Err(error) => {
                            tracing::debug!(%error, "Chromium tab metrics unavailable");
                            None
                        }
                    };
                    *lock_named(&tab.metrics, "tab.metrics") = metrics;
                }
                if std::env::var_os("SHADOWDRIVER_PURGE_JAVASCRIPT_MEMORY").is_some()
                    && !tab_conn.is_dead()
                    && let Err(error) = memory::methods::ForciblyPurgeJavaScriptMemory::default()
                        .send(&tab_conn.session(&tab.session_id))
                        .await
                {
                    tracing::warn!(%error, "Chromium JavaScript memory purge failed");
                }
                let teardown_started = Instant::now();
                cleanup.cleanup().await;
                record_stage(diagnostics, RenderStage::TargetTeardown, teardown_started);
                if let Err(error) = &result
                    && (is_transient_document_navigation_failure(error)
                        || is_page_target_detach_failure(error))
                    && attempt + 1 < TRANSIENT_DOCUMENT_RENDER_ATTEMPTS
                {
                    trace.record_render_retry(attempt + 1, error);
                    rt::sleep(Duration::from_millis(100 * (attempt + 1) as u64)).await;
                    continue;
                }
                return result;
            }
            unreachable!("render attempt loop always returns")
        };
        render.await
    }

    async fn create_tab(
        &self,
        conn: &CdpConnection,
        policy: &RenderPolicy,
        diagnostics: &mut RenderDiagnostics,
    ) -> Result<TabHandle, BrowserError> {
        // Bound target and transport startup because Chromium initializes
        // targets more slowly than it creates them.
        let mut startup = self.tab_startup_metrics.start();
        let queue_started = Instant::now();
        let connect_permit = self.tab_connect_sem.acquire().await;
        startup.queue_wait(queue_started.elapsed());
        let _connect_permit = connect_permit.map_err(|_| BrowserError::PoolClosed)?;
        record_stage(diagnostics, RenderStage::TabStartupQueue, queue_started);
        let target_create_started = Instant::now();
        let target = target::methods::CreateTarget::new("about:blank")
            .send(conn.transport())
            .await;
        startup.target_create(target_create_started.elapsed());
        record_stage(
            diagnostics,
            RenderStage::TargetCreate,
            target_create_started,
        );
        // `targetId` is required by the generated schema, so a response that
        // lacks one cannot be constructed; the browser layer no longer has to
        // check for it by hand.
        let target_id = target?.target_id.to_string();
        // From this acknowledgement onward the target exists independently of
        // the future that is starting its dedicated socket. Keep ownership
        // here, before every remaining await, then transfer it to the render
        // cleanup guard only after the tab is fully established.
        let mut allocation = AllocatedTargetGuard::new(
            conn.clone(),
            target_id.clone(),
            Arc::clone(&self.tab_close_sem),
        );
        let browser_ws_url = {
            let state = lock_async_named(&self.state, "pool.state").await;
            state.browser_ws_url.clone()
        };
        let websocket_connect_started = Instant::now();
        let tab_conn = CdpConnection::connect_with_metrics(
            &browser_ws_url,
            Arc::clone(&self.cdp_metrics),
            ConnectionRole::Tab,
        )
        .await;
        startup.websocket_connect(websocket_connect_started.elapsed());
        record_stage(
            diagnostics,
            RenderStage::TabWebSocketConnect,
            websocket_connect_started,
        );
        let tab_conn = tab_conn.map_err(|message| BrowserError::Protocol {
            backend: "chromium",
            message: format!("connect dedicated tab CDP socket: {message}"),
            code: None,
        })?;
        let tab = self
            .attach_target(&tab_conn, &target_id, policy, diagnostics, &startup)
            .await?;
        let mut active_tabs = lock_async_named(&self.active_tabs, "pool.active_tabs").await;
        active_tabs.push(tab.clone());
        atomic_usize_high_water(&self.active_tab_high_water, active_tabs.len());
        startup.complete();
        allocation.disarm();
        Ok(TabHandle {
            conn: tab_conn,
            ..tab
        })
    }

    async fn attach_target(
        &self,
        conn: &CdpConnection,
        target_id: &str,
        policy: &RenderPolicy,
        diagnostics: &mut RenderDiagnostics,
        startup: &TabStartupGuard,
    ) -> Result<TabHandle, BrowserError> {
        let attach_started = Instant::now();
        let attach = target::methods::AttachToTarget::new(target_id.into())
            .send(conn.transport())
            .await;
        startup.target_attach(attach_started.elapsed());
        record_stage(diagnostics, RenderStage::TargetAttach, attach_started);
        // `create_tab` owns the target from its acknowledgement until this
        // method returns successfully, including cancellation and errors.
        let session_id = attach?.session_id.to_string();
        let preparation_started = Instant::now();
        let preparation = self
            .prepare_target(conn, &session_id, policy, diagnostics)
            .await;
        startup.target_preparation(preparation_started.elapsed());
        record_stage(
            diagnostics,
            RenderStage::TargetPreparation,
            preparation_started,
        );
        preparation?;
        Ok(TabHandle {
            target_id: target_id.to_string(),
            session_id,
            conn: conn.clone(),
            metrics: Arc::new(Mutex::new(None)),
        })
    }

    async fn prepare_target(
        &self,
        conn: &CdpConnection,
        session_id: &str,
        policy: &RenderPolicy,
        diagnostics: &mut RenderDiagnostics,
    ) -> Result<(), BrowserError> {
        // Set up each fresh target before navigation so every render starts
        // with the same protocol and browser-impersonation state.
        let session = conn.session(session_id);
        let setup = rt::try_join3(
            page::methods::Enable::default().send(&session),
            runtime::methods::Enable::default().send(&session),
            network::methods::Enable::default().send(&session),
        )
        .await;
        setup.map_err(chromium_protocol_error)?;

        let auto_attach = target::methods::SetAutoAttach::new(
            true,
            policy.load_deferred_before_frames
                || policy.network_access.block_unmatched_http
                || !policy.network_access.blocked_http_url_prefixes.is_empty(),
        )
        .send(&session);
        let viewport_height: i64 = if self.opts.common.headless { 947 } else { 1080 };
        let metrics =
            emulation::methods::SetDeviceMetricsOverride::new(1920, viewport_height, 1.0, false)
                .send(&session);
        // Only the front tab gets animation frames unless every tab emulates
        // focus. Scrolling and readiness wait for frames, so concurrent
        // renders would otherwise take turns.
        let focus = emulation::methods::SetFocusEmulationEnabled::new(true).send(&session);
        let identity_overrides = async {
            if self.opts.common.identity_mode == crate::BrowserIdentityMode::Emulated {
                let ua_override =
                    network::methods::SetUserAgentOverride::new(self.opts.user_agent.as_str())
                        .with_accept_language(self.opts.common.locale.as_str())
                        .with_platform("MacIntel")
                        .send(&session);
                let tz_override = emulation::methods::SetTimezoneOverride::new(
                    self.opts.common.timezone_id.as_str(),
                )
                .send(&session);
                let locale_override = emulation::methods::SetLocaleOverride::default()
                    .with_locale(self.opts.common.locale.as_str())
                    .send(&session);
                rt::try_join3(ua_override, tz_override, locale_override).await?;
            }
            Ok::<(), CdpError>(())
        };
        let document_start_setup =
            page::methods::AddScriptToEvaluateOnNewDocument::new(crate::document_start_js())
                .send(&session);
        let stealth_setup = (self.opts.common.identity_mode
            == crate::BrowserIdentityMode::Emulated
            && self.opts.stealth)
            .then(|| {
                page::methods::AddScriptToEvaluateOnNewDocument::new(chromium_stealth_js())
                    .send(&session)
            });
        rt::try_join4(auto_attach, metrics, focus, identity_overrides)
            .await
            .map_err(chromium_protocol_error)?;
        document_start_setup
            .await
            .map_err(chromium_protocol_error)?;
        for hook in hooks_for_phase(&policy.hooks, HookPhase::DocumentStart) {
            install_document_start_hook(conn, session_id, &hook, diagnostics).await?;
        }
        if let Some(fut) = stealth_setup {
            fut.await.map_err(chromium_protocol_error)?;
        }
        runtime::methods::RunIfWaitingForDebugger::default()
            .send(&session)
            .await
            .map_err(chromium_protocol_error)?;
        Ok(())
    }

    // The render pipeline threads connection, session, policy,
    // diagnostics, and trace through; grouping them would churn the hot path
    // for no behavioral gain.
    async fn render_target(
        &self,
        conn: &CdpConnection,
        session_id: &str,
        url: &str,
        browser_generation: u64,
        policy: &RenderPolicy,
        diagnostics: &mut RenderDiagnostics,
        trace: &DebugTrace,
    ) -> Result<RenderResult, BrowserError> {
        Box::pin(self.render_target_inner(
            conn,
            session_id,
            url,
            trace,
            browser_generation,
            policy,
            diagnostics,
        ))
        .await
    }

    // See `render_target`: same threading rationale.
    async fn render_target_inner(
        &self,
        conn: &CdpConnection,
        session_id: &str,
        url: &str,
        trace: &DebugTrace,
        browser_generation: u64,
        policy: &RenderPolicy,
        diagnostics: &mut RenderDiagnostics,
    ) -> Result<RenderResult, BrowserError> {
        let instrumentation_started = Instant::now();
        trace.set_phase("instrumentation");
        // A tab owns one ordered WebSocket stream. Keep body extraction
        // bounded locally as well as by the pool-wide limiter so one image
        // heavy page cannot occupy every global body-read permit.
        let tab_body_sem = Arc::new(Semaphore::new(
            self.opts.common.body_concurrency_per_tab.max(1),
        ));
        let body_work_sem = Arc::new(Semaphore::new(MAX_PENDING_RESPONSE_BODY_CAPTURES_PER_TAB));
        let cdp_metrics = Arc::clone(&self.cdp_metrics);
        let sessions: Arc<Mutex<FxHashSet<String>>> = Arc::new(Mutex::new(FxHashSet::default()));
        lock_named(&sessions, "render.sessions").insert(session_id.to_string());
        let target_contexts = Arc::new(Mutex::new({
            let mut contexts = FxHashMap::default();
            contexts.insert(
                session_id.to_string(),
                TargetContext {
                    target_id: String::new(),
                    target_type: "page".into(),
                    url: url.to_string(),
                },
            );
            contexts
        }));
        let detached_targets = Arc::new(AtomicU64::new(0));
        let child_setup_error: Arc<Mutex<Option<BrowserError>>> =
            Arc::new(Mutex::new(None));
        let child_setup_tasks: Arc<Mutex<Vec<rt::JoinHandle<()>>>> =
            Arc::new(Mutex::new(Vec::new()));
        let load_deferred_before_frames = policy.load_deferred_before_frames;
        let block_unmatched_http = policy.network_access.block_unmatched_http;
        let blocked_http_url_prefixes = policy.network_access.blocked_http_url_prefixes.clone();
        let has_network_request_policy =
            block_unmatched_http || !blocked_http_url_prefixes.is_empty();
        let ignored_target_url_prefixes = policy.ignored_target_url_prefixes.clone();
        let responses: Arc<Mutex<FxHashMap<ResponseKey, ResponseMeta>>> =
            Arc::new(Mutex::new(FxHashMap::default()));
        let failures: Arc<Mutex<FxHashMap<ResponseKey, NetworkFailure>>> =
            Arc::new(Mutex::new(FxHashMap::default()));
        let root_document_network_failed = Arc::new(AtomicBool::new(false));
        // `Page.loadEventFired` is scoped to the root session but not to one
        // navigation, and its protocol payload has no loaderId. A newly
        // attached target can therefore emit a stale initial-document load.
        // Keep the waiter armed until Page.navigate returns the loader that
        // belongs to this navigation, then match it against lifecycle events.
        // A root-document failure also wakes it so a retry does not spend the
        // full ready timeout waiting for an event Chrome will never send.
        let (load_tx, load_rx) = crate::rt::sync::oneshot::channel::<()>();
        let load_tx = Arc::new(Mutex::new(Some(load_tx)));
        let expected_load_loader: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let early_root_loaders: Arc<Mutex<FxHashSet<String>>> =
            Arc::new(Mutex::new(FxHashSet::default()));
        let active: Arc<Mutex<FxHashMap<ResponseKey, ActiveRequest>>> =
            Arc::new(Mutex::new(FxHashMap::default()));
        let network_counters = Arc::new(NetworkCounters::default());
        let body_capture = Arc::new(BodyCapture::default());
        let main_document: Arc<Mutex<Option<(String, String, ResponseMetadata)>>> =
            Arc::new(Mutex::new(None));
        let main_document_request: Arc<Mutex<Option<ResponseKey>>> = Arc::new(Mutex::new(None));
        let main_document_finished = Arc::new(AtomicBool::new(false));
        let blocked_requests = Arc::new(BlockedNetworkRequests::default());
        let _network_access_handler = if has_network_request_policy {
            let handler_conn = conn.clone();
            let sessions = Arc::clone(&sessions);
            let blocked_requests = Arc::clone(&blocked_requests);
            let allowed_origins = policy
                .network_access
                .allowed_http_origins
                .iter()
                .filter_map(|origin| normalized_http_origin(origin))
                .collect::<Vec<_>>();
            let blocked_http_url_prefixes = blocked_http_url_prefixes.clone();
            Some(conn.transport().on_event(
                move |session_id, event: &fetch::events::RequestPaused| {
                    if !tracked_session(&sessions, session_id) {
                        return;
                    }
                    let request_id = event.request_id.clone();
                    if request_id.as_str().is_empty() {
                        return;
                    }
                    let request_url = event.request.url.clone();
                    let explicitly_blocked =
                        blocked_http_request(&request_url, &blocked_http_url_prefixes);
                    let permitted = !explicitly_blocked
                        && (!block_unmatched_http
                            || normalized_http_origin(&request_url).is_some_and(|origin| {
                                allowed_origins.iter().any(|allowed| allowed == &origin)
                            }));
                    // Interception is per session, and the session that paused
                    // the request is the only one that can resume it.
                    let Some(session_id) = session_id.map(str::to_owned) else {
                        return;
                    };
                    let conn = handler_conn.clone();
                    if permitted {
                        rt::spawn(async move {
                            let _ = fetch::methods::ContinueRequest::new(request_id)
                                .send(&conn.session(&session_id))
                                .await;
                        });
                    } else {
                        let resource_type = event.resource_type.as_ref().to_string();
                        blocked_requests.record(request_url, resource_type);
                        rt::spawn(async move {
                            let _ = fetch::methods::FailRequest::new(
                                request_id,
                                network::types::ErrorReason::Aborted,
                            )
                            .send(&conn.session(&session_id))
                            .await;
                        });
                    }
                },
            ))
        } else {
            None
        };
        let _target_handler = {
            let handler_conn = conn.transport().clone();
            let browser_conn = conn.clone();
            let sessions = Arc::clone(&sessions);
            let trace = trace.clone();
            let identity_mode = self.opts.common.identity_mode;
            let stealth = self.opts.stealth;
            let user_agent = self.opts.user_agent.clone();
            let locale = self.opts.common.locale.clone();
            let timezone_id = self.opts.common.timezone_id.clone();
            let common_document_start_hooks =
                hooks_for_phase(&policy.hooks, HookPhase::DocumentStart);
            let target_contexts = Arc::clone(&target_contexts);
            let child_setup_error = Arc::clone(&child_setup_error);
            let child_setup_tasks = Arc::clone(&child_setup_tasks);
            handler_conn.clone().on_event(
                move |parent_session_id, event: &target::events::AttachedToTarget| {
                    if !tracked_session(&sessions, parent_session_id) {
                        return;
                    }
                    trace.record_target_attached(parent_session_id, event);
                    let child_session = event.session_id.as_str().to_string();
                    if child_session.is_empty() {
                        return;
                    }
                    let common_document_start_hooks = common_document_start_hooks.clone();
                    if !lock_named(&sessions, "render.sessions").insert(child_session.clone()) {
                        return;
                    }
                    lock_named(&target_contexts, "render.target_contexts").insert(
                        child_session.clone(),
                        TargetContext {
                            target_id: event.target_info.target_id.as_str().to_string(),
                            target_type: event.target_info.type_.as_str().to_string(),
                            url: event.target_info.url.clone(),
                        },
                    );
                    let conn = handler_conn.clone();
                    let browser_conn = browser_conn.clone();
                    let setup = ChildSessionSetup {
                        // Dedicated and shared workers have no Page domain;
                        // they take the same page-less setup as service
                        // workers or their first Page.enable fails -32601.
                        worker_target: matches!(
                            event.target_info.type_.as_str(),
                            "service_worker" | "worker" | "shared_worker"
                        ),
                        identity_mode,
                        user_agent: user_agent.clone(),
                        locale: locale.clone(),
                        timezone_id: timezone_id.clone(),
                        stealth,
                        has_network_request_policy,
                        load_deferred_before_frames,
                    };
                    let document_start_hooks = common_document_start_hooks.clone();
                    let sessions = Arc::clone(&sessions);
                    let target_contexts = Arc::clone(&target_contexts);
                    let child_setup_error = Arc::clone(&child_setup_error);
                    let task = rt::spawn(async move {
                        if let Err(error) = prepare_child_session(
                            &sessions,
                            &conn,
                            &child_session,
                            &setup,
                            &document_start_hooks,
                        )
                        .await
                        {
                            {
                                let mut slot =
                                    lock_named(&child_setup_error, "render.child_setup_error");
                                if slot.is_none() {
                                    *slot = Some(error);
                                }
                            }
                            let target_id = lock_named(
                                &target_contexts,
                                "render.target_contexts",
                            )
                            .get(&child_session)
                            .map(|context| context.target_id.clone());
                            if let Some(target_id) = target_id
                                && !target_id.is_empty()
                            {
                                let _ = close_target(&browser_conn, &target_id).await;
                            }
                        }
                    });
                    lock_named(&child_setup_tasks, "render.child_setup_tasks").push(task);
                },
            )
        };
        let _target_info_handler = {
            let target_contexts = Arc::clone(&target_contexts);
            conn.transport()
                .on_event(move |_, event: &target::events::TargetInfoChanged| {
                    let target = &event.target_info;
                    let target_id = target.target_id.as_str();
                    if target_id.is_empty() {
                        return;
                    }
                    let mut contexts = lock_named(&target_contexts, "render.target_contexts");
                    if let Some(context) = contexts
                        .values_mut()
                        .find(|context| context.target_id == target_id)
                    {
                        if !target.url.is_empty() {
                            context.url = target.url.clone();
                        }
                        context.target_type = target.type_.as_str().to_string();
                    }
                })
        };
        let _target_detached_handler = {
            let sessions = Arc::clone(&sessions);
            let target_contexts = Arc::clone(&target_contexts);
            let detached_targets = Arc::clone(&detached_targets);
            let trace = trace.clone();
            let root_session_id = session_id.to_string();
            let render_url = url.to_string();
            let root_target_id = lock_named(&trace.state, "trace.state").target_id.clone();
            conn.transport()
                .on_event(move |_, event: &target::events::DetachedFromTarget| {
                    let detached_session = event.session_id.as_str();
                    if detached_session.is_empty() {
                        return;
                    }
                    let is_root_session = detached_session == root_session_id;
                    // The root session is tracked from the start, so `remove`
                    // reports whether this detach names a session this render
                    // still owns. A detach for the root page session is the
                    // page-level target swap/destroy the render must surface
                    // as a page retry rather than a dead connection.
                    let known = lock_named(&sessions, "render.sessions")
                        .remove(detached_session);
                    let context = lock_named(&target_contexts, "render.target_contexts")
                        .remove(detached_session);
                    if !known && !is_root_session {
                        return;
                    }
                    if !is_root_session {
                        detached_targets.fetch_add(1, Ordering::Relaxed);
                    }
                    let (mut target_id, target_type, context_url) = context
                        .map(|context| {
                            (context.target_id, context.target_type, context.url)
                        })
                        .unwrap_or_default();
                    if is_root_session && target_id.is_empty() {
                        target_id = root_target_id.clone();
                    }
                    trace.record_target_detached(
                        detached_session,
                        if is_root_session { "page" } else { target_type.as_str() },
                        if context_url.is_empty() {
                            render_url.as_str()
                        } else {
                            context_url.as_str()
                        },
                        target_id.as_str(),
                        is_root_session,
                    );
                })
        };
        let _request_handler = {
            let active = Arc::clone(&active);
            let sessions = Arc::clone(&sessions);
            let trace = trace.clone();
            let network_counters = Arc::clone(&network_counters);
            let ignored_target_url_prefixes = ignored_target_url_prefixes.clone();
            conn.transport().on_event(
                move |session_id, event: &network::events::RequestWillBeSent| {
                    if !tracked_session(&sessions, session_id) {
                        return;
                    }
                    let resource_type = event.type_.as_ref().map(AsRef::as_ref);
                    trace.record_network(
                        "Network.requestWillBeSent",
                        session_id,
                        NetworkTraceFields {
                            request_id: event.request_id.as_str(),
                            resource_type,
                            error_text: None,
                            url: Some(event.request.url.as_str()),
                            mime_type: None,
                            status: None,
                            is_document: resource_type == Some("Document"),
                        },
                    );
                    let request_id = event.request_id.as_str();
                    let Some(session_id) = session_id else {
                        return;
                    };
                    if request_id.is_empty() || session_id.is_empty() {
                        return;
                    }
                    let resource_type = resource_type.unwrap_or_default().to_string();
                    let url = event.request.url.clone();
                    if event.redirect_response.is_some() {
                        network_counters.redirects.fetch_add(1, Ordering::Relaxed);
                    }
                    if !ignored_readiness_request(&url, &ignored_target_url_prefixes) {
                        lock_named(&active, "render.active").insert(
                            ResponseKey::new(session_id, request_id),
                            ActiveRequest {
                                url,
                                resource_type,
                                started: Instant::now(),
                                frame_id: event.frame_id.as_ref().map(ToString::to_string),
                                document_url: Some(event.document_url.clone()),
                                initiator: deser_json::to_string(&event.initiator).ok(),
                            },
                        );
                    }
                },
            )
        };
        let _response_handler = {
            let responses = Arc::clone(&responses);
            let main_document = Arc::clone(&main_document);
            let main_document_request = Arc::clone(&main_document_request);
            let sessions = Arc::clone(&sessions);
            let active = Arc::clone(&active);
            let trace = trace.clone();
            let root_session_id = session_id.to_string();
            conn.transport().on_event(
                move |session_id, event: &network::events::ResponseReceived| {
                    if !tracked_session(&sessions, session_id) {
                        return;
                    }
                    let resource_type = event.type_.as_ref();
                    let response = &event.response;
                    trace.record_network(
                        "Network.responseReceived",
                        session_id,
                        NetworkTraceFields {
                            request_id: event.request_id.as_str(),
                            resource_type: Some(resource_type),
                            error_text: None,
                            url: Some(response.url.as_str()),
                            mime_type: Some(response.mime_type.as_str()),
                            status: u64::try_from(response.status).ok(),
                            is_document: resource_type == "Document",
                        },
                    );
                    let request_id = event.request_id.as_str();
                    let Some(session_id) = session_id else {
                        return;
                    };
                    if request_id.is_empty() || session_id.is_empty() {
                        return;
                    }
                    let response_url = response.url.clone();
                    let mime = response.mime_type.clone();
                    let resource_type = resource_type.to_string();
                    let request = lock_named(&active, "render.active")
                        .get(&ResponseKey::new(session_id, request_id))
                        .cloned();
                    lock_named(&responses, "render.responses").insert(
                        ResponseKey::new(session_id, request_id),
                        ResponseMeta {
                            url: response_url.clone(),
                            mime_type: mime.clone(),
                            resource_type: resource_type.clone(),
                            encoded_len: None,
                            metadata: response_metadata(response),
                            frame_id: event
                                .frame_id
                                .as_ref()
                                .map(ToString::to_string)
                                .or_else(|| request.as_ref().and_then(|r| r.frame_id.clone())),
                            loader_id: Some(event.loader_id.to_string()),
                            document_url: request.as_ref().and_then(|r| r.document_url.clone()),
                            status: u64::try_from(response.status).ok(),
                            from_disk_cache: response.from_disk_cache,
                            from_service_worker: response.from_service_worker,
                            initiator: request.as_ref().and_then(|r| r.initiator.clone()),
                        },
                    );
                    if resource_type == "Document" && session_id == root_session_id {
                        let mut doc = lock_named(&main_document, "render.main_document");
                        if doc.is_none() {
                            *doc = Some((response_url, mime, response_metadata(response)));
                            *lock_named(&main_document_request, "render.main_document_request") =
                                Some(ResponseKey::new(session_id, request_id));
                        }
                    }
                },
            )
        };
        let _finished_handler = {
            let responses = Arc::clone(&responses);
            let main_document_request = Arc::clone(&main_document_request);
            let main_document_finished = Arc::clone(&main_document_finished);
            let active = Arc::clone(&active);
            let sessions = Arc::clone(&sessions);
            let body_capture = Arc::clone(&body_capture);
            let body_sem = Arc::clone(&self.get_body_sem);
            let tab_body_sem = Arc::clone(&tab_body_sem);
            let body_work_sem = Arc::clone(&body_work_sem);
            let cdp_metrics = Arc::clone(&cdp_metrics);
            let body_conn = conn.clone();
            let target_contexts = Arc::clone(&target_contexts);
            let ignored_target_url_prefixes = ignored_target_url_prefixes.clone();
            let trace = trace.clone();
            let network_counters = Arc::clone(&network_counters);
            conn.transport()
                .on_event(move |event_session_id, event: &network::events::LoadingFinished| {
                    if !tracked_session(&sessions, event_session_id) {
                        return;
                    }
                    trace.record_network(
                        "Network.loadingFinished",
                        event_session_id,
                        NetworkTraceFields {
                            request_id: event.request_id.as_str(),
                            resource_type: None,
                            error_text: None,
                            url: None,
                            mime_type: None,
                            status: None,
                            is_document: false,
                        },
                    );
                    let session_id = event_session_id.unwrap_or("");
                    let request_id = event.request_id.as_str();
                    if !request_id.is_empty() {
                    let key = ResponseKey::new(session_id, request_id);
                    if lock_named(&main_document_request, "render.main_document_request")
                        .as_ref()
                        .is_some_and(|main_request| main_request == &key)
                    {
                        main_document_finished.store(true, Ordering::Release);
                    }
                    end_request(&active, &key);
                    network_counters.completed.fetch_add(1, Ordering::Relaxed);
                    body_capture.completed.fetch_add(1, Ordering::Relaxed);
                    if let Some(meta) = lock_named(&responses, "render.responses").get_mut(&key) {
                        meta.encoded_len = whole_u64(event.encoded_data_length);
                    }
                    let meta = lock_named(&responses, "render.responses").get(&key).cloned();
                    let collect_body = {
                        let contexts = lock_named(&target_contexts, "render.target_contexts");
                        !contexts.get(&key.session_id).is_some_and(|context| {
                            ignored_auxiliary_target(context, &ignored_target_url_prefixes)
                        })
                    };
                    if let Some(ref meta) = meta && collect_body && should_collect_body(meta) {
                        let work_permit = match body_work_sem.try_acquire_owned() {
                            Ok(Some(permit)) => permit,
                            Ok(None) | Err(_) => {
                                body_capture.command_failures.fetch_add(1, Ordering::Relaxed);
                                body_capture.record_omission(
                                    &meta.url,
                                    &meta.resource_type,
                                    BodyOmissionReason::BacklogSaturated,
                                    "",
                                );
                                return;
                            }
                        };
                        let meta = meta.clone();
                        body_capture.eligible.fetch_add(1, Ordering::Relaxed);
                        body_capture.in_flight.fetch_add(1, Ordering::AcqRel);
                        let body_capture = Arc::clone(&body_capture);
                        let body_sem = Arc::clone(&body_sem);
                        let tab_body_sem = Arc::clone(&tab_body_sem);
                        let cdp_metrics = Arc::clone(&cdp_metrics);
                        let conn = body_conn.clone();
                        let target_contexts = Arc::clone(&target_contexts);
                        rt::spawn(async move {
                            let _work_permit = work_permit;
                            let result = read_response_body(
                                &conn,
                                &body_sem,
                                &tab_body_sem,
                                &cdp_metrics,
                                &key,
                                &meta,
                            ).await;
                            match result {
                                Ok(BodyReadResult::Captured(body)) => {
                                    body_capture.captured.fetch_add(1, Ordering::Relaxed);
                                    lock_async_named(&body_capture.collected, "render.collected").await.push(body);
                                }
                                Ok(BodyReadResult::CommandFailed {
                                    url,
                                    resource_type,
                                    mime_type,
                                    error,
                                }) => {
                                    body_capture
                                        .command_failures
                                        .fetch_add(1, Ordering::Relaxed);
                                    body_capture.record_omission(
                                        &url,
                                        &resource_type,
                                        BodyOmissionReason::ReadFailed,
                                        &error,
                                    );
                                    let target_context = lock_named(
                                        &target_contexts,
                                        "render.target_contexts",
                                    )
                                    .get(&key.session_id)
                                    .map(|context| {
                                        (
                                            context.target_id.clone(),
                                            context.target_type.clone(),
                                            context.url.clone(),
                                        )
                                    })
                                    .unwrap_or_else(|| {
                                        ("unknown".into(), "unknown".into(), String::new())
                                    });
                                    let target_url = if target_context.2.is_empty() {
                                        meta.document_url.as_deref().unwrap_or("")
                                    } else {
                                        &target_context.2
                                    };
                                    tracing::warn!(
                                        target: "cloner::cdp",
                                        session_id = %key.session_id,
                                        request_id = %key.request_id,
                                        target_id = %target_context.0,
                                        target_type = %target_context.1,
                                        target_url = %target_url,
                                        frame_id = meta.frame_id.as_deref().unwrap_or(""),
                                        loader_id = meta.loader_id.as_deref().unwrap_or(""),
                                        document_url = meta.document_url.as_deref().unwrap_or(""),
                                        status = meta.status.unwrap_or_default(),
                                        from_disk_cache = meta.from_disk_cache.unwrap_or(false),
                                        from_service_worker = meta.from_service_worker.unwrap_or(false),
                                        initiator = meta.initiator.as_deref().unwrap_or(""),
                                        %url,
                                        %resource_type,
                                        %mime_type,
                                        %error,
                                        "CDP response body command failed"
                                    );
                                }
                                Ok(BodyReadResult::ParseFailed {
                                    url,
                                    resource_type,
                                    mime_type,
                                }) => {
                                    body_capture.parse_failures.fetch_add(1, Ordering::Relaxed);
                                    body_capture.record_omission(
                                        &url,
                                        &resource_type,
                                        BodyOmissionReason::InvalidPayload,
                                        "",
                                    );
                                    tracing::warn!(
                                        target: "cloner::cdp",
                                        %url,
                                        %resource_type,
                                        %mime_type,
                                        "CDP response body could not be parsed"
                                    );
                                }
                                Err(error) => {
                                    body_capture
                                        .command_failures
                                        .fetch_add(1, Ordering::Relaxed);
                                    body_capture.record_omission(
                                        &meta.url,
                                        &meta.resource_type,
                                        BodyOmissionReason::ReadFailed,
                                        &error.to_string(),
                                    );
                                    tracing::warn!(
                                        target: "cloner::cdp",
                                        url = %meta.url,
                                        resource_type = %meta.resource_type,
                                        mime_type = %meta.mime_type,
                                        %error,
                                        "CDP response body read task failed"
                                    );
                                }
                            }
                            body_capture.in_flight.fetch_sub(1, Ordering::AcqRel);
                        });
                    } else if meta.is_none() {
                        // Chromium can finish an auxiliary request without a
                        // matching responseReceived event. Its body cannot be
                        // collected, but that is not a failed document render:
                        // the HTML is already captured and grab can use its
                        // HTTP fallback for any referenced resource.
                        body_capture.record_unmatched_finished();
                    }
                }
            })
        };
        let _failed_handler = {
            let active = Arc::clone(&active);
            let failures = Arc::clone(&failures);
            let sessions = Arc::clone(&sessions);
            let root_document_network_failed = Arc::clone(&root_document_network_failed);
            let load_tx = Arc::clone(&load_tx);
            let root_session_id = session_id.to_string();
            let trace = trace.clone();
            let network_counters = Arc::clone(&network_counters);
            conn.transport().on_event(
                move |event_session_id, event: &network::events::LoadingFailed| {
                    if !tracked_session(&sessions, event_session_id) {
                        return;
                    }
                    let resource_type = event.type_.as_ref();
                    trace.record_network(
                        "Network.loadingFailed",
                        event_session_id,
                        NetworkTraceFields {
                            request_id: event.request_id.as_str(),
                            resource_type: Some(resource_type),
                            error_text: Some(event.error_text.as_str()),
                            url: None,
                            mime_type: None,
                            status: None,
                            is_document: resource_type == "Document",
                        },
                    );
                    let session_id = event_session_id.unwrap_or("");
                    if session_id == root_session_id && resource_type == "Document" {
                        root_document_network_failed.store(true, Ordering::Release);
                        if let Some(tx) = lock_named(&load_tx, "render.load_event").take() {
                            let _ = tx.send(());
                        }
                    }
                    let request_id = event.request_id.as_str();
                    if !request_id.is_empty() {
                        let key = ResponseKey::new(session_id, request_id);
                        let active_request = end_request(&active, &key);
                        network_counters.failed.fetch_add(1, Ordering::Relaxed);
                        let error_text = event.error_text.as_str();
                        if let Some(request) = active_request {
                            lock_named(&failures, "render.failures").insert(
                                key,
                                NetworkFailure {
                                    url: request.url,
                                    resource_type: request.resource_type,
                                    reason: error_text.to_string(),
                                },
                            );
                        }
                        if event.canceled.unwrap_or(false)
                            || error_text.eq_ignore_ascii_case("net::ERR_ABORTED")
                            || error_text.eq_ignore_ascii_case("net::ERR_CANCELED")
                        {
                            network_counters.canceled.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                },
            )
        };

        // Keep Page.loadEventFired as diagnostic evidence, but use the
        // loader-bearing Page.lifecycleEvent { name: "load" } to release
        // capture. Recording lifecycle loaders received before Page.navigate
        // replies closes the command/event race without accepting a stale
        // initial-document load.
        let root_session_id = session_id.to_string();
        let load_trace = trace.clone();
        let _load_handler =
            conn.transport()
                .on_event(move |session_id, _: &page::events::LoadEventFired| {
                    if session_id == Some(root_session_id.as_str()) {
                        load_trace.record_load_event(session_id);
                    }
                });
        let root_session_id = session_id.to_string();
        let lifecycle_trace = trace.clone();
        let load_handler_expected_loader = Arc::clone(&expected_load_loader);
        let load_handler_early_loaders = Arc::clone(&early_root_loaders);
        let load_handler_tx = Arc::clone(&load_tx);
        let _lifecycle_handler =
            conn.transport()
                .on_event(move |session_id, event: &page::events::LifecycleEvent| {
                    if session_id != Some(root_session_id.as_str()) {
                        return;
                    }
                    if event.name != "load" {
                        return;
                    }
                    let loader_id = event.loader_id.as_str();
                    lifecycle_trace.record("Page.lifecycleEvent.load", session_id, {
                        let mut extra = json::Object::new();
                        extra.insert("loaderId".into(), str(loader_id));
                        extra
                    });
                    let matches_navigation =
                        lock_named(&load_handler_expected_loader, "render.load_loader").as_deref()
                            == Some(loader_id);
                    if matches_navigation {
                        if let Some(tx) = lock_named(&load_handler_tx, "render.load_event").take() {
                            let _ = tx.send(());
                        }
                    } else {
                        lock_named(&load_handler_early_loaders, "render.early_loaders")
                            .insert(loader_id.to_string());
                    }
                });
        let _frame_navigation_handler = {
            let sessions = Arc::clone(&sessions);
            let network_counters = Arc::clone(&network_counters);
            let trace = trace.clone();
            conn.transport()
                .on_event(move |session_id, event: &page::events::FrameNavigated| {
                    if !tracked_session(&sessions, session_id) {
                        return;
                    }
                    let frame = &event.frame;
                    network_counters.navigations.fetch_add(1, Ordering::Relaxed);
                    trace.record_frame_navigation(session_id, Some(frame.url.as_str()));
                    trace.record("Page.frameNavigated", session_id, {
                        let mut extra = json::Object::new();
                        extra.insert("frameId".into(), str(frame.id.as_str()));
                        if let Some(parent_id) = &frame.parent_id {
                            extra.insert("parentFrameId".into(), str(parent_id.as_str()));
                        }
                        extra.insert("url".into(), str(frame.url.as_str()));
                        extra
                    });
                })
        };

        if has_network_request_policy {
            enable_http_request_interception(conn.transport(), session_id)
                .await
                .map_err(chromium_protocol_error)?;
        }
        page::methods::SetLifecycleEventsEnabled::new(true)
            .send(&conn.session(session_id))
            .await?;
        record_stage(
            diagnostics,
            RenderStage::Instrumentation,
            instrumentation_started,
        );
        let navigation_started = Instant::now();
        trace.set_phase("navigation");
        lock_named(&active, "render.active").clear();
        lock_named(&responses, "render.responses").clear();
        lock_named(&main_document, "render.main_document").take();
        lock_named(&main_document_request, "render.main_document_request").take();
        main_document_finished.store(false, Ordering::Release);
        let navigation = page::methods::Navigate::new(url)
            .send(&conn.session(session_id))
            .await?;
        // The envelope succeeding does not mean the navigation did: Chromium
        // reports a failed navigation as `errorText` on an otherwise normal
        // response, alongside a `loaderId` that may itself be absent.
        if let Some(error_text) = navigation.error_text {
            conn.close();
            return Err(BrowserError::Protocol {
                backend: "chromium",
                message: format!("Page.navigate failed: {error_text}"),
                code: None,
            });
        }
        let Some(loader_id) = navigation.loader_id.as_ref().map(|id| id.as_str()) else {
            conn.close();
            return Err(BrowserError::ConnectionDead {
                backend: "chromium",
                message: "page navigation did not return a document loader".into(),
            });
        };
        let already_loaded = {
            *lock_named(&expected_load_loader, "render.load_loader") = Some(loader_id.to_string());
            lock_named(&early_root_loaders, "render.early_loaders").remove(loader_id)
        };
        if already_loaded && let Some(tx) = lock_named(&load_tx, "render.load_event").take() {
            let _ = tx.send(());
        }
        trace.record_phase("navigation_started");

        // Wait for the load event. This replaces both the old readyState
        // polling loop AND the fixed settle sleep. loadEventFired means all
        // initial resources (images, CSS, fonts) are loaded — no sleep needed.
        // Any post-load JS activity is caught by wait_for_network_idle below.
        let ready_timeout =
            Duration::from_secs((policy.render_timeout.as_secs().saturating_sub(30)).max(10));
        trace.set_phase("load_wait");
        let _ = rt::timeout(ready_timeout, load_rx).await;
        record_stage(diagnostics, RenderStage::Navigation, navigation_started);

        if conn.is_dead() {
            return Err(BrowserError::ConnectionDead {
                backend: "chromium",
                message: "CDP connection died during page load".into(),
            });
        }
        trace.record_phase("navigation_loaded");

        // CDP can deliver the root load event just before its corresponding
        // Network.responseReceived callback runs under a large tab burst.
        // Give the already-registered root-response handler a short bounded
        // chance to publish its metadata before inspecting the rendered tab.
        let document_deadline = Instant::now() + NETWORK_IDLE_MAX_WAIT;
        while lock_named(&main_document, "render.main_document").is_none()
            && Instant::now() < document_deadline
        {
            rt::sleep(Duration::from_millis(25)).await;
        }

        let captured_main_document = lock_named(&main_document, "render.main_document").clone();
        let captured_main_document_completed = main_document_finished.load(Ordering::Acquire);

        if let Some((doc_url, content_type, _metadata)) = &captured_main_document
            && !is_html(content_type)
        {
            return Err(BrowserError::NotHtml {
                url: doc_url.clone(),
                content_type: content_type.clone(),
            });
        }

        // If the server responded with a transient HTTP error, surface it so
        // the cloner retries with backoff instead of permanently failing.
        if let Some((doc_url, _content_type, metadata)) = &captured_main_document
            && (matches!(metadata.status, 404 | 408 | 410 | 425 | 429) || metadata.status >= 500)
        {
            return Err(BrowserError::HttpStatus {
                url: doc_url.clone(),
                status: metadata.status,
                response: metadata.clone(),
            });
        }

        // A root-document network failure produces Chrome's internal error
        // page. Probing it with Runtime.evaluate only waits for a command
        // response that the failed tab may never deliver; return the typed
        // transient error so render_inner can close this tab and retry once
        // on a fresh dedicated transport instead.
        let root_document_failed = root_document_network_failed.load(Ordering::Acquire)
            || lock_named(&failures, "render.failures")
                .values()
                .any(|failure| failure.resource_type == "Document" && failure.url == url);
        if document_navigation_failed(captured_main_document_completed, root_document_failed) {
            conn.close();
            return Err(BrowserError::ConnectionDead {
                backend: "chromium",
                message: "page did not reach a complete HTTP document after navigation".into(),
            });
        }

        // A completed HTTP document is required for both correct HTML capture
        // and browser-network asset provenance. Rather than issue a 60-second
        // Runtime.evaluate probe against a tab that may already be on
        // chrome-error://chromewebdata/, let render_inner retry this one
        // transient startup failure on a fresh dedicated tab transport.
        if captured_main_document.is_none() && url != "about:blank" {
            conn.close();
            return Err(BrowserError::ConnectionDead {
                backend: "chromium",
                message: "page did not reach a complete HTTP document after navigation".into(),
            });
        }

        // Force lazy-loaded content to appear instantly by tricking the page
        // into thinking the viewport covers the entire scroll height, and
        // synthetically firing all IntersectionObserver callbacks. This
        // replaces the need for --scroll on most pages.
        let hydration_started = Instant::now();
        trace.set_phase("deferred_hydration");
        eval_optional(
            conn,
            session_id,
            crate::force_lazy_load_js(),
            trace,
            "force_lazy_load",
        )
        .await;
        trace.record_phase("lazy_forced");
        record_stage(
            diagnostics,
            RenderStage::DeferredHydration,
            hydration_started,
        );

        // Wait for the DOM to settle after load when requested. A zero settle
        // duration is useful for static benchmark fixtures and skips the
        // browser-side MutationObserver entirely.
        let settle_started = Instant::now();
        trace.set_phase("initial_settle");
        wait_for_dom_settled(conn, session_id, policy.settle).await;
        trace.record_phase("initial_settle");
        record_stage(diagnostics, RenderStage::InitialSettle, settle_started);

        for hook in hooks_for_phase(&policy.hooks, HookPhase::AfterInitialSettle) {
            execute_hook(conn, session_id, &hook, diagnostics).await?;
        }

        if policy.scroll {
            let scroll_started = Instant::now();
            eval_await_across_navigation(conn, session_id, auto_scroll_js(), trace, "scroll")
                .await?;
            wait_for_dom_settled(conn, session_id, policy.settle).await;
            trace.record_phase("scroll_settled");
            record_stage(diagnostics, RenderStage::Scroll, scroll_started);
        }

        let preload_started = Instant::now();
        trace.set_phase("resource_preload");
        eval_await_across_navigation(
            conn,
            session_id,
            preload_assets_js(),
            trace,
            "resource_preload",
        )
        .await?;
        trace.record_phase("preload_complete");
        wait_for_network_idle(conn, &active).await;
        record_stage(diagnostics, RenderStage::ResourcePreload, preload_started);

        // Apply capture-only serialization fixups before the final readiness
        // pass so shadow roots, adopted styles, canvas replacements, and
        // temporary-mutation cleanup participate in the stability decision.
        let readiness_started = Instant::now();
        trace.set_phase("final_readiness");
        eval_optional(
            conn,
            session_id,
            crate::pre_capture_fixups_js(),
            trace,
            "pre_capture_fixups",
        )
        .await;

        eval_optional(
            conn,
            session_id,
            crate::final_readiness_js(),
            trace,
            "final_readiness",
        )
        .await;
        // Finalization may start fetches (for example, reconstructed video
        // sources). Reconcile the protocol-level request set after the page
        // has finished its browser-side readiness pass, not only before it.
        wait_for_network_idle(conn, &active).await;
        trace.record_phase("finalization_complete");
        record_stage(diagnostics, RenderStage::FinalReadiness, readiness_started);

        // Client hooks remain immediately before HTML capture.
        let hook_started = Instant::now();
        for hook in hooks_for_phase(&policy.hooks, HookPhase::BeforeCapture) {
            execute_hook(conn, session_id, &hook, diagnostics).await?;
        }
        record_stage(diagnostics, RenderStage::PreCaptureHooks, hook_started);

        let visual = match policy.visual_stability {
            VisualStabilityMode::StrictScreenshot => {
                capture_visual_stability(conn, session_id, policy.visual_stability_tolerance_bytes)
                    .await
            }
            VisualStabilityMode::LayoutOnly | VisualStabilityMode::Disabled => VisualSnapshot {
                stable: matches!(policy.visual_stability, VisualStabilityMode::LayoutOnly),
                ..VisualSnapshot::default()
            },
        };
        trace.record_phase("visual_stability_checked");
        for (index, image) in visual.images.iter().enumerate() {
            trace.write_artifact(&format!("screenshot-{index}.png"), image);
        }

        let fingerprint_started = Instant::now();
        diagnostics.fingerprint = capture_page_fingerprint(conn, session_id).await;
        record_stage(diagnostics, RenderStage::Fingerprint, fingerprint_started);

        // Capture HTML + page info in a single CDP round-trip instead of two
        // sequential eval_string calls.
        let serialization_started = Instant::now();
        trace.set_phase("serialization");
        let combined_json = eval_string(conn, session_id, page_serialization_js()).await?;
        trace.record_phase("html_captured");
        record_stage(
            diagnostics,
            RenderStage::Serialization,
            serialization_started,
        );
        let (html, final_url, title, canvas_data_uris, mut readiness) =
            parse_combined_page_info(&combined_json, url);
        let (active_requests, open_streams, seen_requests, request_types) =
            network_diagnostics(&active, &responses);
        readiness.cdp_active_requests = active_requests;
        readiness.cdp_open_streams = open_streams;
        readiness.cdp_seen_requests = seen_requests;
        readiness.cdp_request_types = request_types;
        readiness.network_completed_requests = network_counters.completed.load(Ordering::Relaxed);
        readiness.network_failed_requests = network_counters.failed.load(Ordering::Relaxed);
        readiness.network_canceled_requests = network_counters.canceled.load(Ordering::Relaxed);
        readiness.network_redirects = network_counters.redirects.load(Ordering::Relaxed);
        readiness.navigation_count = network_counters.navigations.load(Ordering::Relaxed);
        let (target_count, target_frame_count, worker_count, service_worker_count, extension_count) =
            target_diagnostics(&target_contexts);
        let frame_count = frame_diagnostics(&active, &responses).max(target_frame_count);
        readiness.target_count = target_count;
        readiness.frame_target_count = frame_count;
        readiness.worker_target_count = worker_count;
        readiness.service_worker_target_count = service_worker_count;
        readiness.extension_target_count = extension_count;
        readiness.detached_target_count = detached_targets.load(Ordering::Relaxed);
        readiness.active_network = active_network_inventory(&active, &target_contexts);
        readiness.visual_capture_count = visual.capture_count;
        readiness.visual_stable = visual.stable;
        readiness.visual_width = visual.width;
        readiness.visual_height = visual.height;
        readiness.visual_hashes = visual.hashes;
        readiness.visual_layout_stable = visual.layout_stable;
        readiness.visual_layout_width = visual.layout_width;
        readiness.visual_layout_height = visual.layout_height;
        trace.record_readiness(&readiness);
        let drain_started = Instant::now();
        trace.set_phase("network_drain");
        let collected = if policy.collect_assets {
            self.drain_bodies(conn, &active, &body_capture).await?
        } else {
            Vec::new()
        };
        record_stage(diagnostics, RenderStage::NetworkDrain, drain_started);
        let pending_setup =
            std::mem::take(&mut *lock_named(&child_setup_tasks, "render.child_setup_tasks"));
        for task in pending_setup {
            let _ = task.await;
        }
        if let Some(error) = lock_named(&child_setup_error, "render.child_setup_error").take() {
            return Err(error);
        }
        let (observations, observations_truncated, total_observation_count) =
            network_observations(&responses, &failures, &collected, &blocked_requests);
        let (body_omissions, body_omissions_truncated, total_body_omission_count) =
            body_capture.omissions();
        diagnostics.body_omissions = body_omissions;
        diagnostics.body_omissions_truncated = body_omissions_truncated;
        diagnostics.total_body_omission_count = total_body_omission_count;
        diagnostics.network_observations = observations;
        diagnostics.network_observations_truncated = observations_truncated;
        diagnostics.total_network_observation_count = total_observation_count;

        Ok(RenderResult {
            browser_generation,
            html,
            final_url,
            title,
            collected_responses: collected,
            document_metadata: lock_named(&main_document, "render.main_document")
                .as_ref()
                .map(|(_, _, metadata)| metadata.clone())
                .unwrap_or_default(),
            canvas_data_uris,
            readiness,
            diagnostics: RenderDiagnostics::default(),
        })
    }

    async fn drain_bodies(
        &self,
        conn: &CdpConnection,
        active: &Mutex<FxHashMap<ResponseKey, ActiveRequest>>,
        body_capture: &Arc<BodyCapture>,
    ) -> Result<Vec<CollectedResponse>, BrowserError> {
        // Large, concurrent browser-captured assets can legitimately queue
        // behind the shared body limiter. Ten seconds made a render publish
        // before its own already-started body reads had a chance to acquire a
        // permit, silently losing otherwise valid capture results.
        let deadline = rt::Instant::now() + BODY_DRAIN_MAX_WAIT;
        let mut idle_since = None;
        loop {
            if conn.is_dead() {
                return Err(BrowserError::ConnectionDead {
                    backend: "chromium",
                    message: "CDP connection ended before response-body capture drained".into(),
                });
            }

            let has_active = !lock_named(active, "render.active").is_empty();
            let has_body_reads = body_capture.in_flight.load(Ordering::Acquire) != 0;
            if !has_active && !has_body_reads {
                // `Network.loadingFinished` spawns its body task from the
                // CDP reader. Leave one quiet interval after the observed
                // state is empty so a trailing event cannot arrive between
                // this check and returning the collected responses.
                match idle_since {
                    Some(since) if rt::Instant::now().duration_since(since) >= NETWORK_IDLE => {
                        break;
                    }
                    Some(_) => {}
                    None => idle_since = Some(rt::Instant::now()),
                }
            } else {
                idle_since = None;
            }

            if rt::Instant::now() >= deadline {
                return Err(BrowserError::Timeout {
                    backend: "chromium",
                    timeout: BODY_DRAIN_MAX_WAIT,
                });
            }
            rt::sleep(Duration::from_millis(50)).await;
        }
        tracing::debug!(
            target: "cloner::cdp",
            completed = body_capture.completed.load(Ordering::Relaxed),
            eligible = body_capture.eligible.load(Ordering::Relaxed),
            attempted = body_capture.eligible.load(Ordering::Relaxed),
            captured = body_capture.captured.load(Ordering::Relaxed),
            command_failures = body_capture.command_failures.load(Ordering::Relaxed),
            parse_failures = body_capture.parse_failures.load(Ordering::Relaxed),
            "CDP response body drain summary"
        );
        Ok(std::mem::take(
            &mut *lock_async_named(&body_capture.collected, "render.collected").await,
        ))
    }

    /// Clone the currently usable connection together with its generation
    /// while the pool state lock is held. The full provenance is retained once
    /// in `provenance_by_generation`, so a render carries only this scalar ID.
    async fn connection_with_provenance(&self) -> Result<(CdpConnection, u64), BrowserError> {
        let conn = self.connection().await?;
        let state = lock_async_named(&self.state, "pool.state").await;
        let matches_active = state
            .conn
            .as_ref()
            .is_some_and(|active| active.same_connection(&conn));
        match (matches_active, state.provenance.as_ref()) {
            (true, Some(_)) => Ok((conn, state.generation)),
            _ => Err(BrowserError::ConnectionDead {
                backend: "chromium",
                message: "browser replaced while acquiring render provenance".into(),
            }),
        }
    }

    async fn connection(&self) -> Result<CdpConnection, BrowserError> {
        // Fast path: if the pool is tearing down, don't contend on the state
        // lock — and don't reconnect/relaunch a browser we're shutting down.
        // Without this, a page worker calling connection() after ^C tore the
        // browser down would hit the reconnect-failure path and "restart
        // Chromium", racing the shutdown.
        if self.terminated.load(Ordering::SeqCst) || self.emergency.stopping.load(Ordering::SeqCst)
        {
            return Err(BrowserError::PoolClosed);
        }
        let mut state = lock_async_named(&self.state, "pool.state").await;
        // terminate() sets this flag *before* acquiring the lock, so by the
        // time we hold it the teardown has either run or is waiting on us.
        // Re-check so we never hand out — or relaunch — a browser mid-shutdown.
        if self.terminated.load(Ordering::SeqCst) || self.emergency.stopping.load(Ordering::SeqCst)
        {
            return Err(BrowserError::PoolClosed);
        }
        if state.conn.is_none() || state.conn.as_ref().is_some_and(CdpConnection::is_dead) {
            match self.try_reconnect(&mut state).await {
                Ok(false) => {
                    tracing::info!("CDP WebSocket reconnected to existing Chromium");
                }
                Ok(true) => {
                    let generation = state.generation.saturating_add(1).max(1);
                    populate_browser_provenance(&mut state, &self.opts, generation)
                        .await
                        .map_err(|message| BrowserError::Backend {
                            backend: "chromium",
                            message: format!(
                                "refresh browser provenance after replacement: {message}"
                            ),
                        })?;
                    self.remember_browser_provenance(&state);
                    tracing::info!(
                        generation,
                        "CDP endpoint changed; recorded replacement Chromium generation"
                    );
                }
                Err(e) => {
                    // terminate() may have fired while we held the lock (e.g.
                    // ^C during try_reconnect). Don't relaunch a browser we're
                    // tearing down — that's how a Ctrl-C ended up "restarting
                    // Chromium" instead of just shutting down.
                    if self.terminated.load(Ordering::SeqCst)
                        || self.emergency.stopping.load(Ordering::SeqCst)
                    {
                        return Err(BrowserError::PoolClosed);
                    }
                    if let Some(control_url) = &self.opts.control_url {
                        return Err(BrowserError::BrowserCrashed {
                            backend: "chromium",
                            message: format!(
                                "attached browser at {control_url} is unreachable after reconnect failed: {e}"
                            ),
                        });
                    }
                    if !state.owns_browser {
                        tracing::warn!("shared Chromium is gone ({e}), looking for replacement");
                    } else {
                        tracing::warn!("CDP reconnection failed ({e}), restarting Chromium");
                    }
                    // Before launching, check if another process already
                    // started a browser. This avoids the cascade where
                    // every process kills the previous one's launch.
                    let generation = state.generation.saturating_add(1).max(1);
                    let mut replacement = if let Some(s) = try_connect_existing(
                        &self.opts.profile_dir,
                        &self.opts.extensions,
                        &self.cdp_metrics,
                    )
                    .await
                    {
                        s
                    } else {
                        launch_managed_browser(&self.opts, &self.cdp_metrics)
                            .await
                            .map_err(|message| BrowserError::BrowserCrashed {
                                backend: "chromium",
                                message,
                            })?
                    };
                    populate_browser_provenance(&mut replacement, &self.opts, generation)
                        .await
                        .map_err(|message| BrowserError::Backend {
                            backend: "chromium",
                            message: format!("record replacement browser provenance: {message}"),
                        })?;
                    self.remember_browser_provenance(&replacement);
                    *state = replacement;
                }
            }
            if let Some(conn) = &state.conn {
                deny_downloads(conn).await;
            }
            self.emergency.pid.store(
                state
                    .child
                    .as_ref()
                    .map(process::BrowserChild::id)
                    .unwrap_or_default(),
                Ordering::Release,
            );
            self.emergency
                .owns_browser
                .store(state.owns_browser, Ordering::Release);
            lock_async_named(&self.active_tabs, "pool.active_tabs")
                .await
                .clear();
        }
        Ok(state.conn.as_ref().expect("connection initialized").clone())
    }

    /// Attempt to reconnect the WebSocket to the still-running browser
    /// without relaunching the process. Existing page targets are left
    /// alone because a shared browser may contain another grab process's tabs.
    async fn try_reconnect(&self, state: &mut BrowserState) -> Result<bool, String> {
        // If the child process has exited, reconnection won't work.
        if let Some(child) = &mut state.child
            && let Ok(Some(_status)) = child.try_wait()
        {
            return Err("browser process has exited".into());
        }

        let control_url = state.control_url.clone();
        let reconnect_timeout = Duration::from_secs(5);
        let ws_url = rt::timeout(reconnect_timeout, resolve_browser_ws_url(&control_url))
            .await
            .map_err(|_| format!("reconnect timed out after {reconnect_timeout:?}"))??;

        let conn = CdpConnection::connect_with_metrics(
            &ws_url,
            Arc::clone(&self.cdp_metrics),
            ConnectionRole::BrowserControl,
        )
        .await?;
        let browser_replaced = ws_url != state.browser_ws_url;
        state.conn = Some(conn);
        state.browser_ws_url = ws_url;
        Ok(browser_replaced)
    }

    async fn deny_downloads(&self) {
        let state = lock_async_named(&self.state, "pool.state").await;
        if let Some(conn) = &state.conn {
            deny_downloads(conn).await;
        }
    }

    /// Start teardown without blocking the caller. The worker owns the state
    /// until child reaping and profile cleanup complete, including after Drop.
    pub fn close(&mut self) {
        self.start_termination();
    }

    fn start_termination(&self) -> PoolTermination {
        let mut termination = self.termination.lock().unwrap();
        if let Some(worker) = &*termination {
            return worker.clone();
        }
        // Publish shutdown before the worker waits for locks, preventing
        // concurrent renders from admitting work or launching a replacement.
        self.terminated.store(true, Ordering::SeqCst);
        let state = self.state.clone();
        let active_tabs = self.active_tabs.clone();
        let worker = rt::spawn(async move {
            let active_tabs = {
                let mut tabs = active_tabs.lock().await;
                std::mem::take(&mut *tabs)
            };
            let (conn, child, owns_browser) = {
                let mut state = state.lock().await;
                (state.conn.take(), state.child.take(), state.owns_browser)
            };
            // External browsers retain graceful per-target closure. Managed
            // targets end with their process, avoiding a saturated transport.
            if !owns_browser && let Some(conn) = &conn {
                for tab in active_tabs {
                    let _ = close_target(conn, &tab.target_id).await;
                }
            }
            drop(conn);
            if let Some(child) = child {
                child.terminate().await;
            }
        });
        let worker = Arc::new(crate::rt::sync::AsyncMutex::new(Some(worker)));
        *termination = Some(worker.clone());
        worker
    }

    /// Stop admission and await the shared teardown worker. Cancelling a
    /// waiter leaves cleanup running; subsequent calls await the same worker.
    pub async fn terminate(&self) {
        let worker = self.start_termination();
        let mut pending = worker.lock().await;
        if let Some(task) = pending.as_mut()
            && let Err(error) = task.await
        {
            tracing::error!(%error, "browser teardown worker failed");
        }
        *pending = None;
        let bctl = self.bctl.lock().unwrap().take();
        if let Some(bctl) = bctl {
            let _ = rt::spawn_blocking(move || drop(bctl)).await;
        }
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        // Starting teardown again reuses the existing worker. Dropping its
        // handle detaches it, so cancellation never interrupts cleanup.
        self.close();
    }
}

#[derive(Clone, Hash, PartialEq, Eq)]
struct ResponseKey {
    session_id: String,
    request_id: String,
}

impl ResponseKey {
    fn new(session_id: &str, request_id: &str) -> Self {
        ResponseKey {
            session_id: session_id.to_string(),
            request_id: request_id.to_string(),
        }
    }
}

#[derive(Clone)]
struct ResponseMeta {
    url: String,
    mime_type: String,
    resource_type: String,
    encoded_len: Option<u64>,
    metadata: ResponseMetadata,
    frame_id: Option<String>,
    loader_id: Option<String>,
    document_url: Option<String>,
    status: Option<u64>,
    from_disk_cache: Option<bool>,
    from_service_worker: Option<bool>,
    initiator: Option<String>,
}

struct NetworkFailure {
    url: String,
    resource_type: String,
    reason: String,
}

enum BodyReadResult {
    Captured(CollectedResponse),
    CommandFailed {
        url: String,
        resource_type: String,
        mime_type: String,
        error: String,
    },
    ParseFailed {
        url: String,
        resource_type: String,
        mime_type: String,
    },
}

/// Tracks best-effort resource-body extraction for one render. A missing or
/// unreadable auxiliary body must not discard an otherwise valid HTML page:
/// callers can recover referenced resources through their own HTTP fallback.
struct BodyCapture {
    collected: crate::rt::sync::AsyncMutex<Vec<CollectedResponse>>,
    in_flight: AtomicUsize,
    completed: AtomicUsize,
    eligible: AtomicUsize,
    captured: AtomicUsize,
    command_failures: AtomicUsize,
    parse_failures: AtomicUsize,
    unmatched_finished: AtomicUsize,
    omissions: Mutex<Vec<BodyOmission>>,
    omission_total: AtomicUsize,
}

impl Default for BodyCapture {
    fn default() -> Self {
        Self {
            collected: crate::rt::sync::AsyncMutex::new(Vec::new()),
            in_flight: AtomicUsize::new(0),
            completed: AtomicUsize::new(0),
            eligible: AtomicUsize::new(0),
            captured: AtomicUsize::new(0),
            command_failures: AtomicUsize::new(0),
            parse_failures: AtomicUsize::new(0),
            unmatched_finished: AtomicUsize::new(0),
            omissions: Mutex::new(Vec::new()),
            omission_total: AtomicUsize::new(0),
        }
    }
}

impl BodyCapture {
    fn record_omission(
        &self,
        url: &str,
        resource_type: &str,
        reason: BodyOmissionReason,
        detail: &str,
    ) {
        let index = self.omission_total.fetch_add(1, Ordering::Relaxed);
        if index >= MAX_BODY_OMISSIONS {
            return;
        }
        let (detail, _) = bounded_diagnostic_text(detail, MAX_BODY_OMISSION_DETAIL_BYTES);
        lock_named(&self.omissions, "render.body_omissions").push(BodyOmission {
            url: url.to_owned(),
            resource_type: resource_type.to_owned(),
            reason,
            detail,
        });
    }

    /// The bounded omission list, whether it was cut short, and the total.
    fn omissions(&self) -> (Vec<BodyOmission>, bool, u64) {
        let total = self.omission_total.load(Ordering::Relaxed);
        let list = std::mem::take(&mut *lock_named(&self.omissions, "render.body_omissions"));
        (list, total > MAX_BODY_OMISSIONS, total as u64)
    }

    fn record_unmatched_finished(&self) {
        self.unmatched_finished.fetch_add(1, Ordering::Relaxed);
    }

    #[cfg(test)]
    fn unmatched_finished(&self) -> usize {
        self.unmatched_finished.load(Ordering::Relaxed)
    }
}

struct BodyReadMetricsGuard<'a> {
    registry: &'a CdpMetricsRegistry,
    transport: &'a CdpTransportMetrics,
}

impl Drop for BodyReadMetricsGuard<'_> {
    fn drop(&mut self) {
        self.transport.body_in_flight_finished();
        self.registry.body_finished();
    }
}

async fn read_response_body(
    conn: &CdpConnection,
    body_sem: &Arc<Semaphore>,
    tab_body_sem: &Arc<Semaphore>,
    metrics: &Arc<CdpMetricsRegistry>,
    request_id: &ResponseKey,
    meta: &ResponseMeta,
) -> Result<BodyReadResult, BrowserError> {
    // A tab's queued reads must not occupy capacity shared with other tabs.
    let _tab_permit = Arc::clone(tab_body_sem)
        .acquire_owned()
        .await
        .map_err(|_| BrowserError::PoolClosed)?;
    let _permit = Arc::clone(body_sem)
        .acquire_owned()
        .await
        .map_err(|_| BrowserError::PoolClosed)?;
    metrics.body_started();
    conn.metrics().body_in_flight_started();
    let _metrics_guard = BodyReadMetricsGuard {
        registry: metrics,
        transport: conn.metrics(),
    };
    match network::methods::GetResponseBody::new(network::types::RequestId::new(
        request_id.request_id.clone(),
    ))
    .send(&conn.session(&request_id.session_id))
    .await
    {
        Ok(result) => match parse_response_body(&result) {
            Some(body) => Ok(BodyReadResult::Captured(CollectedResponse {
                url: meta.url.clone(),
                body,
                content_type: meta.mime_type.clone(),
                source: "cdp",
                metadata: meta.metadata.clone(),
            })),
            None => Ok(BodyReadResult::ParseFailed {
                url: meta.url.clone(),
                resource_type: meta.resource_type.clone(),
                mime_type: meta.mime_type.clone(),
            }),
        },
        Err(error) => Ok(BodyReadResult::CommandFailed {
            url: meta.url.clone(),
            resource_type: meta.resource_type.clone(),
            mime_type: meta.mime_type.clone(),
            error: error.to_string(),
        }),
    }
}

#[derive(Clone)]
struct ActiveRequest {
    url: String,
    resource_type: String,
    started: Instant,
    frame_id: Option<String>,
    document_url: Option<String>,
    initiator: Option<String>,
}

#[derive(Default)]
struct NetworkCounters {
    completed: AtomicU64,
    failed: AtomicU64,
    canceled: AtomicU64,
    redirects: AtomicU64,
    navigations: AtomicU64,
}

struct TargetContext {
    target_id: String,
    target_type: String,
    url: String,
}

fn tracked_session(sessions: &Mutex<FxHashSet<String>>, session_id: Option<&str>) -> bool {
    session_id
        .is_some_and(|session_id| lock_named(sessions, "render.sessions").contains(session_id))
}

fn ignored_auxiliary_target(context: &TargetContext, prefixes: &[String]) -> bool {
    if context.target_type != "iframe" {
        return false;
    }
    ignored_readiness_request(&context.url, prefixes)
}

/// Prefixes may be full URLs or path prefixes. Consumers normally use a path
/// rule for a known long-lived endpoint; accepting a full URL keeps an exact
/// exception available without exposing raw protocol interception.
fn matches_http_or_path_prefix(url: &str, prefixes: &[String]) -> bool {
    let parsed = Url::parse(url).ok();
    prefixes.iter().any(|prefix| {
        url.starts_with(prefix)
            || parsed
                .as_ref()
                .is_some_and(|parsed| parsed.path().starts_with(prefix))
    })
}

fn blocked_http_request(url: &str, prefixes: &[String]) -> bool {
    matches_http_or_path_prefix(url, prefixes)
}

fn ignored_readiness_request(url: &str, prefixes: &[String]) -> bool {
    matches_http_or_path_prefix(url, prefixes)
}

/// Ends a request in every session. Chromium announces the document of a
/// cross-origin frame and the script of a worker in the parent's session, and
/// ends them with the same id in the session of the new target.
fn end_request(
    active: &Mutex<FxHashMap<ResponseKey, ActiveRequest>>,
    key: &ResponseKey,
) -> Option<ActiveRequest> {
    let mut active = lock_named(active, "render.active");
    let ended = active.remove(key);
    active.retain(|other, _| other.request_id != key.request_id);
    ended
}

async fn wait_for_network_idle(
    conn: &CdpConnection,
    active: &Mutex<FxHashMap<ResponseKey, ActiveRequest>>,
) {
    let deadline = Instant::now() + NETWORK_IDLE_MAX_WAIT;
    let mut idle_since = None;
    loop {
        if conn.is_dead() {
            return;
        }
        let now = Instant::now();
        let active_count = {
            let mut active = lock_named(active, "render.active");
            active.retain(|_, request| {
                let fresh = now.duration_since(request.started) <= NETWORK_REQUEST_MAX_AGE;
                if !fresh {
                    tracing::debug!(
                        url = %request.url,
                        resource_type = %request.resource_type,
                        "dropping stale Chromium network-idle request"
                    );
                }
                fresh
            });
            active
                .values()
                .filter(|request| {
                    !matches!(request.resource_type.as_str(), "WebSocket" | "EventSource")
                })
                .count()
        };

        if active_count == 0 {
            match idle_since {
                Some(since) if now.duration_since(since) >= NETWORK_IDLE => break,
                Some(_) => {}
                None => idle_since = Some(now),
            }
        } else {
            idle_since = None;
        }

        if now >= deadline {
            break;
        }
        rt::sleep(Duration::from_millis(100)).await;
    }
}

fn network_diagnostics(
    active: &Mutex<FxHashMap<ResponseKey, ActiveRequest>>,
    responses: &Mutex<FxHashMap<ResponseKey, ResponseMeta>>,
) -> (u64, u64, u64, Vec<String>) {
    let active = lock_named(active, "render.active");
    let responses = lock_named(responses, "render.responses");
    let mut types = FxHashSet::default();
    let mut open_streams = 0;
    for request in active.values() {
        types.insert(request.resource_type.clone());
        if matches!(request.resource_type.as_str(), "WebSocket" | "EventSource") {
            open_streams += 1;
        }
    }
    for response in responses.values() {
        types.insert(response.resource_type.clone());
    }
    let mut types: Vec<_> = types.into_iter().collect();
    types.sort();
    (
        active.len() as u64,
        open_streams,
        (responses.len() + active.len()) as u64,
        types,
    )
}

fn network_observations(
    responses: &Mutex<FxHashMap<ResponseKey, ResponseMeta>>,
    failures: &Mutex<FxHashMap<ResponseKey, NetworkFailure>>,
    collected: &[CollectedResponse],
    blocked_requests: &BlockedNetworkRequests,
) -> (Vec<NetworkObservation>, bool, u64) {
    let collected_urls: FxHashSet<&str> = collected
        .iter()
        .map(|response| response.url.as_str())
        .collect();
    let mut observations = Vec::new();
    for response in lock_named(responses, "render.responses").values() {
        observations.push(NetworkObservation {
            url: response.url.clone(),
            resource_type: response.resource_type.clone(),
            status: response
                .status
                .and_then(|status| u16::try_from(status).ok()),
            failed: false,
            failure_reason: String::new(),
            from_cache: response.from_disk_cache.unwrap_or(false)
                || response.from_service_worker.unwrap_or(false),
            body_collected: collected_urls.contains(response.url.as_str()),
        });
    }
    for failure in lock_named(failures, "render.failures").values() {
        observations.push(NetworkObservation {
            url: failure.url.clone(),
            resource_type: failure.resource_type.clone(),
            status: None,
            failed: true,
            failure_reason: failure.reason.clone(),
            from_cache: false,
            body_collected: false,
        });
    }
    let blocked = lock_named(
        &blocked_requests.observations,
        "render.blocked_network_requests",
    );
    observations.extend(blocked.iter().cloned());
    let omitted_blocked = blocked_requests
        .total
        .load(Ordering::Relaxed)
        .saturating_sub(blocked.len());
    drop(blocked);
    observations.sort_unstable_by(|left, right| {
        (
            &left.url,
            &left.resource_type,
            left.status,
            left.failed,
            &left.failure_reason,
            left.from_cache,
            left.body_collected,
        )
            .cmp(&(
                &right.url,
                &right.resource_type,
                right.status,
                right.failed,
                &right.failure_reason,
                right.from_cache,
                right.body_collected,
            ))
    });
    observations.dedup();
    let total = observations.len() as u64 + omitted_blocked as u64;
    let truncated = observations.len() > MAX_NETWORK_OBSERVATIONS
        || blocked_requests.truncated.load(Ordering::Relaxed);
    observations.truncate(MAX_NETWORK_OBSERVATIONS);
    (observations, truncated, total)
}

fn target_diagnostics(
    contexts: &Mutex<FxHashMap<String, TargetContext>>,
) -> (u64, u64, u64, u64, u64) {
    let contexts = lock_named(contexts, "render.target_contexts");
    let mut frames = 0;
    let mut workers = 0;
    let mut service_workers = 0;
    let mut extensions = 0;
    for context in contexts.values() {
        match context.target_type.as_str() {
            "iframe" => frames += 1,
            "worker" | "shared_worker" => workers += 1,
            "service_worker" => service_workers += 1,
            "extension" => extensions += 1,
            _ => {}
        }
    }
    (
        contexts.len() as u64,
        frames,
        workers,
        service_workers,
        extensions,
    )
}

fn frame_diagnostics(
    active: &Mutex<FxHashMap<ResponseKey, ActiveRequest>>,
    responses: &Mutex<FxHashMap<ResponseKey, ResponseMeta>>,
) -> u64 {
    let active = lock_named(active, "render.active");
    let responses = lock_named(responses, "render.responses");
    let mut frames = FxHashSet::default();
    for request in active.values() {
        if let Some(frame_id) = &request.frame_id {
            frames.insert(frame_id.clone());
        }
    }
    for response in responses.values() {
        if let Some(frame_id) = &response.frame_id {
            frames.insert(frame_id.clone());
        }
    }
    frames.len().saturating_sub(1) as u64
}

fn active_network_inventory(
    active: &Mutex<FxHashMap<ResponseKey, ActiveRequest>>,
    contexts: &Mutex<FxHashMap<String, TargetContext>>,
) -> Vec<ActiveNetworkSnapshot> {
    let active = lock_named(active, "render.active");
    let contexts = lock_named(contexts, "render.target_contexts");
    active
        .iter()
        .map(|(key, request)| {
            let context = contexts.get(&key.session_id);
            ActiveNetworkSnapshot {
                session_id: key.session_id.clone(),
                target_type: context
                    .map(|context| context.target_type.clone())
                    .unwrap_or_else(|| "unknown".into()),
                frame_id: request.frame_id.clone().unwrap_or_default(),
                resource_type: request.resource_type.clone(),
                url: request.url.clone(),
            }
        })
        .collect()
}

#[derive(Debug, Default)]
struct VisualSnapshot {
    capture_count: u64,
    stable: bool,
    width: u64,
    height: u64,
    hashes: Vec<String>,
    layout_stable: bool,
    layout_width: u64,
    layout_height: u64,
    images: Vec<Vec<u8>>,
}

async fn capture_visual_stability(
    conn: &CdpConnection,
    session_id: &str,
    tolerance_bytes: u64,
) -> VisualSnapshot {
    let first = capture_screenshot(conn, session_id).await;
    let first_layout = capture_layout_metrics(conn, session_id).await;
    rt::sleep(Duration::from_millis(50)).await;
    let second = capture_screenshot(conn, session_id).await;
    let second_layout = capture_layout_metrics(conn, session_id).await;
    let mut snapshot = VisualSnapshot {
        capture_count: (first.is_some() as u64) + (second.is_some() as u64),
        ..VisualSnapshot::default()
    };
    for bytes in [&first, &second].into_iter().flatten() {
        let (width, height) = png_dimensions(bytes).unwrap_or_default();
        snapshot.width = snapshot.width.max(width);
        snapshot.height = snapshot.height.max(height);
        snapshot.hashes.push(fnv1a_hash(bytes));
        snapshot.images.push(bytes.clone());
    }
    let byte_difference = first
        .as_deref()
        .zip(second.as_deref())
        .map(|(a, b)| {
            a.iter()
                .zip(b)
                .filter(|(left, right)| left != right)
                .count() as u64
                + a.len().abs_diff(b.len()) as u64
        })
        .unwrap_or(u64::MAX);
    snapshot.stable = snapshot.capture_count == 2
        && snapshot.hashes.len() == 2
        && byte_difference <= tolerance_bytes
        && snapshot.width > 0
        && snapshot.height > 0;
    snapshot.layout_stable = first_layout.is_some() && first_layout == second_layout;
    if let Some((width, height)) = first_layout {
        snapshot.layout_width = width;
        snapshot.layout_height = height;
    }
    snapshot.stable &= snapshot.layout_stable;
    snapshot
}

async fn capture_screenshot(conn: &CdpConnection, session_id: &str) -> Option<Vec<u8>> {
    let result = page::methods::CaptureScreenshot::new()
        .with_format(page::types::CaptureScreenshotFormat::Png)
        .with_capture_beyond_viewport(true)
        .with_from_surface(true)
        .send(&conn.session(session_id))
        .await
        .ok()?;
    base64::engine::general_purpose::STANDARD
        .decode(result.data)
        .ok()
}

async fn capture_layout_metrics(conn: &CdpConnection, session_id: &str) -> Option<(u64, u64)> {
    let result = page::methods::GetLayoutMetrics::new()
        .send(&conn.session(session_id))
        .await
        .ok()?;
    // `content_size` (device pixels) is what this diagnostic has always read;
    // `css_content_size` is a different unit, not a drop-in replacement.
    #[allow(deprecated)]
    let content = result.content_size;
    Some((
        whole_u64(content.width).unwrap_or(0),
        whole_u64(content.height).unwrap_or(0),
    ))
}

fn png_dimensions(bytes: &[u8]) -> Option<(u64, u64)> {
    (bytes.len() >= 24
        && bytes.get(..8) == Some(b"\x89PNG\r\n\x1a\n")
        && bytes.get(12..16) == Some(b"IHDR"))
    .then(|| {
        (
            u32::from_be_bytes(bytes[16..20].try_into().unwrap()) as u64,
            u32::from_be_bytes(bytes[20..24].try_into().unwrap()) as u64,
        )
    })
}

fn fnv1a_hash(bytes: &[u8]) -> String {
    let mut hash = 0xcbf29ce484222325u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

fn should_collect_body(meta: &ResponseMeta) -> bool {
    if meta
        .encoded_len
        .is_some_and(|encoded_len| encoded_len > MAX_CDP_BODY_BYTES)
    {
        return false;
    }

    match meta.resource_type.as_str() {
        "Document" | "Script" | "XHR" | "WebSocket" | "EventSource" | "Ping" => {
            return false;
        }
        // "Fetch" is deliberately not excluded — preload_assets_js() uses
        // fetch() to warm srcset/images, and those come through as Fetch type.
        _ => {}
    }

    let mime = meta
        .mime_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if mime.is_empty() {
        return true;
    }
    mime.starts_with("image/")
        || mime.starts_with("font/")
        || mime.starts_with("audio/")
        || mime.starts_with("video/")
        || mime == "text/css"
        || mime == "application/font-woff"
        || mime == "application/font-woff2"
        || mime == "application/octet-stream"
}

async fn deny_downloads(conn: &CdpConnection) {
    let _ = browser::methods::SetDownloadBehavior::new(
        browser::types::SetDownloadBehaviorBehavior::Deny,
    )
    .send(conn.transport())
    .await;
}

fn is_transient_document_navigation_failure(error: &BrowserError) -> bool {
    matches!(
        error,
        BrowserError::ConnectionDead { message, .. }
            if message == "page did not reach a complete HTTP document after navigation"
    )
}

/// A `Target.detachedFromTarget` for the render's own page session — an OOPIF
/// frame swap, a prerender activation, or a target destroy — retires only
/// this tab's session, not the connection or the browser. The same URL is
/// worth one fresh tab, exactly like a superseded document navigation.
fn is_page_target_detach_failure(error: &BrowserError) -> bool {
    matches!(
        error,
        BrowserError::Protocol { message, .. } if message.contains("was detached")
    )
}

/// A `Network.loadingFailed` event is not sufficient to invalidate a render:
/// modern pages can abort auxiliary or superseded document requests after the
/// top-level document has already finished. A response header alone is not a
/// capture: the root can still fail before `Network.loadingFinished`.
fn document_navigation_failed(main_document_finished: bool, network_document_failed: bool) -> bool {
    !main_document_finished && network_document_failed
}

#[derive(Clone)]
struct DebugTrace {
    dir: Option<PathBuf>,
    url: String,
    started: Instant,
    events: Arc<Mutex<json::Array>>,
    state: Arc<Mutex<DebugTraceState>>,
    tab_conn: Arc<Mutex<Option<CdpConnection>>>,
}

#[derive(Default)]
struct DebugTraceState {
    phase: String,
    target_id: String,
    session_id: String,
    last_frame_url: String,
    load_events: u64,
    root_document_seen: bool,
    timed_out: bool,
}

impl DebugTrace {
    fn new(url: &str, dir: Option<PathBuf>) -> Self {
        DebugTrace {
            dir,
            url: url.to_string(),
            started: Instant::now(),
            events: Arc::new(Mutex::new(json::Array::new())),
            state: Arc::new(Mutex::new(DebugTraceState::default())),
            tab_conn: Arc::new(Mutex::new(None)),
        }
    }

    fn set_phase(&self, phase: &str) {
        lock_named(&self.state, "trace.state").phase = phase.to_string();
        self.record(phase, None, json::Object::new());
    }

    fn record_timeout(&self) {
        lock_named(&self.state, "trace.state").timed_out = true;
        self.record("render_timeout", None, json::Object::new());
    }

    fn record_render_retry(&self, attempt: usize, error: &BrowserError) {
        let mut extra = json::Object::new();
        extra.insert("attempt".into(), num(attempt as u64));
        extra.insert("error".into(), str(&error.to_string()));
        self.record("transient_document_retry", None, extra);
    }

    fn bind_tab(&self, tab: &TabHandle) {
        let mut state = lock_named(&self.state, "trace.state");
        state.target_id = tab.target_id.clone();
        state.session_id = tab.session_id.clone();
        drop(state);
        *lock_named(&self.tab_conn, "trace.tab_conn") = Some(tab.conn.clone());
    }

    fn record_load_event(&self, session_id: Option<&str>) {
        lock_named(&self.state, "trace.state").load_events += 1;
        self.record("Page.loadEventFired", session_id, json::Object::new());
    }

    fn record_frame_navigation(&self, session_id: Option<&str>, url: Option<&str>) {
        if let Some(url) = url {
            lock_named(&self.state, "trace.state").last_frame_url = url.to_string();
        }
        let mut extra = json::Object::new();
        if let Some(url) = url {
            extra.insert("url".into(), str(url));
        }
        self.record("Page.frameNavigated", session_id, extra);
    }

    /// Record one `Network.*` event in the trace bundle.
    ///
    /// The four recorded events carry different payload types, so the handler
    /// that knows the concrete event fills in [`NetworkTraceFields`]; the trace
    /// format itself stays in one place.
    fn record_network(
        &self,
        method: &str,
        session_id: Option<&str>,
        fields: NetworkTraceFields<'_>,
    ) {
        if self.dir.is_none() {
            return;
        }

        let mut extra = json::Object::new();
        extra.insert("requestId".into(), str(fields.request_id));
        if let Some(resource_type) = fields.resource_type {
            extra.insert("resourceType".into(), str(resource_type));
        }
        if let Some(error_text) = fields.error_text {
            extra.insert("errorText".into(), str(error_text));
        }
        if let Some(url) = fields.url {
            extra.insert("url".into(), str(url));
        }
        if let Some(mime) = fields.mime_type {
            extra.insert("mimeType".into(), str(mime));
        }
        if let Some(status) = fields.status {
            extra.insert("status".into(), num(status));
        }

        if fields.is_document {
            lock_named(&self.state, "trace.state").root_document_seen = true;
        }

        self.record(method, session_id, extra);
    }

    fn record_phase(&self, phase: &str) {
        self.set_phase(phase);
    }

    fn record_readiness(&self, readiness: &ReadinessSnapshot) {
        let mut extra = json::Object::new();
        extra.insert("termination".into(), str(&readiness.termination));
        extra.insert(
            "terminationReason".into(),
            str(readiness.termination_reason.as_str()),
        );
        extra.insert("domMutations".into(), num(readiness.dom_mutations));
        extra.insert(
            "lastMutationMs".into(),
            num(readiness.last_mutation_ms as u64),
        );
        extra.insert("pendingTimers".into(), num(readiness.pending_timers));
        extra.insert("pendingNetwork".into(), num(readiness.pending_network));
        extra.insert("activeRequests".into(), num(readiness.cdp_active_requests));
        extra.insert(
            "networkCompleted".into(),
            num(readiness.network_completed_requests),
        );
        extra.insert(
            "networkFailed".into(),
            num(readiness.network_failed_requests),
        );
        extra.insert("stableFrames".into(), num(readiness.stable_frames));
        extra.insert("layoutShifts".into(), num(readiness.layout_shifts));
        extra.insert("visualStable".into(), boolv(readiness.visual_stable));
        extra.insert(
            "visualLayoutStable".into(),
            boolv(readiness.visual_layout_stable),
        );
        extra.insert("visualWidth".into(), num(readiness.visual_width));
        extra.insert("visualHeight".into(), num(readiness.visual_height));
        self.record("readiness_snapshot", None, extra);
    }

    fn write_artifact(&self, name: &str, bytes: &[u8]) {
        let Some(dir) = &self.dir else {
            return;
        };
        if std::fs::create_dir_all(dir).is_ok() {
            let _ = std::fs::write(dir.join(name), bytes);
        }
    }

    fn record_target_attached(
        &self,
        parent_session_id: Option<&str>,
        event: &target::events::AttachedToTarget,
    ) {
        if self.dir.is_none() {
            return;
        }

        let mut extra = json::Object::new();
        extra.insert("childSessionId".into(), str(event.session_id.as_str()));
        extra.insert("targetType".into(), str(event.target_info.type_.as_str()));
        extra.insert("url".into(), str(event.target_info.url.as_str()));
        self.record("Target.attachedToTarget", parent_session_id, extra);
    }

    fn record_target_detached(
        &self,
        session_id: &str,
        target_type: &str,
        url: &str,
        context_target_id: &str,
        root_session: bool,
    ) {
        let mut extra = json::Object::new();
        if !context_target_id.is_empty() {
            extra.insert("contextTargetId".into(), str(context_target_id));
        }
        extra.insert("targetType".into(), str(target_type));
        extra.insert("url".into(), str(url));
        extra.insert("rootSession".into(), boolv(root_session));
        self.record(
            "Target.detachedFromTarget",
            Some(session_id),
            extra,
        );
    }

    fn record(&self, method: &str, session_id: Option<&str>, extra: json::Object) {
        let mut events = lock_named(&self.events, "trace.events");
        if events.len() >= MAX_TRACE_EVENTS {
            return;
        }

        let mut entry = json::Object::new();
        entry.insert(
            "tsMs".into(),
            num(self
                .started
                .elapsed()
                .as_millis()
                .try_into()
                .unwrap_or(u64::MAX)),
        );
        entry.insert("method".into(), str(method));
        if let Some(session_id) = session_id {
            entry.insert("sessionId".into(), str(session_id));
        }
        for (key, value) in extra {
            entry.insert(key, value);
        }
        events.push(json::Value::Object(entry));
    }

    fn write(&self, error: &str) {
        let Some(dir) = &self.dir else {
            return;
        };
        if let Err(e) = std::fs::create_dir_all(dir) {
            tracing::warn!("failed to create Chromium debug trace dir: {e}");
            return;
        }

        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_millis())
            .unwrap_or_default();
        let path = dir.join(format!("chromium-{stamp}-{}.json", std::process::id()));
        let events = lock_named(&self.events, "trace.events").clone();
        let mut root = json::Object::new();
        root.insert("backend".into(), str("chromium"));
        root.insert("url".into(), str(&self.url));
        root.insert("error".into(), str(error));
        root.insert(
            "elapsedMs".into(),
            num(self
                .started
                .elapsed()
                .as_millis()
                .try_into()
                .unwrap_or(u64::MAX)),
        );
        root.insert("events".into(), json::Value::Array(events));
        let state = lock_named(&self.state, "trace.state");
        let mut context = json::Object::new();
        context.insert("phase".into(), str(&state.phase));
        context.insert("targetId".into(), str(&state.target_id));
        context.insert("sessionId".into(), str(&state.session_id));
        context.insert("lastFrameUrl".into(), str(&state.last_frame_url));
        context.insert("loadEvents".into(), num(state.load_events));
        context.insert("rootDocumentSeen".into(), boolv(state.root_document_seen));
        context.insert("timedOut".into(), boolv(state.timed_out));
        drop(state);
        if let Some(conn) = lock_named(&self.tab_conn, "trace.tab_conn").as_ref() {
            context.insert("cdp".into(), conn.debug_evidence());
        }
        root.insert("context".into(), json::Value::Object(context));
        let text = json::to_string(&json::Value::Object(root));
        if let Err(e) = std::fs::write(&path, text) {
            tracing::warn!(
                "failed to write Chromium debug trace {}: {e}",
                path.display()
            );
        } else {
            tracing::warn!("wrote Chromium debug trace {}", path.display());
        }
    }
}

/// Try to connect to an already-running Chromium using the saved devtools port.
/// Returns None when no browser is running, the port file is stale, or the CDP
/// handshake fails. On success the caller gets a BrowserState with owns_browser
/// set to false — the browser process is not ours to terminate.
async fn try_connect_existing(
    profile_dir: &Path,
    extensions: &[PathBuf],
    cdp_metrics: &Arc<CdpMetricsRegistry>,
) -> Option<BrowserState> {
    let port = read_devtools_port(profile_dir)?;
    if !process::browser_pid_alive(profile_dir) {
        return None;
    }
    let control_url = format!("http://127.0.0.1:{port}");
    let ws_url = resolve_browser_ws_url(&control_url).await.ok()?;
    let conn = CdpConnection::connect_with_metrics(
        &ws_url,
        Arc::clone(cdp_metrics),
        ConnectionRole::BrowserControl,
    )
    .await
    .ok()?;
    if !extensions.is_empty()
        && require_extension_target(&conn, profile_dir, extensions)
            .await
            .is_err()
    {
        return None;
    }
    let alive = process::browser_pid_alive(profile_dir);
    tracing::info!(
        "connected to existing Chromium on port {port} (browser {}alive)",
        if alive { "" } else { "not " }
    );
    Some(BrowserState {
        conn: Some(conn),
        browser_ws_url: ws_url,
        child: None,
        control_url,
        owns_browser: false,
        generation: 0,
        provenance: None,
    })
}

async fn extension_target_count(conn: &CdpConnection) -> Result<usize, CdpError> {
    let result = target::methods::GetTargets::default()
        .send(conn.transport())
        .await?;
    Ok(result
        .target_infos
        .iter()
        .filter(|target| target.url.starts_with("chrome-extension://"))
        .count())
}

/// Background page of the uBlock Origin that ships inside Helium.
const HELIUM_UBLOCK_ORIGIN: &str = "chrome-extension://blockjmkbacgjkknlgpkjjiijinjdanf/";

/// Bring a newly launched browser to the requested extension set before any
/// tab opens. Helium starts its own uBlock Origin despite
/// `--disable-extensions`, and that copy reloads open tabs once its filters
/// are ready, which aborts navigations already in progress.
pub(crate) async fn settle_extensions(
    conn: &CdpConnection,
    profile_dir: &Path,
    extensions: &[PathBuf],
    keep_browser_extensions: bool,
) -> Result<(), String> {
    if !keep_browser_extensions {
        let targets = target::methods::GetTargets::default()
            .send(conn.transport())
            .await
            .map_err(|error| format!("list browser extensions: {error}"))?;
        for extension in targets
            .target_infos
            .iter()
            .filter(|target| target.url.starts_with(HELIUM_UBLOCK_ORIGIN))
        {
            close_target(conn, extension.target_id.as_str())
                .await
                .map_err(|error| format!("close Helium's uBlock Origin: {error}"))?;
        }
    }
    if extensions.is_empty() {
        return Ok(());
    }
    require_extension_target(conn, profile_dir, extensions).await
}

/// Verify that Chromium actually activated the unpacked extensions requested
/// at launch. A directory and a `--load-extension` argument are not evidence
/// of activation: a persistent profile can retain an extension's disabled
/// state, so startup must fail before callers navigate without their policy.
pub(crate) async fn require_extension_target(
    conn: &CdpConnection,
    profile_dir: &Path,
    extensions: &[PathBuf],
) -> Result<(), String> {
    if !extensions_have_background_target(extensions)? {
        return Ok(());
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut last_error = None;
    loop {
        match extension_target_count(conn).await {
            Ok(count) if count > 0 => return Ok(()),
            Ok(_) => {}
            Err(error) => last_error = Some(error.to_string()),
        }
        if Instant::now() >= deadline {
            let detail = last_error
                .map(|error| format!(" ({error})"))
                .unwrap_or_default();
            return Err(format!(
                "Chromium started with extensions, but no active chrome-extension target appeared for profile {}{detail}",
                profile_dir.display()
            ));
        }
        rt::sleep(Duration::from_millis(100)).await;
    }
}

/// Return whether any configured extension declares a background page,
/// service worker, or script. Content-script-only extensions do not create a
/// target of their own, so they cannot be validated through Target.getTargets.
fn extensions_have_background_target(extensions: &[PathBuf]) -> Result<bool, String> {
    let mut has_background = false;
    for path in extensions {
        let manifest_path = path.join("manifest.json");
        let manifest_text = std::fs::read_to_string(&manifest_path).map_err(|error| {
            format!(
                "read extension manifest {}: {error}",
                manifest_path.display()
            )
        })?;
        let manifest = json::from_str::<json::Value>(&manifest_text).map_err(|error| {
            format!(
                "parse extension manifest {}: {error}",
                manifest_path.display()
            )
        })?;
        let background = get_field(&manifest, "background");
        has_background |= field_str(background, "page").is_some_and(|page| !page.is_empty())
            || field_str(background, "service_worker").is_some_and(|worker| !worker.is_empty())
            || !value_array(get_field(background, "scripts")).is_empty();
    }
    Ok(has_background)
}

async fn launch_managed_browser(
    opts: &Options,
    cdp_metrics: &Arc<CdpMetricsRegistry>,
) -> Result<BrowserState, String> {
    process::wait_for_browser_cleanup(&opts.profile_dir).await;
    if !process::profile_process_commands(&opts.profile_dir).is_empty()
        && !process::browser_pid_alive(&opts.profile_dir)
    {
        return Err("profile has a live browser without verified managed ownership; attach explicitly or close it first".into());
    }
    // Move the blocking process termination off the async runtime so the
    // caller (connection()) doesn't hold the state lock across a multi-
    // second std::thread::sleep.
    let profile_dir = opts.profile_dir.clone();
    rt::spawn_blocking(move || {
        process::terminate_profile_processes(&profile_dir);
    })
    .await
    .map_err(|e| format!("terminate existing browser: {e}"))?;
    let mut last_error = None;
    for _ in 0..2 {
        cleanup_chromium_profile(&opts.profile_dir);
        let environment = opts.startup_environment.clone();
        let keep_browser_extensions = environment
            .as_ref()
            .is_some_and(|environment| environment.keep_browser_extensions);
        let port = match &environment {
            Some(environment) => environment.port,
            None => process::free_port()?,
        };
        let binary = opts.binary.clone();
        let profile_dir = opts.profile_dir.clone();
        let extensions = opts.extensions.clone();
        let headless = opts.common.headless;
        let http_only = opts.common.http_only;
        let identity_mode = opts.common.identity_mode;
        let native_compatibility = opts.common.native_compatibility;
        let child = rt::spawn_blocking(move || {
            let child = match environment {
                Some(environment) => launch_chromium_with_args(
                    &environment.binary,
                    &environment.profile_dir,
                    &environment.args,
                ),
                None => launch_chromium(
                    &binary,
                    &profile_dir,
                    port,
                    headless,
                    http_only,
                    &extensions,
                    identity_mode,
                    native_compatibility,
                    false,
                ),
            }?;
            let pid = child.id();
            let child = process::BrowserChild::new(child, profile_dir.clone());
            process::save_browser_pid(&profile_dir, pid);
            Ok::<_, String>(child)
        })
        .await
        .map_err(|e| format!("spawn Chromium: {e}"))??;
        let browser_ws_url =
            match await_managed_browser(port, &opts.profile_dir).await {
                Ok(url) => url,
                Err(e) => {
                    last_error = Some(e);
                    child.terminate().await;
                    continue;
                }
            };
        if !process::browser_pid_alive(&opts.profile_dir) {
            last_error = Some(format!(
                "Chromium DevTools port {port} is not owned by profile {}",
                opts.profile_dir.display()
            ));
            child.terminate().await;
            continue;
        }
        let conn = match CdpConnection::connect_with_metrics(
            &browser_ws_url,
            Arc::clone(cdp_metrics),
            ConnectionRole::BrowserControl,
        )
        .await
        {
            Ok(conn) => conn,
            Err(e) => {
                last_error = Some(e);
                child.terminate().await;
                continue;
            }
        };
        if let Err(error) = settle_extensions(
            &conn,
            &opts.profile_dir,
            &opts.extensions,
            keep_browser_extensions,
        )
        .await
        {
            last_error = Some(error);
            child.terminate().await;
            continue;
        }
        save_devtools_port(&opts.profile_dir, port);
        return Ok(BrowserState {
            conn: Some(conn),
            browser_ws_url,
            child: Some(child),
            control_url: format!("http://127.0.0.1:{port}"),
            owns_browser: true,
            generation: 0,
            provenance: None,
        });
    }
    Err(last_error.unwrap_or_else(|| "failed to launch Chromium".into()))
}

pub(crate) fn launch_chromium(
    binary: &Path,
    profile_dir: &Path,
    port: u16,
    headless: bool,
    http_only: bool,
    extensions: &[PathBuf],
    identity_mode: crate::BrowserIdentityMode,
    native_compatibility: crate::NativeCompatibilityMode,
    no_sandbox: bool,
) -> Result<Child, String> {
    std::fs::create_dir_all(profile_dir).map_err(|e| format!("create profile dir: {e}"))?;
    if !extensions.is_empty() {
        set_developer_mode_pref(profile_dir);
    }
    let mut args = chromium_args(
        profile_dir,
        port,
        headless,
        http_only,
        extensions,
        false,
        identity_mode,
        no_sandbox,
    );
    apply_native_compatibility(&mut args, identity_mode, native_compatibility)?;
    launch_chromium_with_args(binary, profile_dir, &args)
}

fn launch_chromium_with_args(
    binary: &Path,
    profile_dir: &Path,
    args: &[String],
) -> Result<Child, String> {
    std::fs::create_dir_all(profile_dir).map_err(|e| format!("create profile dir: {e}"))?;
    if args.iter().any(|arg| arg.starts_with("--load-extension=")) {
        set_developer_mode_pref(profile_dir);
    }

    let log = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(profile_dir.join("chromium.log"))
        .map_err(|e| format!("open log: {e}"))?;

    let executable = process::launch_executable(binary, args)?;
    Command::new(&executable)
        .process_group(0)
        .args(args)
        .stdout(Stdio::from(
            log.try_clone().map_err(|e| format!("clone log: {e}"))?,
        ))
        .stderr(Stdio::from(log))
        .stdin(Stdio::null())
        .spawn()
        .map_err(|e| format!("spawn Chromium: {e} (tried {})", executable.display()))
}

pub(crate) async fn verify_native_compatibility(
    conn: &CdpConnection,
    mode: crate::NativeCompatibilityMode,
) -> Result<(), String> {
    if mode == crate::NativeCompatibilityMode::Disabled {
        return Ok(());
    }
    if !cfg!(target_os = "macos") {
        return Err("native compatibility requires macOS".into());
    }
    let target = target::methods::CreateTarget::new("about:blank")
        .send(conn.transport())
        .await
        .map_err(|error| format!("create native compatibility probe: {error}"))?;
    let result = async {
        let attached = target::methods::AttachToTarget::new(target.target_id.clone()).send(conn.transport()).await
            .map_err(|error| error.to_string())?;
        let session = conn.session(attached.session_id.as_str());
        emulation::methods::SetAutomationOverride::new(true).send(&session).await.map_err(|error| error.to_string())?;
        let observed = runtime::methods::Evaluate::new("navigator.webdriver === false && !navigator.userAgent.includes('Headless')")
            .with_return_by_value(true).send(&session).await.map_err(|error| error.to_string())?;
        if observed.result.value != Some(deser_value::Value::from(true)) {
            return Err("native compatibility is not active: Chromium may not support --native-automation-compatibility".into());
        }
        Ok(())
    }.await;
    let cleanup = close_target(conn, target.target_id.as_str()).await;
    match (result, cleanup) {
        (Err(error), cleanup) => {
            if let Err(cleanup_error) = cleanup {
                tracing::error!(%cleanup_error, "close native compatibility probe failed");
            }
            Err(error)
        }
        (Ok(()), Err(error)) => Err(format!("close native compatibility probe: {error}")),
        (Ok(()), Ok(())) => Ok(()),
    }
}

fn validate_existing_launch(opts: &Options) -> Result<(), String> {
    if let Some(port) = read_devtools_port(&opts.profile_dir)
        && process::browser_pid_alive(&opts.profile_dir)
    {
        let args = if let Some(environment) = &opts.startup_environment {
            environment.args.clone()
        } else {
            let mut args = chromium_args(
                &opts.profile_dir,
                port,
                opts.common.headless,
                opts.common.http_only,
                &opts.extensions,
                false,
                opts.common.identity_mode,
                false,
            );
            apply_native_compatibility(
                &mut args,
                opts.common.identity_mode,
                opts.common.native_compatibility,
            )?;
            args
        };
        process::validate_browser_launch(&opts.profile_dir, &opts.binary, &args)?;
    }
    Ok(())
}

pub(crate) fn apply_native_compatibility(
    args: &mut Vec<String>,
    identity: crate::BrowserIdentityMode,
    mode: crate::NativeCompatibilityMode,
) -> Result<(), String> {
    if mode == crate::NativeCompatibilityMode::Enabled {
        if !cfg!(target_os = "macos") || identity != crate::BrowserIdentityMode::BrowserNative {
            return Err("native compatibility requires macOS BrowserNative identity".into());
        }
        args.push("--native-automation-compatibility".into());
    }
    Ok(())
}

pub(crate) fn chromium_args(
    profile_dir: &Path,
    port: u16,
    headless: bool,
    http_only: bool,
    extensions: &[PathBuf],
    keep_browser_extensions: bool,
    identity_mode: crate::BrowserIdentityMode,
    no_sandbox: bool,
) -> Vec<String> {
    chromium_args_for_platform(
        profile_dir,
        port,
        headless,
        http_only,
        extensions,
        keep_browser_extensions,
        identity_mode,
        cfg!(target_os = "macos"),
        no_sandbox,
    )
}

fn chromium_args_for_platform(
    profile_dir: &Path,
    port: u16,
    headless: bool,
    http_only: bool,
    extensions: &[PathBuf],
    keep_browser_extensions: bool,
    identity_mode: crate::BrowserIdentityMode,
    is_macos: bool,
    no_sandbox: bool,
) -> Vec<String> {
    let browser_native_macos =
        is_macos && identity_mode == crate::BrowserIdentityMode::BrowserNative;
    let mut args = Vec::new();
    if headless {
        args.push("--headless=new".to_string());
        if !browser_native_macos {
            args.push("--disable-gpu".to_string());
        }
        args.push(
            if browser_native_macos {
                "--window-size=1920,1080"
            } else {
                "--window-size=1680,1050"
            }
            .to_string(),
        );
    } else {
        args.push("--start-maximized".to_string());
    }
    // When http_only is set, disable Chromium's HTTPS-Upgrades feature
    // (enabled by default since Chrome 94) so the browser does not
    // auto-upgrade HTTP navigations to HTTPS.
    let disable_features = if http_only {
        "Translate,DialMediaRouteProvider,MediaRouter,OptimizationHints,GlobalMediaControls,PaintHolding,AvoidUnnecessaryBeforeUnloadCheckSync,HttpsUpgrades"
    } else {
        "Translate,DialMediaRouteProvider,MediaRouter,OptimizationHints,GlobalMediaControls,PaintHolding,AvoidUnnecessaryBeforeUnloadCheckSync"
    };
    let extension_disable_features = if keep_browser_extensions {
        ""
    } else if extensions.is_empty() {
        ",ExtensionManifestV2Disabled"
    } else {
        ",ExtensionManifestV2Disabled,ExtensionDisableUnsupportedDeveloper"
    };
    args.extend([
        format!("--remote-debugging-port={port}"),
        "--remote-debugging-address=127.0.0.1".to_string(),
        format!("--user-data-dir={}", profile_dir.display()),
        "--no-first-run".to_string(),
        "--no-default-browser-check".to_string(),
    ]);
    if !browser_native_macos {
        args.push("--disable-blink-features=AutomationControlled".to_string());
    }
    if is_macos {
        args.push("--use-mock-keychain".to_string());
    }
    args.push(format!(
        "--disable-features={disable_features}{extension_disable_features}"
    ));
    if !browser_native_macos {
        args.push("--allow-running-insecure-content".to_string());
    }
    args.extend([
        "--disable-hang-monitor".to_string(),
        "--disable-prompt-on-repost".to_string(),
        "--disable-background-timer-throttling".to_string(),
        "--disable-renderer-backgrounding".to_string(),
        "--disable-infobars".to_string(),
        "--disable-field-trial-config".to_string(),
        "--disable-client-side-phishing-detection".to_string(),
        "--disable-default-apps".to_string(),
        "--disable-breakpad".to_string(),
        "--disable-sync".to_string(),
        "--force-webrtc-ip-handling-policy=default_public_interface_only".to_string(),
        "--disable-dev-shm-usage".to_string(),
    ]);
    if extensions.is_empty() && !keep_browser_extensions {
        args.push("--disable-background-networking".to_string());
        args.push("--disable-component-extensions-with-background-pages".to_string());
        args.push("--disable-component-update".to_string());
        args.push("--disable-extensions".to_string());
    } else if !extensions.is_empty() {
        let extension_arg = extensions
            .iter()
            .map(|path| path.to_string_lossy())
            .collect::<Vec<_>>()
            .join(",");
        args.push(format!("--load-extension={extension_arg}"));
    }
    if let Some(limit) = std::env::var("SHADOWDRIVER_RENDERER_PROCESS_LIMIT")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .filter(|limit| *limit > 0)
    {
        // Chromium otherwise derives a renderer cap from host heuristics.
        // The opt-in setting exists for high-cardinality test/benchmark runs;
        // ordinary managed crawls retain Chromium's resource policy.
        args.push(format!("--renderer-process-limit={limit}"));
    }
    if no_sandbox {
        args.push("--no-sandbox".to_string());
    }
    args.push("about:blank".to_string());
    args
}

/// Wait for the DevTools endpoint of a browser this process just launched.
///
/// A cold start on a busy disk can outlast one poll. Relaunching a browser
/// that is still alive discards its progress, so keep waiting for it, up to
/// [`STARTUP_LIMIT`]. A browser that has exited fails after one poll.
pub(crate) async fn await_managed_browser(port: u16, profile_dir: &Path) -> Result<String, String> {
    poll_while_alive(port, profile_dir, STARTUP_POLL, STARTUP_LIMIT, || {
        process::browser_pid_alive(profile_dir)
    })
    .await
}

async fn poll_while_alive(
    port: u16,
    profile_dir: &Path,
    poll: Duration,
    limit: Duration,
    alive: impl Fn() -> bool,
) -> Result<String, String> {
    let deadline = Instant::now() + limit;
    loop {
        match poll_devtools(port, profile_dir, poll).await {
            Err(_) if Instant::now() < deadline && alive() => {}
            result => return result,
        }
    }
}

pub(crate) async fn poll_devtools(
    port: u16,
    profile_dir: &Path,
    timeout: Duration,
) -> Result<String, String> {
    let control_url = format!("http://127.0.0.1:{port}");
    let deadline = rt::Instant::now() + timeout;
    loop {
        match resolve_browser_ws_url(&control_url).await {
            Ok(url) => return Ok(url),
            Err(e) => {
                if rt::Instant::now() > deadline {
                    if let Some(actual_port) = read_devtools_port_from_log(profile_dir)
                        && actual_port != port
                    {
                        return Err(format!(
                            "Chromium started DevTools on unexpected port {actual_port}; requested {port}"
                        ));
                    }
                    return Err(format!(
                        "timed out waiting for Chromium DevTools on port {port}: {e}"
                    ));
                }
                rt::sleep(Duration::from_millis(200)).await;
            }
        }
    }
}

/// Mark a managed profile as using extension developer mode before Chromium
/// starts. Interactive launches use the same profile as crawler launches, so
/// they must establish this preference too or Chromium can persist uBlock as a
/// disabled unpacked extension.
pub fn enable_extension_developer_mode(profile_dir: &Path) {
    set_developer_mode_pref(profile_dir);
}

fn set_developer_mode_pref(profile_dir: &Path) {
    use std::io::Write;

    let prefs_path = profile_dir.join("Default").join("Preferences");
    if let Some(parent) = prefs_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let mut prefs: json::Object = if prefs_path.exists() {
        match std::fs::read_to_string(&prefs_path) {
            Ok(text) => match json::from_str(&text) {
                Ok(json::Value::Object(obj)) => obj,
                _ => json::Object::new(),
            },
            Err(_) => json::Object::new(),
        }
    } else {
        json::Object::new()
    };

    let extensions = prefs
        .entry("extensions".into())
        .or_insert_with(|| json::Value::Object(json::Object::new()));
    if let json::Value::Object(ext_obj) = extensions {
        let ui = ext_obj
            .entry("ui".into())
            .or_insert_with(|| json::Value::Object(json::Object::new()));
        if let json::Value::Object(ui_obj) = ui {
            ui_obj.insert("developer_mode".into(), json::Value::Bool(true));
        }
    }

    let json_bytes = json::to_string(&json::Value::Object(prefs));
    let _ = std::fs::File::create(&prefs_path)
        .and_then(|mut file| file.write_all(json_bytes.as_bytes()));
}

fn managed_profile_dir(root: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(root).map_err(|e| format!("create Chromium profile root: {e}"))?;
    // Use a stable name so cookies (e.g. cf_clearance from a prior
    // --headful session) persist across runs.
    Ok(root.join("profile"))
}

pub(crate) fn save_devtools_port(profile_dir: &Path, port: u16) {
    let _ = std::fs::write(profile_dir.join("devtools-port"), port.to_string());
}

pub(crate) fn read_devtools_port(profile_dir: &Path) -> Option<u16> {
    std::fs::read_to_string(profile_dir.join("devtools-port"))
        .ok()?
        .trim()
        .parse()
        .ok()
}

fn read_devtools_port_from_log(profile_dir: &Path) -> Option<u16> {
    let text = std::fs::read_to_string(profile_dir.join("chromium.log")).ok()?;
    for line in text.lines().rev() {
        if let Some((_, rest)) = line.split_once("DevTools listening on ws://") {
            let (_, after_host) = rest.rsplit_once(':')?;
            let port = after_host.split('/').next()?.parse().ok()?;
            return Some(port);
        }
    }
    None
}

pub(crate) async fn resolve_browser_ws_url(control_url: &str) -> Result<String, String> {
    if control_url.starts_with("ws://") || control_url.starts_with("wss://") {
        return Ok(control_url.to_string());
    }

    // The HTTP /json/version handshake is blocking I/O (connect + write_all
    // + read_to_end) and Chromium may accept the socket without ever
    // replying. Running it on the executor thread parks `block_on` in
    // __recvfrom and starves every other future.
    // Push the entire handshake onto a helper thread.
    let control_url = control_url.to_string();
    rt::spawn_blocking(move || resolve_browser_ws_url_blocking(&control_url))
        .await
        .map_err(|_| "resolve_browser_ws_url: spawn_blocking panicked".to_string())?
}

fn resolve_browser_ws_url_blocking(control_url: &str) -> Result<String, String> {
    let base = Url::parse(control_url).map_err(|e| format!("invalid control URL: {e}"))?;
    if base.scheme() != "http" {
        return Err("Chromium control URL must be ws://, wss://, or http://".into());
    }

    let host = base.host_str().ok_or("missing host")?;
    let port = base.port_or_known_default().ok_or("missing port")?;
    let addr = format!("{host}:{port}");

    // Bound the handshake. Chromium will be killed by the caller if it
    // doesn't come up, but this prevents read_to_end from parking forever
    // if the socket connects but the browser never replies.
    const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

    use std::io::Write;
    let mut stream =
        std::net::TcpStream::connect(&addr).map_err(|e| format!("tcp connect: {e}"))?;
    stream
        .set_read_timeout(Some(HANDSHAKE_TIMEOUT))
        .map_err(|e| format!("set read timeout: {e}"))?;
    stream
        .set_write_timeout(Some(HANDSHAKE_TIMEOUT))
        .map_err(|e| format!("set write timeout: {e}"))?;

    stream
        .write_all(
            format!(
                "GET /json/version HTTP/1.1\r\nHost: {host}:{port}\r\nConnection: close\r\n\r\n"
            )
            .as_bytes(),
        )
        .map_err(|e| format!("write /json/version request: {e}"))?;

    // DevTools replies with Content-Length but does not close the socket
    // (it ignores `Connection: close`), so read_to_end would block forever.
    // Read headers, parse Content-Length, then read exactly that many body
    // bytes.
    let body = read_http_body(&mut stream).map_err(|e| format!("read /json/version: {e}"))?;

    let text = std::str::from_utf8(&body).map_err(|e| format!("utf8 /json/version: {e}"))?;
    parse_browser_ws_url(text)
}

/// Read an HTTP/1.1 response body from a synchronous stream, honoring
/// `Content-Length` and falling back to read-until-EOF. Used by the
/// DevTools `/json/version` handshake. The socket must have a read
/// timeout set, otherwise a server that neither sends `Content-Length`
/// nor closes the connection can park this forever.
fn read_http_body(stream: &mut std::net::TcpStream) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let header_end = loop {
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos;
        }
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "connection closed before end of HTTP headers",
            ));
        }
        buf.extend_from_slice(&chunk[..n]);
    };

    let headers = &buf[..header_end];
    let body_start = header_end + 4;
    let content_length = parse_content_length(headers).ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "HTTP response missing Content-Length",
        )
    })?;
    let mut body = buf[body_start..].to_vec();
    while (body.len() as u64) < content_length {
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "connection closed before Content-Length bytes received",
            ));
        }
        body.extend_from_slice(&chunk[..(n.min(content_length as usize - body.len()))]);
    }
    Ok(body)
}

fn parse_content_length(headers: &[u8]) -> Option<u64> {
    let headers_str = std::str::from_utf8(headers).ok()?;
    for line in headers_str.split("\r\n") {
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            return value.trim().parse().ok();
        }
    }
    None
}

fn parse_browser_ws_url(text: &str) -> Result<String, String> {
    let value: json::Value =
        json::from_str(text).map_err(|_| "parse /json/version JSON".to_string())?;
    field_str(&value, "webSocketDebuggerUrl")
        .map(str::to_string)
        .ok_or_else(|| "/json/version missing webSocketDebuggerUrl".into())
}

impl From<CdpError> for BrowserError {
    /// Preserve the historical public classification of CDP failures.
    ///
    /// `Protocol` keeps Chromium's code. `Decode` is new information — the
    /// browser answered, but not in the shape the protocol describes — and is
    /// reported as a protocol failure because the connection itself is
    /// healthy. `SessionClosed` means one flat session's target went away —
    /// a page-level target swap or destroy, not a dead socket — so it is a
    /// page retry, not evidence the connection died. Everything else,
    /// including a refusal
    /// ([`CdpErrorKind::Overloaded`]), leaves this render unable to trust
    /// the connection, which is what `ConnectionDead` has always meant to
    /// callers.
    fn from(value: CdpError) -> Self {
        match value.kind() {
            CdpErrorKind::Protocol | CdpErrorKind::Decode | CdpErrorKind::Unsupported => {
                BrowserError::Protocol {
                    backend: "chromium",
                    message: value.message().to_owned(),
                    code: value.code(),
                }
            }
            CdpErrorKind::SessionClosed => BrowserError::Protocol {
                backend: "chromium",
                message: value.to_string(),
                code: value.code(),
            },
            _ => BrowserError::ConnectionDead {
                backend: "chromium",
                message: value.to_string(),
            },
        }
    }
}

pub(crate) async fn set_cookies_command(
    conn: &CdpConnection,
    session_id: &str,
    cookies: json::Value,
) -> Result<(), CdpError> {
    let cookies = crate::cdp::bridge::from_miniserde(cookies);
    let cookies: Vec<network::types::CookieParam> = deser_value::from_value(&cookies)
        .map_err(|error| CdpError::decode("Network.setCookies", error.to_string()))?;
    network::methods::SetCookies::new(cookies)
        .send(&conn.session(session_id))
        .await
        .map(|_| ())
}

fn chromium_protocol_error(error: CdpError) -> BrowserError {
    error.into()
}

/// A CDP connection as the browser layer holds it.
///
/// A thin facade over [`crate::cdp::Connection`]: the transport, its metrics,
/// its reader and writer tasks, and its teardown all live in `crate::cdp`, and
/// this type carries only what the render and crawler paths still need on top
/// of it: the caller-budgeted `miniserde` adapter for raw commands.
#[derive(Clone)]
pub(crate) struct CdpConnection {
    transport: Arc<Connection>,
}

impl CdpConnection {
    /// Connect with a private metrics registry.
    pub(crate) async fn connect(ws_url: &str) -> Result<Self, String> {
        Self::connect_with_metrics(
            ws_url,
            Arc::new(CdpMetricsRegistry::new()),
            ConnectionRole::BrowserControl,
        )
        .await
    }

    pub(crate) async fn connect_redacted(ws_url: &str) -> Result<Self, String> {
        let dispatch = tracing::Dispatch::none();
        let mut future = std::pin::pin!(Self::connect(ws_url));
        std::future::poll_fn(|cx| tracing::dispatcher::with_default(&dispatch, || std::future::Future::poll(future.as_mut(), cx))).await
    }

    /// Connect, registering the connection's telemetry with `registry`.
    async fn connect_with_metrics(
        ws_url: &str,
        registry: Arc<CdpMetricsRegistry>,
        role: ConnectionRole,
    ) -> Result<Self, String> {
        let options = ConnectionOptions::new(ws_url, role, registry);
        let transport = Connection::connect(options)
            .await
            .map_err(|error| error.to_string())?;
        tracing::debug!(
            connection_id = transport.metrics().connection_id,
            role = role.as_str(),
            "CDP connection created"
        );
        Ok(Self {
            transport: Arc::new(transport),
        })
    }

    /// The transport itself, for callers that speak the generated bindings.
    pub(crate) fn transport(&self) -> &Connection {
        &self.transport
    }

    /// A typed handle addressing one attached target.
    pub(crate) fn session(&self, session_id: &str) -> Session {
        self.transport.session(session_id.to_owned())
    }

    /// Send one command and return its raw result.
    ///
    /// This is the pre-migration surface: parameters and response are
    /// `miniserde` values, converted at the boundary
    /// ([`crate::cdp::bridge`]). Known commands use the generated bindings —
    /// `self.transport().send_cmd(..)` or `self.session(id).send_cmd(..)` —
    /// which is where call sites are moving.
    pub(crate) async fn command(
        &self,
        session_id: Option<&str>,
        method: &str,
        params: json::Value,
        timeout: Duration,
    ) -> Result<json::Value, CdpError> {
        let params = crate::cdp::bridge::from_miniserde(params);
        let response = match session_id {
            Some(session_id) => {
                self.transport
                    .session(session_id.to_owned())
                    .send_raw(method, Some(params), timeout)
                    .await
            }
            None => {
                self.transport
                    .send_raw(method, Some(params), timeout)
                    .await
            }
        }?;
        Ok(crate::cdp::bridge::to_miniserde(&response))
    }

    /// Register a handler for one event method, in the pre-migration shape.
    ///
    /// Handlers used to run synchronously on the reader task, so a slow handler
    /// stalled every command on the connection. Each handler now owns a raw
    /// subscription and the task that pumps it: the reader only enqueues, so a
    /// slow handler delays only itself. Dropping the guard stops the pump and
    /// releases the subscription, which is the unregister operation callers
    /// already rely on.
    ///
    /// The subscription is reliable: a handler that cannot keep up ends with
    /// the loss recorded in the connection's metrics, rather than silently
    /// missing events a caller believes it saw.
    pub(crate) fn add_handler<F>(&self, method: &str, handler: F) -> HandlerGuard
    where
        F: Fn(CdpEvent) + Send + Sync + 'static,
    {
        let stop = Arc::new(HandlerStop {
            stopped: AtomicBool::new(false),
            event: Event::new(),
        });
        let stream = match self.transport.observe(
            ObserverScope::Method(Arc::from(method)),
            SubscriptionConfig::default(),
        ) {
            Ok(stream) => stream,
            Err(error) => {
                // The connection is already terminal, so no event can arrive
                // and the handler can never run — the same observable
                // behaviour as registering on a connection that died a moment
                // later. The guard must still be droppable.
                tracing::warn!(
                    method,
                    error = %error,
                    "handler registered on a closed CDP connection; it can never fire"
                );
                return HandlerGuard { stop };
            }
        };
        let handler = Arc::new(handler);
        let task_stop = Arc::clone(&stop);
        let transport = Arc::clone(&self.transport);
        rt::spawn(async move {
            let mut stream = stream;
            loop {
                // The stop flag is armed before it is observed, so a stop that
                // lands between the two is not missed.
                let listener = task_stop.event.listen();
                if task_stop.stopped.load(Ordering::Acquire) {
                    break;
                }
                let wake = futures_lite::future::race(
                    async { HandlerWake::Event(stream.next().await) },
                    async {
                        listener.await;
                        HandlerWake::Stop
                    },
                )
                .await;
                match wake {
                    HandlerWake::Event(Some(Ok(event))) => handler(CdpEvent::from(event)),
                    HandlerWake::Event(Some(Err(error))) => {
                        transport.fail(error);
                        break;
                    }
                    // The subscription is done: the connection or session
                    // ended, or the queue overflowed and the loss is counted.
                    HandlerWake::Event(None) => break,
                    HandlerWake::Stop => break,
                }
            }
        });
        HandlerGuard { stop }
    }

    pub(crate) fn is_dead(&self) -> bool {
        self.transport.is_closed()
    }

    /// Drive this connection to its terminal state.
    ///
    /// The render path uses this when a tab's transport must not be reused: the
    /// socket is released, commands still in flight fail, and subscriptions
    /// end. The first terminal reason wins, so a later failure cannot rewrite
    /// why the connection closed.
    pub(crate) fn close(&self) {
        self.transport.close();
    }

    pub(crate) fn metrics(&self) -> &Arc<CdpTransportMetrics> {
        self.transport.metrics()
    }

    /// This connection's transport diagnostics, in the shape the trace bundle
    /// has always recorded them.
    fn debug_evidence(&self) -> json::Value {
        let mut evidence = crate::cdp::bridge::to_miniserde(&self.transport.metrics().evidence());
        if let json::Value::Object(object) = &mut evidence {
            object.insert("dead".into(), boolv(self.is_dead()));
        }
        evidence
    }

    fn same_connection(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.transport, &other.transport)
    }
}

/// Which side of a handler's wait completed.
enum HandlerWake {
    /// The next observed event, or the end of the subscription.
    Event(Option<Result<CdpRawEvent, CdpError>>),
    /// The handler's guard was dropped.
    Stop,
}

/// The stop signal a [`HandlerGuard`] triggers on drop.
struct HandlerStop {
    stopped: AtomicBool,
    event: Event,
}

/// Stops a handler's delivery task and releases its subscription.
///
/// Dropping the guard is the unregister operation, exactly as it was when
/// handlers lived in a registry on the connection.
pub(crate) struct HandlerGuard {
    stop: Arc<HandlerStop>,
}

impl Drop for HandlerGuard {
    fn drop(&mut self) {
        self.stop.stopped.store(true, Ordering::Release);
        self.stop.event.notify(usize::MAX);
    }
}

/// One event, in the shape the pre-migration handlers take.
#[derive(Clone)]
pub(crate) struct CdpEvent {
    pub(crate) session_id: Option<String>,
    pub(crate) params: json::Value,
}

impl From<CdpRawEvent> for CdpEvent {
    fn from(event: CdpRawEvent) -> Self {
        Self {
            session_id: event.session_id.as_deref().map(str::to_owned),
            params: crate::cdp::bridge::to_miniserde(&event.params),
        }
    }
}

/// Evaluate `expression` and return its result object.
///
/// The envelope succeeding (`{id, result}`) does not mean the expression
/// itself succeeded: Chromium reports a thrown JavaScript exception as
/// `exceptionDetails` alongside a normal-looking `result`, so that is checked
/// here rather than left for each caller to forget.
pub(crate) async fn evaluate(
    conn: &CdpConnection,
    session_id: &str,
    expression: &str,
    await_promise: bool,
) -> Result<runtime::types::RemoteObject, CdpError> {
    let response = runtime::methods::Evaluate::new(expression)
        .with_await_promise(await_promise)
        .with_return_by_value(true)
        .send(&conn.session(session_id))
        .await?;
    match response.exception_details {
        Some(exception) => Err(evaluation_exception_error(&exception)),
        None => Ok(response.result),
    }
}

/// Render a thrown-exception `Runtime.evaluate` response as a `CdpError`.
fn evaluation_exception_error(exception: &runtime::types::ExceptionDetails) -> CdpError {
    let message = exception
        .exception
        .as_ref()
        .and_then(|remote| remote.description.clone())
        .unwrap_or_else(|| exception.text.clone());
    CdpError::protocol(message, None, exception.exception_meta_data.clone())
        .with_method("Runtime.evaluate")
}

/// A `RemoteObject`'s `value`, when the evaluated expression returned a
/// string (as every `returnByValue` expression in this file does).
fn remote_object_string(result: &runtime::types::RemoteObject) -> Option<String> {
    result
        .value
        .as_ref()
        .and_then(|value| value.as_str())
        .map(str::to_owned)
}

async fn eval_await(
    conn: &CdpConnection,
    session_id: &str,
    expression: &str,
) -> Result<(), CdpError> {
    evaluate(conn, session_id, expression, true)
        .await
        .map(|_| ())
}

/// Chromium answers an awaited evaluation with this error when the document
/// it ran in is replaced, or its target closes, before the promise settles.
fn is_inspected_target_navigated(error: &CdpError) -> bool {
    error.kind() == CdpErrorKind::Protocol
        && error.code() == Some(-32000)
        && error.message() == "Inspected target navigated or closed"
}

/// Like [`eval_await`], for a step that must complete before capture. A page
/// can replace its own document (a refresh, a client redirect) while the step
/// is in flight, and the step then fails through no fault of the render. Wait
/// for the replacement document to finish loading and run the step once more
/// against it. A second failure, a closed target and a replacement that never
/// finishes loading all surface unchanged.
async fn eval_await_across_navigation(
    conn: &CdpConnection,
    session_id: &str,
    expression: &str,
    trace: &DebugTrace,
    phase: &str,
) -> Result<(), CdpError> {
    let error = match eval_await(conn, session_id, expression).await {
        Err(error) if is_inspected_target_navigated(&error) => error,
        outcome => return outcome,
    };
    let mut extra = json::Object::new();
    extra.insert("phase".into(), str(phase));
    trace.record("Runtime.evaluate.document_replaced", Some(session_id), extra);
    if !wait_for_replacement_document(conn, session_id).await {
        return Err(error);
    }
    eval_await(conn, session_id, expression).await
}

/// Poll until the target's current document has finished loading. Returns
/// false when the target is gone or no document completes within
/// [`DOCUMENT_REPLACEMENT_MAX_WAIT`].
async fn wait_for_replacement_document(conn: &CdpConnection, session_id: &str) -> bool {
    let deadline = Instant::now() + DOCUMENT_REPLACEMENT_MAX_WAIT;
    loop {
        match eval_string(conn, session_id, "document.readyState").await {
            Ok(state) if state == "complete" => return true,
            Ok(_) => {}
            Err(error)
                if error.kind() == CdpErrorKind::Protocol
                    && !matches!(
                        error.message(),
                        "No session with given id" | "No target with given id"
                    ) => {}
            Err(_) => return false,
        }
        if Instant::now() >= deadline {
            return false;
        }
        rt::sleep(DOCUMENT_REPLACEMENT_POLL).await;
    }
}

/// Optional capture fixups must never make an otherwise renderable page fail,
/// but a timed-out CDP evaluation is still actionable transport evidence. In
/// particular, retaining the phase in a trace prevents a best-effort `.ok()`
/// from hiding which browser-side script exhausted its command budget.
async fn eval_optional(
    conn: &CdpConnection,
    session_id: &str,
    expression: &str,
    trace: &DebugTrace,
    phase: &str,
) {
    if let Err(error) = eval_await(conn, session_id, expression).await {
        let mut extra = json::Object::new();
        extra.insert("phase".into(), str(phase));
        extra.insert("error".into(), str(&error.to_string()));
        trace.record("Runtime.evaluate.optional_failed", Some(session_id), extra);
        if error.kind() == CdpErrorKind::Timeout {
            trace.write(&format!(
                "optional Runtime.evaluate timed out during {phase}"
            ));
        }
    }
}

/// Wait for the DOM to stop mutating. Injects a MutationObserver that resolves
/// a promise when no DOM mutations have occurred for the requested duration,
/// with a hard cap slightly beyond it. Inspired by SingleFile's lazy-load
/// settle strategy: event-driven instead of a fixed sleep, so static pages
/// resolve almost instantly while JS-heavy pages get the time they need.
async fn wait_for_dom_settled(conn: &CdpConnection, session_id: &str, settle: Duration) {
    if settle.is_zero() {
        return;
    }
    let stability_ms = settle.as_millis().min(u128::from(u64::MAX)) as u64;
    let max_ms = stability_ms.saturating_add(5000);
    let expression = dom_settle_js(stability_ms, max_ms);
    let _ = eval_await(conn, session_id, &expression).await;
}

fn dom_settle_js(stability_ms: u64, max_ms: u64) -> String {
    format!(
        "(() => {{\n{}\nreturn __shadowdriverDomSettle({}, {});\n}})()",
        include_str!("../ts/browser/generated/dom_settle.js"),
        stability_ms,
        max_ms,
    )
}

async fn eval_string(
    conn: &CdpConnection,
    session_id: &str,
    expression: &str,
) -> Result<String, CdpError> {
    let result = evaluate(conn, session_id, expression, false).await?;
    Ok(remote_object_string(&result).unwrap_or_default())
}

async fn eval_string_await(
    conn: &CdpConnection,
    session_id: &str,
    expression: &str,
) -> Result<String, CdpError> {
    let result = evaluate(conn, session_id, expression, true).await?;
    Ok(remote_object_string(&result).unwrap_or_default())
}

async fn capture_page_fingerprint(
    conn: &CdpConnection,
    session_id: &str,
) -> Option<PageFingerprint> {
    let expression = page_fingerprint_js();
    let raw = eval_string(conn, session_id, &expression).await.ok()?;
    let value = json::from_str::<json::Value>(&raw).ok()?;
    let text = field_str(&value, "text").unwrap_or("");
    let (text, bounded) = bounded_diagnostic_text(text, MAX_FINGERPRINT_TEXT_BYTES);
    Some(PageFingerprint {
        visible_text_sha256: crate::provenance::sha256_hex(text.as_bytes()),
        visible_text_simhash: visible_text_simhash(&text),
        visible_text_bytes: text.len() as u64,
        visible_text_words: text.split_whitespace().count() as u64,
        element_count: get_field(&value, "elementCount").as_u64().unwrap_or(0),
        link_count: get_field(&value, "linkCount").as_u64().unwrap_or(0),
        image_count: get_field(&value, "imageCount").as_u64().unwrap_or(0),
        loaded_image_count: get_field(&value, "loadedImageCount").as_u64().unwrap_or(0),
        stylesheet_count: get_field(&value, "stylesheetCount").as_u64().unwrap_or(0),
        control_count: get_field(&value, "controlCount").as_u64().unwrap_or(0),
        document_width: get_field(&value, "documentWidth").as_u64().unwrap_or(0),
        document_height: get_field(&value, "documentHeight").as_u64().unwrap_or(0),
        viewport_width: get_field(&value, "viewportWidth").as_u64().unwrap_or(0),
        viewport_height: get_field(&value, "viewportHeight").as_u64().unwrap_or(0),
        text_truncated: get_field(&value, "textTruncated").as_bool() || bounded,
    })
}

fn visible_text_simhash(text: &str) -> u64 {
    let mut weights = [0_i64; 64];
    for token in text.split_whitespace() {
        let mut hash = 0xcbf2_9ce4_8422_2325_u64;
        for byte in token.as_bytes() {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        for (bit, weight) in weights.iter_mut().enumerate() {
            if hash & (1_u64 << bit) == 0 {
                *weight -= 1;
            } else {
                *weight += 1;
            }
        }
    }
    weights
        .iter()
        .enumerate()
        .fold(0_u64, |value, (bit, weight)| {
            if *weight > 0 {
                value | (1_u64 << bit)
            } else {
                value
            }
        })
}

fn parse_combined_page_info(
    json_str: &str,
    fallback_url: &str,
) -> (String, String, String, Vec<String>, ReadinessSnapshot) {
    if let Ok(info) = json::from_str::<json::Value>(json_str) {
        let html = field_str(&info, "html").unwrap_or("").to_string();
        let url = field_str(&info, "url").unwrap_or(fallback_url).to_string();
        let title = field_str(&info, "title").unwrap_or("").to_string();
        let canvases = match &info {
            json::Value::Object(obj) => match obj.get("canvases") {
                Some(json::Value::Array(arr)) => arr
                    .iter()
                    .filter_map(|v| match v {
                        json::Value::String(s) => Some(s.clone()),
                        _ => None,
                    })
                    .collect(),
                _ => Vec::new(),
            },
            _ => Vec::new(),
        };
        let readiness = ReadinessSnapshot {
            termination: field_str(get_field(&info, "readiness"), "termination")
                .unwrap_or("unknown")
                .to_string(),
            termination_reason: ReadinessReason::parse(
                field_str(get_field(&info, "readiness"), "terminationReason").unwrap_or("unknown"),
            ),
            dom_mutations: get_field(get_field(&info, "readiness"), "domMutations")
                .as_u64()
                .unwrap_or(0),
            last_mutation_ms: get_field(get_field(&info, "readiness"), "lastMutation")
                .as_f64()
                .unwrap_or(0.0),
            pending_timers: get_field(get_field(&info, "readiness"), "pendingTimers")
                .as_u64()
                .unwrap_or(0),
            pending_intervals: get_field(get_field(&info, "readiness"), "pendingIntervals")
                .as_u64()
                .unwrap_or(0),
            pending_idle_callbacks: get_field(
                get_field(&info, "readiness"),
                "pendingIdleCallbacks",
            )
            .as_u64()
            .unwrap_or(0),
            pending_animation_frames: get_field(
                get_field(&info, "readiness"),
                "pendingAnimationFrames",
            )
            .as_u64()
            .unwrap_or(0),
            pending_network: get_field(get_field(&info, "readiness"), "pendingNetwork")
                .as_u64()
                .unwrap_or(0),
            pending_images: get_field(get_field(&info, "readiness"), "pendingImages")
                .as_u64()
                .unwrap_or(0),
            pending_videos: get_field(get_field(&info, "readiness"), "pendingVideos")
                .as_u64()
                .unwrap_or(0),
            pending_xhr: get_field(get_field(&info, "readiness"), "pendingXhr")
                .as_u64()
                .unwrap_or(0),
            pending_web_sockets: get_field(get_field(&info, "readiness"), "pendingWebSockets")
                .as_u64()
                .unwrap_or(0),
            pending_event_sources: get_field(get_field(&info, "readiness"), "pendingEventSources")
                .as_u64()
                .unwrap_or(0),
            pending_custom_elements: get_field(
                get_field(&info, "readiness"),
                "pendingCustomElements",
            )
            .as_u64()
            .unwrap_or(0),
            pending_fonts: get_field(get_field(&info, "readiness"), "pendingFonts")
                .as_u64()
                .unwrap_or(0),
            pending_microtasks: get_field(get_field(&info, "readiness"), "pendingMicrotasks")
                .as_u64()
                .unwrap_or(0),
            cdp_active_requests: get_field(get_field(&info, "readiness"), "cdpActiveRequests")
                .as_u64()
                .unwrap_or(0),
            cdp_open_streams: get_field(get_field(&info, "readiness"), "cdpOpenStreams")
                .as_u64()
                .unwrap_or(0),
            cdp_seen_requests: get_field(get_field(&info, "readiness"), "cdpSeenRequests")
                .as_u64()
                .unwrap_or(0),
            cdp_request_types: string_array(get_field(
                get_field(&info, "readiness"),
                "cdpRequestTypes",
            )),
            lazy_strategies: string_array(get_field(
                get_field(&info, "readiness"),
                "lazyStrategies",
            )),
            outstanding_lazy_observers: get_field(
                get_field(&info, "readiness"),
                "outstandingLazyObservers",
            )
            .as_u64()
            .unwrap_or(0),
            active_network: Vec::new(),
            policy_changes: string_array(get_field(get_field(&info, "readiness"), "policyChanges")),
            content_elements: get_field(get_field(&info, "readiness"), "contentElements")
                .as_u64()
                .unwrap_or(0),
            control_elements: get_field(get_field(&info, "readiness"), "controlElements")
                .as_u64()
                .unwrap_or(0),
            overlay_elements: get_field(get_field(&info, "readiness"), "overlayElements")
                .as_u64()
                .unwrap_or(0),
            loading_elements: get_field(get_field(&info, "readiness"), "loadingElements")
                .as_u64()
                .unwrap_or(0),
            decorative_elements: get_field(get_field(&info, "readiness"), "decorativeElements")
                .as_u64()
                .unwrap_or(0),
            network_completed_requests: get_field(
                get_field(&info, "readiness"),
                "networkCompletedRequests",
            )
            .as_u64()
            .unwrap_or(0),
            network_failed_requests: get_field(
                get_field(&info, "readiness"),
                "networkFailedRequests",
            )
            .as_u64()
            .unwrap_or(0),
            network_canceled_requests: get_field(
                get_field(&info, "readiness"),
                "networkCanceledRequests",
            )
            .as_u64()
            .unwrap_or(0),
            network_redirects: get_field(get_field(&info, "readiness"), "networkRedirects")
                .as_u64()
                .unwrap_or(0),
            navigation_count: get_field(get_field(&info, "readiness"), "navigationCount")
                .as_u64()
                .unwrap_or(0),
            target_count: get_field(get_field(&info, "readiness"), "targetCount")
                .as_u64()
                .unwrap_or(0),
            frame_target_count: get_field(get_field(&info, "readiness"), "frameTargetCount")
                .as_u64()
                .unwrap_or(0),
            worker_target_count: get_field(get_field(&info, "readiness"), "workerTargetCount")
                .as_u64()
                .unwrap_or(0),
            service_worker_target_count: get_field(
                get_field(&info, "readiness"),
                "serviceWorkerTargetCount",
            )
            .as_u64()
            .unwrap_or(0),
            extension_target_count: get_field(
                get_field(&info, "readiness"),
                "extensionTargetCount",
            )
            .as_u64()
            .unwrap_or(0),
            detached_target_count: get_field(get_field(&info, "readiness"), "detachedTargetCount")
                .as_u64()
                .unwrap_or(0),
            stylesheet_count: get_field(get_field(&info, "readiness"), "stylesheetCount")
                .as_u64()
                .unwrap_or(0),
            stylesheet_order: match get_field(get_field(&info, "readiness"), "stylesheetOrder") {
                json::Value::Array(values) => values
                    .iter()
                    .filter_map(|value| match value {
                        json::Value::String(value) => Some(value.clone()),
                        _ => None,
                    })
                    .collect(),
                _ => Vec::new(),
            },
            stylesheet_details: stylesheet_snapshots(get_field(
                get_field(&info, "readiness"),
                "stylesheetDetails",
            )),
            unreadable_stylesheets: get_field(
                get_field(&info, "readiness"),
                "unreadableStylesheets",
            )
            .as_u64()
            .unwrap_or(0),
            hidden_content: get_field(get_field(&info, "readiness"), "hiddenContent")
                .as_u64()
                .unwrap_or(0),
            hidden_content_samples: string_array(get_field(
                get_field(&info, "readiness"),
                "hiddenContentSamples",
            )),
            hidden_content_bounds: hidden_content_bounds(get_field(
                get_field(&info, "readiness"),
                "hiddenContentBounds",
            )),
            component_finalizations: get_field(
                get_field(&info, "readiness"),
                "componentFinalizations",
            )
            .as_u64()
            .unwrap_or(0),
            activity_quiet_polls: get_field(get_field(&info, "readiness"), "activityQuietPolls")
                .as_u64()
                .unwrap_or(0),
            activity_deadline_ms: get_field(get_field(&info, "readiness"), "activityDeadlineMs")
                .as_u64()
                .unwrap_or(0),
            stable_frames: get_field(get_field(&info, "readiness"), "stableFrames")
                .as_u64()
                .unwrap_or(0),
            layout_shifts: get_field(get_field(&info, "readiness"), "layoutShifts")
                .as_u64()
                .unwrap_or(0),
            visual_capture_count: get_field(get_field(&info, "readiness"), "visualCaptureCount")
                .as_u64()
                .unwrap_or(0),
            visual_stable: get_field(get_field(&info, "readiness"), "visualStable").as_bool(),
            visual_width: get_field(get_field(&info, "readiness"), "visualWidth")
                .as_u64()
                .unwrap_or(0),
            visual_height: get_field(get_field(&info, "readiness"), "visualHeight")
                .as_u64()
                .unwrap_or(0),
            visual_hashes: string_array(get_field(get_field(&info, "readiness"), "visualHashes")),
            visual_layout_stable: get_field(get_field(&info, "readiness"), "visualLayoutStable")
                .as_bool(),
            visual_layout_width: get_field(get_field(&info, "readiness"), "visualLayoutWidth")
                .as_u64()
                .unwrap_or(0),
            visual_layout_height: get_field(get_field(&info, "readiness"), "visualLayoutHeight")
                .as_u64()
                .unwrap_or(0),
        };
        (html, url, title, canvases, readiness)
    } else {
        (
            String::new(),
            fallback_url.to_string(),
            String::new(),
            Vec::new(),
            ReadinessSnapshot::default(),
        )
    }
}

fn parse_response_body(result: &network::responses::GetResponseBodyResponse) -> Option<Vec<u8>> {
    use base64::Engine;

    if result.base64_encoded {
        base64::engine::general_purpose::STANDARD
            .decode(&result.body)
            .ok()
    } else {
        Some(result.body.as_bytes().to_vec())
    }
}

fn is_html(content_type: &str) -> bool {
    let mt = content_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    mt.is_empty() || mt == "text/html" || mt == "application/xhtml+xml"
}

fn chromium_stealth_js() -> &'static str {
    include_str!("../ts/browser/generated/chromium/stealth.js")
}

fn auto_scroll_js() -> &'static str {
    include_str!("../ts/browser/generated/chromium/scroll.js")
}

fn preload_assets_js() -> &'static str {
    include_str!("../ts/browser/generated/preload.js")
}

fn page_fingerprint_js() -> String {
    format!(
        "(() => {{\n{}\nreturn __shadowdriverPageFingerprint({});\n}})()",
        include_str!("../ts/browser/generated/chromium/page_fingerprint.js"),
        MAX_FINGERPRINT_TEXT_BYTES,
    )
}

fn page_serialization_js() -> &'static str {
    include_str!("../ts/browser/generated/chromium/serialize_page.js")
}

/// A protocol float that the caller needs as a non-negative whole number.
///
/// The schema has no integer type, so byte counts and node counts arrive as
/// `f64`. Chromium sends whole numbers; one that is not a non-negative whole
/// number becomes `None`, exactly as it did when this was read out of untyped
/// JSON with `as_u64`.
fn whole_u64(value: f64) -> Option<u64> {
    (value >= 0.0 && value.fract() == 0.0 && value < u64::MAX as f64).then_some(value as u64)
}

fn str(s: &str) -> json::Value {
    json::Value::String(s.to_string())
}

fn num(n: u64) -> json::Value {
    json::Value::Number(json::Number::U64(n))
}

fn boolv(v: bool) -> json::Value {
    json::Value::Bool(v)
}

fn get_field<'a>(v: &'a json::Value, key: &str) -> &'a json::Value {
    match v {
        json::Value::Object(obj) => obj.get(key).unwrap_or(&json::Value::Null),
        _ => &json::Value::Null,
    }
}

fn field_str<'a>(v: &'a json::Value, key: &str) -> Option<&'a str> {
    match v {
        json::Value::Object(obj) => obj.get(key).and_then(val_str),
        _ => None,
    }
}

/// The public metadata recorded for one response.
///
/// The protocol types the status line wider than a status code, so a value that
/// is not a `u16` is reported as 200, exactly as it was when this was read out
/// of untyped JSON.
fn response_metadata(response: &network::types::Response) -> ResponseMetadata {
    ResponseMetadata {
        status: u16::try_from(response.status).unwrap_or(200),
        headers: response_headers(&response.headers),
    }
}

/// The response's headers, which the protocol leaves as a free-form object.
///
/// Non-string header values are dropped: the public shape carries strings, and
/// the wire has no header value that is not one.
fn response_headers(headers: &network::types::Headers) -> Vec<ResponseHeader> {
    let Some(map) = headers.as_map() else {
        return Vec::new();
    };
    map.iter()
        .filter_map(|(name, value)| {
            Some(ResponseHeader {
                name: name.as_str()?.to_string(),
                value: value.as_str()?.to_string(),
            })
        })
        .collect()
}

fn val_str(v: &json::Value) -> Option<&str> {
    match v {
        json::Value::String(s) => Some(s),
        _ => None,
    }
}

fn value_array(v: &json::Value) -> &[json::Value] {
    match v {
        json::Value::Array(values) => values,
        _ => &[],
    }
}

fn string_array(v: &json::Value) -> Vec<String> {
    value_array(v)
        .iter()
        .filter_map(|value| val_str(value).map(str::to_string))
        .collect()
}

fn stylesheet_snapshots(v: &json::Value) -> Vec<StylesheetSnapshot> {
    value_array(v)
        .iter()
        .map(|value| StylesheetSnapshot {
            url: field_str(value, "url").unwrap_or("").to_string(),
            media: field_str(value, "media").unwrap_or("").to_string(),
            disabled: get_field(value, "disabled").as_bool(),
            readable: get_field(value, "readable").as_bool(),
            rule_count: get_field(value, "ruleCount").as_u64().unwrap_or(0),
            order: get_field(value, "order").as_u64().unwrap_or(0),
        })
        .collect()
}

fn hidden_content_bounds(v: &json::Value) -> Vec<HiddenContentBounds> {
    value_array(v)
        .iter()
        .map(|value| HiddenContentBounds {
            selector: field_str(value, "selector").unwrap_or("").to_string(),
            x: get_field(value, "x").as_f64().unwrap_or(0.0),
            y: get_field(value, "y").as_f64().unwrap_or(0.0),
            width: get_field(value, "width").as_f64().unwrap_or(0.0),
            height: get_field(value, "height").as_f64().unwrap_or(0.0),
        })
        .collect()
}

trait JsonValueExt {
    fn as_bool(&self) -> bool;
    fn as_u64(&self) -> Option<u64>;
    fn as_f64(&self) -> Option<f64>;
}

impl JsonValueExt for json::Value {
    fn as_bool(&self) -> bool {
        matches!(self, json::Value::Bool(true))
    }

    fn as_u64(&self) -> Option<u64> {
        match self {
            json::Value::Number(json::Number::U64(n)) => Some(*n),
            json::Value::Number(json::Number::I64(n)) => u64::try_from(*n).ok(),
            json::Value::Number(json::Number::F64(n)) if *n >= 0.0 => Some(*n as u64),
            _ => None,
        }
    }

    fn as_f64(&self) -> Option<f64> {
        match self {
            json::Value::Number(json::Number::F64(n)) => Some(*n),
            json::Value::Number(json::Number::I64(n)) => Some(*n as f64),
            json::Value::Number(json::Number::U64(n)) => Some(*n as f64),
            _ => None,
        }
    }
}

struct ActiveRenderGuard<'a> {
    active: &'a AtomicUsize,
    url: String,
    started: Instant,
}

struct TabCleanupGuard {
    active_tabs: Arc<crate::rt::sync::AsyncMutex<Vec<TabHandle>>>,
    browser_conn: CdpConnection,
    target_id: String,
    close_sem: Arc<Semaphore>,
    disarmed: bool,
}

/// Owns a browser target during startup. It is created immediately after
/// `Target.createTarget` acknowledges allocation and is disarmed only once the
/// returned `TabHandle` has been registered for normal render cleanup.
struct AllocatedTargetGuard {
    browser_conn: CdpConnection,
    target_id: String,
    close_sem: Arc<Semaphore>,
    disarmed: bool,
}

impl AllocatedTargetGuard {
    fn new(browser_conn: CdpConnection, target_id: String, close_sem: Arc<Semaphore>) -> Self {
        Self {
            browser_conn,
            target_id,
            close_sem,
            disarmed: false,
        }
    }

    fn disarm(&mut self) {
        self.disarmed = true;
    }
}

impl Drop for AllocatedTargetGuard {
    fn drop(&mut self) {
        if self.disarmed {
            return;
        }
        let browser_conn = self.browser_conn.clone();
        let target_id = self.target_id.clone();
        let close_sem = Arc::clone(&self.close_sem);
        rt::spawn(async move {
            let Ok(_permit) = close_sem.acquire().await else {
                return;
            };
            let _ = close_target(&browser_conn, &target_id).await;
        });
    }
}

impl TabCleanupGuard {
    fn new(
        active_tabs: Arc<crate::rt::sync::AsyncMutex<Vec<TabHandle>>>,
        browser_conn: CdpConnection,
        target_id: String,
        close_sem: Arc<Semaphore>,
    ) -> Self {
        Self {
            active_tabs,
            browser_conn,
            target_id,
            close_sem,
            disarmed: false,
        }
    }

    async fn cleanup(mut self) {
        lock_async_named(&self.active_tabs, "cleanup.active_tabs")
            .await
            .retain(|active| active.target_id != self.target_id);
        let browser_conn = self.browser_conn.clone();
        let target_id = self.target_id.clone();
        let close_sem = Arc::clone(&self.close_sem);
        rt::spawn(async move {
            let Ok(_permit) = close_sem.acquire().await else {
                return;
            };
            let _ = close_target(&browser_conn, &target_id).await;
        });
        self.disarmed = true;
    }
}

impl Drop for TabCleanupGuard {
    fn drop(&mut self) {
        if self.disarmed {
            return;
        }
        let active_tabs = Arc::clone(&self.active_tabs);
        let browser_conn = self.browser_conn.clone();
        let target_id = self.target_id.clone();
        let close_sem = Arc::clone(&self.close_sem);
        rt::spawn(async move {
            lock_async_named(&active_tabs, "cleanup.active_tabs")
                .await
                .retain(|active| active.target_id != target_id);
            let Ok(_permit) = close_sem.acquire().await else {
                return;
            };
            let _ = close_target(&browser_conn, &target_id).await;
        });
    }
}

/// `Target.closeTarget` on the browser-control connection, addressed by id.
pub(crate) async fn close_target(conn: &CdpConnection, target_id: &str) -> Result<(), CdpError> {
    target::methods::CloseTarget::new(target::types::TargetID::new(target_id.to_owned()))
        .send(conn.transport())
        .await
        .map(|_| ())
}

impl<'a> ActiveRenderGuard<'a> {
    fn new(active: &'a AtomicUsize, url: &str) -> Self {
        let now_active = active.fetch_add(1, Ordering::Relaxed) + 1;
        tracing::debug!(url, active = now_active, "chromium render start");
        ActiveRenderGuard {
            active,
            url: url.to_string(),
            started: Instant::now(),
        }
    }
}

impl Drop for ActiveRenderGuard<'_> {
    fn drop(&mut self) {
        let now_active = self.active.fetch_sub(1, Ordering::Relaxed) - 1;
        tracing::debug!(
            url = %self.url,
            active = now_active,
            elapsed_ms = self.started.elapsed().as_millis(),
            "chromium render finish"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cdp::testkit::{FakePeer, Handshake};

    #[test]
    fn a_request_ends_in_every_session_that_announced_it() {
        let request = |resource_type: &str| ActiveRequest {
            url: "https://frame.example/".to_owned(),
            resource_type: resource_type.to_owned(),
            started: Instant::now(),
            frame_id: None,
            document_url: None,
            initiator: None,
        };
        let active = Mutex::new(FxHashMap::default());
        {
            let mut active = active.lock().unwrap();
            active.insert(ResponseKey::new("parent", "frame-loader"), request("Document"));
            active.insert(ResponseKey::new("parent", "image"), request("Image"));
        }

        assert!(end_request(&active, &ResponseKey::new("frame", "frame-loader")).is_none());
        let left: Vec<String> = active
            .lock()
            .unwrap()
            .keys()
            .map(|key| key.request_id.clone())
            .collect();
        assert_eq!(left, ["image"]);

        let ended = end_request(&active, &ResponseKey::new("parent", "image")).unwrap();
        assert_eq!(ended.resource_type, "Image");
        assert!(active.lock().unwrap().is_empty());
    }

    fn child_setup_commands(identity_mode: crate::BrowserIdentityMode) -> Vec<deser_value::Value> {
        let peer = FakePeer::start(Handshake::Valid);
        let conn = async_io::block_on(async {
            let connection = CdpConnection::connect(peer.url())
                .await
                .expect("connect to fake CDP peer");
            assert_eq!(
                peer.handshake().await,
                "GET /devtools/browser/fake HTTP/1.1"
            );
            connection
        });
        let transport = conn.transport().clone();
        let setup = ChildSessionSetup {
            worker_target: false,
            identity_mode,
            user_agent: "legacy-agent".to_owned(),
            locale: "fr-FR".to_owned(),
            timezone_id: "Europe/Paris".to_owned(),
            stealth: true,
            has_network_request_policy: false,
            load_deferred_before_frames: false,
        };
        let hooks = vec![ScriptHook {
            id: "caller-hook".to_owned(),
            phase: HookPhase::DocumentStart,
            source: "() => { window.callerHook = true; }".to_owned(),
            failure_policy: crate::HookFailurePolicy::Continue,
        }];
        let mut live = FxHashSet::default();
        live.insert("session-child".to_string());
        let sessions = Mutex::new(live);
        let operation = rt::spawn(async move {
            prepare_child_session(
                &sessions,
                conn.transport(),
                "session-child",
                &setup,
                &hooks,
            )
            .await
        });
        let count = if identity_mode == crate::BrowserIdentityMode::Emulated {
            11
        } else {
            7
        };
        let commands = async_io::block_on(async {
            let mut commands = Vec::with_capacity(count);
            for _ in 0..count {
                let request = peer.read_text().await;
                let command: deser_value::Value = deser_json::from_str(&request).unwrap();
                let response = if command["method"] == "Page.addScriptToEvaluateOnNewDocument" {
                    deser_value::value!({"identifier": "script"})
                } else {
                    deser_value::value!({})
                };
                let id = command["id"].as_u64().expect("command id");
                peer.reply(id, response).await;
                commands.push(command);
            }
            operation
                .await
                .expect("child setup task")
                .expect("child setup succeeds");
            commands
        });
        transport.close();
        async_io::block_on(transport.closed());
        commands
    }

    #[test]
    fn child_session_gone_matches_dead_targets() {
        let mut live = FxHashSet::default();
        live.insert("child".to_string());
        let sessions = Mutex::new(live);
        assert!(child_session_gone(
            &sessions,
            "other",
            &CdpError::protocol("boom", Some(-32000), None),
        ));
        for kind in [CdpErrorKind::SessionClosed, CdpErrorKind::Closed] {
            assert!(child_session_gone(
                &sessions,
                "child",
                &CdpError::new(kind, "gone"),
            ));
        }
        for message in ["No session with given id", "No target with given id"] {
            assert!(child_session_gone(
                &sessions,
                "child",
                &CdpError::protocol(message, Some(-32000), None),
            ));
        }
        assert!(!child_session_gone(
            &sessions,
            "child",
            &CdpError::protocol("boom", Some(-32000), None),
        ));
        assert!(!child_session_gone(
            &sessions,
            "child",
            &CdpError::new(CdpErrorKind::Timeout, "slow"),
        ));
    }

    #[test]
    fn locale_already_overridden_accepts_only_that_protocol_answer() {
        let message = "Another locale override is already in effect";
        assert!(locale_already_overridden(&CdpError::protocol(message, Some(-32000), None)));
        assert!(!locale_already_overridden(&CdpError::protocol(
            "Invalid locale name",
            Some(-32000),
            None
        )));
        assert!(!locale_already_overridden(&CdpError::new(CdpErrorKind::Timeout, message)));
    }

    /// Chromium detaches a page session when its target closes. The failure is page-scoped — the
    /// connection and browser are healthy — so it must classify as a transient
    /// page retry, never as `ConnectionDead` infrastructure that opens Grab's
    /// browser circuit.
    #[test]
    fn detached_page_session_is_a_transient_page_failure() {
        let detached = CdpError::new(
            CdpErrorKind::SessionClosed,
            "Runtime.evaluate failed: CDP session ABC123 was detached",
        );
        let error = BrowserError::from(detached);
        assert!(
            matches!(error, BrowserError::Protocol { .. }),
            "detached session must not be a dead connection: {error:?}"
        );
        assert!(!error.is_infrastructure());
        assert!(error.is_transient_render_error());
        assert!(is_page_target_detach_failure(&error));
        assert!(!is_transient_document_navigation_failure(&error));
    }

    #[test]
    fn child_setup_failure_on_live_target_fails_render() {
        async_io::block_on(async {
            let peer = FakePeer::start(Handshake::Valid);
            let conn = CdpConnection::connect(peer.url()).await.unwrap();
            peer.handshake().await;
            let transport = conn.transport().clone();
            let setup = ChildSessionSetup {
                worker_target: false,
                identity_mode: crate::BrowserIdentityMode::Emulated,
                user_agent: "legacy-agent".into(),
                locale: "en-US".into(),
                timezone_id: "UTC".into(),
                stealth: false,
                has_network_request_policy: true,
                load_deferred_before_frames: true,
            };
            let mut live = FxHashSet::default();
            live.insert("session-child".to_string());
            let sessions = Mutex::new(live);
            let operation = rt::spawn(async move {
                prepare_child_session(&sessions, conn.transport(), "session-child", &setup, &[])
                    .await
            });
            let request = peer.read_text().await;
            let command: deser_value::Value = deser_json::from_str(&request).unwrap();
            assert_eq!(command["method"], "Page.enable");
            let id = command["id"].as_u64().expect("command id");
            peer.reply_error(id, -32000, "boom").await;
            let result = operation.await.expect("child setup task");
            let error = result.expect_err("live setup failure must fail the render");
            assert!(
                matches!(error, BrowserError::Protocol { .. }),
                "unexpected error: {error:?}"
            );
            let stray = rt::timeout(Duration::from_millis(200), peer.read_text()).await;
            assert!(stray.is_err(), "failed setup must stop before release");
            transport.close();
            transport.closed().await;
        });
    }

    async fn reply_to_next_command(peer: &FakePeer, method: &str, expression: &str) -> u64 {
        let request = peer.read_text().await;
        let command: deser_value::Value = deser_json::from_str(&request).unwrap();
        assert_eq!(command["method"], method);
        assert!(
            command["params"]["expression"]
                .as_str()
                .is_some_and(|sent| sent.contains(expression)),
            "unexpected expression in {request}"
        );
        command["id"].as_u64().expect("command id")
    }

    #[test]
    fn awaited_step_reruns_once_on_the_document_that_replaced_it() {
        async_io::block_on(async {
            let peer = FakePeer::start(Handshake::Valid);
            let conn = CdpConnection::connect(peer.url()).await.unwrap();
            peer.handshake().await;
            let transport = conn.transport().clone();
            let operation = rt::spawn(async move {
                let trace = DebugTrace::new("http://fixture.test/", None);
                eval_await_across_navigation(&conn, "session", "step()", &trace, "test").await
            });
            let id = reply_to_next_command(&peer, "Runtime.evaluate", "step()").await;
            peer.reply_error(id, -32000, "Inspected target navigated or closed")
                .await;
            for state in ["loading", "complete"] {
                let id = reply_to_next_command(&peer, "Runtime.evaluate", "document.readyState").await;
                peer.reply(
                    id,
                    deser_value::value!({"result": {"type": "string", "value": state}}),
                )
                .await;
            }
            let id = reply_to_next_command(&peer, "Runtime.evaluate", "step()").await;
            peer.reply(id, deser_value::value!({"result": {"type": "undefined"}}))
                .await;
            operation
                .await
                .expect("step task")
                .expect("the rerun on the replacement document succeeds");
            transport.close();
            transport.closed().await;
        });
    }

    #[test]
    fn awaited_step_fails_when_the_rerun_is_replaced_again() {
        async_io::block_on(async {
            let peer = FakePeer::start(Handshake::Valid);
            let conn = CdpConnection::connect(peer.url()).await.unwrap();
            peer.handshake().await;
            let transport = conn.transport().clone();
            let operation = rt::spawn(async move {
                let trace = DebugTrace::new("http://fixture.test/", None);
                eval_await_across_navigation(&conn, "session", "step()", &trace, "test").await
            });
            let id = reply_to_next_command(&peer, "Runtime.evaluate", "step()").await;
            peer.reply_error(id, -32000, "Inspected target navigated or closed")
                .await;
            let id = reply_to_next_command(&peer, "Runtime.evaluate", "document.readyState").await;
            peer.reply(
                id,
                deser_value::value!({"result": {"type": "string", "value": "complete"}}),
            )
            .await;
            let id = reply_to_next_command(&peer, "Runtime.evaluate", "step()").await;
            peer.reply_error(id, -32000, "Inspected target navigated or closed")
                .await;
            let error = operation
                .await
                .expect("step task")
                .expect_err("a second replacement is not retried");
            assert!(is_inspected_target_navigated(&error), "{error:?}");
            let stray = rt::timeout(Duration::from_millis(200), peer.read_text()).await;
            assert!(stray.is_err(), "the step runs at most twice");
            transport.close();
            transport.closed().await;
        });
    }

    #[test]
    fn awaited_step_is_not_rerun_for_an_unrelated_error() {
        async_io::block_on(async {
            let peer = FakePeer::start(Handshake::Valid);
            let conn = CdpConnection::connect(peer.url()).await.unwrap();
            peer.handshake().await;
            let transport = conn.transport().clone();
            let operation = rt::spawn(async move {
                let trace = DebugTrace::new("http://fixture.test/", None);
                eval_await_across_navigation(&conn, "session", "step()", &trace, "test").await
            });
            let id = reply_to_next_command(&peer, "Runtime.evaluate", "step()").await;
            peer.reply_error(id, -32000, "boom").await;
            let error = operation
                .await
                .expect("step task")
                .expect_err("an unrelated protocol error is returned as is");
            assert_eq!(error.message(), "boom");
            let stray = rt::timeout(Duration::from_millis(200), peer.read_text()).await;
            assert!(stray.is_err(), "no readiness poll or rerun follows");
            transport.close();
            transport.closed().await;
        });
    }

    #[test]
    fn awaited_step_keeps_the_original_failure_when_the_target_is_gone() {
        async_io::block_on(async {
            let peer = FakePeer::start(Handshake::Valid);
            let conn = CdpConnection::connect(peer.url()).await.unwrap();
            peer.handshake().await;
            let transport = conn.transport().clone();
            let operation = rt::spawn(async move {
                let trace = DebugTrace::new("http://fixture.test/", None);
                eval_await_across_navigation(&conn, "session", "step()", &trace, "test").await
            });
            let id = reply_to_next_command(&peer, "Runtime.evaluate", "step()").await;
            peer.reply_error(id, -32000, "Inspected target navigated or closed")
                .await;
            let id = reply_to_next_command(&peer, "Runtime.evaluate", "document.readyState").await;
            peer.reply_error(id, -32000, "No target with given id").await;
            let error = operation
                .await
                .expect("step task")
                .expect_err("a closed target keeps the original failure");
            assert!(is_inspected_target_navigated(&error), "{error:?}");
            let stray = rt::timeout(Duration::from_millis(200), peer.read_text()).await;
            assert!(stray.is_err(), "a closed target is not retried");
            transport.close();
            transport.closed().await;
        });
    }

    #[test]
    fn child_setup_destroyed_target_succeeds() {
        async_io::block_on(async {
            let peer = FakePeer::start(Handshake::Valid);
            let conn = CdpConnection::connect(peer.url()).await.unwrap();
            peer.handshake().await;
            let transport = conn.transport().clone();
            let setup = ChildSessionSetup {
                worker_target: false,
                identity_mode: crate::BrowserIdentityMode::Emulated,
                user_agent: "legacy-agent".into(),
                locale: "en-US".into(),
                timezone_id: "UTC".into(),
                stealth: true,
                has_network_request_policy: true,
                load_deferred_before_frames: true,
            };
            let mut live = FxHashSet::default();
            live.insert("session-child".to_string());
            let sessions = Mutex::new(live);
            let operation = rt::spawn(async move {
                prepare_child_session(&sessions, conn.transport(), "session-child", &setup, &[])
                    .await
            });
            for _ in 0..11 {
                let request = peer.read_text().await;
                let command: deser_value::Value = deser_json::from_str(&request).unwrap();
                let id = command["id"].as_u64().expect("command id");
                peer
                    .reply_error(id, -32000, "No session with given id")
                    .await;
            }
            operation
                .await
                .expect("child setup task")
                .expect("destroyed target is not a failure");
            transport.close();
            transport.closed().await;
        });
    }

    #[test]
    fn child_setup_detached_session_succeeds() {
        async_io::block_on(async {
            let peer = FakePeer::start(Handshake::Valid);
            let conn = CdpConnection::connect(peer.url()).await.unwrap();
            peer.handshake().await;
            let transport = conn.transport().clone();
            let setup = ChildSessionSetup {
                worker_target: false,
                identity_mode: crate::BrowserIdentityMode::Emulated,
                user_agent: "legacy-agent".into(),
                locale: "en-US".into(),
                timezone_id: "UTC".into(),
                stealth: true,
                has_network_request_policy: true,
                load_deferred_before_frames: true,
            };
            let mut live = FxHashSet::default();
            live.insert("session-child".to_string());
            let sessions = Mutex::new(live);
            let operation = rt::spawn(async move {
                prepare_child_session(&sessions, conn.transport(), "session-child", &setup, &[])
                    .await
            });
            let request = peer.read_text().await;
            let command: deser_value::Value = deser_json::from_str(&request).unwrap();
            let id = command["id"].as_u64().expect("command id");
            peer
                .send_event(
                    "Target.detachedFromTarget",
                    None,
                    deser_value::value!({"sessionId": "session-child", "targetId": "child"}),
                )
                .await;
            peer.reply_error(id, -32000, "boom").await;
            operation
                .await
                .expect("child setup task")
                .expect("detached target is not a failure");
            transport.close();
            transport.closed().await;
        });
    }

    #[test]
    fn paused_service_worker_queues_setup_before_releasing_startup() {
        async_io::block_on(async {
            let peer = FakePeer::start(Handshake::Valid);
            let conn = CdpConnection::connect(peer.url()).await.unwrap();
            peer.handshake().await;
            let transport = conn.transport().clone();
            let setup = ChildSessionSetup {
                worker_target: true,
                identity_mode: crate::BrowserIdentityMode::Emulated,
                user_agent: "legacy-agent".into(),
                locale: "en-US".into(),
                timezone_id: "UTC".into(),
                stealth: true,
                has_network_request_policy: false,
                load_deferred_before_frames: true,
            };
            let mut live = FxHashSet::default();
            live.insert("service-worker".to_string());
            let sessions = Mutex::new(live);
            let operation = rt::spawn(async move {
                prepare_child_session(&sessions, conn.transport(), "service-worker", &setup, &[])
                    .await
            });
            let mut pending = Vec::new();
            let mut methods = Vec::new();
            for _ in 0..5 {
                let text = rt::timeout(Duration::from_secs(1), peer.read_text())
                    .await
                    .unwrap_or_else(|_| {
                        panic!(
                            "service worker setup must not wait for a renderer reply before release"
                        )
                    });
                let command: deser_value::Value = deser_json::from_str(&text).unwrap();
                let method = command["method"].as_str().unwrap();
                let id = command["id"].as_u64().unwrap();
                methods.push(method.to_owned());
                if method == "Runtime.runIfWaitingForDebugger" {
                    for pending_id in pending.drain(..) {
                        peer.reply(pending_id, deser_value::value!({})).await;
                    }
                    peer.reply(id, deser_value::value!({})).await;
                } else if method == "Target.setAutoAttach" {
                    peer.reply(id, deser_value::value!({})).await;
                } else {
                    pending.push(id);
                }
            }
            operation.await.unwrap().unwrap();
            let release = methods
                .iter()
                .position(|method| method == "Runtime.runIfWaitingForDebugger")
                .unwrap();
            for method in [
                "Runtime.enable",
                "Network.enable",
                "Network.setUserAgentOverride",
            ] {
                assert!(
                    methods
                        .iter()
                        .position(|candidate| candidate == method)
                        .unwrap()
                        < release
                );
            }
            transport.close();
            transport.closed().await;
        });
    }

    fn ownership_test_pool(profile: PathBuf, child: process::BrowserChild) -> Pool {
        let pid = child.id();
        Pool {
            bctl: Mutex::new(None),
            opts: Options {
                backend: None,
                common: BrowserCommonOptions {
                    instrumentation: crate::BrowserInstrumentation::InstrumentedCapture,
                    native_compatibility: crate::NativeCompatibilityMode::Disabled,
                    identity_mode: crate::BrowserIdentityMode::Emulated,
                    headless: true,
                    workers: 1,
                    settle: Duration::from_secs(1),
                    render_timeout: Duration::from_secs(30),
                    scroll: false,
                    locale: "en-US".to_string(),
                    timezone_id: "America/Los_Angeles".to_string(),
                    load_deferred_before_frames: true,
                    document_start_hooks: Vec::new(),
                    pre_capture_hooks: Vec::new(),
                    http_only: false,
                    collect_assets: true,
                    body_concurrency_per_tab: 2,
                    ignored_target_url_prefixes: Vec::new(),
                    tab_jitter: Duration::ZERO,
                    visual_stability: crate::VisualStabilityMode::LayoutOnly,
                    visual_stability_tolerance_bytes: 0,
                },
                binary: PathBuf::from("unused"),
                profile_dir: profile.clone(),
                control_url: None,
                fresh_browser: true,
                extensions: Vec::new(),
                stealth: false,
                debug_trace_dir: None,
                user_agent: String::new(),
                startup_environment: None,
            },
            sem: Arc::new(Semaphore::new(1)),
            get_body_sem: Arc::new(Semaphore::new(1)),
            tab_connect_sem: Arc::new(Semaphore::new(1)),
            tab_close_sem: Arc::new(Semaphore::new(1)),
            tab_startup_metrics: Arc::new(TabStartupMetrics::new(1)),
            cdp_metrics: Arc::new(CdpMetricsRegistry::default()),
            active_tabs: Arc::new(rt::sync::AsyncMutex::new(Vec::new())),
            active_tab_high_water: Arc::new(AtomicUsize::new(0)),
            state: Arc::new(rt::sync::AsyncMutex::new(BrowserState {
                conn: None,
                browser_ws_url: String::new(),
                child: Some(child),
                control_url: String::new(),
                owns_browser: true,
                generation: 0,
                provenance: None,
            })),
            termination: Mutex::new(None),
            provenance_by_generation: Mutex::new(FxHashMap::default()),
            active: AtomicUsize::new(0),
            terminated: AtomicBool::new(false),
            emergency: Arc::new(EmergencyTermination {
                pid: AtomicU32::new(pid),
                owns_browser: AtomicBool::new(true),
                stopping: AtomicBool::new(false),
            }),
        }
    }

    #[test]
    fn cancelled_browser_state_initialization_reaps_child() {
        let profile = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join(".work/tmp")
            .join(format!("shadowdriver-state-cancel-{}", std::process::id()));
        std::fs::create_dir_all(&profile).unwrap();
        let child = process::BrowserChild::new(
            Command::new("sleep")
                .arg("60")
                .process_group(0)
                .spawn()
                .unwrap(),
            profile.clone(),
        );
        let pid = child.id();
        process::save_browser_pid(&profile, pid);
        let state = BrowserState {
            conn: None,
            browser_ws_url: String::new(),
            child: Some(child),
            control_url: String::new(),
            owns_browser: true,
            generation: 0,
            provenance: None,
        };
        let reaped = async_io::block_on(async {
            let mut initializing = Box::pin(async move {
                let state = state;
                futures_lite::future::pending::<()>().await;
                state
            });
            assert!(
                futures_lite::future::poll_once(&mut initializing)
                    .await
                    .is_none()
            );
            drop(initializing);
            process::wait_for_browser_cleanup(&profile).await;
            rustix::process::test_kill_process(rustix::process::Pid::from_raw(pid as i32).unwrap())
                .is_err()
                && !profile.join("browser-pid").exists()
        });
        std::fs::remove_dir_all(profile).unwrap();
        assert!(reaped, "cancelled state initialization abandoned its child");
    }

    #[test]
    fn cancelled_pool_termination_can_be_awaited_again() {
        let profile = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join(".work/tmp")
            .join(format!("shadowdriver-pool-cancel-{}", std::process::id()));
        std::fs::create_dir_all(&profile).unwrap();
        let child = process::BrowserChild::new(
            Command::new("sleep")
                .arg("60")
                .process_group(0)
                .spawn()
                .unwrap(),
            profile.clone(),
        );
        let pid = child.id();
        process::save_browser_pid(&profile, pid);
        let pool = ownership_test_pool(profile.clone(), child);
        let reaped = async_io::block_on(async {
            let held = pool.active_tabs.lock().await;
            let mut closing = Box::pin(pool.terminate());
            assert!(
                futures_lite::future::poll_once(&mut closing)
                    .await
                    .is_none()
            );
            drop(closing);
            drop(held);
            pool.terminate().await;
            rustix::process::test_kill_process(rustix::process::Pid::from_raw(pid as i32).unwrap())
                .is_err()
                && !profile.join("browser-pid").exists()
        });
        drop(pool);
        std::fs::remove_dir_all(profile).unwrap();
        assert!(reaped, "cancelled pool termination abandoned its child");
    }

    #[test]
    fn dropped_pool_keeps_teardown_until_child_is_reaped() {
        let profile = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join(".work/tmp")
            .join(format!("shadowdriver-pool-drop-{}", std::process::id()));
        std::fs::create_dir_all(&profile).unwrap();
        let child = process::BrowserChild::new(
            Command::new("sleep")
                .arg("60")
                .process_group(0)
                .spawn()
                .unwrap(),
            profile.clone(),
        );
        let pid = child.id();
        process::save_browser_pid(&profile, pid);
        std::fs::write(profile.join("SingletonLock"), "owned").unwrap();
        let pool = ownership_test_pool(profile.clone(), child);
        async_io::block_on(async {
            let state = pool.state.clone();
            let held = state.lock().await;
            let worker = pool.start_termination();
            drop(pool);
            // Drop must finish even while the worker cannot take the state.
            assert!(held.child.is_some());
            drop(held);
            let mut task = worker.lock().await;
            task.as_mut().unwrap().await.unwrap();
            *task = None;
        });
        assert!(
            rustix::process::test_kill_process(rustix::process::Pid::from_raw(pid as i32).unwrap())
                .is_err()
        );
        assert!(!profile.join("browser-pid").exists());
        assert!(!profile.join("SingletonLock").exists());
        std::fs::remove_dir_all(profile).unwrap();
    }

    #[test]
    fn external_browser_termination_preserves_process_and_profile() {
        let profile = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join(".work/tmp")
            .join(format!("shadowdriver-pool-external-{}", std::process::id()));
        std::fs::create_dir_all(&profile).unwrap();
        let child = process::BrowserChild::new(
            Command::new("sleep")
                .arg("60")
                .process_group(0)
                .spawn()
                .unwrap(),
            profile.clone(),
        );
        let pid = child.id();
        process::save_browser_pid(&profile, pid);
        std::fs::write(profile.join("SingletonLock"), "owned").unwrap();
        let mut pool = ownership_test_pool(profile.clone(), child);
        pool.opts.control_url = Some("ws://external".into());
        let child = async_io::block_on(async {
            let child = {
                let mut state = pool.state.lock().await;
                state.owns_browser = false;
                state.child.take().unwrap()
            };
            pool.terminate().await;
            child
        });
        let survived =
            rustix::process::test_kill_process(rustix::process::Pid::from_raw(pid as i32).unwrap())
                .is_ok()
                && profile.join("browser-pid").exists()
                && profile.join("SingletonLock").exists();
        drop(pool);
        async_io::block_on(child.terminate());
        std::fs::remove_dir_all(profile).unwrap();
        assert!(survived, "pool terminated an externally owned browser");
    }

    #[test]
    fn completed_main_document_wins_over_later_document_failure() {
        assert!(!document_navigation_failed(true, true));
        assert!(document_navigation_failed(false, true));
        assert!(!document_navigation_failed(false, false));
    }

    #[test]
    fn root_session_only_accepts_its_own_events() {
        let sessions = Mutex::new(FxHashSet::from_iter(["render-session".to_string()]));

        assert!(tracked_session(&sessions, Some("render-session")));
        assert!(!tracked_session(&sessions, Some("other-tab-session")));
        assert!(!tracked_session(&sessions, None));
    }

    #[test]
    fn test_parse_browser_ws_url() {
        let ws = parse_browser_ws_url(
            r#"{"Browser":"Chrome","webSocketDebuggerUrl":"ws://127.0.0.1:9222/devtools/browser/abc"}"#,
        )
        .unwrap();
        assert_eq!(ws, "ws://127.0.0.1:9222/devtools/browser/abc");
    }

    #[test]
    fn test_chromium_args_keep_sandbox() {
        let args = chromium_args(
            Path::new("/tmp/profile"),
            9222,
            true,
            false,
            &[],
            false,
            crate::BrowserIdentityMode::Emulated,
            false,
        );
        assert!(args.contains(&"--headless=new".to_string()));
        assert!(args.contains(&"--remote-debugging-port=9222".to_string()));
        assert!(args.contains(&"--user-data-dir=/tmp/profile".to_string()));
        assert_eq!(
            args.contains(&"--use-mock-keychain".to_string()),
            cfg!(target_os = "macos")
        );
        assert!(args.contains(&"--disable-extensions".to_string()));
        assert!(!args.iter().any(|arg| arg == "--no-sandbox"));
    }

    #[test]
    fn test_chromium_args_no_sandbox_opt_in() {
        let args = chromium_args(
            Path::new("/tmp/profile"),
            9222,
            true,
            false,
            &[],
            false,
            crate::BrowserIdentityMode::Emulated,
            true,
        );
        assert!(args.iter().any(|arg| arg == "--no-sandbox"));
    }

    #[test]
    fn chromium_args_match_shared_launch_fixture() {
        unsafe {
            std::env::remove_var("SHADOWDRIVER_RENDERER_PROCESS_LIMIT");
        }
        let fixture: deser_value::Value = deser_json::from_str(include_str!(
            "../tests/fixtures/chromium_launch_args.json"
        ))
        .expect("launch args fixture parses");
        let profile = Path::new(
            fixture["profile_dir"]
                .as_str()
                .expect("fixture profile_dir"),
        );
        let port = fixture["port"].as_u64().expect("fixture port") as u16;
        let cases = fixture["cases"].as_seq().expect("fixture cases");
        assert!(!cases.is_empty(), "launch args fixture has no cases");
        for case in cases {
            let identity = match case["identity_mode"].as_str() {
                Some("browser_native") => crate::BrowserIdentityMode::BrowserNative,
                _ => crate::BrowserIdentityMode::Emulated,
            };
            let extensions: Vec<std::path::PathBuf> = case["extensions"]
                .as_seq()
                .expect("fixture extensions")
                .iter()
                .map(|extension| {
                    std::path::PathBuf::from(extension.as_str().expect("extension path"))
                })
                .collect();
            let actual = chromium_args_for_platform(
                profile,
                port,
                case["headless"].as_bool().expect("fixture headless"),
                case["http_only"].as_bool().expect("fixture http_only"),
                &extensions,
                case["keep_browser_extensions"]
                    .as_bool()
                    .expect("fixture keep_browser_extensions"),
                identity,
                case["platform"].as_str().expect("fixture platform") == "macos",
                case["no_sandbox"]
                    .as_bool()
                    .expect("fixture no_sandbox"),
            );
            let expected: Vec<String> = case["args"]
                .as_seq()
                .expect("fixture args")
                .iter()
                .map(|arg| arg.as_str().expect("fixture arg").to_string())
                .collect();
            assert_eq!(
                actual,
                expected,
                "launch args diverged for case {}",
                case["name"].as_str().unwrap_or("?")
            );
        }
    }

    #[test]
    fn browser_native_macos_args_preserve_browser_owned_capabilities() {
        let args = chromium_args_for_platform(
            Path::new("/tmp/profile"),
            9222,
            true,
            false,
            &[],
            false,
            crate::BrowserIdentityMode::BrowserNative,
            true,
            false,
        );
        for forbidden in [
            "--disable-gpu",
            "--disable-blink-features=AutomationControlled",
            "--allow-running-insecure-content",
        ] {
            assert!(!args.iter().any(|arg| arg == forbidden), "{forbidden}");
        }
        assert!(args.iter().any(|arg| arg == "--use-mock-keychain"));
        assert!(args.iter().any(|arg| arg == "--window-size=1920,1080"));

        let emulated = chromium_args_for_platform(
            Path::new("/tmp/profile"),
            9222,
            true,
            false,
            &[],
            false,
            crate::BrowserIdentityMode::Emulated,
            true,
            false,
        );
        for preserved in [
            "--disable-gpu",
            "--disable-blink-features=AutomationControlled",
            "--use-mock-keychain",
            "--allow-running-insecure-content",
        ] {
            assert!(emulated.iter().any(|arg| arg == preserved), "{preserved}");
        }

        let linux_native = chromium_args_for_platform(
            Path::new("/tmp/profile"),
            9222,
            true,
            false,
            &[],
            false,
            crate::BrowserIdentityMode::BrowserNative,
            false,
            false,
        );
        for preserved in [
            "--disable-gpu",
            "--disable-blink-features=AutomationControlled",
            "--allow-running-insecure-content",
        ] {
            assert!(
                linux_native.iter().any(|arg| arg == preserved),
                "{preserved}"
            );
        }
        assert!(!linux_native.iter().any(|arg| arg == "--use-mock-keychain"));
    }

    #[test]
    fn browser_identity_mode_controls_child_overrides_and_keeps_capture_scripts() {
        let native = child_setup_commands(crate::BrowserIdentityMode::BrowserNative);
        let native_methods = native
            .iter()
            .filter_map(|command| command["method"].as_str())
            .collect::<Vec<_>>();
        for command in [
            "Network.setUserAgentOverride",
            "Emulation.setTimezoneOverride",
            "Emulation.setLocaleOverride",
        ] {
            assert!(!native_methods.contains(&command), "{command}");
        }
        assert_eq!(
            native_methods
                .iter()
                .filter(|method| **method == "Page.addScriptToEvaluateOnNewDocument")
                .count(),
            2
        );
        let native_sources = native
            .iter()
            .filter(|command| command["method"] == "Page.addScriptToEvaluateOnNewDocument")
            .map(|command| command["params"]["source"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(native_sources[0], crate::document_start_js());
        assert_eq!(native_sources[1], "() => { window.callerHook = true; }");
        assert!(native_methods.contains(&"Target.setAutoAttach"));
        assert!(native_methods.contains(&"Runtime.runIfWaitingForDebugger"));

        let emulated = child_setup_commands(crate::BrowserIdentityMode::Emulated);
        let emulated_methods = emulated
            .iter()
            .filter_map(|command| command["method"].as_str())
            .collect::<Vec<_>>();
        for command in [
            "Network.setUserAgentOverride",
            "Emulation.setTimezoneOverride",
            "Emulation.setLocaleOverride",
        ] {
            assert!(emulated_methods.contains(&command), "{command}");
        }
        assert!(emulated.iter().any(|command| {
            command["method"] == "Page.addScriptToEvaluateOnNewDocument"
                && command["params"]["source"] == chromium_stealth_js()
        }));
    }

    #[test]
    fn browser_native_provenance_reports_only_effective_identity_settings() {
        let peer = FakePeer::start(Handshake::Valid);
        let conn = async_io::block_on(async {
            let connection = CdpConnection::connect(peer.url())
                .await
                .expect("connect to fake CDP peer");
            assert_eq!(
                peer.handshake().await,
                "GET /devtools/browser/fake HTTP/1.1"
            );
            connection
        });
        let transport = conn.transport().clone();
        let policy = BrowserLaunchPolicy {
            instrumentation: crate::BrowserInstrumentation::InstrumentedCapture,
            native_compatibility: crate::NativeCompatibilityMode::Disabled,
            headless: true,
            http_only: false,
            identity_mode: crate::BrowserIdentityMode::BrowserNative,
            stealth: false,
            user_agent: String::new(),
            locale: String::new(),
            timezone_id: String::new(),
            load_deferred_before_frames: true,
            collect_assets: true,
            viewport_width: CAPTURE_VIEWPORT_WIDTH,
            viewport_height: 947,
        };
        let operation = rt::spawn(async move {
            browser_provenance_for_connection(&conn, 1, &policy, Vec::new(), Vec::new()).await
        });
        let result = async_io::block_on(async {
            let version = peer.read_text().await;
            let command: deser_value::Value = deser_json::from_str(&version).unwrap();
            assert_eq!(command["method"], "Browser.getVersion");
            peer.reply(
                command["id"].as_u64().expect("command id"),
                deser_value::value!({
                    "product": "Chromium/test",
                    "revision": "revision-test",
                    "protocolVersion": "1.3",
                    "userAgent": "Chromium native agent",
                    "jsVersion": "test-js"
                }),
            )
            .await;

            let targets = peer.read_text().await;
            let command: deser_value::Value = deser_json::from_str(&targets).unwrap();
            assert_eq!(command["method"], "Target.getTargets");
            peer.reply(
                command["id"].as_u64().expect("command id"),
                deser_value::value!({"targetInfos": []}),
            )
            .await;
            operation.await.expect("provenance task")
        });
        transport.close();
        async_io::block_on(transport.closed());
        let provenance = result.expect("native provenance");
        assert_eq!(
            provenance.identity_mode,
            crate::BrowserIdentityMode::BrowserNative
        );
        assert_eq!(provenance.user_agent, "Chromium native agent");
        assert_eq!(provenance.locale, None);
        assert_eq!(provenance.timezone, None);
    }

    #[test]
    fn test_chromium_args_load_extensions_when_configured() {
        let extensions = vec![PathBuf::from("/tmp/ext-a"), PathBuf::from("/tmp/ext-b")];
        let args = chromium_args(
            Path::new("/tmp/profile"),
            9222,
            true,
            false,
            &extensions,
            false,
            crate::BrowserIdentityMode::Emulated,
            false,
        );
        assert!(!args.iter().any(|arg| arg == "--disable-extensions"));
        assert!(
            !args
                .iter()
                .any(|arg| arg == "--disable-background-networking")
        );
        assert!(
            !args
                .iter()
                .any(|arg| arg == "--disable-component-extensions-with-background-pages")
        );
        assert!(!args.iter().any(|arg| arg == "--disable-component-update"));
        assert!(args.contains(&"--load-extension=/tmp/ext-a,/tmp/ext-b".to_string()));
        let disable_features = args
            .iter()
            .find_map(|arg| arg.strip_prefix("--disable-features="))
            .expect("extension launch should include a disable-features argument");
        assert!(
            disable_features
                .split(',')
                .any(|feature| feature == "ExtensionDisableUnsupportedDeveloper")
        );
    }

    #[test]
    fn test_chromium_args_preserve_browser_extensions() {
        let args = chromium_args(
            Path::new("/tmp/profile"),
            9222,
            true,
            false,
            &[],
            true,
            crate::BrowserIdentityMode::Emulated,
            false,
        );

        assert!(args.contains(&"--headless=new".to_string()));
        assert!(args.contains(&"--remote-debugging-port=9222".to_string()));
        assert!(!args.iter().any(|arg| arg == "--disable-extensions"));
        assert!(
            !args
                .iter()
                .any(|arg| arg == "--disable-background-networking")
        );
        assert!(
            !args
                .iter()
                .any(|arg| arg == "--disable-component-extensions-with-background-pages")
        );
        assert!(!args.iter().any(|arg| arg == "--disable-component-update"));
        assert!(!args.iter().any(|arg| arg.starts_with("--load-extension=")));
        let disable_features = args
            .iter()
            .find_map(|arg| arg.strip_prefix("--disable-features="))
            .expect("browser-extension-preserving launch should include disable-features");
        assert!(
            !disable_features
                .split(',')
                .any(|feature| feature.starts_with("Extension"))
        );
    }

    #[test]
    fn developer_mode_pref_is_written_to_default_profile() {
        let root = std::env::temp_dir().join(format!(
            "shadowdriver-developer-mode-{}-{}",
            std::process::id(),
            fastrand::u64(..)
        ));
        set_developer_mode_pref(&root);

        assert!(!root.join("Preferences").exists());
        let prefs: json::Value =
            json::from_str(&std::fs::read_to_string(root.join("Default/Preferences")).unwrap())
                .unwrap();
        assert!(
            get_field(
                get_field(get_field(&prefs, "extensions"), "ui"),
                "developer_mode"
            )
            .as_bool()
        );
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn test_png_dimensions_and_hash_are_deterministic() {
        let mut png = vec![
            0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0, b'I', b'H', b'D', b'R',
        ];
        png.extend_from_slice(&1680u32.to_be_bytes());
        png.extend_from_slice(&947u32.to_be_bytes());
        assert_eq!(png_dimensions(&png), Some((1680, 947)));
        assert_eq!(fnv1a_hash(&png), fnv1a_hash(&png));
        assert_ne!(fnv1a_hash(&png), fnv1a_hash(b"different"));
    }

    #[test]
    fn slow_startup_is_awaited_only_while_the_browser_is_alive() {
        use std::io::{Read, Write};

        let profile = std::env::temp_dir();
        let poll = Duration::from_millis(50);
        let limit = Duration::from_secs(30);
        let port = process::free_port().unwrap();
        let exited = async_io::block_on(poll_while_alive(port, &profile, poll, limit, || false));
        assert!(exited.unwrap_err().contains("timed out waiting"));

        let polls = std::cell::Cell::new(0);
        let server = std::cell::Cell::new(None);
        let url = format!("ws://127.0.0.1:{port}/devtools/browser/slow");
        let reply = format!(r#"{{"webSocketDebuggerUrl":"{url}"}}"#);
        let found = async_io::block_on(poll_while_alive(port, &profile, poll, limit, || {
            polls.set(polls.get() + 1);
            if polls.get() == 2 {
                let listener = std::net::TcpListener::bind(("127.0.0.1", port)).unwrap();
                let reply = reply.clone();
                server.set(Some(std::thread::spawn(move || {
                    let (mut stream, _) = listener.accept().unwrap();
                    let mut request = [0; 1024];
                    let _ = stream.read(&mut request).unwrap();
                    write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                        reply.len()
                    )
                    .unwrap();
                })));
            }
            true
        }));
        assert_eq!(found.unwrap(), url);
        assert_eq!(polls.get(), 2);
        server.take().unwrap().join().unwrap();
    }

    #[test]
    fn test_startup_environment_resolves_managed_profile_and_exact_args() {
        async_io::block_on(async {
            let root = std::env::temp_dir().join(format!(
                "shadowdriver-startup-env-{}-{}",
                std::process::id(),
                fastrand::u64(..)
            ));
            let mut options = ChromiumStartupOptions::new(root.clone());
            options.binary = PathBuf::from("/tmp/Chromium");
            options.ublock = false;
            options.extensions = vec![PathBuf::from("/tmp/extension")];
            let environment = chromium_startup_environment(options).await.unwrap();

            assert_eq!(environment.profile_dir, root.join("profile"));
            assert!(environment.port > 0);
            assert_eq!(
                environment
                    .args
                    .contains(&"--use-mock-keychain".to_string()),
                cfg!(target_os = "macos")
            );
            assert!(environment.args.contains(&format!(
                "--user-data-dir={}",
                environment.profile_dir.display()
            )));
            assert!(
                environment
                    .args
                    .contains(&"--load-extension=/tmp/extension".to_string())
            );
            assert_eq!(
                environment.control_url(),
                format!("http://127.0.0.1:{}", environment.port)
            );
            assert_eq!(environment.profile_dir.parent(), Some(root.as_path()));
            let _ = std::fs::remove_dir_all(root);
        });
    }

    #[test]
    fn test_startup_environment_preserves_browser_extensions_without_injecting_ublock() {
        async_io::block_on(async {
            let root = std::env::temp_dir().join(format!(
                "shadowdriver-native-extensions-{}-{}",
                std::process::id(),
                fastrand::u64(..)
            ));
            let mut options = ChromiumStartupOptions::new(root.clone());
            options.binary = PathBuf::from("/Applications/Helium.app/Contents/MacOS/Helium");
            options.ublock = true;
            options.keep_browser_extensions = true;

            let environment = chromium_startup_environment(options).await.unwrap();

            assert!(environment.extensions.is_empty());
            assert!(
                !environment
                    .args
                    .iter()
                    .any(|arg| arg.starts_with("--load-extension="))
            );
            assert!(
                !environment
                    .args
                    .iter()
                    .any(|arg| arg == "--disable-extensions")
            );
            assert!(
                !environment
                    .args
                    .iter()
                    .any(|arg| arg == "--disable-component-extensions-with-background-pages")
            );
            let _ = std::fs::remove_dir_all(root);
        });
    }

    #[test]
    fn response_body_fairness_queued_tab_does_not_block_other_tab_and_cancellation_releases_capacity() {
        async_io::block_on(async {
            let peer = FakePeer::start(Handshake::Valid);
            let conn = CdpConnection::connect(peer.url()).await.unwrap();
            peer.handshake().await;
            let metrics = Arc::new(CdpMetricsRegistry::new());
            let global = Arc::new(Semaphore::new(2));
            let tab_a = Arc::new(Semaphore::new(1));
            let tab_b = Arc::new(Semaphore::new(1));
            let meta = ResponseMeta {
                url: "https://example.com/image.png".into(),
                mime_type: "image/png".into(),
                resource_type: "Image".into(),
                encoded_len: None,
                metadata: ResponseMetadata::default(),
                frame_id: None,
                loader_id: None,
                document_url: None,
                status: Some(200),
                from_disk_cache: None,
                from_service_worker: None,
                initiator: None,
            };
            let key_a = ResponseKey::new("tab-a", "active");
            let key_wait = ResponseKey::new("tab-a", "queued");
            let key_b = ResponseKey::new("tab-b", "other");
            let mut active = Box::pin(read_response_body(
                &conn, &global, &tab_a, &metrics, &key_a, &meta,
            ));
            assert!(std::future::poll_fn(|cx| std::task::Poll::Ready(active.as_mut().poll(cx).is_pending())).await);
            let first: deser_value::Value = deser_json::from_str(&peer.read_text().await).unwrap();
            assert_eq!(first["params"]["requestId"].as_str(), Some("active"));

            let mut queued = Box::pin(read_response_body(
                &conn, &global, &tab_a, &metrics, &key_wait, &meta,
            ));
            assert!(std::future::poll_fn(|cx| std::task::Poll::Ready(queued.as_mut().poll(cx).is_pending())).await);
            let mut other = Box::pin(read_response_body(
                &conn, &global, &tab_b, &metrics, &key_b, &meta,
            ));
            assert!(std::future::poll_fn(|cx| std::task::Poll::Ready(other.as_mut().poll(cx).is_pending())).await);
            let text = rt::timeout(Duration::from_secs(2), peer.read_text()).await
                .unwrap_or_else(|_| panic!("other tab must send while the first tab has a queued read"));
            let command: deser_value::Value = deser_json::from_str(&text).unwrap();
            assert_eq!(command["params"]["requestId"].as_str(), Some("other"));
            peer.reply(
                command["id"].as_u64().unwrap(),
                deser_value::value!({"body": "ok", "base64Encoded": false}),
            ).await;
            assert!(matches!(other.await.unwrap(), BodyReadResult::Captured(_)));
            assert_eq!(metrics.snapshot().response_body_in_flight, 1);

            drop(queued);
            drop(active);
            assert_eq!(metrics.snapshot().response_body_in_flight, 0);
            let _global_one = global.try_acquire_owned().unwrap().expect("first global permit returned");
            let _global_two = global.try_acquire_owned().unwrap().expect("second global permit returned");
            let mut global_waiter = Box::pin(read_response_body(
                &conn, &global, &tab_a, &metrics, &key_wait, &meta,
            ));
            assert!(std::future::poll_fn(|cx| std::task::Poll::Ready(global_waiter.as_mut().poll(cx).is_pending())).await);
            drop(global_waiter);
            let tab_a_permit = tab_a.try_acquire_owned().unwrap().expect("tab A permit returned after cancellation");
            drop(tab_a_permit);
            global.close();
            assert!(matches!(
                read_response_body(&conn, &global, &tab_a, &metrics, &key_wait, &meta).await,
                Err(BrowserError::PoolClosed)
            ));
            let _tab_a = tab_a.try_acquire_owned().unwrap().expect("tab A permit returned after error");
            let _tab_b = tab_b.try_acquire_owned().unwrap().expect("tab B permit returned");
            conn.transport().close();
            conn.transport().closed().await;
        });
    }

    #[test]
    fn response_body_fairness_cancelled_read_releases_metrics_and_permits() {
        async_io::block_on(async {
            let peer = FakePeer::start(Handshake::Valid);
            let conn = CdpConnection::connect(peer.url()).await.unwrap();
            peer.handshake().await;
            let metrics = Arc::new(CdpMetricsRegistry::new());
            let global = Arc::new(Semaphore::new(1));
            let tab = Arc::new(Semaphore::new(1));
            let meta = ResponseMeta {
                url: "https://example.com/image.png".into(),
                mime_type: "image/png".into(),
                resource_type: "Image".into(),
                encoded_len: None,
                metadata: ResponseMetadata::default(),
                frame_id: None,
                loader_id: None,
                document_url: None,
                status: Some(200),
                from_disk_cache: None,
                from_service_worker: None,
                initiator: None,
            };
            let key = ResponseKey::new("tab", "active");
            let mut read = Box::pin(read_response_body(&conn, &global, &tab, &metrics, &key, &meta));
            assert!(std::future::poll_fn(|cx| std::task::Poll::Ready(read.as_mut().poll(cx).is_pending())).await);
            let _: deser_value::Value = deser_json::from_str(&peer.read_text().await).unwrap();
            assert_eq!(metrics.snapshot().response_body_in_flight, 1);
            drop(read);
            assert!(global.try_acquire_owned().unwrap().is_some());
            assert!(tab.try_acquire_owned().unwrap().is_some());
            assert_eq!(metrics.snapshot().response_body_in_flight, 0);
            conn.transport().close();
            conn.transport().closed().await;
        });
    }

    #[test]
    fn test_parse_response_body_base64() {
        let result = network::responses::GetResponseBodyResponse {
            body: "aGVsbG8=".to_string(),
            base64_encoded: true,
        };
        assert_eq!(parse_response_body(&result).unwrap(), b"hello");
    }

    #[test]
    fn test_should_collect_body_filters_documents_scripts_and_large_bodies() {
        let image = ResponseMeta {
            url: "https://example.com/a.png".into(),
            mime_type: "image/png".into(),
            resource_type: "Image".into(),
            encoded_len: Some(1024),
            metadata: ResponseMetadata::default(),
            frame_id: None,
            loader_id: None,
            document_url: None,
            status: Some(200),
            from_disk_cache: None,
            from_service_worker: None,
            initiator: None,
        };
        assert!(should_collect_body(&image));

        let document = ResponseMeta {
            resource_type: "Document".into(),
            ..image.clone()
        };
        assert!(!should_collect_body(&document));

        let script = ResponseMeta {
            resource_type: "Script".into(),
            mime_type: "application/javascript".into(),
            ..image.clone()
        };
        assert!(!should_collect_body(&script));

        let huge = ResponseMeta {
            encoded_len: Some(MAX_CDP_BODY_BYTES + 1),
            ..image
        };
        assert!(!should_collect_body(&huge));
    }

    #[test]
    fn unmatched_loading_finished_is_not_a_body_capture_failure() {
        let capture = BodyCapture::default();

        capture.record_unmatched_finished();

        assert_eq!(capture.unmatched_finished(), 1);
    }

    #[test]
    fn body_omissions_keep_reason_and_bound_detail_and_count() {
        let capture = BodyCapture::default();
        capture.record_omission(
            "https://a.test/font.woff2",
            "Font",
            BodyOmissionReason::ReadFailed,
            &"x".repeat(MAX_BODY_OMISSION_DETAIL_BYTES * 2),
        );
        capture.record_omission(
            "https://a.test/s.css",
            "Stylesheet",
            BodyOmissionReason::InvalidPayload,
            "",
        );
        capture.record_omission(
            "https://a.test/i.png",
            "Image",
            BodyOmissionReason::BacklogSaturated,
            "",
        );
        let (omissions, truncated, total) = capture.omissions();
        assert_eq!(total, 3);
        assert!(!truncated);
        assert_eq!(
            omissions
                .iter()
                .map(|omission| (omission.url.as_str(), omission.reason))
                .collect::<Vec<_>>(),
            [
                ("https://a.test/font.woff2", BodyOmissionReason::ReadFailed),
                ("https://a.test/s.css", BodyOmissionReason::InvalidPayload),
                ("https://a.test/i.png", BodyOmissionReason::BacklogSaturated),
            ]
        );
        assert!(omissions[0].detail.ends_with("[truncated]"));
        assert!(omissions[0].detail.len() < MAX_BODY_OMISSION_DETAIL_BYTES + 32);

        let capture = BodyCapture::default();
        for index in 0..MAX_BODY_OMISSIONS + 5 {
            capture.record_omission(
                &format!("https://a.test/{index}"),
                "Image",
                BodyOmissionReason::BacklogSaturated,
                "",
            );
        }
        let (omissions, truncated, total) = capture.omissions();
        assert_eq!(omissions.len(), MAX_BODY_OMISSIONS);
        assert!(truncated);
        assert_eq!(total, (MAX_BODY_OMISSIONS + 5) as u64);
    }

    #[test]
    fn test_is_html_content_type() {
        assert!(is_html("text/html; charset=utf-8"));
        assert!(is_html("application/xhtml+xml"));
        assert!(!is_html("application/pdf"));
    }

    #[test]
    fn dom_settle_wrapper_evaluates_to_helper_promise_without_placeholders() {
        let expression = dom_settle_js(120, 5300);
        assert!(!expression.contains("{STABILITY}"));
        assert!(!expression.contains("{MAX}"));
        assert!(
            expression.contains("__shadowdriverDomSettle(120, 5300)"),
            "dom settle wrapper must invoke the helper with numeric timings"
        );
        assert!(
            expression.contains("return __shadowdriverDomSettle"),
            "the CDP expression must evaluate to the helper promise"
        );
        assert!(
            !expression.contains("export"),
            "generated browser code must remain a classic script"
        );
    }

    #[test]
    fn page_fingerprint_wrapper_evaluates_to_helper_result_without_placeholders() {
        let expression = page_fingerprint_js();
        assert!(!expression.contains("__SHADOWDRIVER_FINGERPRINT_LIMIT__"));
        assert!(
            expression.contains("__shadowdriverPageFingerprint("),
            "fingerprint wrapper must invoke the helper with a byte limit"
        );
        assert!(
            expression.contains("return __shadowdriverPageFingerprint"),
            "the CDP expression must evaluate to the helper result"
        );
    }

    #[test]
    fn generated_browser_scripts_remain_classic_scripts() {
        for source in [
            crate::document_start_js(),
            crate::force_lazy_load_js(),
            preload_assets_js(),
            crate::pre_capture_fixups_js(),
            crate::final_readiness_js(),
            auto_scroll_js(),
            chromium_stealth_js(),
            page_serialization_js(),
        ] {
            assert!(
                !source.contains("\nexport "),
                "browser script must not be a module"
            );
            assert!(
                !source.contains("\nimport "),
                "browser script must not be a module"
            );
        }
    }

    #[test]
    fn readiness_ignore_rules_match_full_urls_or_paths() {
        let prefixes = vec![
            "/events/stream".to_owned(),
            "https://api.example.test/slow".to_owned(),
        ];
        assert!(ignored_readiness_request(
            "https://site.example.test/events/stream?session=1",
            &prefixes,
        ));
        assert!(ignored_readiness_request(
            "https://api.example.test/slow/poll",
            &prefixes,
        ));
        assert!(!ignored_readiness_request(
            "https://site.example.test/article",
            &prefixes,
        ));
    }

    #[test]
    fn request_block_rules_match_full_urls_or_paths() {
        let prefixes = vec![
            "/analytics/pixel".to_owned(),
            "https://api.example.test/runtime/tracker".to_owned(),
        ];
        assert!(blocked_http_request(
            "https://site.example.test/analytics/pixel?session=1",
            &prefixes,
        ));
        assert!(blocked_http_request(
            "https://api.example.test/runtime/tracker.gif",
            &prefixes,
        ));
        assert!(!blocked_http_request(
            "https://site.example.test/article",
            &prefixes,
        ));
    }

    #[test]
    fn final_readiness_stays_generic_and_excludes_mirror_policy() {
        let source = crate::final_readiness_js();
        assert!(!source.contains("__grabCaptureOptions"));
        assert!(!source.contains("data-grab-reveal-finalized"));
        assert!(!source.contains("data-grab-static-carousel"));
        assert!(
            source.contains("setTimeout(resolve, 100)"),
            "final readiness must bound requestAnimationFrame for background tabs"
        );
    }

    #[test]
    fn test_stealth_js_includes_canvas_noise_defense() {
        let js = chromium_stealth_js();
        // Canvas noise: the noiseCanvas helper must be present.
        assert!(
            js.contains("noiseCanvas"),
            "stealth JS must contain canvas noise helper"
        );
        // toDataURL override: the noise must be applied before every
        // toDataURL call so Cloudflare's canvas fingerprinting hash breaks.
        // The patch is installed via defineProperty (not direct assignment)
        // to preserve the original method type.
        assert!(
            js.contains("toDataURL"),
            "stealth JS must override toDataURL for canvas noise"
        );
        // Small-canvas guard: noise only applies to canvases ≤ 60 000 px².
        // This threshold keeps real content canvases (charts, games, maps)
        // untouched. TypeScript emits the threshold with a numeric separator.
        assert!(
            js.contains("60_000"),
            "stealth JS must guard canvas noise with pixel-count threshold"
        );
        // LSB flip: the actual perturbation that breaks fingerprint hashes.
        assert!(
            js.contains("^ 1"),
            "stealth JS must flip pixel LSB for canvas noise"
        );
        // getImageData: required to read back pixel data before noising.
        assert!(
            js.contains("getImageData"),
            "stealth JS must read canvas pixels via getImageData"
        );
        // putImageData: required to write noised pixels back.
        assert!(
            js.contains("putImageData"),
            "stealth JS must write noised pixels via putImageData"
        );
        // willReadFrequently: needed to avoid GPU readback stalls.
        assert!(
            js.contains("willReadFrequently"),
            "stealth JS must use willReadFrequently hint for canvas noise"
        );
    }

    #[test]
    fn default_tab_startup_concurrency_is_bounded_to_eight() {
        assert_eq!(default_tab_startup_concurrency(1), 1);
        assert_eq!(default_tab_startup_concurrency(8), 8);
        assert_eq!(default_tab_startup_concurrency(32), 8);
    }

    #[test]
    fn test_user_agent_is_threaded_through_options() {
        let opts = Options {
            backend: None,
            common: BrowserCommonOptions {
                instrumentation: crate::BrowserInstrumentation::InstrumentedCapture,
                native_compatibility: crate::NativeCompatibilityMode::Disabled,
                identity_mode: crate::BrowserIdentityMode::Emulated,
                headless: true,
                workers: 1,
                settle: Duration::from_secs(1),
                render_timeout: Duration::from_secs(30),
                scroll: false,
                locale: "en-US".to_string(),
                timezone_id: "America/Los_Angeles".to_string(),
                load_deferred_before_frames: true,
                document_start_hooks: Vec::new(),
                pre_capture_hooks: Vec::new(),
                http_only: false,
                collect_assets: true,
                body_concurrency_per_tab: 2,
                ignored_target_url_prefixes: Vec::new(),
                tab_jitter: Duration::ZERO,
                visual_stability: crate::VisualStabilityMode::LayoutOnly,
                visual_stability_tolerance_bytes: 0,
            },
            binary: PathBuf::from("chromium"),
            profile_dir: PathBuf::from("/tmp/p"),
            control_url: None,
            fresh_browser: false,
            extensions: Vec::new(),
            stealth: true,
            debug_trace_dir: None,
            user_agent: "test-ua/1.0".to_string(),
            startup_environment: None,
        };
        assert_eq!(opts.user_agent, "test-ua/1.0");
        // Verify the field survives clone — it's used inside render_target_inner
        // after the Options is moved into the Pool.
        let cloned = opts.clone();
        assert_eq!(cloned.user_agent, "test-ua/1.0");
    }

    fn bctl_pool_options() -> Options {
        Options {
            backend: Some(crate::BrowserBackend::Bctl),
            common: BrowserCommonOptions {
                instrumentation: crate::BrowserInstrumentation::InstrumentedCapture,
                native_compatibility: crate::NativeCompatibilityMode::Disabled,
                identity_mode: crate::BrowserIdentityMode::Emulated,
                headless: true,
                workers: 1,
                settle: Duration::from_secs(1),
                render_timeout: Duration::from_secs(30),
                scroll: false,
                locale: "en-US".to_string(),
                timezone_id: "America/Los_Angeles".to_string(),
                load_deferred_before_frames: true,
                document_start_hooks: Vec::new(),
                pre_capture_hooks: Vec::new(),
                http_only: false,
                collect_assets: true,
                body_concurrency_per_tab: 2,
                ignored_target_url_prefixes: Vec::new(),
                tab_jitter: Duration::ZERO,
                visual_stability: crate::VisualStabilityMode::LayoutOnly,
                visual_stability_tolerance_bytes: 0,
            },
            binary: PathBuf::new(),
            profile_dir: PathBuf::new(),
            control_url: None,
            fresh_browser: true,
            extensions: Vec::new(),
            stealth: true,
            debug_trace_dir: None,
            user_agent: "test-ua/1.0".to_string(),
            startup_environment: None,
        }
    }

    #[test]
    fn pool_rejects_host_options_on_bctl_before_start() {
        let mut cases: Vec<(&str, Options)> = Vec::new();
        let mut binary = bctl_pool_options();
        binary.binary = PathBuf::from("/host/chromium");
        cases.push(("a host binary", binary));
        let mut profile = bctl_pool_options();
        profile.profile_dir = PathBuf::from("/host/profile");
        cases.push(("a host profile directory", profile));
        let mut extensions = bctl_pool_options();
        extensions.extensions.push(PathBuf::from("/host/extension"));
        cases.push(("host extensions", extensions));
        let mut http_only = bctl_pool_options();
        http_only.common.http_only = true;
        cases.push(("http_only", http_only));
        let mut compatibility = bctl_pool_options();
        compatibility.common.native_compatibility = crate::NativeCompatibilityMode::Enabled;
        cases.push(("native_compatibility", compatibility));
        for (name, options) in cases {
            let error = match async_io::block_on(Pool::new(options)) {
                Ok(_) => panic!("{name} was accepted on bctl"),
                Err(error) => error,
            };
            assert!(error.contains(name), "{error}");
            assert!(error.contains("SHADOWDRIVER_CHROMIUM_BINARY"), "{error}");
        }
    }

    #[test]
    fn test_ua_override_command_has_required_keys() {
        // Serialize the same typed command render_target_inner sends and
        // verify the wire method and params survive field renames. This is
        // the typed-boundary replacement for a handwritten JSON assertion.
        use shadowdriver_cdp_protocol::Method as _;
        let cmd = network::methods::SetUserAgentOverride::new("test-ua/1.0")
            .with_accept_language("en-US,en;q=0.9")
            .with_platform("MacIntel");
        assert_eq!(
            network::methods::SetUserAgentOverride::METHOD,
            "Network.setUserAgentOverride",
            "UA override command must use Network.setUserAgentOverride method"
        );
        let params = deser_value::to_value(&cmd).expect("UA override command must serialize");
        assert_eq!(
            params["userAgent"], "test-ua/1.0",
            "UA override must carry the user-provided UA string"
        );
        assert_eq!(
            params["acceptLanguage"], "en-US,en;q=0.9",
            "UA override must set Accept-Language to en-US"
        );
        assert_eq!(
            params["platform"], "MacIntel",
            "UA override must set platform to MacIntel"
        );
    }
}
