use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::{Duration, Instant};

use shadowdriver::{
    BrowserCommonOptions, BrowserOptions, ChromiumBackendOptions, DEFAULT_CHROMIUM_BINARY, Pool,
    RenderRequest,
};

mod support;
use support::chromium::{browser_test_lock, startup_environment_with_http_only, temp_profile_dir};
use support::http::{LocalHttpServer, Response};

#[test]
#[ignore = "requires local Chromium; performance stress"]
fn chromium_stress_32_tabs() -> Result<(), Box<dyn std::error::Error>> {
    run_stress(stress_tab_count(32))
}

#[test]
#[ignore = "requires local Chromium; performance stress"]
fn chromium_stress_64_tabs() -> Result<(), Box<dyn std::error::Error>> {
    run_stress(stress_tab_count(64))
}

#[test]
#[ignore = "requires local Chromium; performance stress"]
fn chromium_stress_256_tabs() -> Result<(), Box<dyn std::error::Error>> {
    run_stress(stress_tab_count(256))
}

/// A bounded startup-capacity diagnostic for the 256-tab acceptance test.
///
/// Unlike the acceptance run, this deliberately stops Chromium after a short
/// observation window. It makes a stalled target/transport startup visible
/// without mistaking a long fixture hold for useful throughput.
#[test]
#[ignore = "requires local Chromium; bounded 256-tab capacity diagnostic"]
fn chromium_stress_256_tab_capacity_probe() -> Result<(), Box<dyn std::error::Error>> {
    run_stress_with_probe(
        stress_tab_count(256),
        stress_probe_window(Duration::from_secs(20)),
    )
}

#[test]
#[ignore = "requires local Chromium; bounded startup-ramp comparison"]
fn chromium_startup_ramp_8_to_32() -> Result<(), Box<dyn std::error::Error>> {
    for startup_concurrency in [8, 16, 24, 32] {
        let _startup_concurrency = EnvironmentVariableGuard::set(
            "SHADOWDRIVER_TAB_STARTUP_CONCURRENCY",
            startup_concurrency.to_string(),
        );
        eprintln!("startup-ramp-point={startup_concurrency}");
        run_stress_with_probe(256, Duration::from_secs(8))?;
    }
    Ok(())
}

struct EnvironmentVariableGuard {
    name: &'static str,
    previous: Option<std::ffi::OsString>,
}

impl EnvironmentVariableGuard {
    fn set(name: &'static str, value: String) -> Self {
        let previous = std::env::var_os(name);
        unsafe {
            std::env::set_var(name, value);
        }
        Self { name, previous }
    }
}

impl Drop for EnvironmentVariableGuard {
    fn drop(&mut self) {
        unsafe {
            match &self.previous {
                Some(value) => std::env::set_var(self.name, value),
                None => std::env::remove_var(self.name),
            }
        }
    }
}

fn stress_tab_count(default: usize) -> usize {
    match std::env::var("SHADOWDRIVER_STRESS_TABS") {
        Ok(value) => value
            .parse()
            .ok()
            .filter(|tabs: &usize| *tabs > 0)
            .expect("SHADOWDRIVER_STRESS_TABS must be a positive integer"),
        Err(_) => default,
    }
}

