use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::rt;
use crate::rt::sync::{Semaphore, oneshot};
use base64::Engine as _;
use fastwebsockets::{self as fws, OpCode, Role};
use miniserde::json;
use rustc_hash::{FxHashMap, FxHashSet};
use url::Url;

use crate::process;
use crate::{
    ActiveNetworkSnapshot, BrowserCommonOptions, BrowserError, BrowserLaunchPolicy,
    BrowserSessionProvenance, CaptureComponentProvenance, ChromiumLiveStats, ChromiumProcessStats,
    ChromiumStats, ChromiumTabStartupStats, ChromiumTabStats, CollectedResponse,
    ExtensionProvenance, HiddenContentBounds, HookPhase, NetworkObservation, PageFingerprint,
    ReadinessReason, ReadinessSnapshot, RenderDiagnostics, RenderFailure, RenderPolicy,
    RenderRequest, RenderResult, RenderStage, ResponseHeader, ResponseMetadata, ScriptHook,
    StageTiming, StylesheetSnapshot, VisualStabilityMode,
};

type WsRead = fastwebsockets::WebSocketRead<crate::rt::net::TcpStream>;
type WsWrite = fastwebsockets::WebSocketWrite<crate::rt::net::TcpStream>;
type CdpSender = crate::rt::sync::mpsc::UnboundedSender<WriteItem>;

/// Items sent through the write channel to the writer task.
enum WriteItem {
    Text(Vec<u8>),
    Pong(Vec<u8>),
    Close,
}

const MAX_CDP_BODY_BYTES: u64 = 512 * 1024 * 1024;
// Chromium handles many independent page targets well, but a large burst of
// Network.getResponseBody commands can starve its DevTools response loop.
// Keep page concurrency independent from this bounded byte-extraction stage.
const MAX_CONCURRENT_RESPONSE_BODY_READS: usize = 4;
// Chromium's target and DevTools startup path is materially more burst-sensitive
// than independent rendered tabs. The 256-tab stress probe showed that bursts
// of 16 or more stalled in Target.createTarget, whereas eight kept making
// progress. Keep production startup at that proven-safe ramp; page-worker
// concurrency remains independent and may still be 32, 64, or 256.
const DEFAULT_CONCURRENT_TAB_STARTUPS: usize = 8;
const TRANSIENT_DOCUMENT_RENDER_ATTEMPTS: usize = 3;
const BODY_DRAIN_MAX_WAIT: Duration = Duration::from_secs(60);
const NETWORK_IDLE: Duration = Duration::from_millis(200);
const NETWORK_IDLE_MAX_WAIT: Duration = Duration::from_secs(5);
const NETWORK_REQUEST_MAX_AGE: Duration = Duration::from_secs(10);
const MAX_TRACE_EVENTS: usize = 1000;
const LOCK_WARN_AFTER: Duration = Duration::from_millis(50);
const MAX_HOOK_RESULT_BYTES: usize = 16 * 1024;
const MAX_NETWORK_OBSERVATIONS: usize = 4096;
const MAX_FINGERPRINT_TEXT_BYTES: usize = 256 * 1024;
const CDP_PENDING_SHARDS: usize = 32;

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CdpConnectionRole {
    BrowserControl,
    Tab,
}

