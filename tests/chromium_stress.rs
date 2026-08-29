use std::path::PathBuf;
use std::sync::Arc;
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
    run_stress(32)
}

#[test]
#[ignore = "requires local Chromium; performance stress"]
fn chromium_stress_64_tabs() -> Result<(), Box<dyn std::error::Error>> {
    run_stress(64)
}

fn run_stress(tabs: usize) -> Result<(), Box<dyn std::error::Error>> {
    let _browser_lock = browser_test_lock();
    async_io::block_on(async move {
        let payload = Arc::new(format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"64\" height=\"64\"><desc>{}</desc><rect width=\"64\" height=\"64\" fill=\"#246\"/></svg>",
            "shadowdriver-cdp-stress-payload-".repeat(2_000)
        ));
        let server = LocalHttpServer::bind_handler({
            let payload = Arc::clone(&payload);
            move |request| {
                let path = request.target.split('?').next().unwrap_or_default();
                match path {
                    "/page.html" => Response::ok(
                        "text/html; charset=utf-8",
                        r#"<!doctype html><title>CDP stress</title><main id="app">source marker absent</main><script>
const id = new URL(location.href).searchParams.get('id');
document.querySelector('#app').textContent = `Rendered stress page ${id}`;
document.write(`<img src="/payload.svg?page=${id}&slot=0" alt="stress ${id} slot 0"><img src="/payload.svg?page=${id}&slot=1" alt="stress ${id} slot 1">`);
const holdUntil = performance.now() + 250;
while (performance.now() < holdUntil) {}
document.documentElement.dataset.stressHold = id;
</script>"#,
                    ),
                    "/payload.svg" => Response::ok("image/svg+xml", payload.as_bytes().to_vec()),
                    _ => Response::not_found(),
                }
            }
        });
        let profile = temp_profile_dir(&format!("shadowdriver-cdp-stress-{tabs}"));
        let trace_dir = profile.join("failure-traces");
        let startup = startup_environment_with_http_only(profile.clone(), Vec::new(), false, true).await?;
        let pool = Arc::new(Pool::new(BrowserOptions {
            common: BrowserCommonOptions {
                headless: true, workers: tabs, settle: Duration::ZERO,
                render_timeout: Duration::from_secs(180), scroll: false,
                locale: "en-US".to_string(), timezone_id: "UTC".to_string(),
                load_deferred_before_frames: true, document_start_hooks: Vec::new(),
                pre_capture_hooks: Vec::new(), http_only: true, collect_assets: true,
                body_concurrency_per_tab: 1,
                ignored_target_url_prefixes: Vec::new(), tab_jitter: Duration::ZERO,
                visual_stability: shadowdriver::VisualStabilityMode::LayoutOnly,
                visual_stability_tolerance_bytes: 0,
            },
            backend: ChromiumBackendOptions {
                binary: PathBuf::from(DEFAULT_CHROMIUM_BINARY), profile_dir: profile,
                control_url: None, fresh_browser: true, extensions: Vec::new(), stealth: false,
                debug_trace_dir: Some(trace_dir.clone()), user_agent: "shadowdriver-stress/1.0".to_string(),
                startup_environment: Some(startup),
            },
        }).await?);
        let started = Instant::now();
        let results = shadowdriver::rt::join_all((0..128).map(|page| {
            let pool = Arc::clone(&pool);
            let url = format!("{}/page.html?id={page:03}", server.base_url());
            async move {
                let request = RenderRequest::new(url, pool.default_render_policy());
                (page, pool.render_with(request).await)
            }
        })).await;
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
            assert!(result.html.contains(&format!("Rendered stress page {page:03}")));
            assert!(result.html.contains("payload.svg"));
            let captured_payloads = result
                .collected_responses
                .iter()
                .filter(|asset| asset.url.contains("payload.svg"))
                .count();
            assert!(
                captured_payloads >= 2,
                "page {page:03} captured {captured_payloads} payloads; completed={}, seen={}, active={}, request_types={:?}, html_payload_urls={}",
                result.readiness.network_completed_requests,
                result.readiness.cdp_seen_requests,
                result.readiness.cdp_active_requests,
                result.readiness.cdp_request_types,
                result.html.matches("payload.svg").count(),
            );
        }
        let stats = pool.chromium_stats().await?.expect("Chromium stats are available");
        eprintln!(
            "tabs={tabs}\npages=128\nelapsed_ms={}\npages_per_second={:.2}\nactive_tabs_high_water={}\ncdp_connections_high_water={}\ncommands={}\npending_high_water={}\npending_lock_contentions={}\npending_lock_wait_ms={:.3}\npending_lock_max_wait_us={:.3}\nbody_commands={}\nbody_bytes={}\nbody_inflight_high_water={}\nlargest_message_bytes={}\njson_parse_ms={:.3}\njson_parse_max_us={:.3}\ntimeouts={}\ndropped_responses={}\ndropped_events={}\nlate_responses={}",
            started.elapsed().as_millis(), 128.0 / started.elapsed().as_secs_f64(),
            stats.active_tab_high_water, stats.cdp.live_connections_high_water,
            stats.cdp.commands_started, stats.cdp.pending_commands_high_water,
            stats.cdp.pending_lock_contentions, stats.cdp.pending_lock_wait_ns as f64 / 1_000_000.0,
            stats.cdp.pending_lock_max_wait_ns as f64 / 1_000.0, stats.cdp.response_body_commands,
            stats.cdp.response_body_bytes, stats.cdp.response_body_in_flight_high_water,
            stats.cdp.largest_received_message_bytes, stats.cdp.json_parse_ns as f64 / 1_000_000.0,
            stats.cdp.json_parse_max_ns as f64 / 1_000.0, stats.cdp.commands_timed_out,
            stats.cdp.dropped_responses, stats.cdp.dropped_events, stats.cdp.late_responses,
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
