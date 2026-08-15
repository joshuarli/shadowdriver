use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{self, Arc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rustc_hash::FxHashSet;
use url::Url;

use miniserde::json;

use crate::bidi::BidiConnection;
use crate::process;
use crate::rt::sync::{AsyncMutex, Semaphore};
use crate::{
    BrowserCommonOptions, BrowserError, CollectedResponse, HiddenContentBounds, ReadinessReason,
    ReadinessSnapshot, RenderResult, ResponseHeader, ResponseMetadata, StylesheetSnapshot,
};

const MAX_TRACE_EVENTS: usize = 1000;

fn readiness_snapshot(info: &json::Value) -> ReadinessSnapshot {
    let readiness = get_field(info, "readiness");
    let number = |name| match get_field(readiness, name) {
        json::Value::Number(json::Number::U64(value)) => *value,
        json::Value::Number(json::Number::I64(value)) => u64::try_from(*value).unwrap_or(0),
        _ => 0,
    };
    ReadinessSnapshot {
        termination: field_str(readiness, "termination")
            .unwrap_or("unknown")
            .to_string(),
        termination_reason: ReadinessReason::parse(
            field_str(readiness, "terminationReason").unwrap_or("unknown"),
        ),
        dom_mutations: number("domMutations"),
        last_mutation_ms: match get_field(readiness, "lastMutation") {
            json::Value::Number(json::Number::F64(value)) => *value,
            json::Value::Number(json::Number::U64(value)) => *value as f64,
            _ => 0.0,
        },
        pending_timers: number("pendingTimers"),
        pending_intervals: number("pendingIntervals"),
        pending_idle_callbacks: number("pendingIdleCallbacks"),
        pending_animation_frames: number("pendingAnimationFrames"),
        pending_network: number("pendingNetwork"),
        pending_images: number("pendingImages"),
        pending_videos: number("pendingVideos"),
        pending_xhr: number("pendingXhr"),
        pending_web_sockets: number("pendingWebSockets"),
        pending_event_sources: number("pendingEventSources"),
        pending_custom_elements: number("pendingCustomElements"),
        pending_fonts: number("pendingFonts"),
        pending_microtasks: number("pendingMicrotasks"),
        cdp_active_requests: number("cdpActiveRequests"),
        cdp_open_streams: number("cdpOpenStreams"),
        cdp_seen_requests: number("cdpSeenRequests"),
        cdp_request_types: match get_field(readiness, "cdpRequestTypes") {
            json::Value::Array(values) => values
                .iter()
                .filter_map(|value| match value {
                    json::Value::String(value) => Some(value.clone()),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        },
        lazy_strategies: match get_field(readiness, "lazyStrategies") {
            json::Value::Array(values) => values
                .iter()
                .filter_map(|value| match value {
                    json::Value::String(value) => Some(value.clone()),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        },
        outstanding_lazy_observers: number("outstandingLazyObservers"),
        active_network: Vec::new(),
        policy_changes: match get_field(readiness, "policyChanges") {
            json::Value::Array(values) => values
                .iter()
                .filter_map(|value| match value {
                    json::Value::String(value) => Some(value.clone()),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        },
        content_elements: number("contentElements"),
        control_elements: number("controlElements"),
        overlay_elements: number("overlayElements"),
        loading_elements: number("loadingElements"),
        decorative_elements: number("decorativeElements"),
        network_completed_requests: number("networkCompletedRequests"),
        network_failed_requests: number("networkFailedRequests"),
        network_canceled_requests: number("networkCanceledRequests"),
        network_redirects: number("networkRedirects"),
        navigation_count: number("navigationCount"),
        target_count: number("targetCount").max(1),
        frame_target_count: number("frameTargetCount"),
        worker_target_count: number("workerTargetCount"),
        service_worker_target_count: number("serviceWorkerTargetCount"),
        extension_target_count: number("extensionTargetCount"),
        detached_target_count: number("detachedTargetCount"),
        stylesheet_count: number("stylesheetCount"),
        stylesheet_order: match get_field(readiness, "stylesheetOrder") {
            json::Value::Array(values) => values
                .iter()
                .filter_map(|value| match value {
                    json::Value::String(value) => Some(value.clone()),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        },
        stylesheet_details: stylesheet_snapshots(get_field(readiness, "stylesheetDetails")),
        unreadable_stylesheets: number("unreadableStylesheets"),
        hidden_content: number("hiddenContent"),
        hidden_content_samples: match get_field(readiness, "hiddenContentSamples") {
            json::Value::Array(values) => values
                .iter()
                .filter_map(|value| match value {
                    json::Value::String(value) => Some(value.clone()),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        },
        hidden_content_bounds: hidden_content_bounds(get_field(readiness, "hiddenContentBounds")),
        component_finalizations: number("componentFinalizations"),
        activity_quiet_polls: number("activityQuietPolls"),
        activity_deadline_ms: number("activityDeadlineMs"),
        stable_frames: number("stableFrames"),
        layout_shifts: number("layoutShifts"),
        visual_capture_count: number("visualCaptureCount"),
        visual_stable: matches!(
            get_field(readiness, "visualStable"),
            json::Value::Bool(true)
        ),
        visual_width: number("visualWidth"),
        visual_height: number("visualHeight"),
        visual_hashes: match get_field(readiness, "visualHashes") {
            json::Value::Array(values) => values
                .iter()
                .filter_map(|value| match value {
                    json::Value::String(value) => Some(value.clone()),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        },
        visual_layout_stable: matches!(
            get_field(readiness, "visualLayoutStable"),
            json::Value::Bool(true)
        ),
        visual_layout_width: number("visualLayoutWidth"),
        visual_layout_height: number("visualLayoutHeight"),
    }
}

#[derive(Debug, Clone)]
pub struct Options {
    pub common: BrowserCommonOptions,
    pub binary: PathBuf,
    pub profile_dir: PathBuf,
    pub stealth: bool,
    pub debug_trace_dir: Option<PathBuf>,
    pub user_agent: String,
}

pub struct Pool {
    _opts: Options,
    sem: Arc<Semaphore>,
    get_data_sem: Arc<Semaphore>,
    state: AsyncMutex<BrowserState>,
    active: AtomicUsize,
    profile_dir: PathBuf,
    terminated: AtomicBool,
}

struct BrowserState {
    conn: Option<BidiConnection>,
    child: Option<std::process::Child>,
    port: u16,
    /// Whether this pool owns the browser process. true when we launched it
    /// ourselves; false when connected to an existing browser. Only the owner
    /// terminates the process on shutdown.
    owns_browser: bool,
}

#[derive(Default)]
struct BidiNetworkCounters {
    completed: AtomicU64,
    failed: AtomicU64,
    canceled: AtomicU64,
    redirects: AtomicU64,
}

/// Try to connect to an already-running Firefox using the saved BiDi port.
/// Returns None when no browser is running, the port file is stale, or the
/// BiDi handshake fails. On success the caller gets (conn, child, port,
/// owns_browser) with owns_browser set to false.
async fn try_connect_existing_firefox(
    profile_dir: &std::path::Path,
) -> Option<(
    Option<BidiConnection>,
    Option<std::process::Child>,
    u16,
    bool,
)> {
    let port = process::read_port_file(profile_dir)?;
    if !process::browser_pid_alive(profile_dir) {
        return None;
    }
    let conn = BidiConnection::connect(port).await.ok()?;
    let alive = process::browser_pid_alive(profile_dir);
    tracing::info!(
        "connected to existing Firefox on port {port} (browser {}alive)",
        if alive { "" } else { "not " }
    );
    Some((Some(conn), None, port, false))
}

impl Pool {
    pub async fn new(mut opts: Options) -> Result<Self, String> {
        opts.profile_dir = managed_profile_dir(&opts.profile_dir)?;

        // Try to connect to an already-running Firefox first. If another
        // grab process is using this profile, we share its browser instead
        // of launching a second one.
        let (conn, child, port, owns_browser) =
            if let Some(existing) = try_connect_existing_firefox(&opts.profile_dir).await {
                existing
            } else {
                // No existing browser — clean up any stale processes and launch.
                process::terminate_profile_processes(&opts.profile_dir);
                let port = process::free_port()?;
                let child = process::launch_firefox(
                    &opts.binary,
                    &opts.profile_dir,
                    port,
                    opts.common.headless,
                    opts.common.http_only,
                )?;
                process::poll_bidi(port, Duration::from_secs(15)).await?;
                let conn = BidiConnection::connect(port).await?;
                process::save_bidi_port(&opts.profile_dir, port).ok();
                process::save_browser_pid(&opts.profile_dir, child.id());
                (Some(conn), Some(child), port, true)
            };

        Ok(Pool {
            sem: Arc::new(Semaphore::new(opts.common.workers)),
            get_data_sem: Arc::new(Semaphore::new(opts.common.workers)),
            state: AsyncMutex::new(BrowserState {
                conn,
                child,
                port,
                owns_browser,
            }),
            active: AtomicUsize::new(0),
            profile_dir: opts.profile_dir.clone(),
            terminated: AtomicBool::new(false),
            _opts: opts,
        })
    }

    pub async fn render(&self, url: &str) -> Result<RenderResult, BrowserError> {
        let _permit = self
            .sem
            .acquire()
            .await
            .map_err(|_| BrowserError::PoolClosed)?;
        let _active = ActiveRenderGuard::new(&self.active, url);

        let conn = self.connection().await?;
        let trace = DebugTrace::new(url, self._opts.debug_trace_dir.clone());

        // Create tab.
        let create_result = conn
            .command("browsingContext.create", obj(&[("type", str("tab"))]))
            .await?;
        let context = val_str(get_field(&create_result, "context")).to_string();

        let render_timeout = self._opts.common.render_timeout;
        let result = crate::rt::timeout(render_timeout, async {
        // Set viewport. In headless mode use 947 px height so there is a
        // realistic gap between innerHeight and outerHeight. A viewport that
        // equals the screen height is a headless tell — real browsers have
        // window chrome (tab bar, address bar) consuming vertical space.
        let viewport_height: u64 = if self._opts.common.headless { 947 } else { 1080 };
        let setvp = obj(&[
            ("context", str(&context)),
            (
                "viewport",
                obj(&[("width", num(1920)), ("height", num(viewport_height))]),
            ),
        ]);
        conn.command("browsingContext.setViewport", setvp).await?;

        let document_start_params = obj(&[
            ("functionDeclaration", str(crate::document_start_js())),
            ("contexts", json::Value::Array({
                let mut a = json::Array::new();
                a.push(str(&context));
                a
            })),
        ]);
        conn.command("script.addPreloadScript", document_start_params).await.ok();
        for source in &self._opts.common.document_start_hooks {
            let params = obj(&[
                ("functionDeclaration", str(source)),
                (
                    "contexts",
                    json::Value::Array({
                        let mut a = json::Array::new();
                        a.push(str(&context));
                        a
                    }),
                ),
            ]);
            conn.command("script.addPreloadScript", params).await.ok();
        }

        // Stealth preload script — runs before every page script to make the
        // browser look like a normal Firefox, not a WebDriver-controlled one.
        //
        // prefs set dom.webdriver.enabled=false, which makes navigator.webdriver
        // return false, but a real browser returns undefined. This script patches
        // that and aligns window/screen dimensions with the headless viewport
        // (innerHeight=947, outerHeight=1080) to create a realistic browser-chrome gap.
        let stealth_js = include_str!("../js/firefox/stealth.js");
        if self._opts.stealth {
            let preload_params = obj(&[
                ("functionDeclaration", str(stealth_js)),
                (
                    "contexts",
                    json::Value::Array({
                        let mut a = json::Array::new();
                        a.push(str(&context));
                        a
                    }),
                ),
            ]);
            conn.command("script.addPreloadScript", preload_params)
                .await
                .ok();
        }

        // Track completed responses from network.responseCompleted events.
        // We store (request_id, url, mime_type) for each completed response.
        let completed: Arc<sync::Mutex<Vec<(String, String, String, ResponseMetadata)>>> =
            Arc::new(sync::Mutex::new(Vec::new()));
        let active_requests = Arc::new(sync::Mutex::new(FxHashSet::default()));
        let network_counters = Arc::new(BidiNetworkCounters::default());
        let document_metadata: Arc<sync::Mutex<Option<ResponseMetadata>>> =
            Arc::new(sync::Mutex::new(None));
        let _before_request_handler = {
            let active_requests = Arc::clone(&active_requests);
            let network_counters = Arc::clone(&network_counters);
            let context2 = context.clone();
            let trace = trace.clone();
            conn.add_handler(
                "network.beforeRequestSent",
                Box::new(move |params: json::Value| {
                    if field_str(&params, "context").unwrap_or("") != context2.as_str() {
                        return;
                    }
                    let request = get_field(&params, "request");
                    let request_id = field_str(request, "request").unwrap_or("");
                    if request_id.is_empty() {
                        return;
                    }
                    if value_as_u64(get_field(&params, "redirectCount")).unwrap_or(0) > 0 {
                        network_counters.redirects.fetch_add(1, Ordering::Relaxed);
                    }
                    active_requests.lock().unwrap().insert(request_id.to_string());
                    trace.record_phase("network_request_started");
                }),
            )
        };
        let _response_completed_handler = {
            let completed2 = Arc::clone(&completed);
            let active_requests = Arc::clone(&active_requests);
            let network_counters = Arc::clone(&network_counters);
            let document_metadata = Arc::clone(&document_metadata);
            let context2 = context.clone();
            let trace = trace.clone();
            conn.add_handler(
                "network.responseCompleted",
                Box::new(move |params: json::Value| {
                    let event_context = field_str(&params, "context").unwrap_or("");
                    if !event_context.is_empty() && event_context != context2.as_str() {
                        return;
                    }
                    let req = get_field(&params, "request");
                    let req_id = field_str(req, "request").unwrap_or("").to_string();
                    let resp = get_field(&params, "response");
                    let url = val_str(get_field(resp, "url")).to_string();
                    let mime = val_str(get_field(resp, "mimeType")).to_string();
                    let metadata = response_metadata(resp);
                    trace.record_response_completed(&params);
                    if mime.starts_with("text/html") {
                        let mut document = document_metadata.lock().unwrap();
                        if document.is_none() {
                            *document = Some(metadata.clone());
                        }
                    }
                    if !req_id.is_empty() {
                        active_requests.lock().unwrap().remove(&req_id);
                        network_counters.completed.fetch_add(1, Ordering::Relaxed);
                        let mut v = completed2.lock().unwrap();
                        v.push((req_id, url, mime, metadata));
                    }
                }),
            )
        };
        let _fetch_error_handler = {
            let active_requests = Arc::clone(&active_requests);
            let network_counters = Arc::clone(&network_counters);
            let context2 = context.clone();
            conn.add_handler(
                "network.fetchError",
                Box::new(move |params: json::Value| {
                    if field_str(&params, "context").unwrap_or("") != context2.as_str() {
                        return;
                    }
                    let request = get_field(&params, "request");
                    let request_id = field_str(request, "request").unwrap_or("");
                    if !request_id.is_empty() {
                        active_requests.lock().unwrap().remove(request_id);
                        network_counters.failed.fetch_add(1, Ordering::Relaxed);
                        let error = field_str(&params, "errorText").unwrap_or("");
                        if error.to_ascii_lowercase().contains("abort")
                            || error.to_ascii_lowercase().contains("cancel")
                        {
                            network_counters.canceled.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                }),
            )
        };

        // Subscribe to network events for this context.
        let mut events_arr = json::Array::new();
        events_arr.push(str("network.responseCompleted"));
        events_arr.push(str("network.beforeRequestSent"));
        events_arr.push(str("network.fetchError"));
        let mut ctxs_arr = json::Array::new();
        ctxs_arr.push(str(&context));
        let sub = obj(&[
            ("events", json::Value::Array(events_arr)),
            ("contexts", json::Value::Array(ctxs_arr)),
        ]);
        let _ = conn.command("session.subscribe", sub).await;

        let collector_id = if self._opts.common.collect_assets {
            // Start collecting response bodies for this context.
            // Firefox 143+ requires maxEncodedDataSize (max bytes to collect per body)
            // and dataTypes (array of "request" | "response" | "both").
            let mut data_types = json::Array::new();
            data_types.push(str("response"));
            let collector = obj(&[
                ("context", str(&context)),
                ("dataTypes", json::Value::Array(data_types)),
                // Firefox 200 MB total pool — must be strictly less.
                ("maxEncodedDataSize", num(199_999_999)),
            ]);
            match conn.command("network.addDataCollector", collector).await {
                Ok(ref result) => field_str(result, "collector").map(|s| s.to_string()),
                Err(ref e) => {
                    tracing::warn!("network.addDataCollector failed: {e}");
                    None
                }
            }
        } else {
            None
        };

        // Discard any responseCompleted events from before the collector was
        // active (e.g. the tab's initial about:blank navigation).
        completed.lock().unwrap().clear();

        // Navigate — use "interactive" so we don't block on all subresources
        // (which can hit the 60 s BiDi command timeout on media-heavy pages).
        // We poll readyState separately below with a bounded deadline.
        let nav = obj(&[
            ("context", str(&context)),
            ("url", str(url)),
            ("wait", str("interactive")),
        ]);
        conn.command("browsingContext.navigate", nav).await?;
        trace.record_phase("navigation_started");

        // Poll document.readyState until "complete" so the BiDi collector
        // captures all subresources, but reserve ≥30 s of the render_timeout
        // for settle, preload, and body draining.
        {
            let ready_timeout = Duration::from_secs(
                (render_timeout.as_secs().saturating_sub(30)).max(10),
            );
            let ready_deadline = crate::rt::Instant::now() + ready_timeout;
            loop {
                let eval = obj(&[
                    ("expression", str("document.readyState")),
                    ("target", obj(&[("context", str(&context))])),
                    ("awaitPromise", json::Value::Bool(false)),
                ]);
                if let Ok(result) = conn.command("script.evaluate", eval).await {
                    let state = val_str(get_field(get_field(&result, "result"), "value"));
                    if state == "complete" {
                        break;
                    }
                }
                if crate::rt::Instant::now() >= ready_deadline {
                    break;
                }
                crate::rt::sleep(Duration::from_millis(50)).await;
            }
        }
        trace.record_phase("navigation_loaded");

        // Force lazy-loaded content to appear instantly by tricking the page
        // into thinking the viewport covers the entire scroll height, and
        // synthetically firing all IntersectionObserver callbacks. This
        // replaces the need for --scroll on most pages.
        let force_lazy = obj(&[
            ("expression", str(crate::force_lazy_load_js())),
            ("target", obj(&[("context", str(&context))])),
            ("awaitPromise", json::Value::Bool(false)),
        ]);
        let _ = conn.command("script.evaluate", force_lazy).await;
        trace.record_phase("lazy_forced");

        // Settle: wait for the DOM to stop mutating when requested. A zero
        // settle duration skips the browser-side MutationObserver entirely.
        wait_for_dom_settled(&conn, &context, self._opts.common.settle).await;
        trace.record_phase("initial_settle");

        // Auto-scroll.
        if self._opts.common.scroll {
            let scroll_js = include_str!("../js/firefox/scroll.js");
            let eval = obj(&[
                ("expression", str(scroll_js)),
                ("target", obj(&[("context", str(&context))])),
                ("awaitPromise", json::Value::Bool(true)),
            ]);
            conn.command("script.evaluate", eval).await?;
            wait_for_dom_settled(&conn, &context, self._opts.common.settle).await;
            trace.record_phase("scroll_settled");
        }

        // Force the browser to fetch every image variant (srcset thumbnails,
        // lightbox full-size images, lazy-load placeholders) and every font
        // referenced by @font-face rules. We use fetch() so responses go
        // through the browser's network stack and are captured by the BiDi
        // collector. Batched to avoid flooding the WebSocket.
        let preload_js = include_str!("../js/preload.js");
        let eval = obj(&[
            ("expression", str(preload_js)),
            ("target", obj(&[("context", str(&context))])),
            ("awaitPromise", json::Value::Bool(true)),
        ]);
        conn.command("script.evaluate", eval).await?;
        trace.record_phase("preload_complete");

        // Apply serialization fixups before final readiness so shadow roots,
        // adopted styles, media placeholders, and cleanup mutations are part
        // of the stability decision.
        let fixup = obj(&[
            ("expression", str(crate::pre_capture_fixups_js())),
            ("target", obj(&[("context", str(&context))])),
            ("awaitPromise", json::Value::Bool(false)),
        ]);
        let _ = conn.command("script.evaluate", fixup).await;

        let capture_options = obj(&[
            ("expression", str(&format!(
                "window.__grabCaptureOptions = {{finalizeReveals:{}}};",
                self._opts.common.finalize_reveals
            ))),
            ("target", obj(&[("context", str(&context))])),
            ("awaitPromise", json::Value::Bool(false)),
        ]);
        let _ = conn.command("script.evaluate", capture_options).await;
        let final_ready = obj(&[
            ("expression", str(crate::final_readiness_js())),
            ("target", obj(&[("context", str(&context))])),
            ("awaitPromise", json::Value::Bool(true)),
        ]);
        conn.command("script.evaluate", final_ready).await.ok();
        trace.record_phase("finalization_complete");

        // Client hooks remain immediately before HTML capture.
        for source in &self._opts.common.pre_capture_hooks {
            let eval = obj(&[
                ("expression", str(source)),
                ("target", obj(&[("context", str(&context))])),
                ("awaitPromise", json::Value::Bool(true)),
            ]);
            let _ = conn.command("script.evaluate", eval).await;
        }

        // Get HTML.
        let eval = obj(&[
            ("expression", str("document.documentElement.outerHTML")),
            ("target", obj(&[("context", str(&context))])),
            ("awaitPromise", json::Value::Bool(false)),
        ]);
        let html_result = conn.command("script.evaluate", eval).await?;
        let html = val_str(get_field(get_field(&html_result, "result"), "value")).to_string();
        trace.record_phase("html_captured");

        // Get URL + title + canvas data URIs.
        let eval = obj(&[
            (
                "expression",
                str("JSON.stringify({url:location.href,title:document.title,canvases:window._grabCanvases||[],readiness:window.__grabReadinessSnapshot?window.__grabReadinessSnapshot():{}})"),
            ),
            ("target", obj(&[("context", str(&context))])),
            ("awaitPromise", json::Value::Bool(false)),
        ]);
        let info_result = conn.command("script.evaluate", eval).await?;
        let info_json = val_str(get_field(get_field(&info_result, "result"), "value"));
        let (final_url, title, canvas_data_uris, mut readiness) = if let Ok(info) = json::from_str::<json::Value>(info_json) {
            let u = field_str(&info, "url").unwrap_or(url).to_string();
            let t = field_str(&info, "title").unwrap_or("").to_string();
            let c = match &info {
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
            (u, t, c, readiness_snapshot(&info))
        } else {
            (url.to_string(), String::new(), Vec::new(), ReadinessSnapshot::default())
        };

        // Drain responseCompleted events until the browser goes idle.
        // We keep draining with 500ms pauses until two consecutive drains
        // come up empty (meaning no new responses for ~1s), or a 10s
        // deadline is exceeded.
        let mut collected = Vec::new();
        let mut seen: FxHashSet<String> = FxHashSet::default();
        let mut idle_drains = 0u32;
        let deadline = crate::rt::Instant::now() + Duration::from_secs(10);
        loop {
            let entries: Vec<(String, String, String, ResponseMetadata)> = {
                let mut v = completed.lock().unwrap();
                std::mem::take(&mut *v)
            };
            if entries.is_empty() {
                if crate::rt::Instant::now() >= deadline || idle_drains >= 2 {
                    break;
                }
                idle_drains += 1;
                crate::rt::sleep(Duration::from_millis(500)).await;
                continue;
            }
            idle_drains = 0;
            for (req_id, url, mime_type, metadata) in entries {
                if !seen.insert(req_id.clone()) {
                    continue;
                }
                if !self._opts.common.collect_assets {
                    continue;
                }
                let params = if let Some(ref cid) = collector_id {
                    obj(&[
                        ("context", str(&context)),
                        ("collector", str(cid)),
                        ("request", str(&req_id)),
                        ("dataType", str("response")),
                    ])
                } else {
                    obj(&[
                        ("context", str(&context)),
                        ("request", str(&req_id)),
                        ("dataType", str("response")),
                    ])
                };
                // cross-origin or pre-collector errors are expected; fallback handles them
                let _get_data_permit = self
                    .get_data_sem
                    .acquire()
                    .await
                    .map_err(|_| BrowserError::PoolClosed)?;
                if let Ok(result) = conn.command("network.getData", params).await
                    && let Some(body) = parse_response_body(&result)
                {
                    collected.push(CollectedResponse {
                        url,
                        body,
                        content_type: mime_type,
                        source: "bidi",
                        metadata,
                    });
                }
            }
        }

        readiness.network_completed_requests = network_counters.completed.load(Ordering::Relaxed);
        readiness.network_failed_requests = network_counters.failed.load(Ordering::Relaxed);
        readiness.network_canceled_requests = network_counters.canceled.load(Ordering::Relaxed);
        readiness.network_redirects = network_counters.redirects.load(Ordering::Relaxed);
        readiness.navigation_count = 1;
        readiness.target_count = 1;
        readiness.active_network = active_requests
            .lock()
            .unwrap()
            .iter()
            .map(|_request_id| crate::ActiveNetworkSnapshot {
                session_id: context.clone(),
                target_type: "page".into(),
                frame_id: context.clone(),
                resource_type: "unknown".into(),
                url: String::new(),
            })
            .collect();
        trace.record_readiness(&readiness);

        Ok::<_, BrowserError>(RenderResult {
            html,
            final_url,
            title,
            collected_responses: collected,
            document_metadata: document_metadata
                .lock()
                .unwrap()
                .clone()
                .unwrap_or_default(),
            canvas_data_uris,
            readiness,
        })
        }).await;

        let close = obj(&[("context", str(&context))]);
        conn.command("browsingContext.close", close).await.ok();

        match result {
            Ok(inner) => {
                if let Err(err) = &inner {
                    trace.write(&err.to_string());
                } else {
                    trace.write("ok");
                }
                inner
            }
            Err(_) => {
                let err = BrowserError::Timeout {
                    backend: "firefox",
                    timeout: render_timeout,
                };
                trace.write(&err.to_string());
                Err(err)
            }
        }
    }

    pub async fn set_cookies(&self, cookies: json::Value) -> Result<(), BrowserError> {
        let json::Value::Array(cookies) = cookies else {
            return Err(BrowserError::Protocol {
                backend: "firefox",
                message: "cookies must be a JSON array".into(),
                code: None,
            });
        };
        let conn = self.connection().await?;
        for cookie in cookies {
            let cookie = bidi_cookie(&cookie).map_err(|message| BrowserError::Protocol {
                backend: "firefox",
                message,
                code: None,
            })?;
            conn.command("storage.setCookie", obj(&[("cookie", cookie)]))
                .await?;
        }
        Ok(())
    }

    async fn connection(&self) -> Result<BidiConnection, BrowserError> {
        // Fast path: if the pool is tearing down, don't contend on the lock —
        // and don't restart a browser we're shutting down (mirrors chromium).
        // Without this, a page worker calling connection() after ^C tore the
        // browser down would hit the "restarting Firefox" path, racing the
        // shutdown.
        if self.terminated.load(Ordering::SeqCst) {
            return Err(BrowserError::PoolClosed);
        }
        let mut state = self.state.lock().await;
        // terminate() sets this flag *before* acquiring the lock, so by the
        // time we hold it the teardown has either run or is waiting on us.
        // Re-check under the lock so a ^C that arrived while we waited aborts
        // the restart instead of relaunching Firefox mid-shutdown.
        if self.terminated.load(Ordering::SeqCst) {
            return Err(BrowserError::PoolClosed);
        }
        if state.conn.is_none() || state.conn.as_ref().is_some_and(|c| c.is_dead()) {
            if !state.owns_browser {
                // The browser we connected to is gone. Promote to owner
                // and launch a fresh one instead of giving up.
                tracing::warn!(
                    port = state.port,
                    profile = %self.profile_dir.display(),
                    "shared Firefox is gone, launching replacement"
                );
            } else {
                tracing::warn!(
                    port = state.port,
                    profile = %self.profile_dir.display(),
                    "BiDi connection unavailable, restarting Firefox"
                );
            }
            self.restart_browser(&mut state).await?;
        }
        Ok(state.conn.as_ref().expect("connection initialized").clone())
    }

    async fn restart_browser(&self, state: &mut BrowserState) -> Result<(), BrowserError> {
        state.conn.take();
        state.child.take();
        // Move the blocking process termination off the async runtime so we
        // don't hold the state lock across a multi-second std::thread::sleep.
        let profile_dir = self.profile_dir.clone();
        crate::rt::spawn_blocking(move || {
            process::terminate_profile_processes(&profile_dir);
        })
        .await
        .map_err(|_| BrowserError::Backend {
            backend: "firefox",
            message: "terminate processes: spawn_blocking panicked".into(),
        })?;

        let port = process::free_port().map_err(|message| BrowserError::Backend {
            backend: "firefox",
            message,
        })?;
        let child = process::launch_firefox(
            &self._opts.binary,
            &self.profile_dir,
            port,
            self._opts.common.headless,
            self._opts.common.http_only,
        )
        .map_err(|message| BrowserError::Backend {
            backend: "firefox",
            message,
        })?;
        process::poll_bidi(port, Duration::from_secs(15))
            .await
            .map_err(|message| BrowserError::Backend {
                backend: "firefox",
                message,
            })?;
        let conn = BidiConnection::connect(port).await.map_err(|message| {
            BrowserError::ConnectionDead {
                backend: "firefox",
                message,
            }
        })?;
        process::save_bidi_port(&self.profile_dir, port).ok();
        process::save_browser_pid(&self.profile_dir, child.id());

        state.conn = Some(conn);
        state.child = Some(child);
        state.port = port;
        Ok(())
    }

    /// Sync cleanup used by Drop. Uses get_mut() to avoid locking since we
    /// have &mut self. Only meaningful when terminate() hasn't already run.
    pub fn close(&mut self) {
        if self.terminated.swap(true, Ordering::SeqCst) {
            return;
        }
        // Drop the connection first so the reader task exits cleanly.
        // BidiConnection holds the write_tx; dropping it signals the reader
        // to send a close frame and exit.
        let state = self.state.get_mut();
        state.conn.take();
        if let Some(mut child) = state.child.take() {
            process::kill_process_group(child.id());
            let _ = child.wait();
        }
        if state.owns_browser {
            process::terminate_profile_processes(&self.profile_dir);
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
        let (conn, child, owns_browser) = {
            let mut state = self.state.lock().await;
            (state.conn.take(), state.child.take(), state.owns_browser)
        };
        // Drop conn first; dropping conn's write_tx signals the reader task
        // to send a close frame and exit.
        drop(conn);
        if let Some(mut child) = child {
            let pid = child.id();
            crate::rt::spawn_blocking(move || {
                process::kill_process_group(pid);
            })
            .await
            .ok();
            let _ = child.wait();
        }
        if owns_browser {
            let profile_dir = self.profile_dir.clone();
            crate::rt::spawn_blocking(move || {
                process::terminate_profile_processes(&profile_dir);
            })
            .await
            .ok();
        }
    }
}

struct ActiveRenderGuard<'a> {
    active: &'a AtomicUsize,
    url: String,
    started: Instant,
}

impl<'a> ActiveRenderGuard<'a> {
    fn new(active: &'a AtomicUsize, url: &str) -> Self {
        let now_active = active.fetch_add(1, Ordering::Relaxed) + 1;
        tracing::debug!(url, active = now_active, "browser render start");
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
            "browser render finish"
        );
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        // close() checks the terminated flag, so if terminate().await
        // already ran this is a cheap no-op.
        self.close();
    }
}

#[derive(Clone)]
struct DebugTrace {
    dir: Option<PathBuf>,
    url: String,
    started: Instant,
    events: Arc<sync::Mutex<json::Array>>,
}

impl DebugTrace {
    fn new(url: &str, dir: Option<PathBuf>) -> Self {
        DebugTrace {
            dir,
            url: url.to_string(),
            started: Instant::now(),
            events: Arc::new(sync::Mutex::new(json::Array::new())),
        }
    }

    fn record_response_completed(&self, params: &json::Value) {
        if self.dir.is_none() {
            return;
        }

        let request = get_field(params, "request");
        let response = get_field(params, "response");
        let mut event = json::Object::new();
        event.insert(
            "tsMs".into(),
            num(self
                .started
                .elapsed()
                .as_millis()
                .try_into()
                .unwrap_or(u64::MAX)),
        );
        event.insert("method".into(), str("network.responseCompleted"));
        if let Some(context) = field_str(params, "context") {
            event.insert("context".into(), str(context));
        }
        if let Some(request_id) = field_str(request, "request") {
            event.insert("requestId".into(), str(request_id));
        }
        if let Some(url) = field_str(response, "url") {
            event.insert("url".into(), str(url));
        }
        if let Some(mime) = field_str(response, "mimeType") {
            event.insert("mimeType".into(), str(mime));
        }
        if let Some(status) = value_as_u64(get_field(response, "status")) {
            event.insert("status".into(), num(status));
        }

        let mut events = self.events.lock().unwrap();
        if events.len() < MAX_TRACE_EVENTS {
            events.push(json::Value::Object(event));
        }
    }

    fn record_phase(&self, phase: &str) {
        if self.dir.is_none() {
            return;
        }
        let mut event = json::Object::new();
        event.insert(
            "tsMs".into(),
            num(self
                .started
                .elapsed()
                .as_millis()
                .try_into()
                .unwrap_or(u64::MAX)),
        );
        event.insert("method".into(), str(phase));
        let mut events = self.events.lock().unwrap();
        if events.len() < MAX_TRACE_EVENTS {
            events.push(json::Value::Object(event));
        }
    }

    fn record_readiness(&self, readiness: &ReadinessSnapshot) {
        if self.dir.is_none() {
            return;
        }
        let mut event = json::Object::new();
        event.insert("termination".into(), str(&readiness.termination));
        event.insert(
            "terminationReason".into(),
            str(readiness.termination_reason.as_str()),
        );
        event.insert("domMutations".into(), num(readiness.dom_mutations));
        event.insert("pendingNetwork".into(), num(readiness.pending_network));
        event.insert(
            "networkCompleted".into(),
            num(readiness.network_completed_requests),
        );
        event.insert(
            "networkFailed".into(),
            num(readiness.network_failed_requests),
        );
        event.insert("stableFrames".into(), num(readiness.stable_frames));
        event.insert(
            "tsMs".into(),
            num(self
                .started
                .elapsed()
                .as_millis()
                .try_into()
                .unwrap_or(u64::MAX)),
        );
        event.insert("method".into(), str("readiness_snapshot"));
        let mut events = self.events.lock().unwrap();
        if events.len() < MAX_TRACE_EVENTS {
            events.push(json::Value::Object(event));
        }
    }

    fn write(&self, error: &str) {
        let Some(dir) = &self.dir else {
            return;
        };
        if let Err(e) = std::fs::create_dir_all(dir) {
            tracing::warn!("failed to create Firefox debug trace dir: {e}");
            return;
        }

        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_millis())
            .unwrap_or_default();
        let path = dir.join(format!("firefox-{stamp}-{}.json", std::process::id()));
        let events = self.events.lock().unwrap().clone();
        let mut root = json::Object::new();
        root.insert("backend".into(), str("firefox"));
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
        let text = json::to_string(&json::Value::Object(root));
        if let Err(e) = std::fs::write(&path, text) {
            tracing::warn!(
                "failed to write Firefox debug trace {}: {e}",
                path.display()
            );
        } else {
            tracing::warn!("wrote Firefox debug trace {}", path.display());
        }
    }
}

fn managed_profile_dir(root: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(root).map_err(|e| format!("create Firefox profile root: {e}"))?;
    // Use a stable name so cookies (e.g. cf_clearance from a prior
    // --headful session) persist across runs.
    Ok(root.join("profile"))
}

/// Wait for the DOM to stop mutating. Injects a MutationObserver that resolves
/// a promise when no DOM mutations have occurred for the requested duration,
/// with a hard cap slightly beyond it. Event-driven instead of a fixed sleep —
/// static pages resolve almost instantly while JS-heavy pages get the time they
/// need.
async fn wait_for_dom_settled(conn: &BidiConnection, context: &str, settle: Duration) {
    if settle.is_zero() {
        return;
    }
    let stability_ms = settle.as_millis().min(u128::from(u64::MAX)) as u64;
    let max_ms = stability_ms.saturating_add(5000);
    let expression = format!(
        include_str!("../js/dom_settle.js"),
        STABILITY = stability_ms,
        MAX = max_ms,
    );
    let eval = obj(&[
        ("expression", str(&expression)),
        ("target", obj(&[("context", str(context))])),
        ("awaitPromise", json::Value::Bool(true)),
    ]);
    let _ = conn.command("script.evaluate", eval).await;
}

fn str(s: &str) -> json::Value {
    json::Value::String(s.to_string())
}

fn num(n: u64) -> json::Value {
    json::Value::Number(json::Number::U64(n))
}

fn obj(pairs: &[(&str, json::Value)]) -> json::Value {
    let mut m = json::Object::new();
    for (k, v) in pairs {
        m.insert(k.to_string(), v.clone());
    }
    json::Value::Object(m)
}

fn bidi_cookie(value: &json::Value) -> Result<json::Value, String> {
    let json::Value::Object(source) = value else {
        return Err("cookie must be an object".into());
    };
    let name = field_str(value, "name").ok_or("cookie needs a string name")?;
    let raw_value = field_str(value, "value").ok_or("cookie needs a string value")?;
    let domain = field_str(value, "domain")
        .map(ToOwned::to_owned)
        .or_else(|| {
            field_str(value, "url")
                .and_then(|url| Url::parse(url).ok())
                .and_then(|url| url.host_str().map(ToOwned::to_owned))
        })
        .ok_or("cookie needs a domain or URL with a host")?;
    let mut cookie = json::Object::new();
    cookie.insert("name".into(), str(name));
    cookie.insert(
        "value".into(),
        obj(&[("type", str("string")), ("value", str(raw_value))]),
    );
    cookie.insert("domain".into(), str(&domain));
    cookie.insert("path".into(), str(field_str(value, "path").unwrap_or("/")));
    cookie.insert(
        "secure".into(),
        json::Value::Bool(matches!(
            source.get("secure"),
            Some(json::Value::Bool(true))
        )),
    );
    cookie.insert(
        "httpOnly".into(),
        json::Value::Bool(matches!(
            source.get("httpOnly"),
            Some(json::Value::Bool(true))
        )),
    );
    let same_site = match field_str(value, "sameSite") {
        Some("Strict" | "strict") => "strict",
        Some("None" | "none" | "no_restriction") => "none",
        Some("Lax" | "lax") => "lax",
        _ => "default",
    };
    cookie.insert("sameSite".into(), str(same_site));
    if let Some(expiry) = source
        .get("expires")
        .or_else(|| source.get("expirationDate"))
    {
        cookie.insert("expiry".into(), expiry.clone());
    }
    Ok(json::Value::Object(cookie))
}

fn get_field<'a>(v: &'a json::Value, key: &str) -> &'a json::Value {
    match v {
        json::Value::Object(obj) => obj.get(key).unwrap_or(&json::Value::Null),
        _ => &json::Value::Null,
    }
}

fn stylesheet_snapshots(v: &json::Value) -> Vec<StylesheetSnapshot> {
    let json::Value::Array(values) = v else {
        return Vec::new();
    };
    values
        .iter()
        .map(|value| StylesheetSnapshot {
            url: field_str(value, "url").unwrap_or("").to_string(),
            media: field_str(value, "media").unwrap_or("").to_string(),
            disabled: matches!(get_field(value, "disabled"), json::Value::Bool(true)),
            readable: matches!(get_field(value, "readable"), json::Value::Bool(true)),
            rule_count: match get_field(value, "ruleCount") {
                json::Value::Number(json::Number::U64(number)) => *number,
                _ => 0,
            },
            order: match get_field(value, "order") {
                json::Value::Number(json::Number::U64(number)) => *number,
                _ => 0,
            },
        })
        .collect()
}

fn hidden_content_bounds(v: &json::Value) -> Vec<HiddenContentBounds> {
    let json::Value::Array(values) = v else {
        return Vec::new();
    };
    let number = |value: &json::Value| match value {
        json::Value::Number(json::Number::U64(number)) => *number as f64,
        json::Value::Number(json::Number::I64(number)) => *number as f64,
        json::Value::Number(json::Number::F64(number)) => *number,
        _ => 0.0,
    };
    values
        .iter()
        .map(|value| HiddenContentBounds {
            selector: field_str(value, "selector").unwrap_or("").to_string(),
            x: number(get_field(value, "x")),
            y: number(get_field(value, "y")),
            width: number(get_field(value, "width")),
            height: number(get_field(value, "height")),
        })
        .collect()
}

fn val_str(v: &json::Value) -> &str {
    match v {
        json::Value::String(s) => s,
        _ => "",
    }
}

fn field_str<'a>(v: &'a json::Value, key: &str) -> Option<&'a str> {
    match v {
        json::Value::Object(obj) => match obj.get(key) {
            Some(json::Value::String(s)) => Some(s),
            _ => None,
        },
        _ => None,
    }
}

fn response_metadata(response: &json::Value) -> ResponseMetadata {
    ResponseMetadata {
        status: value_as_u64(get_field(response, "status"))
            .and_then(|status| u16::try_from(status).ok())
            .unwrap_or(200),
        headers: response_headers(get_field(response, "headers")),
    }
}

fn response_headers(headers: &json::Value) -> Vec<ResponseHeader> {
    match headers {
        json::Value::Array(items) => items
            .iter()
            .filter_map(|item| {
                let name = field_str(item, "name")?.to_string();
                let value = get_field(item, "value");
                let value = field_str(value, "value")
                    .or(match value {
                        json::Value::String(s) => Some(s.as_str()),
                        _ => None,
                    })?
                    .to_string();
                Some(ResponseHeader { name, value })
            })
            .collect(),
        json::Value::Object(map) => map
            .iter()
            .filter_map(|(name, value)| {
                let value = match value {
                    json::Value::String(s) => s.clone(),
                    _ => return None,
                };
                Some(ResponseHeader {
                    name: name.clone(),
                    value,
                })
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn value_as_u64(v: &json::Value) -> Option<u64> {
    match v {
        json::Value::Number(json::Number::U64(n)) => Some(*n),
        json::Value::Number(json::Number::I64(n)) => u64::try_from(*n).ok(),
        json::Value::Number(json::Number::F64(n)) if *n >= 0.0 => Some(*n as u64),
        _ => None,
    }
}

fn parse_response_body(result: &json::Value) -> Option<Vec<u8>> {
    use base64::Engine;

    let bytes = get_field(result, "bytes");
    let btype = val_str(get_field(bytes, "type"));
    let value = val_str(get_field(bytes, "value"));

    if value.is_empty() {
        return None;
    }

    match btype {
        "string" => Some(value.as_bytes().to_vec()),
        "base64" => base64::engine::general_purpose::STANDARD.decode(value).ok(),
        _ => Some(value.as_bytes().to_vec()),
    }
}