fn stress_probe_window(default: Duration) -> Duration {
    std::env::var("SHADOWDRIVER_STRESS_PROBE_SECONDS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|seconds| *seconds > 0)
        .map(Duration::from_secs)
        .unwrap_or(default)
}

/// The normal acceptance hold is deliberately generous for a full 256-tab
/// wave. A test-only override lets a smaller exact run prove its high-water
/// contract without paying the 256-tab hold duration.
fn stress_hold(default: Duration) -> Duration {
    std::env::var("SHADOWDRIVER_STRESS_HOLD_SECONDS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|seconds| *seconds > 0)
        .map(Duration::from_secs)
        .unwrap_or(default)
}

fn run_stress(tabs: usize) -> Result<(), Box<dyn std::error::Error>> {
    run_stress_inner(tabs, None)
}

fn run_stress_with_probe(
    tabs: usize,
    observation_window: Duration,
) -> Result<(), Box<dyn std::error::Error>> {
    run_stress_inner(tabs, Some(observation_window))
}

fn run_stress_inner(
    tabs: usize,
    observation_window: Option<Duration>,
) -> Result<(), Box<dyn std::error::Error>> {
    let _browser_lock = browser_test_lock();
    // Pool renders are scheduled on shadowdriver's process-global executor.
    // Its production-safe fallback is two threads, which cannot drive a
    // 256-tab test to the requested high-water mark before the fixture hold
    // expires. Mirror Grab's explicit worker configuration while respecting
    // an operator-provided override.
    if std::env::var_os("GRAB_THREADS").is_none() {
        unsafe {
            std::env::set_var("GRAB_THREADS", tabs.to_string());
        }
    }
    let hold = stress_hold(Duration::from_secs(240));
    async_io::block_on(async move {
        let payload = Arc::new(format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"64\" height=\"64\"><desc>{}</desc><rect width=\"64\" height=\"64\" fill=\"#246\"/></svg>",
            "shadowdriver-cdp-stress-payload-".repeat(2_000)
        ));
        let payload_a = LocalHttpServer::bind_handler({
            let payload = Arc::clone(&payload);
            move |request| match request.target.split('?').next().unwrap_or_default() {
                "/payload.svg" => Response::ok("image/svg+xml", payload.as_bytes().to_vec())
                    .with_header("Access-Control-Allow-Origin", "*"),
                _ => Response::not_found(),
            }
        });
        let payload_b = LocalHttpServer::bind_handler({
            let payload = Arc::clone(&payload);
            move |request| match request.target.split('?').next().unwrap_or_default() {
                "/payload.svg" => Response::ok("image/svg+xml", payload.as_bytes().to_vec())
                    .with_header("Access-Control-Allow-Origin", "*"),
                _ => Response::not_found(),
            }
        });
        let payload_a_url = payload_a.url("/payload.svg");
        let payload_b_url = payload_b.url("/payload.svg");
        let hold_port = Arc::new(AtomicU16::new(0));
        let server = LocalHttpServer::bind_ipv6_handler_with_workers(tabs, {
            let payload_a_url = payload_a_url.clone();
            let payload_b_url = payload_b_url.clone();
            let hold_port = Arc::clone(&hold_port);
            move |request| {
                let path = request.target.split('?').next().unwrap_or_default();
                match path {
                    "/page.html" => {
                        let id = request
                            .target
                            .split('?')
                            .nth(1)
                            .and_then(|query| {
                                query.split('&').find_map(|part| part.strip_prefix("id="))
                            })
                            .unwrap_or_default();
                        let port = hold_port.load(Ordering::Acquire);
                        Response::ok(
                            "text/html; charset=utf-8",
                            format!(
                                r#"<!doctype html><title>CDP stress</title><main id="app">source marker absent</main><img src="{payload_a_url}?page={id}&slot=0" alt="stress {id} slot 0"><img src="{payload_b_url}?page={id}&slot=1" alt="stress {id} slot 1"><script>
const id = new URL(location.href).searchParams.get('id');
document.querySelector('#app').textContent = `Rendered stress page ${{id}}`;
setTimeout(() => {{ document.documentElement.dataset.stressHold = id; }}, 250);
document.write(`<script src="http://hold-${{id}}.stress.shadowdriver.localhost:{port}/_grab/stress-hold.js"><\/script>`);
Promise.all([
  `{payload_a_url}?page=${{encodeURIComponent(id)}}&slot=0`,
  `{payload_b_url}?page=${{encodeURIComponent(id)}}&slot=1`,
].map(async asset => {{
  const response = await fetch(asset, {{mode: 'cors', cache: 'reload'}});
  await response.arrayBuffer();
}})).then(() => {{ document.documentElement.dataset.stressAssets = 'reloaded'; }});
</script>"#
                            ),
                        )
                    }
                    "/_grab/stress-hold.js" => Response::ok(
                        "application/javascript; charset=utf-8",
                        "/* deterministic per-tab stress hold */",
                    )
                    .with_delay(hold),
                    _ => Response::not_found(),
                }
            }
        });
        hold_port.store(server.port(), Ordering::Release);
        // Exact correctness runs need one page per requested tab: otherwise a
        // 32-tab test silently turns into four hold waves. The bounded probe
        // deliberately keeps a 128-page corpus so every ramp point sees the
        // same queue pressure without waiting for those pages to complete.
        let pages = if observation_window.is_some() {
            tabs.max(128)
        } else {
            tabs
        };
        let profile = temp_profile_dir(&format!("shadowdriver-cdp-stress-{tabs}"));
        let trace_dir = profile.join("failure-traces");
        let startup =
            startup_environment_with_http_only(profile.clone(), Vec::new(), false, true).await?;
        let pool = Arc::new(
            Pool::new(BrowserOptions {
                common: BrowserCommonOptions {
                    headless: true,
                    workers: tabs,
                    settle: Duration::ZERO,
                    render_timeout: Duration::from_secs(480),
                    scroll: false,
                    locale: "en-US".to_string(),
                    timezone_id: "UTC".to_string(),
                    load_deferred_before_frames: true,
                    document_start_hooks: Vec::new(),
                    pre_capture_hooks: Vec::new(),
                    http_only: true,
                    collect_assets: true,
                    body_concurrency_per_tab: 1,
                    ignored_target_url_prefixes: Vec::new(),
                    tab_jitter: Duration::ZERO,
                    visual_stability: shadowdriver::VisualStabilityMode::LayoutOnly,
                    visual_stability_tolerance_bytes: 0,
                },
                backend: ChromiumBackendOptions {
                    binary: PathBuf::from(DEFAULT_CHROMIUM_BINARY),
                    profile_dir: profile,
                    control_url: None,
                    fresh_browser: true,
                    extensions: Vec::new(),
                    stealth: false,
                    debug_trace_dir: Some(trace_dir.clone()),
                    user_agent: "shadowdriver-stress/1.0".to_string(),
                    startup_environment: Some(startup),
                },
            })
            .await?,
        );
        let started = Instant::now();
        if let Some(observation_window) = observation_window {
            // Keep each render detached: `Pool::terminate()` tears down the
            // managed browser instead of awaiting the fixture's slow hold.
            // Awaiting the fixture's deliberately slow response would hide
            // the startup state this probe exists to capture.
            for page in 0..pages {
                let pool = Arc::clone(&pool);
                let url = format!("{}/page.html?id={page:03}", server.base_url());
                let policy = pool.default_render_policy();
                shadowdriver::rt::spawn(async move {
                    let _ = pool.render_with(RenderRequest::new(url, policy)).await;
                });
            }
            shadowdriver::rt::sleep(observation_window).await;
            let stats = pool.chromium_live_stats().await;
            eprintln!(
                "{tabs}-tab capacity probe\nwindow_ms={}\nactive_tabs={}\nactive_tabs_high_water={}\npage_targets=unqueried\ntargets=unqueried\ntab_startup_concurrency={}\ntab_startups_started={}\ntab_startups_completed={}\ntab_startups_failed={}\ntab_startups_in_flight={}\ntab_startup_queue_wait_ms={:.3}\ntab_target_create_ms={:.3}\ntab_websocket_connect_ms={:.3}\ntab_target_attach_ms={:.3}\ntab_target_preparation_ms={:.3}\ncdp_live_connections={}\ncdp_live_connections_high_water={}\ncdp_tab_connections_created={}\ncdp_pending={}\ncdp_pending_high_water={}\ncdp_command_timeouts={}\ncdp_dropped_responses={}\ncdp_dropped_events={}\ncdp_late_responses={}\nbrowser_pid={}\nbrowser_processes={}\nbrowser_process_cpu_seconds={}\nbrowser_process_rss_bytes={}\nbrowser_process_rss_per_active_tab_bytes={}",
                started.elapsed().as_millis(),
                stats.active_tab_count,
                stats.active_tab_high_water,
                stats.tab_startup.concurrency_limit,
                stats.tab_startup.started,
                stats.tab_startup.completed,
                stats.tab_startup.failed,
                stats.tab_startup.in_flight,
                stats.tab_startup.queue_wait_ns as f64 / 1_000_000.0,
                stats.tab_startup.target_create_ns as f64 / 1_000_000.0,
                stats.tab_startup.websocket_connect_ns as f64 / 1_000_000.0,
                stats.tab_startup.target_attach_ns as f64 / 1_000_000.0,
                stats.tab_startup.target_preparation_ns as f64 / 1_000_000.0,
                stats.cdp.live_connections,
                stats.cdp.live_connections_high_water,
                stats.cdp.tab_connections_created,
                stats.cdp.pending_commands,
                stats.cdp.pending_commands_high_water,
                stats.cdp.commands_timed_out,
                stats.cdp.dropped_responses,
                stats.cdp.dropped_events,
                stats.cdp.late_responses,
                stats
                    .browser_pid
                    .map_or("unavailable".to_owned(), |pid| pid.to_string()),
                stats.browser_process_count,
                stats
                    .browser_process_cpu_seconds
                    .map_or("unavailable".to_owned(), |cpu| cpu.to_string()),
                stats
                    .browser_process_rss_bytes
                    .map_or("unavailable".to_owned(), |rss| rss.to_string()),
                stats
                    .browser_process_rss_bytes
                    .zip((stats.active_tab_count > 0).then_some(stats.active_tab_count as u64))
                    .map_or("unavailable".to_owned(), |(rss, active)| (rss / active)
                        .to_string()),
            );
            pool.terminate().await;
            return Ok(());
        }
        let results = shadowdriver::rt::join_all((0..pages).map(|page| {
            let pool = Arc::clone(&pool);
            let url = format!("{}/page.html?id={page:03}", server.base_url());
            let policy = pool.default_render_policy();
            async move {
                let request = RenderRequest::new(url, policy);
                (page, pool.render_with(request).await)
            }
        }))
        .await;
        for (page, result) in results {
            let result = result.map_err(|failure| {
                let target = format!("/page.html?id={page:03}");
                let records = server.requests();
                let matching = records
                    .iter()
                    .filter(|record| record.request.target == target)
                    .map(|record| record.status)
                    .collect::<Vec<_>>();
                let recent = records
                    .iter()
                    .rev()
                    .take(16)
                    .map(|record| format!("{} {} {}", record.request.method, record.status, record.request.target))
                    .collect::<Vec<_>>();
                eprintln!(
                    "failed_tab={page:03}\nerror={}\nbrowser_generation={:?}\ncompleted_stages={:?}\norigin_document_statuses={matching:?}\norigin_recent_requests={recent:?}\ntrace_dir={}",
                    failure.error,
                    failure.browser_generation,
                    failure.diagnostics.stage_timings,
                    trace_dir.display(),
                );
                failure
            })?;
            assert!(
                result
                    .html
                    .contains(&format!("Rendered stress page {page:03}"))
            );
            assert!(result.html.contains("payload.svg"));
            let captured_payloads = result
                .collected_responses
                .iter()
                .filter(|asset| asset.url.contains("payload.svg"))
                .count();
            let payload_target = format!("/payload.svg?page={page:03}&");
            let origin_payloads = payload_a
                .requests()
                .into_iter()
                .chain(payload_b.requests())
                .filter(|record| {
                    record.request.target.starts_with(&payload_target) && record.response_completed
                })
                .map(|record| record.request.target)
                .collect::<Vec<_>>();
            assert!(
                captured_payloads >= 2,
                "page {page:03} captured {captured_payloads} payloads; origin_payloads={origin_payloads:?}; completed={}, seen={}, active={}, request_types={:?}, html_payload_urls={}",
                result.readiness.network_completed_requests,
                result.readiness.cdp_seen_requests,
                result.readiness.cdp_active_requests,
                result.readiness.cdp_request_types,
                result.html.matches("payload.svg").count(),
            );
        }
        let stats = pool
            .chromium_stats()
            .await?
            .expect("Chromium stats are available");
        eprintln!(
            "tabs={tabs}\npages={pages}\nelapsed_ms={}\npages_per_second={:.2}\nactive_tabs_high_water={}\ncdp_connections_high_water={}\ncommands={}\npending_high_water={}\npending_lock_contentions={}\npending_lock_wait_ms={:.3}\npending_lock_max_wait_us={:.3}\nbody_commands={}\nbody_bytes={}\nbody_inflight_high_water={}\nlargest_message_bytes={}\njson_parse_ms={:.3}\njson_parse_max_us={:.3}\ntimeouts={}\nbody_timeouts={}\nother_timeouts={}\ntimeout_commands={:?}\ndropped_responses={}\ndropped_events={}\nlate_responses={}",
            started.elapsed().as_millis(),
            pages as f64 / started.elapsed().as_secs_f64(),
            stats.active_tab_high_water,
            stats.cdp.live_connections_high_water,
            stats.cdp.commands_started,
            stats.cdp.pending_commands_high_water,
            stats.cdp.pending_lock_contentions,
            stats.cdp.pending_lock_wait_ns as f64 / 1_000_000.0,
            stats.cdp.pending_lock_max_wait_ns as f64 / 1_000.0,
            stats.cdp.response_body_commands,
            stats.cdp.response_body_bytes,
            stats.cdp.response_body_in_flight_high_water,
            stats.cdp.largest_received_message_bytes,
            stats.cdp.json_parse_ns as f64 / 1_000_000.0,
            stats.cdp.json_parse_max_ns as f64 / 1_000.0,
            stats.cdp.commands_timed_out,
            stats.cdp.response_body_commands_timed_out,
            stats.cdp.other_commands_timed_out,
            stats.cdp.command_timeouts,
            stats.cdp.dropped_responses,
            stats.cdp.dropped_events,
            stats.cdp.late_responses,
        );
        assert_eq!(stats.active_tab_high_water, tabs);
        assert!(stats.cdp.tab_connections_created >= tabs as u64);
        assert_eq!(stats.cdp.commands_timed_out, 0);
        assert_eq!(stats.cdp.dropped_responses, 0);
        assert_eq!(stats.cdp.dropped_events, 0);
        assert_eq!(stats.cdp.late_responses, 0);
        assert_eq!(stats.cdp.pending_commands, 0);
        pool.terminate().await;
        Ok(())
    })
}