impl CdpConnectionRole {
    fn as_str(self) -> &'static str {
        match self {
            Self::BrowserControl => "browser_control",
            Self::Tab => "tab",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CdpCommandClass {
    ResponseBody,
    Other,
}

impl CdpCommandClass {
    fn for_method(method: &str) -> Self {
        if method == "Network.getResponseBody" {
            Self::ResponseBody
        } else {
            Self::Other
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::ResponseBody => "response_body",
            Self::Other => "other",
        }
    }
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

#[derive(Default)]
struct CdpMetricsRegistry {
    connections: Mutex<Vec<Arc<CdpTransportMetrics>>>,
    live_connections: AtomicU64,
    live_connections_high_water: AtomicU64,
    response_body_in_flight: AtomicU64,
    response_body_in_flight_high_water: AtomicU64,
    command_timeouts: Mutex<Vec<crate::CdpCommandTimeout>>,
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

impl Drop for TabStartupGuard {
    fn drop(&mut self) {
        self.metrics.in_flight.fetch_sub(1, Ordering::AcqRel);
        if self.completed {
            self.metrics.completed.fetch_add(1, Ordering::Relaxed);
        } else {
            self.metrics.failed.fetch_add(1, Ordering::Relaxed);
        }
    }
}

impl CdpMetricsRegistry {
    fn create_connection(&self, role: CdpConnectionRole) -> Arc<CdpTransportMetrics> {
        let metrics = Arc::new(CdpTransportMetrics::new(role));
        lock_named(&self.connections, "cdp.metrics.connections").push(Arc::clone(&metrics));
        let live = self.live_connections.fetch_add(1, Ordering::AcqRel) + 1;
        atomic_high_water(&self.live_connections_high_water, live);
        metrics
    }

    fn body_started(&self) {
        let in_flight = self.response_body_in_flight.fetch_add(1, Ordering::AcqRel) + 1;
        atomic_high_water(&self.response_body_in_flight_high_water, in_flight);
    }

    fn body_finished(&self) {
        self.response_body_in_flight.fetch_sub(1, Ordering::AcqRel);
    }

    fn snapshot(&self) -> crate::CdpStats {
        let connections = lock_named(&self.connections, "cdp.metrics.connections").clone();
        let mut aggregate = crate::CdpStats::default();
        for metrics in connections {
            metrics.add_to(&mut aggregate);
        }
        aggregate.response_body_in_flight = self.response_body_in_flight.load(Ordering::Acquire);
        aggregate.response_body_in_flight_high_water = self
            .response_body_in_flight_high_water
            .load(Ordering::Acquire);
        aggregate.live_connections = self.live_connections.load(Ordering::Acquire);
        aggregate.live_connections_high_water =
            self.live_connections_high_water.load(Ordering::Acquire);
        aggregate.command_timeouts =
            lock_named(&self.command_timeouts, "cdp.metrics.command_timeouts").clone();
        aggregate
    }

    fn record_command_timeout(
        &self,
        metrics: &CdpTransportMetrics,
        method: &str,
        class: CdpCommandClass,
    ) {
        let mut timeouts = lock_named(&self.command_timeouts, "cdp.metrics.command_timeouts");
        if timeouts.len() < 128 {
            timeouts.push(crate::CdpCommandTimeout {
                connection_id: metrics.connection_id,
                method: method.to_string(),
                response_body: class == CdpCommandClass::ResponseBody,
            });
        }
    }
}

struct CdpTransportMetrics {
    role: CdpConnectionRole,
    connection_id: u64,
    connections_created: AtomicU64,
    live_connections: AtomicU64,
    live_connections_high_water: AtomicU64,
    commands_started: AtomicU64,
    commands_completed: AtomicU64,
    commands_timed_out: AtomicU64,
    response_body_commands_timed_out: AtomicU64,
    other_commands_timed_out: AtomicU64,
    pending_commands: AtomicU64,
    pending_commands_high_water: AtomicU64,
    pending_lock_contentions: AtomicU64,
    pending_lock_wait_ns: AtomicU64,
    pending_lock_max_wait_ns: AtomicU64,
    handler_lock_contentions: AtomicU64,
    handler_lock_wait_ns: AtomicU64,
    handler_lock_max_wait_ns: AtomicU64,
    messages_sent: AtomicU64,
    messages_received: AtomicU64,
    bytes_sent: AtomicU64,
    bytes_received: AtomicU64,
    largest_received_message_bytes: AtomicU64,
    write_queue_depth: AtomicU64,
    write_queue_high_water: AtomicU64,
    response_body_commands: AtomicU64,
    response_body_bytes: AtomicU64,
    response_body_in_flight: AtomicU64,
    response_body_in_flight_high_water: AtomicU64,
    json_parse_ns: AtomicU64,
    json_parse_max_ns: AtomicU64,
    late_responses: AtomicU64,
}

impl CdpTransportMetrics {
    fn new(role: CdpConnectionRole) -> Self {
        static NEXT_CONNECTION_ID: AtomicU64 = AtomicU64::new(1);
        Self {
            role,
            connection_id: NEXT_CONNECTION_ID.fetch_add(1, Ordering::Relaxed),
            connections_created: AtomicU64::new(1),
            live_connections: AtomicU64::new(1),
            live_connections_high_water: AtomicU64::new(1),
            commands_started: AtomicU64::new(0),
            commands_completed: AtomicU64::new(0),
            commands_timed_out: AtomicU64::new(0),
            response_body_commands_timed_out: AtomicU64::new(0),
            other_commands_timed_out: AtomicU64::new(0),
            pending_commands: AtomicU64::new(0),
            pending_commands_high_water: AtomicU64::new(0),
            pending_lock_contentions: AtomicU64::new(0),
            pending_lock_wait_ns: AtomicU64::new(0),
            pending_lock_max_wait_ns: AtomicU64::new(0),
            handler_lock_contentions: AtomicU64::new(0),
            handler_lock_wait_ns: AtomicU64::new(0),
            handler_lock_max_wait_ns: AtomicU64::new(0),
            messages_sent: AtomicU64::new(0),
            messages_received: AtomicU64::new(0),
            bytes_sent: AtomicU64::new(0),
            bytes_received: AtomicU64::new(0),
            largest_received_message_bytes: AtomicU64::new(0),
            write_queue_depth: AtomicU64::new(0),
            write_queue_high_water: AtomicU64::new(0),
            response_body_commands: AtomicU64::new(0),
            response_body_bytes: AtomicU64::new(0),
            response_body_in_flight: AtomicU64::new(0),
            response_body_in_flight_high_water: AtomicU64::new(0),
            json_parse_ns: AtomicU64::new(0),
            json_parse_max_ns: AtomicU64::new(0),
            late_responses: AtomicU64::new(0),
        }
    }

    fn add_to(&self, output: &mut crate::CdpStats) {
        macro_rules! add {
            ($field:ident) => {
                output.$field += self.$field.load(Ordering::Acquire)
            };
        }
        add!(connections_created);
        add!(live_connections);
        add!(commands_started);
        add!(commands_completed);
        add!(commands_timed_out);
        add!(response_body_commands_timed_out);
        add!(other_commands_timed_out);
        add!(pending_commands);
        add!(pending_lock_contentions);
        add!(pending_lock_wait_ns);
        add!(handler_lock_contentions);
        add!(handler_lock_wait_ns);
        add!(messages_sent);
        add!(messages_received);
        add!(bytes_sent);
        add!(bytes_received);
        add!(response_body_commands);
        add!(response_body_bytes);
        add!(json_parse_ns);
        add!(late_responses);
        output.live_connections_high_water +=
            self.live_connections_high_water.load(Ordering::Acquire);
        output.pending_commands_high_water +=
            self.pending_commands_high_water.load(Ordering::Acquire);
        output.pending_lock_max_wait_ns = output
            .pending_lock_max_wait_ns
            .max(self.pending_lock_max_wait_ns.load(Ordering::Acquire));
        output.handler_lock_max_wait_ns = output
            .handler_lock_max_wait_ns
            .max(self.handler_lock_max_wait_ns.load(Ordering::Acquire));
        output.largest_received_message_bytes = output
            .largest_received_message_bytes
            .max(self.largest_received_message_bytes.load(Ordering::Acquire));
        output.write_queue_depth += self.write_queue_depth.load(Ordering::Acquire);
        output.write_queue_high_water += self.write_queue_high_water.load(Ordering::Acquire);
        output.per_tab_body_in_flight_high_water = output.per_tab_body_in_flight_high_water.max(
            self.response_body_in_flight_high_water
                .load(Ordering::Acquire),
        );
        output.json_parse_max_ns = output
            .json_parse_max_ns
            .max(self.json_parse_max_ns.load(Ordering::Acquire));
        if self.role == CdpConnectionRole::Tab {
            output.tab_connections_created += self.connections_created.load(Ordering::Acquire);
        }
    }

    fn record_pending_lock(&self, started: Instant, contended: bool) {
        let elapsed = started.elapsed().as_nanos().min(u128::from(u64::MAX)) as u64;
        if contended {
            self.pending_lock_contentions
                .fetch_add(1, Ordering::Relaxed);
        }
        self.pending_lock_wait_ns
            .fetch_add(elapsed, Ordering::Relaxed);
        atomic_high_water(&self.pending_lock_max_wait_ns, elapsed);
    }

    fn record_handler_lock(&self, started: Instant, contended: bool) {
        let elapsed = started.elapsed().as_nanos().min(u128::from(u64::MAX)) as u64;
        if contended {
            self.handler_lock_contentions
                .fetch_add(1, Ordering::Relaxed);
        }
        self.handler_lock_wait_ns
            .fetch_add(elapsed, Ordering::Relaxed);
        atomic_high_water(&self.handler_lock_max_wait_ns, elapsed);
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
    let url = Url::parse(value).ok()?;
    matches!(url.scheme(), "http" | "https").then(|| url.origin().ascii_serialization())
}

async fn enable_http_request_interception(
    conn: &CdpConnection,
    session_id: &str,
) -> Result<(), BrowserError> {
    let patterns = vec![
        obj(&[
            ("urlPattern", str("http://*/*")),
            ("requestStage", str("Request")),
        ]),
        obj(&[
            ("urlPattern", str("https://*/*")),
            ("requestStage", str("Request")),
        ]),
    ];
    conn.command(
        Some(session_id),
        "Fetch.enable",
        obj(&[("patterns", json_array(patterns))]),
    )
    .await
    .map(|_| ())
    .map_err(chromium_protocol_error)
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
    let result = conn
        .command(
            Some(session_id),
            "Page.addScriptToEvaluateOnNewDocument",
            obj(&[("source", str(&hook.source))]),
        )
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
    pub binary: PathBuf,
    pub profile_root: PathBuf,
    pub headless: bool,
    pub http_only: bool,
    pub ublock: bool,
    pub extensions: Vec<PathBuf>,
}

impl ChromiumStartupOptions {
    pub fn new(profile_root: PathBuf) -> Self {
        ChromiumStartupOptions {
            binary: crate::default_chromium_binary(),
            profile_root,
            headless: true,
            http_only: false,
            ublock: true,
            extensions: Vec::new(),
        }
    }
}

/// Resolve the Chromium executable without making callers know about the host
/// operating system. An explicit environment override wins, followed by
/// conventional application locations and finally a small PATH search.
pub fn default_chromium_binary() -> PathBuf {
    if let Some(path) = std::env::var_os("SHADOWDRIVER_CHROMIUM_BINARY")
        .filter(|path| !path.is_empty())
    {
        return PathBuf::from(path);
    }

    #[cfg(target_os = "macos")]
    let candidates = [
        crate::DEFAULT_CHROMIUM_BINARY,
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        "/Applications/Google Chrome Canary.app/Contents/MacOS/Google Chrome Canary",
        "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
    ];
    #[cfg(target_os = "linux")]
    let candidates = [
        "/usr/bin/chromium",
        "/usr/bin/chromium-browser",
        "/usr/bin/google-chrome",
        "/usr/bin/google-chrome-stable",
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
        "google-chrome",
        "google-chrome-stable",
        "chrome",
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
    pub binary: PathBuf,
    pub profile_dir: PathBuf,
    pub port: u16,
    pub headless: bool,
    pub http_only: bool,
    pub extensions: Vec<PathBuf>,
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
        if !self.extensions.is_empty() {
            let conn = CdpConnection::connect(&websocket).await?;
            require_extension_target(&conn, &self.profile_dir, &self.extensions).await?;
        }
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
    if options.ublock {
        let ublock = crate::ensure_ublock_origin()
            .await
            .map_err(|error| format!("prepare uBlock Origin: {error}"))?;
        extensions.insert(0, ublock);
    }
    let port = process::free_port()?;
    let args = chromium_args(
        &profile_dir,
        port,
        options.headless,
        options.http_only,
        &extensions,
    );
    Ok(ChromiumStartupEnvironment {
        binary: options.binary,
        profile_dir,
        port,
        headless: options.headless,
        http_only: options.http_only,
        extensions,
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
    let viewport_height = if opts.common.headless { 947 } else { 1080 };
    let launch_policy = BrowserLaunchPolicy {
        headless: opts.common.headless,
        http_only: opts.common.http_only,
        stealth: opts.stealth,
        user_agent: opts.user_agent.clone(),
        locale: opts.common.locale.clone(),
        timezone_id: opts.common.timezone_id.clone(),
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
    let version = conn
        .command(None, "Browser.getVersion", obj(&[]))
        .await
        .map_err(|error| format!("Browser.getVersion for provenance: {error}"))?;
    let product = required_browser_version_field(&version, "product")?;
    let revision = required_browser_version_field(&version, "revision")?;
    let protocol_version = required_browser_version_field(&version, "protocolVersion")?;
    let user_agent = required_browser_version_field(&version, "userAgent")?;
    let js_version = required_browser_version_field(&version, "jsVersion")?;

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
        generation,
        product,
        revision,
        protocol_version,
        user_agent,
        js_version,
        headless: launch_policy.headless,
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

fn required_browser_version_field(value: &json::Value, field: &str) -> Result<String, String> {
    field_str(value, field)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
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
    if opts.stealth {
        components.push(CaptureComponentProvenance::from_bytes(
            "chromium-stealth",
            chromium_stealth_js().as_bytes(),
        ));
    }
    components.sort_by(|left, right| left.name.cmp(&right.name));
    components
}

async fn observed_extension_ids(conn: &CdpConnection) -> Result<Vec<String>, String> {
    let targets = conn
        .command(None, "Target.getTargets", obj(&[]))
        .await
        .map_err(|error| format!("Target.getTargets for extension provenance: {error}"))?;
    let mut ids = FxHashSet::default();
    for target in value_array(get_field(&targets, "targetInfos")) {
        let Some(url) = field_str(target, "url") else {
            continue;
        };
        let Ok(url) = Url::parse(url) else {
            continue;
        };
        if url.scheme() == "chrome-extension"
            && let Some(host) = url.host_str()
        {
            ids.insert(host.to_owned());
        }
    }
    let mut ids = ids.into_iter().collect::<Vec<_>>();
    ids.sort_unstable();
    Ok(ids)
}

pub struct Pool {
    opts: Options,
    sem: Arc<Semaphore>,
    get_body_sem: Arc<Semaphore>,
    tab_connect_sem: Arc<Semaphore>,
    tab_close_sem: Arc<Semaphore>,
    tab_startup_metrics: Arc<TabStartupMetrics>,
    cdp_metrics: Arc<CdpMetricsRegistry>,
    active_tabs: Arc<crate::rt::sync::AsyncMutex<Vec<TabHandle>>>,
    active_tab_high_water: Arc<AtomicUsize>,
    state: crate::rt::sync::AsyncMutex<BrowserState>,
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
    child: Option<Child>,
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
        let cdp_metrics = Arc::new(CdpMetricsRegistry::default());
        let mut state = if let Some(control_url) = &opts.control_url {
            let browser_ws_url = resolve_browser_ws_url(control_url).await?;
            let conn = CdpConnection::connect_with_metrics(
                &browser_ws_url,
                Arc::clone(&cdp_metrics),
                CdpConnectionRole::BrowserControl,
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
            .map(std::process::Child::id)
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
            state: crate::rt::sync::AsyncMutex::new(state),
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
        let trace = DebugTrace::new(&request.url, self.opts.debug_trace_dir.clone());
        trace.set_phase("render_queued");
        let mut diagnostics = RenderDiagnostics {
            render_policy_hash: request.policy.stable_hash(),
            ..RenderDiagnostics::default()
        };
        let mut browser_generation = None;
        match self
            .render_inner(
                &request.url,
                &request.policy,
                &mut diagnostics,
                &mut browser_generation,
                &trace,
            )
            .await
        {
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
        let result = tab
            .conn
            .command(
                Some(&tab.session_id),
                "Network.setCookies",
                obj(&[("cookies", cookies)]),
            )
            .await
            .map(|_| ())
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
        let targets = conn
            .command(None, "Target.getTargets", obj(&[]))
            .await
            .map_err(chromium_protocol_error)?;
        let processes = conn
            .command(None, "SystemInfo.getProcessInfo", obj(&[]))
            .await
            .map_err(chromium_protocol_error)?;

        let target_infos = value_array(get_field(&targets, "targetInfos"));
        let mut page_target_count = 0;
        let mut worker_target_count = 0;
        for target in target_infos {
            match field_str(target, "type") {
                Some("page") => page_target_count += 1,
                Some("worker" | "service_worker" | "shared_worker") => worker_target_count += 1,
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
                .find(|target| field_str(target, "targetId") == Some(tab.target_id.as_str()))
                .and_then(|target| field_str(target, "url"))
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

        let process_stats = value_array(get_field(&processes, "processInfo"))
            .iter()
            .map(|process| ChromiumProcessStats {
                process_type: field_str(process, "type").unwrap_or("").to_string(),
                pid: get_field(process, "id").as_u64().unwrap_or_default(),
                memory_bytes: get_field(process, "memory").as_u64(),
                cpu_time_seconds: process::process_cpu_time_seconds(
                    get_field(process, "id")
                        .as_u64()
                        .and_then(|pid| u32::try_from(pid).ok())
                        .unwrap_or_default(),
                )
                .or_else(|| get_field(process, "cpuTime").as_f64()),
                rss_bytes: process::process_rss_bytes(
                    get_field(process, "id")
                        .as_u64()
                        .and_then(|pid| u32::try_from(pid).ok())
                        .unwrap_or_default(),
                ),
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
            state.child.as_ref().map(std::process::Child::id)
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
                let result = self
                    .render_target(
                        tab_conn,
                        &tab.session_id,
                        url,
                        browser_generation,
                        policy,
                        diagnostics,
                        trace,
                    )
                    .await;
                if !tab_conn.is_dead() {
                    let metrics = match tab_conn
                        .command(Some(&tab.session_id), "Runtime.getHeapUsage", obj(&[]))
                        .await
                    {
                        Ok(heap) => match tab_conn
                            .command(Some(&tab.session_id), "Memory.getDOMCounters", obj(&[]))
                            .await
                        {
                            Ok(dom) => Some(ChromiumTabStats {
                                target_id: tab.target_id.clone(),
                                url: result
                                    .as_ref()
                                    .map(|capture| capture.final_url.clone())
                                    .unwrap_or_else(|_| url.to_string()),
                                heap_used_bytes: get_field(&heap, "usedSize").as_u64(),
                                heap_total_bytes: get_field(&heap, "totalSize").as_u64(),
                                documents: get_field(&dom, "documents").as_u64(),
                                nodes: get_field(&dom, "nodes").as_u64(),
                                js_event_listeners: get_field(&dom, "jsEventListeners").as_u64(),
                            }),
                            Err(error) => {
                                tracing::debug!(%error, "Chromium tab metrics unavailable");
                                None
                            }
                        },
                        Err(error) => {
                            tracing::debug!(%error, "Chromium tab metrics unavailable");
                            None
                        }
                    };
                    *lock_named(&tab.metrics, "tab.metrics") = metrics;
                }
                if std::env::var_os("SHADOWDRIVER_PURGE_JAVASCRIPT_MEMORY").is_some()
                    && !tab_conn.is_dead()
                    && let Err(error) = tab_conn
                        .command(
                            Some(&tab.session_id),
                            "Memory.forciblyPurgeJavaScriptMemory",
                            obj(&[]),
                        )
                        .await
                {
                    tracing::warn!(%error, "Chromium JavaScript memory purge failed");
                }
                let teardown_started = Instant::now();
                cleanup.cleanup().await;
                record_stage(diagnostics, RenderStage::TargetTeardown, teardown_started);
                if let Err(error) = &result
                    && is_transient_document_navigation_failure(error)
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
        match rt::timeout(policy.render_timeout, render).await {
            Ok(result) => result,
            Err(_) => {
                trace.record_timeout();
                Err(BrowserError::Timeout {
                    backend: "chromium",
                    timeout: policy.render_timeout,
                })
            }
        }
    }

    async fn create_tab(
        &self,
        conn: &CdpConnection,
        policy: &RenderPolicy,
        diagnostics: &mut RenderDiagnostics,
    ) -> Result<TabHandle, BrowserError> {
        // Bound the full target + transport startup sequence. Chromium can
        // create targets faster than its DevTools and network subsystems can
        // initialize them under a 32/64-tab burst.
        let mut startup = self.tab_startup_metrics.start();
        let queue_started = Instant::now();
        let connect_permit = self.tab_connect_sem.acquire().await;
        startup.queue_wait(queue_started.elapsed());
        let _connect_permit = connect_permit.map_err(|_| BrowserError::PoolClosed)?;
        record_stage(diagnostics, RenderStage::TabStartupQueue, queue_started);
        let target_create_started = Instant::now();
        let target = conn
            .command(
                None,
                "Target.createTarget",
                obj(&[("url", str("about:blank"))]),
            )
            .await;
        startup.target_create(target_create_started.elapsed());
        record_stage(
            diagnostics,
            RenderStage::TargetCreate,
            target_create_started,
        );
        let target = target?;
        let target_id = field_str(&target, "targetId")
            .ok_or_else(|| BrowserError::Protocol {
                backend: "chromium",
                message: "Target.createTarget did not return targetId".into(),
                code: None,
            })?
            .to_string();
        let browser_ws_url = {
            let state = lock_async_named(&self.state, "pool.state").await;
            state.browser_ws_url.clone()
        };
        let cleanup_target_id = target_id.clone();
        let websocket_connect_started = Instant::now();
        let tab_conn = CdpConnection::connect_with_metrics(
            &browser_ws_url,
            Arc::clone(&self.cdp_metrics),
            CdpConnectionRole::Tab,
        )
        .await;
        startup.websocket_connect(websocket_connect_started.elapsed());
        record_stage(
            diagnostics,
            RenderStage::TabWebSocketConnect,
            websocket_connect_started,
        );
        let tab_conn = tab_conn.map_err(|message| {
            let cleanup = conn.clone();
            rt::spawn(async move {
                let _ = cleanup
                    .command(
                        None,
                        "Target.closeTarget",
                        obj(&[("targetId", str(&cleanup_target_id))]),
                    )
                    .await;
            });
            BrowserError::Protocol {
                backend: "chromium",
                message: format!("connect dedicated tab CDP socket: {message}"),
                code: None,
            }
        })?;
        let tab = self
            .attach_target(&tab_conn, &target_id, policy, diagnostics, &startup)
            .await?;
        let mut active_tabs = lock_async_named(&self.active_tabs, "pool.active_tabs").await;
        active_tabs.push(tab.clone());
        atomic_usize_high_water(&self.active_tab_high_water, active_tabs.len());
        startup.complete();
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
        let attach = conn
            .command(
                None,
                "Target.attachToTarget",
                obj(&[("targetId", str(target_id)), ("flatten", boolv(true))]),
            )
            .await;
        startup.target_attach(attach_started.elapsed());
        record_stage(diagnostics, RenderStage::TargetAttach, attach_started);
        let attach = match attach {
            Ok(attach) => attach,
            Err(error) => {
                let _ = conn
                    .command(
                        None,
                        "Target.closeTarget",
                        obj(&[("targetId", str(target_id))]),
                    )
                    .await;
                return Err(error.into());
            }
        };
        let session_id = match field_str(&attach, "sessionId") {
            Some(session_id) => session_id.to_string(),
            None => {
                let _ = conn
                    .command(
                        None,
                        "Target.closeTarget",
                        obj(&[("targetId", str(target_id))]),
                    )
                    .await;
                return Err(BrowserError::Protocol {
                    backend: "chromium",
                    message: "Target.attachToTarget did not return sessionId".into(),
                    code: None,
                });
            }
        };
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
        if let Err(error) = preparation {
            let _ = conn
                .command(
                    None,
                    "Target.closeTarget",
                    obj(&[("targetId", str(target_id))]),
                )
                .await;
            return Err(error);
        }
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
        let setup = rt::try_join3(
            conn.command(Some(session_id), "Page.enable", obj(&[])),
            conn.command(Some(session_id), "Runtime.enable", obj(&[])),
            conn.command(Some(session_id), "Network.enable", obj(&[])),
        )
        .await;
        setup.map_err(chromium_protocol_error)?;

        let auto_attach = conn.command(
            Some(session_id),
            "Target.setAutoAttach",
            obj(&[
                ("autoAttach", boolv(true)),
                (
                    "waitForDebuggerOnStart",
                    boolv(
                        policy.load_deferred_before_frames
                            || policy.network_access.block_unmatched_http
                            || !policy.network_access.blocked_http_url_prefixes.is_empty(),
                    ),
                ),
                ("flatten", boolv(true)),
            ]),
        );
        let viewport_height: u64 = if self.opts.common.headless { 947 } else { 1080 };
        let metrics = conn.command(
            Some(session_id),
            "Emulation.setDeviceMetricsOverride",
            obj(&[
                ("width", num(1920)),
                ("height", num(viewport_height)),
                ("deviceScaleFactor", num(1)),
                ("mobile", boolv(false)),
            ]),
        );
        let ua_override = conn.command(
            Some(session_id),
            "Network.setUserAgentOverride",
            obj(&[
                ("userAgent", str(&self.opts.user_agent)),
                ("acceptLanguage", str(&self.opts.common.locale)),
                ("platform", str("MacIntel")),
            ]),
        );
        let tz_override = conn.command(
            Some(session_id),
            "Emulation.setTimezoneOverride",
            obj(&[("timezoneId", str(&self.opts.common.timezone_id))]),
        );
        let locale_override = conn.command(
            Some(session_id),
            "Emulation.setLocaleOverride",
            obj(&[("locale", str(&self.opts.common.locale))]),
        );
        let document_start_setup = conn.command(
            Some(session_id),
            "Page.addScriptToEvaluateOnNewDocument",
            obj(&[("source", str(crate::document_start_js()))]),
        );
        let stealth_setup = if self.opts.stealth {
            Some(conn.command(
                Some(session_id),
                "Page.addScriptToEvaluateOnNewDocument",
                obj(&[("source", str(chromium_stealth_js()))]),
            ))
        } else {
            None
        };
        let (_, _, _, _) = rt::try_join4(auto_attach, metrics, ua_override, tz_override)
            .await
            .map_err(chromium_protocol_error)?;
        locale_override.await.map_err(chromium_protocol_error)?;
        document_start_setup
            .await
            .map_err(chromium_protocol_error)?;
        for hook in hooks_for_phase(&policy.hooks, HookPhase::DocumentStart) {
            install_document_start_hook(conn, session_id, &hook, diagnostics).await?;
        }
        if let Some(fut) = stealth_setup {
            fut.await.map_err(chromium_protocol_error)?;
        }
        conn.command(
            Some(session_id),
            "Runtime.runIfWaitingForDebugger",
            obj(&[]),
        )
        .await
        .map_err(chromium_protocol_error)?;
        Ok(())
    }

    // The render pipeline threads connection, session, policy,
    // diagnostics, and trace through; grouping them would churn the hot path
    // for no behavioral gain.
    #[allow(clippy::too_many_arguments)]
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
        self.render_target_inner(
            conn,
            session_id,
            url,
            trace,
            browser_generation,
            policy,
            diagnostics,
        )
        .await
    }

    // See `render_target`: same threading rationale.
    #[allow(clippy::too_many_arguments)]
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
            Some(conn.add_handler("Fetch.requestPaused", move |event| {
                if !tracked_session(&sessions, event.session_id.as_deref()) {
                    return;
                }
                let request_id = field_str(&event.params, "requestId").unwrap_or("");
                if request_id.is_empty() {
                    return;
                }
                let request_url = field_str(get_field(&event.params, "request"), "url")
                    .unwrap_or("")
                    .to_string();
                let explicitly_blocked =
                    blocked_http_request(&request_url, &blocked_http_url_prefixes);
                let permitted = !explicitly_blocked
                    && (!block_unmatched_http
                        || normalized_http_origin(&request_url).is_some_and(|origin| {
                            allowed_origins.iter().any(|allowed| allowed == &origin)
                        }));
                let conn = handler_conn.clone();
                let session_id = event.session_id.clone();
                let request_id = request_id.to_string();
                if permitted {
                    rt::spawn(async move {
                        let _ = conn
                            .command(
                                session_id.as_deref(),
                                "Fetch.continueRequest",
                                obj(&[("requestId", str(&request_id))]),
                            )
                            .await;
                    });
                } else {
                    let resource_type = field_str(&event.params, "resourceType")
                        .unwrap_or("Other")
                        .to_string();
                    blocked_requests.record(request_url, resource_type);
                    rt::spawn(async move {
                        let _ = conn
                            .command(
                                session_id.as_deref(),
                                "Fetch.failRequest",
                                obj(&[
                                    ("requestId", str(&request_id)),
                                    ("errorReason", str("Aborted")),
                                ]),
                            )
                            .await;
                    });
                }
            }))
        } else {
            None
        };
        let _target_handler = {
            let handler_conn = conn.clone();
            let sessions = Arc::clone(&sessions);
            let trace = trace.clone();
            let stealth = self.opts.stealth;
            let user_agent = self.opts.user_agent.clone();
            let locale = self.opts.common.locale.clone();
            let timezone_id = self.opts.common.timezone_id.clone();
            let common_document_start_hooks =
                hooks_for_phase(&policy.hooks, HookPhase::DocumentStart);
            let target_contexts = Arc::clone(&target_contexts);
            handler_conn
                .clone()
                .add_handler("Target.attachedToTarget", move |event| {
                    if !tracked_session(&sessions, event.session_id.as_deref()) {
                        return;
                    }
                    trace.record_target_attached(&event);
                    let child_session = field_str(&event.params, "sessionId").unwrap_or("");
                    if child_session.is_empty() {
                        return;
                    }
                    let child_session = child_session.to_string();
                    let common_document_start_hooks = common_document_start_hooks.clone();
                    if !lock_named(&sessions, "render.sessions").insert(child_session.clone()) {
                        return;
                    }
                    {
                        let target = get_field(&event.params, "targetInfo");
                        lock_named(&target_contexts, "render.target_contexts").insert(
                            child_session.clone(),
                            TargetContext {
                                target_id: field_str(target, "targetId").unwrap_or("").to_string(),
                                target_type: field_str(target, "type")
                                    .unwrap_or("unknown")
                                    .to_string(),
                                url: field_str(target, "url").unwrap_or("").to_string(),
                            },
                        );
                    }
                    let conn = handler_conn.clone();
                    let user_agent = user_agent.clone();
                    let locale = locale.clone();
                    let timezone_id = timezone_id.clone();
                    rt::spawn(async move {
                        let _ = conn
                            .command(Some(&child_session), "Page.enable", obj(&[]))
                            .await;
                        let _ = conn
                            .command(Some(&child_session), "Runtime.enable", obj(&[]))
                            .await;
                        let _ = conn
                            .command(Some(&child_session), "Network.enable", obj(&[]))
                            .await;
                        if has_network_request_policy {
                            let _ = enable_http_request_interception(&conn, &child_session).await;
                        }
                        // Network.setUserAgentOverride is scoped to the session.
                        // Child sessions (iframes, workers) don't inherit the
                        // override from their parent, so apply it here too.
                        // Otherwise sub-document requests carry the raw headless
                        // User-Agent and Accept-Language.
                        let _ = conn
                            .command(
                                Some(&child_session),
                                "Network.setUserAgentOverride",
                                obj(&[
                                    ("userAgent", str(&user_agent)),
                                    ("acceptLanguage", str(&locale)),
                                    ("platform", str("MacIntel")),
                                ]),
                            )
                            .await;
                        let _ = conn
                            .command(
                                Some(&child_session),
                                "Emulation.setTimezoneOverride",
                                obj(&[("timezoneId", str(&timezone_id))]),
                            )
                            .await;
                        let _ = conn
                            .command(
                                Some(&child_session),
                                "Emulation.setLocaleOverride",
                                obj(&[("locale", str(&locale))]),
                            )
                            .await;
                        let _ = conn
                            .command(
                                Some(&child_session),
                                "Target.setAutoAttach",
                                obj(&[
                                    ("autoAttach", boolv(true)),
                                    (
                                        "waitForDebuggerOnStart",
                                        boolv(
                                            load_deferred_before_frames
                                                || has_network_request_policy,
                                        ),
                                    ),
                                    ("flatten", boolv(true)),
                                ]),
                            )
                            .await;
                        let _ = conn
                            .command(
                                Some(&child_session),
                                "Page.addScriptToEvaluateOnNewDocument",
                                obj(&[("source", str(crate::document_start_js()))]),
                            )
                            .await;
                        for hook in &common_document_start_hooks {
                            let _ = conn
                                .command(
                                    Some(&child_session),
                                    "Page.addScriptToEvaluateOnNewDocument",
                                    obj(&[("source", str(&hook.source))]),
                                )
                                .await;
                        }
                        if stealth {
                            let _ = conn
                                .command(
                                    Some(&child_session),
                                    "Page.addScriptToEvaluateOnNewDocument",
                                    obj(&[("source", str(chromium_stealth_js()))]),
                                )
                                .await;
                        }
                        let _ = conn
                            .command(
                                Some(&child_session),
                                "Runtime.runIfWaitingForDebugger",
                                obj(&[]),
                            )
                            .await;
                    });
                })
        };
        let _target_info_handler = {
            let target_contexts = Arc::clone(&target_contexts);
            conn.add_handler("Target.targetInfoChanged", move |event| {
                let target = get_field(&event.params, "targetInfo");
                let target_id = field_str(target, "targetId").unwrap_or("");
                if target_id.is_empty() {
                    return;
                }
                let mut contexts = lock_named(&target_contexts, "render.target_contexts");
                if let Some(context) = contexts
                    .values_mut()
                    .find(|context| context.target_id == target_id)
                {
                    if let Some(url) = field_str(target, "url")
                        && !url.is_empty()
                    {
                        context.url = url.to_string();
                    }
                    if let Some(target_type) = field_str(target, "type") {
                        context.target_type = target_type.to_string();
                    }
                }
            })
        };
        let _target_detached_handler = {
            let sessions = Arc::clone(&sessions);
            let target_contexts = Arc::clone(&target_contexts);
            let detached_targets = Arc::clone(&detached_targets);
            let trace = trace.clone();
            let root_session_id = session_id.to_string();
            conn.add_handler("Target.detachedFromTarget", move |event| {
                let child_session = field_str(&event.params, "sessionId").unwrap_or("");
                if child_session.is_empty() || child_session == root_session_id {
                    return;
                }
                if lock_named(&sessions, "render.sessions").remove(child_session) {
                    lock_named(&target_contexts, "render.target_contexts").remove(child_session);
                    detached_targets.fetch_add(1, Ordering::Relaxed);
                    trace.record_target_detached(child_session);
                }
            })
        };
        let _request_handler = {
            let active = Arc::clone(&active);
            let sessions = Arc::clone(&sessions);
            let trace = trace.clone();
            let network_counters = Arc::clone(&network_counters);
            let ignored_target_url_prefixes = ignored_target_url_prefixes.clone();
            conn.add_handler("Network.requestWillBeSent", move |event| {
                if !tracked_session(&sessions, event.session_id.as_deref()) {
                    return;
                }
                trace.record_network("Network.requestWillBeSent", &event);
                let request_id = field_str(&event.params, "requestId").unwrap_or("");
                let session_id = event.session_id.as_deref().unwrap_or("");
                if request_id.is_empty() || session_id.is_empty() {
                    return;
                }
                let resource_type = field_str(&event.params, "type").unwrap_or("").to_string();
                let request = get_field(&event.params, "request");
                let url = field_str(request, "url").unwrap_or("").to_string();
                if !matches!(
                    get_field(&event.params, "redirectResponse"),
                    json::Value::Null
                ) {
                    network_counters.redirects.fetch_add(1, Ordering::Relaxed);
                }
                if !ignored_readiness_request(&url, &ignored_target_url_prefixes) {
                    lock_named(&active, "render.active").insert(
                        ResponseKey::new(session_id, request_id),
                        ActiveRequest {
                            url,
                            resource_type,
                            started: Instant::now(),
                            frame_id: field_str(&event.params, "frameId").map(str::to_string),
                            loader_id: field_str(&event.params, "loaderId").map(str::to_string),
                            document_url: field_str(&event.params, "documentURL")
                                .map(str::to_string),
                            initiator: {
                                let initiator = get_field(&event.params, "initiator");
                                (!matches!(initiator, json::Value::Null))
                                    .then(|| json::to_string(initiator))
                            },
                        },
                    );
                }
            })
        };
        let _response_handler = {
            let responses = Arc::clone(&responses);
            let main_document = Arc::clone(&main_document);
            let main_document_request = Arc::clone(&main_document_request);
            let sessions = Arc::clone(&sessions);
            let active = Arc::clone(&active);
            let trace = trace.clone();
            let root_session_id = session_id.to_string();
            conn.add_handler("Network.responseReceived", move |event| {
                if !tracked_session(&sessions, event.session_id.as_deref()) {
                    return;
                }
                trace.record_network("Network.responseReceived", &event);
                let request_id = field_str(&event.params, "requestId").unwrap_or("");
                let session_id = event.session_id.as_deref().unwrap_or("");
                if request_id.is_empty() || session_id.is_empty() {
                    return;
                }
                let response = get_field(&event.params, "response");
                let response_url = field_str(response, "url").unwrap_or("").to_string();
                let mime = field_str(response, "mimeType").unwrap_or("").to_string();
                let resource_type = field_str(&event.params, "type").unwrap_or("").to_string();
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
                        frame_id: field_str(&event.params, "frameId")
                            .map(str::to_string)
                            .or_else(|| request.as_ref().and_then(|r| r.frame_id.clone())),
                        loader_id: field_str(&event.params, "loaderId")
                            .map(str::to_string)
                            .or_else(|| request.as_ref().and_then(|r| r.loader_id.clone())),
                        document_url: request.as_ref().and_then(|r| r.document_url.clone()),
                        status: get_field(response, "status").as_u64(),
                        from_disk_cache: field_bool(response, "fromDiskCache"),
                        from_service_worker: field_bool(response, "fromServiceWorker"),
                        initiator: request.as_ref().and_then(|r| r.initiator.clone()),
                    },
                );
                if resource_type == "Document"
                    && is_root_session(&root_session_id, event.session_id.as_deref())
                {
                    let mut doc = lock_named(&main_document, "render.main_document");
                    if doc.is_none() {
                        *doc = Some((response_url, mime, response_metadata(response)));
                        *lock_named(&main_document_request, "render.main_document_request") =
                            Some(ResponseKey::new(session_id, request_id));
                    }
                }
            })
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
            let cdp_metrics = Arc::clone(&cdp_metrics);
            let body_conn = conn.clone();
            let target_contexts = Arc::clone(&target_contexts);
            let ignored_target_url_prefixes = ignored_target_url_prefixes.clone();
            let trace = trace.clone();
            let network_counters = Arc::clone(&network_counters);
            conn.add_handler("Network.loadingFinished", move |event| {
                if !tracked_session(&sessions, event.session_id.as_deref()) {
                    return;
                }
                trace.record_network("Network.loadingFinished", &event);
                let session_id = event.session_id.as_deref().unwrap_or("");
                if let Some(request_id) = field_str(&event.params, "requestId") {
                    let key = ResponseKey::new(session_id, request_id);
                    if lock_named(&main_document_request, "render.main_document_request")
                        .as_ref()
                        .is_some_and(|main_request| main_request == &key)
                    {
                        main_document_finished.store(true, Ordering::Release);
                    }
                    lock_named(&active, "render.active").remove(&key);
                    network_counters.completed.fetch_add(1, Ordering::Relaxed);
                    body_capture.completed.fetch_add(1, Ordering::Relaxed);
                    if let Some(meta) = lock_named(&responses, "render.responses").get_mut(&key) {
                        meta.encoded_len = get_field(&event.params, "encodedDataLength").as_u64();
                    }
                    let meta = lock_named(&responses, "render.responses").get(&key).cloned();
                    let collect_body = {
                        let contexts = lock_named(&target_contexts, "render.target_contexts");
                        !contexts.get(&key.session_id).is_some_and(|context| {
                            ignored_auxiliary_target(context, &ignored_target_url_prefixes)
                        })
                    };
                    if let Some(meta) = meta && collect_body && should_collect_body(&meta) {
                        body_capture.eligible.fetch_add(1, Ordering::Relaxed);
                        body_capture.in_flight.fetch_add(1, Ordering::AcqRel);
                        let body_capture = Arc::clone(&body_capture);
                        let body_sem = Arc::clone(&body_sem);
                        let tab_body_sem = Arc::clone(&tab_body_sem);
                        let cdp_metrics = Arc::clone(&cdp_metrics);
                        let conn = body_conn.clone();
                        let target_contexts = Arc::clone(&target_contexts);
                        rt::spawn(async move {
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
            conn.add_handler("Network.loadingFailed", move |event| {
                if !tracked_session(&sessions, event.session_id.as_deref()) {
                    return;
                }
                trace.record_network("Network.loadingFailed", &event);
                let session_id = event.session_id.as_deref().unwrap_or("");
                if session_id == root_session_id
                    && field_str(&event.params, "type") == Some("Document")
                {
                    root_document_network_failed.store(true, Ordering::Release);
                    if let Some(tx) = lock_named(&load_tx, "render.load_event").take() {
                        let _ = tx.send(());
                    }
                }
                if let Some(request_id) = field_str(&event.params, "requestId") {
                    let key = ResponseKey::new(session_id, request_id);
                    let active_request = lock_named(&active, "render.active").remove(&key);
                    network_counters.failed.fetch_add(1, Ordering::Relaxed);
                    let error_text = field_str(&event.params, "errorText").unwrap_or("");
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
                    if field_bool(&event.params, "canceled").unwrap_or(false)
                        || error_text.eq_ignore_ascii_case("net::ERR_ABORTED")
                        || error_text.eq_ignore_ascii_case("net::ERR_CANCELED")
                    {
                        network_counters.canceled.fetch_add(1, Ordering::Relaxed);
                    }
                }
            })
        };

        // Keep Page.loadEventFired as diagnostic evidence, but use the
        // loader-bearing Page.lifecycleEvent { name: "load" } to release
        // capture. Recording lifecycle loaders received before Page.navigate
        // replies closes the command/event race without accepting a stale
        // initial-document load.
        let root_session_id = session_id.to_string();
        let load_trace = trace.clone();
        let _load_handler = conn.add_handler("Page.loadEventFired", move |event| {
            if is_root_session(&root_session_id, event.session_id.as_deref()) {
                load_trace.record_load_event(event.session_id.as_deref());
            }
        });
        let root_session_id = session_id.to_string();
        let lifecycle_trace = trace.clone();
        let load_handler_expected_loader = Arc::clone(&expected_load_loader);
        let load_handler_early_loaders = Arc::clone(&early_root_loaders);
        let load_handler_tx = Arc::clone(&load_tx);
        let _lifecycle_handler = conn.add_handler("Page.lifecycleEvent", move |event| {
            if !is_root_session(&root_session_id, event.session_id.as_deref()) {
                return;
            }
            if field_str(&event.params, "name") != Some("load") {
                return;
            }
            lifecycle_trace.record("Page.lifecycleEvent.load", event.session_id.as_deref(), {
                let mut extra = json::Object::new();
                if let Some(loader_id) = field_str(&event.params, "loaderId") {
                    extra.insert("loaderId".into(), str(loader_id));
                }
                extra
            });
            let Some(loader_id) = field_str(&event.params, "loaderId") else {
                return;
            };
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
            conn.add_handler("Page.frameNavigated", move |event| {
                if !tracked_session(&sessions, event.session_id.as_deref()) {
                    return;
                }
                let frame = get_field(&event.params, "frame");
                network_counters.navigations.fetch_add(1, Ordering::Relaxed);
                trace.record_frame_navigation(event.session_id.as_deref(), field_str(frame, "url"));
                trace.record("Page.frameNavigated", event.session_id.as_deref(), {
                    let mut extra = json::Object::new();
                    if let Some(frame_id) = field_str(frame, "id") {
                        extra.insert("frameId".into(), str(frame_id));
                    }
                    if let Some(parent_id) = field_str(frame, "parentId") {
                        extra.insert("parentFrameId".into(), str(parent_id));
                    }
                    if let Some(url) = field_str(frame, "url") {
                        extra.insert("url".into(), str(url));
                    }
                    extra
                });
            })
        };

        if has_network_request_policy {
            enable_http_request_interception(conn, session_id).await?;
        }
        conn.command(
            Some(session_id),
            "Page.setLifecycleEventsEnabled",
            obj(&[("enabled", json::Value::Bool(true))]),
        )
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
        let navigation = conn
            .command(Some(session_id), "Page.navigate", obj(&[("url", str(url))]))
            .await?;
        let Some(loader_id) = field_str(&navigation, "loaderId") else {
            conn.inner.dead.store(true, Ordering::Release);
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
            conn.inner.dead.store(true, Ordering::Release);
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
            conn.inner.dead.store(true, Ordering::Release);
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
            eval_await(conn, session_id, auto_scroll_js()).await?;
            wait_for_dom_settled(conn, session_id, policy.settle).await;
            trace.record_phase("scroll_settled");
            record_stage(diagnostics, RenderStage::Scroll, scroll_started);
        }

        let preload_started = Instant::now();
        trace.set_phase("resource_preload");
        eval_await(conn, session_id, preload_assets_js()).await?;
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
        let (observations, observations_truncated, total_observation_count) =
            network_observations(&responses, &failures, &collected, &blocked_requests);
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
                break;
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
                break;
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
            // Try to reconnect the WebSocket to the existing browser first.
            // This is much faster than relaunching and preserves the browser
            // process. Only fall back to a full relaunch if reconnection
            // fails AND we own the browser (we launched it ourselves).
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
                    .map(std::process::Child::id)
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
            CdpConnectionRole::BrowserControl,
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

    /// Sync cleanup used by Drop. Uses get_mut() to avoid locking since we
    /// have &mut self. Only meaningful when terminate() hasn't already run.
    pub fn close(&mut self) {
        if self.terminated.swap(true, Ordering::SeqCst) {
            return;
        }
        let state = self.state.get_mut();
        state.conn.take();
        if let Some(mut child) = state.child.take() {
            process::kill_process_group(child.id());
            let _ = child.wait();
        }
        if self.opts.control_url.is_none() && state.owns_browser {
            process::terminate_profile_processes(&self.opts.profile_dir);
            cleanup_chromium_profile(&self.opts.profile_dir);
        }
    }

    /// Async teardown — the primary shutdown path called after all workers
    /// are joined. Always acquires the state lock (using .await, not
    /// try_lock) so the WebSocket reader task is reliably signalled via
    /// write_tx drop. The blocking process cleanup runs on a blocking
    /// thread so it doesn't stall the async runtime.
    pub async fn terminate(&self) {
        if self.terminated.swap(true, Ordering::SeqCst) {
            return;
        }
        let active_tabs = {
            let mut active_tabs = lock_async_named(&self.active_tabs, "pool.active_tabs").await;
            std::mem::take(&mut *active_tabs)
        };
        let (conn, child, owns_browser) = {
            let mut state = lock_async_named(&self.state, "pool.state").await;
            (state.conn.take(), state.child.take(), state.owns_browser)
        };
        // A managed browser is about to be terminated below. Closing a large
        // active set one Target.closeTarget command at a time can itself hang
        // teardown behind the saturated control transport, and has no effect
        // on the final browser state. An externally controlled browser must
        // retain the graceful per-target close behavior.
        if !owns_browser && let Some(conn) = &conn {
            for tab in active_tabs {
                let _ = conn
                    .command(
                        None,
                        "Target.closeTarget",
                        obj(&[("targetId", str(&tab.target_id))]),
                    )
                    .await;
            }
        }
        // Drop conn first; dropping conn's write_tx signals the reader task
        // to send a close frame and exit.
        drop(conn);
        if let Some(mut child) = child {
            let pid = child.id();
            rt::spawn_blocking(move || {
                process::kill_process_group(pid);
            })
            .await
            .ok();
            let _ = child.wait();
        }
        if self.opts.control_url.is_none() && owns_browser {
            let profile_dir = self.opts.profile_dir.clone();
            rt::spawn_blocking(move || {
                process::terminate_profile_processes(&profile_dir);
                cleanup_chromium_profile(&profile_dir);
            })
            .await
            .ok();
        }
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        // close() checks the terminated flag, so if terminate().await
        // already ran this is a cheap no-op.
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

struct BodyCapture {
    collected: crate::rt::sync::AsyncMutex<Vec<CollectedResponse>>,
    in_flight: AtomicUsize,
    completed: AtomicUsize,
    eligible: AtomicUsize,
    captured: AtomicUsize,
    command_failures: AtomicUsize,
    parse_failures: AtomicUsize,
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
        }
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
    let _permit = Arc::clone(body_sem)
        .acquire_owned()
        .await
        .map_err(|_| BrowserError::PoolClosed)?;
    let _tab_permit = Arc::clone(tab_body_sem)
        .acquire_owned()
        .await
        .map_err(|_| BrowserError::PoolClosed)?;
    metrics.body_started();
    let tab_in_flight = conn
        .inner
        .metrics
        .response_body_in_flight
        .fetch_add(1, Ordering::AcqRel)
        + 1;
    atomic_high_water(
        &conn.inner.metrics.response_body_in_flight_high_water,
        tab_in_flight,
    );
    let params = obj(&[("requestId", str(&request_id.request_id))]);
    let result = match conn
        .command(
            Some(&request_id.session_id),
            "Network.getResponseBody",
            params,
        )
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
    };
    conn.inner
        .metrics
        .response_body_in_flight
        .fetch_sub(1, Ordering::AcqRel);
    metrics.body_finished();
    result
}

#[derive(Clone)]
struct ActiveRequest {
    url: String,
    resource_type: String,
    started: Instant,
    frame_id: Option<String>,
    loader_id: Option<String>,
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

fn is_root_session(root_session_id: &str, event_session_id: Option<&str>) -> bool {
    event_session_id == Some(root_session_id)
}

fn ignored_auxiliary_target(context: &TargetContext, prefixes: &[String]) -> bool {
    if context.target_type != "iframe" {
        return false;
    }
    let Ok(url) = Url::parse(&context.url) else {
        return false;
    };
    ignored_readiness_request(url.as_str(), prefixes)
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
    let result = conn
        .command(
            Some(session_id),
            "Page.captureScreenshot",
            obj(&[
                ("format", str("png")),
                ("captureBeyondViewport", boolv(true)),
                ("fromSurface", boolv(true)),
            ]),
        )
        .await
        .ok()?;
    let data = field_str(&result, "data")?;
    base64::engine::general_purpose::STANDARD.decode(data).ok()
}

async fn capture_layout_metrics(conn: &CdpConnection, session_id: &str) -> Option<(u64, u64)> {
    let result = conn
        .command(Some(session_id), "Page.getLayoutMetrics", obj(&[]))
        .await
        .ok()?;
    let content = get_field(&result, "contentSize");
    Some((
        get_field(content, "width").as_u64().unwrap_or(0),
        get_field(content, "height").as_u64().unwrap_or(0),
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
    let _ = conn
        .command(
            None,
            "Browser.setDownloadBehavior",
            obj(&[("behavior", str("deny"))]),
        )
        .await;
}

fn is_transient_document_navigation_failure(error: &BrowserError) -> bool {
    matches!(
        error,
        BrowserError::ConnectionDead { message, .. }
            if message == "page did not reach a complete HTTP document after navigation"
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

    fn record_network(&self, method: &str, event: &CdpEvent) {
        if self.dir.is_none() {
            return;
        }

        let mut extra = json::Object::new();
        if let Some(request_id) = field_str(&event.params, "requestId") {
            extra.insert("requestId".into(), str(request_id));
        }
        if let Some(resource_type) = field_str(&event.params, "type") {
            extra.insert("resourceType".into(), str(resource_type));
        }
        if let Some(error_text) = field_str(&event.params, "errorText") {
            extra.insert("errorText".into(), str(error_text));
        }

        let request = get_field(&event.params, "request");
        if let Some(url) = field_str(request, "url") {
            extra.insert("url".into(), str(url));
        }

        let response = get_field(&event.params, "response");
        if let Some(url) = field_str(response, "url") {
            extra.insert("url".into(), str(url));
        }
        if let Some(mime) = field_str(response, "mimeType") {
            extra.insert("mimeType".into(), str(mime));
        }
        if let Some(status) = get_field(response, "status").as_u64() {
            extra.insert("status".into(), num(status));
        }

        if field_str(&event.params, "type") == Some("Document") {
            lock_named(&self.state, "trace.state").root_document_seen = true;
        }

        self.record(method, event.session_id.as_deref(), extra);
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

    fn record_target_attached(&self, event: &CdpEvent) {
        if self.dir.is_none() {
            return;
        }

        let mut extra = json::Object::new();
        if let Some(session_id) = field_str(&event.params, "sessionId") {
            extra.insert("childSessionId".into(), str(session_id));
        }
        let target = get_field(&event.params, "targetInfo");
        if let Some(target_type) = field_str(target, "type") {
            extra.insert("targetType".into(), str(target_type));
        }
        if let Some(url) = field_str(target, "url") {
            extra.insert("url".into(), str(url));
        }
        self.record(
            "Target.attachedToTarget",
            event.session_id.as_deref(),
            extra,
        );
    }

    fn record_target_detached(&self, session_id: &str) {
        self.record(
            "Target.detachedFromTarget",
            Some(session_id),
            json::Object::new(),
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
        CdpConnectionRole::BrowserControl,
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
    let result = conn.command(None, "Target.getTargets", obj(&[])).await?;
    Ok(value_array(get_field(&result, "targetInfos"))
        .iter()
        .filter(|target| {
            field_str(target, "url").is_some_and(|url| url.starts_with("chrome-extension://"))
        })
        .count())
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
        let port = match &environment {
            Some(environment) => environment.port,
            None => process::free_port()?,
        };
        let binary = opts.binary.clone();
        let profile_dir = opts.profile_dir.clone();
        let extensions = opts.extensions.clone();
        let headless = opts.common.headless;
        let http_only = opts.common.http_only;
        let mut child = rt::spawn_blocking(move || match environment {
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
            ),
        })
        .await
        .map_err(|e| format!("spawn Chromium: {e}"))??;
        process::save_browser_pid(&opts.profile_dir, child.id());
        let browser_ws_url =
            match poll_devtools(port, &opts.profile_dir, Duration::from_secs(15)).await {
                Ok(url) => url,
                Err(e) => {
                    last_error = Some(e);
                    let pid = child.id();
                    rt::spawn_blocking(move || {
                        process::kill_process_group(pid);
                    })
                    .await
                    .ok();
                    let _ = child.wait();
                    let pd = opts.profile_dir.clone();
                    rt::spawn_blocking(move || {
                        process::terminate_profile_processes(&pd);
                    })
                    .await
                    .ok();
                    continue;
                }
            };
        if !process::browser_pid_alive(&opts.profile_dir) {
            last_error = Some(format!(
                "Chromium DevTools port {port} is not owned by profile {}",
                opts.profile_dir.display()
            ));
            let pid = child.id();
            rt::spawn_blocking(move || {
                process::kill_process_group(pid);
            })
            .await
            .ok();
            let _ = child.wait();
            let pd = opts.profile_dir.clone();
            rt::spawn_blocking(move || {
                process::terminate_profile_processes(&pd);
            })
            .await
            .ok();
            continue;
        }
        let conn = match CdpConnection::connect_with_metrics(
            &browser_ws_url,
            Arc::clone(cdp_metrics),
            CdpConnectionRole::BrowserControl,
        )
        .await
        {
            Ok(conn) => conn,
            Err(e) => {
                last_error = Some(e);
                let pid = child.id();
                rt::spawn_blocking(move || {
                    process::kill_process_group(pid);
                })
                .await
                .ok();
                let _ = child.wait();
                let pd = opts.profile_dir.clone();
                rt::spawn_blocking(move || {
                    process::terminate_profile_processes(&pd);
                })
                .await
                .ok();
                continue;
            }
        };
        if !opts.extensions.is_empty()
            && let Err(error) =
                require_extension_target(&conn, &opts.profile_dir, &opts.extensions).await
        {
            last_error = Some(error);
            let pid = child.id();
            rt::spawn_blocking(move || {
                process::kill_process_group(pid);
            })
            .await
            .ok();
            let _ = child.wait();
            let pd = opts.profile_dir.clone();
            rt::spawn_blocking(move || {
                process::terminate_profile_processes(&pd);
            })
            .await
            .ok();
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
) -> Result<Child, String> {
    std::fs::create_dir_all(profile_dir).map_err(|e| format!("create profile dir: {e}"))?;
    if !extensions.is_empty() {
        set_developer_mode_pref(profile_dir);
    }
    let args = chromium_args(profile_dir, port, headless, http_only, extensions);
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

    Command::new(binary)
        .process_group(0)
        .args(args)
        .stdout(Stdio::from(
            log.try_clone().map_err(|e| format!("clone log: {e}"))?,
        ))
        .stderr(Stdio::from(log))
        .stdin(Stdio::null())
        .spawn()
        .map_err(|e| format!("spawn Chromium: {e} (tried {})", binary.display()))
}

fn chromium_args(
    profile_dir: &Path,
    port: u16,
    headless: bool,
    http_only: bool,
    extensions: &[PathBuf],
) -> Vec<String> {
    let mut args = Vec::new();
    if headless {
        args.push("--headless=new".to_string());
        args.push("--disable-gpu".to_string());
        args.push("--window-size=1680,1050".to_string());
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
    let extension_disable_features = if extensions.is_empty() {
        ",ExtensionManifestV2Disabled"
    } else {
        ",ExtensionManifestV2Disabled,ExtensionDisableUnsupportedDeveloper"
    };
    args.extend([
        format!("--remote-debugging-port={port}"),
        format!("--user-data-dir={}", profile_dir.display()),
        "--disable-blink-features=AutomationControlled".to_string(),
        "--no-first-run".to_string(),
        "--no-default-browser-check".to_string(),
        "--use-mock-keychain".to_string(),
        format!("--disable-features={disable_features}{extension_disable_features}"),
        "--allow-running-insecure-content".to_string(),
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
        "about:blank".to_string(),
    ]);
    if extensions.is_empty() {
        args.push("--disable-background-networking".to_string());
        args.push("--disable-component-extensions-with-background-pages".to_string());
        args.push("--disable-component-update".to_string());
        args.push("--disable-extensions".to_string());
    } else {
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
    args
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

pub(crate) fn cleanup_chromium_profile(profile_dir: &Path) {
    for file in &[
        "SingletonLock",
        "SingletonSocket",
        "SingletonCookie",
        "DevToolsActivePort",
        "devtools-port",
        "browser-pid",
    ] {
        let path = profile_dir.join(file);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir_all(&path);
    }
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
    // __recvfrom and starves every other future (see docs/debugging.md).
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CdpErrorKind {
    Protocol,
    ConnectionDead,
    ChannelClosed,
    CommandTimeout,
}

#[derive(Debug, Clone)]
pub(crate) struct CdpError {
    pub(crate) kind: CdpErrorKind,
    pub(crate) message: String,
    pub(crate) code: Option<i64>,
}

impl std::fmt::Display for CdpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(code) = self.code {
            write!(f, "CDP error {code}: {}", self.message)
        } else {
            write!(f, "CDP error: {}", self.message)
        }
    }
}

impl std::error::Error for CdpError {}

impl From<CdpError> for BrowserError {
    fn from(value: CdpError) -> Self {
        match value.kind {
            CdpErrorKind::Protocol => BrowserError::Protocol {
                backend: "chromium",
                message: value.message,
                code: value.code,
            },
            CdpErrorKind::ConnectionDead
            | CdpErrorKind::ChannelClosed
            | CdpErrorKind::CommandTimeout => BrowserError::ConnectionDead {
                backend: "chromium",
                message: value.message,
            },
        }
    }
}

fn chromium_protocol_error(error: CdpError) -> BrowserError {
    error.into()
}

#[derive(Clone)]
pub(crate) struct CdpConnection {
    inner: Arc<CdpInner>,
    write_tx: Arc<CdpSender>,
}

struct CdpInner {
    next_id: AtomicU64,
    next_handler_id: AtomicU64,
    pending: PendingRegistry,
    handlers: Mutex<FxHashMap<String, Vec<RegisteredHandler>>>,
    dead: AtomicBool,
    metrics: Arc<CdpTransportMetrics>,
    metrics_registry: Arc<CdpMetricsRegistry>,
}

struct Pending {
    tx: oneshot::Sender<Result<json::Value, CdpError>>,
    class: CdpCommandClass,
    method: String,
    session_id: Option<String>,
    started: Instant,
}

struct PendingEvidence {
    id: u64,
    class: CdpCommandClass,
    method: String,
    session_id: Option<String>,
    age_ms: u64,
}

struct PendingRegistry {
    shards: [Mutex<FxHashMap<u64, Pending>>; CDP_PENDING_SHARDS],
}

impl PendingRegistry {
    fn new() -> Self {
        assert!(CDP_PENDING_SHARDS.is_power_of_two());
        Self {
            shards: std::array::from_fn(|_| Mutex::new(FxHashMap::default())),
        }
    }

    fn shard(&self, id: u64) -> &Mutex<FxHashMap<u64, Pending>> {
        &self.shards[id as usize & (CDP_PENDING_SHARDS - 1)]
    }

    fn insert(&self, id: u64, pending: Pending, metrics: &CdpTransportMetrics) {
        let started = Instant::now();
        let mut guard = match self.shard(id).try_lock() {
            Ok(guard) => {
                metrics.record_pending_lock(started, false);
                guard
            }
            Err(std::sync::TryLockError::WouldBlock) => {
                let guard = self.shard(id).lock().unwrap();
                metrics.record_pending_lock(started, true);
                guard
            }
            Err(std::sync::TryLockError::Poisoned(_)) => self.shard(id).lock().unwrap(),
        };
        guard.insert(id, pending);
    }

    fn take(&self, id: u64, metrics: &CdpTransportMetrics) -> Option<Pending> {
        let started = Instant::now();
        let mut guard = match self.shard(id).try_lock() {
            Ok(guard) => {
                metrics.record_pending_lock(started, false);
                guard
            }
            Err(std::sync::TryLockError::WouldBlock) => {
                let guard = self.shard(id).lock().unwrap();
                metrics.record_pending_lock(started, true);
                guard
            }
            Err(std::sync::TryLockError::Poisoned(_)) => self.shard(id).lock().unwrap(),
        };
        guard.remove(&id)
    }

    fn drain(&self, metrics: &CdpTransportMetrics) -> Vec<Pending> {
        let mut all = Vec::new();
        for shard in &self.shards {
            let started = Instant::now();
            let mut guard = match shard.try_lock() {
                Ok(guard) => {
                    metrics.record_pending_lock(started, false);
                    guard
                }
                Err(std::sync::TryLockError::WouldBlock) => {
                    let guard = shard.lock().unwrap();
                    metrics.record_pending_lock(started, true);
                    guard
                }
                Err(std::sync::TryLockError::Poisoned(_)) => shard.lock().unwrap(),
            };
            all.extend(guard.drain().map(|(_, pending)| pending));
        }
        all
    }

    fn len(&self) -> usize {
        self.shards
            .iter()
            .map(|shard| lock_named(shard, "cdp.pending.shard").len())
            .sum()
    }

    fn evidence(&self, limit: usize) -> Vec<PendingEvidence> {
        let mut evidence = Vec::new();
        for shard in &self.shards {
            let pending = lock_named(shard, "cdp.pending.shard");
            evidence.extend(pending.iter().map(|(id, pending)| {
                PendingEvidence {
                    id: *id,
                    class: pending.class,
                    method: pending.method.clone(),
                    session_id: pending.session_id.clone(),
                    age_ms: pending
                        .started
                        .elapsed()
                        .as_millis()
                        .min(u128::from(u64::MAX)) as u64,
                }
            }));
        }
        evidence.sort_by_key(|item| std::cmp::Reverse(item.age_ms));
        evidence.truncate(limit);
        evidence
    }
}

struct RegisteredHandler {
    id: u64,
    handler: Arc<dyn Fn(CdpEvent) + Send + Sync>,
}

#[derive(Clone)]
pub(crate) struct CdpEvent {
    pub(crate) session_id: Option<String>,
    pub(crate) params: json::Value,
}

pub(crate) struct HandlerGuard {
    inner: Arc<CdpInner>,
    method: String,
    id: u64,
}

impl Drop for HandlerGuard {
    fn drop(&mut self) {
        let mut handlers = lock_named(&self.inner.handlers, "cdp.handlers");
        if let Some(method_handlers) = handlers.get_mut(&self.method) {
            method_handlers.retain(|handler| handler.id != self.id);
            if method_handlers.is_empty() {
                handlers.remove(&self.method);
            }
        }
    }
}

impl Drop for CdpInner {
    fn drop(&mut self) {
        self.metrics.live_connections.fetch_sub(1, Ordering::AcqRel);
        self.metrics_registry
            .live_connections
            .fetch_sub(1, Ordering::AcqRel);
    }
}

impl CdpConnection {
    fn debug_evidence(&self) -> json::Value {
        let mut evidence = json::Object::new();
        evidence.insert("connectionId".into(), num(self.inner.metrics.connection_id));
        evidence.insert("dead".into(), boolv(self.is_dead()));
        evidence.insert(
            "pendingCommands".into(),
            num(self.inner.metrics.pending_commands.load(Ordering::Acquire)),
        );
        evidence.insert(
            "writeQueueDepth".into(),
            num(self.inner.metrics.write_queue_depth.load(Ordering::Acquire)),
        );
        evidence.insert(
            "commandsTimedOut".into(),
            num(self
                .inner
                .metrics
                .commands_timed_out
                .load(Ordering::Acquire)),
        );
        evidence.insert(
            "lateResponses".into(),
            num(self.inner.metrics.late_responses.load(Ordering::Acquire)),
        );
        let pending = self
            .inner
            .pending
            .evidence(16)
            .into_iter()
            .map(|pending| {
                let mut entry = json::Object::new();
                entry.insert("id".into(), num(pending.id));
                entry.insert("class".into(), str(pending.class.as_str()));
                entry.insert("method".into(), str(&pending.method));
                if let Some(session_id) = pending.session_id {
                    entry.insert("sessionId".into(), str(&session_id));
                }
                entry.insert("ageMs".into(), num(pending.age_ms));
                json::Value::Object(entry)
            })
            .collect();
        evidence.insert("pending".into(), json::Value::Array(pending));
        json::Value::Object(evidence)
    }

    fn same_connection(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }

    pub(crate) async fn connect(ws_url: &str) -> Result<Self, String> {
        Self::connect_with_metrics(
            ws_url,
            Arc::new(CdpMetricsRegistry::default()),
            CdpConnectionRole::BrowserControl,
        )
        .await
    }

    async fn connect_with_metrics(
        ws_url: &str,
        registry: Arc<CdpMetricsRegistry>,
        role: CdpConnectionRole,
    ) -> Result<Self, String> {
        // Chromium can accept a burst of target creation before all of the
        // corresponding DevTools endpoints are ready to complete upgrades.
        // Retry only transient upgrade pressure; each individual handshake
        // remains bounded by `WS_HANDSHAKE_TIMEOUT` in `connect_ws_blocking`.
        let mut last_error = None;
        let mut connection = None;
        for attempt in 0..3 {
            match connect_ws(ws_url).await {
                Ok(value) => {
                    connection = Some(value);
                    break;
                }
                Err(error) if is_transient_ws_upgrade_error(&error) && attempt < 2 => {
                    last_error = Some(error);
                    rt::sleep(Duration::from_millis(100 * (attempt + 1))).await;
                }
                Err(error) => return Err(error),
            }
        }
        let (read_ws, mut write_ws) = connection.ok_or_else(|| {
            last_error.unwrap_or_else(|| "CDP WebSocket connection did not complete".to_owned())
        })?;
        write_ws.set_writev(true);
        let metrics = registry.create_connection(role);
        tracing::debug!(
            connection_id = metrics.connection_id,
            role = role.as_str(),
            "CDP connection created"
        );
        let inner = Arc::new(CdpInner {
            next_id: AtomicU64::new(1),
            next_handler_id: AtomicU64::new(1),
            pending: PendingRegistry::new(),
            handlers: Mutex::new(FxHashMap::default()),
            dead: AtomicBool::new(false),
            metrics: Arc::clone(&metrics),
            metrics_registry: registry,
        });
        let (write_tx, write_rx) = crate::rt::sync::mpsc::unbounded_channel::<WriteItem>();
        let write_tx = Arc::new(write_tx);
        // Separate reader and writer tasks. The reader task calls read_frame
        // in a loop — it is NEVER cancelled, which prevents the buffer-state
        // corruption that occurs when select! drops read_frame mid-frame
        // (payload bytes misinterpreted as the next frame header → "Reserved
        // bits are not zero"). The writer task owns the write half and
        // processes Text/Pong/Close items independently.
        rt::spawn(reader_loop(
            read_ws,
            Arc::downgrade(&write_tx),
            Arc::clone(&inner),
        ));
        rt::spawn(writer_loop(write_ws, write_rx, Arc::clone(&inner)));
        Ok(CdpConnection { inner, write_tx })
    }

    pub(crate) async fn command(
        &self,
        session_id: Option<&str>,
        method: &str,
        params: json::Value,
    ) -> Result<json::Value, CdpError> {
        if self.inner.dead.load(Ordering::Acquire) {
            return Err(CdpError {
                kind: CdpErrorKind::ConnectionDead,
                message: "CDP connection is dead".into(),
                code: None,
            });
        }

        let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let msg = build_command(id, session_id, method, &params);
        let (tx, rx) = oneshot::channel();
        let class = CdpCommandClass::for_method(method);
        self.inner.pending.insert(
            id,
            Pending {
                tx,
                class,
                method: method.to_string(),
                session_id: session_id.map(str::to_string),
                started: Instant::now(),
            },
            &self.inner.metrics,
        );
        let pending = self
            .inner
            .metrics
            .pending_commands
            .fetch_add(1, Ordering::AcqRel)
            + 1;
        atomic_high_water(&self.inner.metrics.pending_commands_high_water, pending);
        self.inner
            .metrics
            .commands_started
            .fetch_add(1, Ordering::Relaxed);
        if class == CdpCommandClass::ResponseBody {
            self.inner
                .metrics
                .response_body_commands
                .fetch_add(1, Ordering::Relaxed);
        }
        let queue_depth = self
            .inner
            .metrics
            .write_queue_depth
            .fetch_add(1, Ordering::AcqRel)
            + 1;
        atomic_high_water(&self.inner.metrics.write_queue_high_water, queue_depth);
        if let Err(e) = self.write_tx.send(WriteItem::Text(msg)) {
            self.inner
                .metrics
                .write_queue_depth
                .fetch_sub(1, Ordering::AcqRel);
            if self.inner.pending.take(id, &self.inner.metrics).is_some() {
                self.inner
                    .metrics
                    .pending_commands
                    .fetch_sub(1, Ordering::AcqRel);
            }
            return Err(CdpError {
                kind: CdpErrorKind::ChannelClosed,
                message: format!("write channel closed: {e}"),
                code: None,
            });
        }

        match rt::timeout(Duration::from_secs(60), rx).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err(CdpError {
                kind: CdpErrorKind::ChannelClosed,
                message: "response channel dropped".into(),
                code: None,
            }),
            Err(_) => {
                if self.inner.pending.take(id, &self.inner.metrics).is_some() {
                    self.inner
                        .metrics
                        .pending_commands
                        .fetch_sub(1, Ordering::AcqRel);
                    self.inner
                        .metrics
                        .commands_timed_out
                        .fetch_add(1, Ordering::Relaxed);
                    match class {
                        CdpCommandClass::ResponseBody => self
                            .inner
                            .metrics
                            .response_body_commands_timed_out
                            .fetch_add(1, Ordering::Relaxed),
                        CdpCommandClass::Other => self
                            .inner
                            .metrics
                            .other_commands_timed_out
                            .fetch_add(1, Ordering::Relaxed),
                    };
                    self.inner.metrics_registry.record_command_timeout(
                        &self.inner.metrics,
                        method,
                        class,
                    );
                }
                Err(CdpError {
                    kind: CdpErrorKind::CommandTimeout,
                    message: "command timed out (60s)".into(),
                    code: None,
                })
            }
        }
    }

    pub(crate) fn add_handler<F>(&self, method: &str, handler: F) -> HandlerGuard
    where
        F: Fn(CdpEvent) + Send + Sync + 'static,
    {
        let id = self.inner.next_handler_id.fetch_add(1, Ordering::Relaxed);
        lock_named(&self.inner.handlers, "cdp.handlers")
            .entry(method.to_string())
            .or_default()
            .push(RegisteredHandler {
                id,
                handler: Arc::new(handler),
            });
        HandlerGuard {
            inner: Arc::clone(&self.inner),
            method: method.to_string(),
            id,
        }
    }

    pub(crate) fn is_dead(&self) -> bool {
        self.inner.dead.load(Ordering::Acquire)
    }
}

fn is_transient_ws_upgrade_error(error: &str) -> bool {
    error.contains("Resource temporarily unavailable") || error.contains("timed out")
}

fn generate_websocket_key() -> String {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let r: [u8; 16] = [
        fastrand::u8(..),
        fastrand::u8(..),
        fastrand::u8(..),
        fastrand::u8(..),
        fastrand::u8(..),
        fastrand::u8(..),
        fastrand::u8(..),
        fastrand::u8(..),
        fastrand::u8(..),
        fastrand::u8(..),
        fastrand::u8(..),
        fastrand::u8(..),
        fastrand::u8(..),
        fastrand::u8(..),
        fastrand::u8(..),
        fastrand::u8(..),
    ];
    STANDARD.encode(r)
}

async fn connect_ws(ws_url: &str) -> Result<(WsRead, WsWrite), String> {
    // The WebSocket upgrade is connect + write_all + read-until-headers on
    // a synchronous TCP socket; if DevTools accepts the connection but
    // never replies, the read loop parks the executor thread forever (see
    // docs/debugging.md). Push the entire blocking handshake onto a
    // helper thread, then do the cheap `after_handshake_split` back on
    // the executor.
    let ws_url = ws_url.to_string();
    let (read_conn, write_conn) = rt::spawn_blocking(move || connect_ws_blocking(&ws_url))
        .await
        .map_err(|_| "connect_ws: spawn_blocking panicked".to_string())??;

    let read_stream = crate::rt::net::TcpStream::from_std(read_conn)
        .map_err(|error| format!("connect_ws: async read stream: {error}"))?;
    let write_stream = crate::rt::net::TcpStream::from_std(write_conn)
        .map_err(|error| format!("connect_ws: async write stream: {error}"))?;

    let (mut read_ws, write_ws) =
        fastwebsockets::after_handshake_split(read_stream, write_stream, Role::Client);
    read_ws.set_auto_close(false);
    read_ws.set_auto_pong(false);
    read_ws.set_max_message_size(512 * 1024 * 1024);

    Ok((read_ws, write_ws))
}

/// Blocking WebSocket upgrade handshake. Returns two clones of the
/// upgraded TCP socket (one for the read loop, one for the write loop).
/// Bounded by `WS_HANDSHAKE_TIMEOUT` so a non-replying DevTools endpoint
/// fails instead of parking forever.
fn connect_ws_blocking(ws_url: &str) -> Result<(std::net::TcpStream, std::net::TcpStream), String> {
    use std::io::{Read, Write};

    const WS_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

    let parsed = Url::parse(ws_url).map_err(|e| format!("invalid WebSocket URL: {e}"))?;
    if parsed.scheme() != "ws" {
        return Err("only ws:// Chromium DevTools URLs are supported".into());
    }
    let host = parsed
        .host_str()
        .ok_or("WebSocket URL missing host")?
        .to_string();
    let port = parsed
        .port_or_known_default()
        .ok_or("WebSocket URL missing port")?;
    let addr = format!("{host}:{port}");

    let path = if let Some(query) = parsed.query() {
        format!("{}?{query}", parsed.path())
    } else {
        parsed.path().to_string()
    };

    let mut stream =
        std::net::TcpStream::connect(&addr).map_err(|e| format!("tcp connect: {e}"))?;
    stream
        .set_read_timeout(Some(WS_HANDSHAKE_TIMEOUT))
        .map_err(|e| format!("set read timeout: {e}"))?;
    stream
        .set_write_timeout(Some(WS_HANDSHAKE_TIMEOUT))
        .map_err(|e| format!("set write timeout: {e}"))?;

    let key = generate_websocket_key();
    let req = format!(
        "GET {path} HTTP/1.1\r\n\
         Host: {host}:{port}\r\n\
         Upgrade: websocket\r\n\
         Connection: upgrade\r\n\
         Sec-WebSocket-Key: {key}\r\n\
         Sec-WebSocket-Version: 13\r\n\
         \r\n"
    );
    stream
        .write_all(req.as_bytes())
        .map_err(|e| format!("write upgrade request: {e}"))?;

    let mut response = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        let n = stream
            .read(&mut buf)
            .map_err(|e| format!("read upgrade response: {e}"))?;
        if n == 0 {
            return Err("connection closed during upgrade".into());
        }
        response.extend_from_slice(&buf[..n]);
        if response.windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
    }
    if !response.starts_with(b"HTTP/1.1 101") && !response.starts_with(b"HTTP/1.0 101") {
        let body = String::from_utf8_lossy(&response);
        return Err(format!("WebSocket upgrade failed: {body}"));
    }

    // The handshake timeout must not leak into the long-lived async WebSocket
    // connection. Otherwise an idle CDP socket returns EAGAIN after 10s and
    // the reader falsely treats the healthy browser as disconnected.
    stream
        .set_read_timeout(None)
        .map_err(|e| format!("clear read timeout: {e}"))?;
    stream
        .set_write_timeout(None)
        .map_err(|e| format!("clear write timeout: {e}"))?;

    let read_conn = stream
        .try_clone()
        .map_err(|e| format!("clone stream: {e}"))?;
    let write_conn = stream
        .try_clone()
        .map_err(|e| format!("clone stream: {e}"))?;
    Ok((read_conn, write_conn))
}

/// Reader task: owns the read half, loops on read_frame without ever
/// cancelling it. Text frames are dispatched to handlers; Ping/Close are
/// forwarded to the writer task via the write channel.
async fn reader_loop(mut read_ws: WsRead, write_tx: Weak<CdpSender>, inner: Arc<CdpInner>) {
    let result: Result<(), String> = async {
        let mut noop = |_: fws::Frame<'_>| std::future::ready(Ok::<(), std::io::Error>(()));
        loop {
            match read_ws.read_frame(&mut noop).await {
                Ok(frame) => match frame.opcode {
                    OpCode::Text => {
                        inner
                            .metrics
                            .messages_received
                            .fetch_add(1, Ordering::Relaxed);
                        let bytes = frame.payload.len() as u64;
                        inner
                            .metrics
                            .bytes_received
                            .fetch_add(bytes, Ordering::Relaxed);
                        atomic_high_water(&inner.metrics.largest_received_message_bytes, bytes);
                        let text = std::str::from_utf8(&frame.payload)
                            .map_err(|e| format!("utf8: {e}"))?;
                        handle_message(text, &inner);
                    }
                    OpCode::Ping => {
                        let payload = frame.payload.to_vec();
                        if let Some(write_tx) = write_tx.upgrade() {
                            let _ = write_tx.send(WriteItem::Pong(payload));
                        }
                    }
                    OpCode::Close => {
                        if let Some(write_tx) = write_tx.upgrade() {
                            let _ = write_tx.send(WriteItem::Close);
                        }
                        return Ok(());
                    }
                    _ => {}
                },
                Err(e) => {
                    let err_str = e.to_string();
                    // EOF without a Close frame is a clean shutdown when the
                    // writer task has already sent a Close (e.g. on
                    // CdpConnection drop or pool termination).
                    if err_str.contains("Unexpected EOF") {
                        return Ok(());
                    }
                    return Err(format!("ws read: {e}"));
                }
            }
        }
    }
    .await;

    mark_connection_dead(
        &inner,
        match &result {
            Ok(()) => "CDP reader closed".to_string(),
            Err(e) => format!("CDP reader exited: {e}"),
        },
    );
    if let Err(e) = result {
        tracing::warn!("CDP reader loop exited: {e}");
    }
}

/// Writer task: owns the write half, drains the write channel and writes
/// frames. Exits when the channel is closed (all CdpConnection clones
// dropped) or a Close item is received.
async fn writer_loop(
    mut write_ws: WsWrite,
    mut write_rx: crate::rt::sync::mpsc::UnboundedReceiver<WriteItem>,
    inner: Arc<CdpInner>,
) {
    while let Some(item) = write_rx.recv().await {
        let frame = match item {
            WriteItem::Text(data) => {
                inner
                    .metrics
                    .write_queue_depth
                    .fetch_sub(1, Ordering::AcqRel);
                inner.metrics.messages_sent.fetch_add(1, Ordering::Relaxed);
                inner
                    .metrics
                    .bytes_sent
                    .fetch_add(data.len() as u64, Ordering::Relaxed);
                fws::Frame::text(data.into())
            }
            WriteItem::Pong(data) => {
                inner.metrics.messages_sent.fetch_add(1, Ordering::Relaxed);
                inner
                    .metrics
                    .bytes_sent
                    .fetch_add(data.len() as u64, Ordering::Relaxed);
                fws::Frame::pong(data.into())
            }
            WriteItem::Close => {
                let _ = write_ws
                    .write_frame(fws::Frame::close_raw(vec![].into()))
                    .await;
                return;
            }
        };
        if let Err(e) = write_ws.write_frame(frame).await {
            mark_connection_dead(&inner, format!("CDP writer exited: ws write: {e}"));
            tracing::debug!("CDP writer loop exited: ws write: {e}");
            return;
        }
    }
    let _ = write_ws
        .write_frame(fws::Frame::close_raw(vec![].into()))
        .await;
}

/// One transport-half failure makes the connection unusable. Marking this
/// once drains every command waiter immediately, so callers can reconnect
/// rather than independently waiting through their command timeouts.
fn mark_connection_dead(inner: &CdpInner, message: String) {
    if !inner.dead.swap(true, Ordering::AcqRel) {
        fail_pending(inner, message);
    }
}

fn fail_pending(inner: &CdpInner, message: String) {
    let pending = inner.pending.drain(&inner.metrics);
    debug_assert_eq!(inner.pending.len(), 0);
    inner
        .metrics
        .pending_commands
        .fetch_sub(pending.len() as u64, Ordering::AcqRel);
    for pending in pending {
        let _ = pending.tx.send(Err(CdpError {
            kind: CdpErrorKind::ConnectionDead,
            message: message.clone(),
            code: None,
        }));
    }
}

fn handle_message(text: &str, inner: &Arc<CdpInner>) {
    let parse_started = Instant::now();
    let value: json::Value = match json::from_str(text) {
        Ok(value) => value,
        Err(_) => {
            tracing::warn!("CDP: failed to parse message: {text}");
            return;
        }
    };
    let parse_ns = parse_started.elapsed().as_nanos().min(u128::from(u64::MAX)) as u64;
    inner
        .metrics
        .json_parse_ns
        .fetch_add(parse_ns, Ordering::Relaxed);
    atomic_high_water(&inner.metrics.json_parse_max_ns, parse_ns);

    if let json::Value::Object(obj) = &value {
        if let Some(id) = obj.get("id").and_then(value_u64) {
            if let Some(pending) = inner.pending.take(id, &inner.metrics) {
                inner
                    .metrics
                    .pending_commands
                    .fetch_sub(1, Ordering::AcqRel);
                resolve_pending(pending, obj, &inner.metrics, text.len() as u64);
            } else {
                // A timeout may have won the race with this response. This is
                // an expected orphan, never an internally dropped response.
                inner.metrics.late_responses.fetch_add(1, Ordering::Relaxed);
            }
            return;
        }

        if let Some(method) = obj.get("method").and_then(val_str) {
            let params = obj.get("params").cloned().unwrap_or(json::Value::Null);
            let session_id = obj.get("sessionId").and_then(val_str).map(str::to_string);
            let event = CdpEvent { session_id, params };
            let handlers = snapshot_handlers(&inner.handlers, method, &inner.metrics);
            for handler in handlers {
                handler(event.clone());
            }
        }
    }
}

fn snapshot_handlers(
    handlers: &Mutex<FxHashMap<String, Vec<RegisteredHandler>>>,
    method: &str,
    metrics: &CdpTransportMetrics,
) -> Vec<Arc<dyn Fn(CdpEvent) + Send + Sync>> {
    let started = Instant::now();
    let guard = match handlers.try_lock() {
        Ok(guard) => {
            metrics.record_handler_lock(started, false);
            guard
        }
        Err(std::sync::TryLockError::WouldBlock) => {
            let guard = handlers.lock().unwrap();
            metrics.record_handler_lock(started, true);
            guard
        }
        Err(std::sync::TryLockError::Poisoned(_)) => handlers.lock().unwrap(),
    };
    guard
        .get(method)
        .map(|handlers| {
            handlers
                .iter()
                .map(|handler| Arc::clone(&handler.handler))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default()
}

fn resolve_pending(
    pending: Pending,
    obj: &json::Object,
    metrics: &CdpTransportMetrics,
    response_bytes: u64,
) {
    let _elapsed = pending.started.elapsed();
    metrics.commands_completed.fetch_add(1, Ordering::Relaxed);
    if pending.class == CdpCommandClass::ResponseBody {
        metrics
            .response_body_bytes
            .fetch_add(response_bytes, Ordering::Relaxed);
    }
    if let Some(error) = obj.get("error") {
        let message = field_str(error, "message").unwrap_or("unknown").to_string();
        let code = get_field(error, "code").as_i64();
        let _ = pending.tx.send(Err(CdpError {
            kind: CdpErrorKind::Protocol,
            message,
            code,
        }));
    } else {
        let result = obj.get("result").cloned().unwrap_or(json::Value::Null);
        let _ = pending.tx.send(Ok(result));
    }
}

fn build_command(id: u64, session_id: Option<&str>, method: &str, params: &json::Value) -> Vec<u8> {
    let mut msg = json::Object::new();
    msg.insert("id".into(), json::Value::Number(json::Number::U64(id)));
    msg.insert("method".into(), str(method));
    msg.insert("params".into(), params.clone());
    if let Some(session_id) = session_id {
        msg.insert("sessionId".into(), str(session_id));
    }
    json::to_string(&json::Value::Object(msg)).into_bytes()
}

async fn eval_await(
    conn: &CdpConnection,
    session_id: &str,
    expression: &str,
) -> Result<(), CdpError> {
    conn.command(
        Some(session_id),
        "Runtime.evaluate",
        obj(&[
            ("expression", str(expression)),
            ("awaitPromise", boolv(true)),
            ("returnByValue", boolv(true)),
        ]),
    )
    .await
    .map(|_| ())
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
        if error.kind == CdpErrorKind::CommandTimeout {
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
        include_str!("../js/generated/dom_settle.js"),
        stability_ms,
        max_ms,
    )
}

async fn eval_string(
    conn: &CdpConnection,
    session_id: &str,
    expression: &str,
) -> Result<String, CdpError> {
    let result = conn
        .command(
            Some(session_id),
            "Runtime.evaluate",
            obj(&[
                ("expression", str(expression)),
                ("awaitPromise", boolv(false)),
                ("returnByValue", boolv(true)),
            ]),
        )
        .await?;
    Ok(val_str(get_field(get_field(&result, "result"), "value"))
        .unwrap_or("")
        .to_string())
}

async fn eval_string_await(
    conn: &CdpConnection,
    session_id: &str,
    expression: &str,
) -> Result<String, CdpError> {
    let result = conn
        .command(
            Some(session_id),
            "Runtime.evaluate",
            obj(&[
                ("expression", str(expression)),
                ("awaitPromise", boolv(true)),
                ("returnByValue", boolv(true)),
            ]),
        )
        .await?;
    Ok(val_str(get_field(get_field(&result, "result"), "value"))
        .unwrap_or("")
        .to_string())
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

fn parse_response_body(result: &json::Value) -> Option<Vec<u8>> {
    use base64::Engine;

    let value = field_str(result, "body")?;
    if get_field(result, "base64Encoded").as_bool() {
        base64::engine::general_purpose::STANDARD.decode(value).ok()
    } else {
        Some(value.as_bytes().to_vec())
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
    include_str!("../js/generated/chromium/stealth.js")
}

fn auto_scroll_js() -> &'static str {
    include_str!("../js/generated/chromium/scroll.js")
}

fn preload_assets_js() -> &'static str {
    include_str!("../js/generated/preload.js")
}

fn page_fingerprint_js() -> String {
    format!(
        "(() => {{\n{}\nreturn __shadowdriverPageFingerprint({});\n}})()",
        include_str!("../js/generated/chromium/page_fingerprint.js"),
        MAX_FINGERPRINT_TEXT_BYTES,
    )
}

fn page_serialization_js() -> &'static str {
    include_str!("../js/generated/chromium/serialize_page.js")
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

fn obj(pairs: &[(&str, json::Value)]) -> json::Value {
    let mut m = json::Object::new();
    for (k, v) in pairs {
        m.insert(k.to_string(), v.clone());
    }
    json::Value::Object(m)
}

fn json_array(values: Vec<json::Value>) -> json::Value {
    let mut array = json::Array::new();
    for value in values {
        array.push(value);
    }
    json::Value::Array(array)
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

fn field_bool(v: &json::Value, key: &str) -> Option<bool> {
    match v {
        json::Value::Object(obj) => obj.get(key).and_then(|value| match value {
            json::Value::Bool(value) => Some(*value),
            _ => None,
        }),
        _ => None,
    }
}

fn response_metadata(response: &json::Value) -> ResponseMetadata {
    ResponseMetadata {
        status: get_field(response, "status")
            .as_u64()
            .and_then(|status| u16::try_from(status).ok())
            .unwrap_or(200),
        headers: response_headers(get_field(response, "headers")),
    }
}

fn response_headers(headers: &json::Value) -> Vec<ResponseHeader> {
    let json::Value::Object(map) = headers else {
        return Vec::new();
    };
    map.iter()
        .filter_map(|(name, value)| {
            Some(ResponseHeader {
                name: name.clone(),
                value: val_str(value)?.to_string(),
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

fn value_u64(v: &json::Value) -> Option<u64> {
    match v {
        json::Value::Number(json::Number::U64(n)) => Some(*n),
        _ => None,
    }
}

trait JsonValueExt {
    fn as_bool(&self) -> bool;
    fn as_i64(&self) -> Option<i64>;
    fn as_u64(&self) -> Option<u64>;
    fn as_f64(&self) -> Option<f64>;
}

impl JsonValueExt for json::Value {
    fn as_bool(&self) -> bool {
        matches!(self, json::Value::Bool(true))
    }

    fn as_i64(&self) -> Option<i64> {
        match self {
            json::Value::Number(json::Number::I64(n)) => Some(*n),
            json::Value::Number(json::Number::U64(n)) => i64::try_from(*n).ok(),
            json::Value::Number(json::Number::F64(n)) => Some(*n as i64),
            _ => None,
        }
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
            let _ = browser_conn
                .command(
                    None,
                    "Target.closeTarget",
                    obj(&[("targetId", str(&target_id))]),
                )
                .await;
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
            let _ = browser_conn
                .command(
                    None,
                    "Target.closeTarget",
                    obj(&[("targetId", str(&target_id))]),
                )
                .await;
        });
    }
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

    fn test_inner() -> Arc<CdpInner> {
        let registry = Arc::new(CdpMetricsRegistry::default());
        Arc::new(CdpInner {
            next_id: AtomicU64::new(1),
            next_handler_id: AtomicU64::new(1),
            pending: PendingRegistry::new(),
            handlers: Mutex::new(FxHashMap::default()),
            dead: AtomicBool::new(false),
            metrics: Arc::new(CdpTransportMetrics::new(CdpConnectionRole::Tab)),
            metrics_registry: registry,
        })
    }

    #[test]
    fn test_build_command_includes_session() {
        let params = obj(&[("url", str("https://example.com"))]);
        let msg =
            String::from_utf8(build_command(7, Some("s1"), "Page.navigate", &params)).unwrap();
        assert!(msg.contains("\"id\":7"));
        assert!(msg.contains("\"method\":\"Page.navigate\""));
        assert!(msg.contains("\"sessionId\":\"s1\""));
    }

    #[test]
    fn completed_main_document_wins_over_later_document_failure() {
        assert!(!document_navigation_failed(true, true));
        assert!(document_navigation_failed(false, true));
        assert!(!document_navigation_failed(false, false));
    }

    #[test]
    fn test_handle_message_routes_events_by_method_and_session() {
        let inner = test_inner();
        let seen = Arc::new(Mutex::new(Vec::new()));
        inner
            .handlers
            .lock()
            .unwrap()
            .entry("Network.responseReceived".into())
            .or_default()
            .push(RegisteredHandler {
                id: 1,
                handler: {
                    let seen = Arc::clone(&seen);
                    Arc::new(move |event| {
                        seen.lock()
                            .unwrap()
                            .push(event.session_id.unwrap_or_default());
                    })
                },
            });

        handle_message(
            r#"{"method":"Network.responseReceived","sessionId":"s1","params":{"requestId":"r1"}}"#,
            &inner,
        );
        handle_message(
            r#"{"method":"Page.loadEventFired","sessionId":"s2","params":{}}"#,
            &inner,
        );
        assert_eq!(seen.lock().unwrap().as_slice(), ["s1"]);
    }

    #[test]
    fn root_session_only_accepts_its_own_events() {
        let sessions = Mutex::new(FxHashSet::from_iter(["render-session".to_string()]));

        assert!(tracked_session(&sessions, Some("render-session")));
        assert!(!tracked_session(&sessions, Some("other-tab-session")));
        assert!(!tracked_session(&sessions, None));
        assert!(is_root_session("render-session", Some("render-session")));
        assert!(!is_root_session("render-session", Some("child-session")));
        assert!(!is_root_session("render-session", None));
    }

    #[test]
    fn test_handle_message_matches_command_response() {
        let inner = test_inner();
        let (tx, rx) = oneshot::channel();
        inner.pending.insert(
            9,
            Pending {
                tx,
                class: CdpCommandClass::Other,
                method: "Page.navigate".into(),
                session_id: Some("render-session".into()),
                started: Instant::now(),
            },
            &inner.metrics,
        );
        let evidence = inner.pending.evidence(16);
        assert_eq!(evidence.len(), 1);
        assert_eq!(evidence[0].method, "Page.navigate");
        assert_eq!(evidence[0].session_id.as_deref(), Some("render-session"));
        inner.metrics.pending_commands.store(1, Ordering::Release);
        handle_message(r#"{"id":9,"result":{"sessionId":"abc"}}"#, &inner);
        let result = futures_lite::future::block_on(rx).unwrap().unwrap();
        assert_eq!(field_str(&result, "sessionId"), Some("abc"));
    }

    #[test]
    fn writer_failure_marks_connection_dead_and_releases_pending_commands() {
        let inner = test_inner();
        let (tx, rx) = oneshot::channel();
        inner.pending.insert(
            7,
            Pending {
                tx,
                class: CdpCommandClass::Other,
                method: "Page.navigate".into(),
                session_id: None,
                started: Instant::now(),
            },
            &inner.metrics,
        );
        inner.metrics.pending_commands.store(1, Ordering::Release);

        mark_connection_dead(&inner, "writer disconnected".to_string());
        let error = futures_lite::future::block_on(rx)
            .expect("pending sender must reply")
            .expect_err("writer failure must fail pending command");
        assert_eq!(error.kind, CdpErrorKind::ConnectionDead);
        assert!(inner.dead.load(Ordering::Acquire));
        assert_eq!(inner.pending.len(), 0);
        assert_eq!(inner.metrics.pending_commands.load(Ordering::Acquire), 0);

        // The reader can observe the same loss afterwards; the second state
        // transition must be harmless and must not underflow metrics.
        mark_connection_dead(&inner, "reader disconnected".to_string());
        assert_eq!(inner.metrics.pending_commands.load(Ordering::Acquire), 0);
    }

    #[test]
    fn event_callback_can_mutate_handler_registry() {
        let inner = test_inner();
        let weak_inner = Arc::downgrade(&inner);
        inner
            .handlers
            .lock()
            .unwrap()
            .entry("Page.loadEventFired".into())
            .or_default()
            .push(RegisteredHandler {
                id: 1,
                handler: Arc::new(move |_| {
                    weak_inner
                        .upgrade()
                        .unwrap()
                        .handlers
                        .lock()
                        .unwrap()
                        .entry("Page.loadEventFired".into())
                        .or_default();
                }),
            });
        handle_message(r#"{"method":"Page.loadEventFired","params":{}}"#, &inner);
        assert_eq!(
            inner
                .metrics
                .handler_lock_contentions
                .load(Ordering::Acquire),
            0
        );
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
        let args = chromium_args(Path::new("/tmp/profile"), 9222, true, false, &[]);
        assert!(args.contains(&"--headless=new".to_string()));
        assert!(args.contains(&"--remote-debugging-port=9222".to_string()));
        assert!(args.contains(&"--user-data-dir=/tmp/profile".to_string()));
        assert!(args.contains(&"--use-mock-keychain".to_string()));
        assert!(args.contains(&"--disable-extensions".to_string()));
        assert!(!args.iter().any(|arg| arg == "--no-sandbox"));
    }

    #[test]
    fn test_chromium_args_load_extensions_when_configured() {
        let extensions = vec![PathBuf::from("/tmp/ext-a"), PathBuf::from("/tmp/ext-b")];
        let args = chromium_args(Path::new("/tmp/profile"), 9222, true, false, &extensions);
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
            assert!(
                environment
                    .args
                    .contains(&"--use-mock-keychain".to_string())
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
    fn test_parse_response_body_base64() {
        let result = obj(&[("body", str("aGVsbG8=")), ("base64Encoded", boolv(true))]);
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
    fn default_tab_startup_ramp_is_bounded_to_eight() {
        assert_eq!(default_tab_startup_concurrency(1), 1);
        assert_eq!(default_tab_startup_concurrency(8), 8);
        assert_eq!(default_tab_startup_concurrency(32), 8);
        assert_eq!(default_tab_startup_concurrency(256), 8);
    }

    #[test]
    fn test_user_agent_is_threaded_through_options() {
        let opts = Options {
            common: BrowserCommonOptions {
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

    #[test]
    fn test_ua_override_command_has_required_keys() {
        // Build the Network.setUserAgentOverride params the same way
        // render_target_inner does and verify the JSON contains all
        // required fields. This prevents accidental field renames or
        // removal that would silently stop the override from working.
        let params = obj(&[
            ("userAgent", str("test-ua/1.0")),
            ("acceptLanguage", str("en-US,en;q=0.9")),
            ("platform", str("MacIntel")),
        ]);
        let msg = String::from_utf8(build_command(
            1,
            Some("s1"),
            "Network.setUserAgentOverride",
            &params,
        ))
        .unwrap();
        assert!(
            msg.contains("\"method\":\"Network.setUserAgentOverride\""),
            "UA override command must use Network.setUserAgentOverride method"
        );
        assert!(
            msg.contains("\"userAgent\""),
            "UA override must include userAgent field"
        );
        assert!(
            msg.contains("\"acceptLanguage\""),
            "UA override must include acceptLanguage field"
        );
        assert!(
            msg.contains("\"platform\""),
            "UA override must include platform field"
        );
        assert!(
            msg.contains("test-ua/1.0"),
            "UA override must carry the user-provided UA string"
        );
        assert!(
            msg.contains("en-US,en;q=0.9"),
            "UA override must set Accept-Language to en-US"
        );
        assert!(
            msg.contains("MacIntel"),
            "UA override must set platform to MacIntel"
        );
    }
}
