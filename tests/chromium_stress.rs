use std::sync::Arc;
use std::time::{Duration, Instant};

use shadowdriver::{
    BrowserCommonOptions, BrowserIdentityMode, BrowserOptions, ChromiumBackendOptions, Pool,
    RenderRequest,
};

mod support;
use support::chromium::{
    browser_test_lock, startup_environment_with_identity_mode, temp_profile_dir,
};

#[test]
#[ignore = "requires local Chromium; performance stress"]
fn chromium_stress_1_pages() -> Result<(), Box<dyn std::error::Error>> {
    run_stress(1)
}

#[test]
#[ignore = "requires local Chromium; performance stress"]
fn chromium_stress_8_pages() -> Result<(), Box<dyn std::error::Error>> {
    run_stress(8)
}

#[test]
#[ignore = "requires local Chromium; performance stress"]
fn chromium_stress_32_pages() -> Result<(), Box<dyn std::error::Error>> {
    run_stress(32)
}

#[test]
#[ignore = "requires local Chromium; performance stress"]
fn chromium_stress_64_pages() -> Result<(), Box<dyn std::error::Error>> {
    run_stress(64)
}

fn stress_identity_mode() -> Result<BrowserIdentityMode, Box<dyn std::error::Error>> {
    match std::env::var("SHADOWDRIVER_STRESS_IDENTITY_MODE")
        .as_deref()
        .unwrap_or("emulated")
    {
        "emulated" => Ok(BrowserIdentityMode::Emulated),
        "browser-native" => Ok(BrowserIdentityMode::BrowserNative),
        mode => Err(format!("unsupported stress identity mode: {mode}").into()),
    }
}

fn run_stress(pages: usize) -> Result<(), Box<dyn std::error::Error>> {
    let identity_mode = stress_identity_mode()?;
    let workers = pages.min(8);
    let _browser_lock = browser_test_lock();
    if std::env::var_os("GRAB_THREADS").is_none() {
        unsafe {
            std::env::set_var("GRAB_THREADS", workers.to_string());
        }
    }
    async_io::block_on(async move {
        let payload = "shadowdriver-cdp-stress-payload-".repeat(2_000);
        let page_urls = (0..pages)
            .map(|page| {
                data_url(&format!(
                    "<!doctype html><title>CDP stress {page:03}</title><main id=\"app\">source marker absent</main><pre>{payload}</pre><script>document.querySelector('#app').textContent = 'Rendered stress page {page:03}';</script>"
                ))
            })
            .collect::<Vec<_>>();
        let profile = temp_profile_dir(&format!("shadowdriver-cdp-stress-{pages}"));
        let trace_dir = profile.join("failure-traces");
        let startup = startup_environment_with_identity_mode(
            profile.clone(),
            Vec::new(),
            false,
            true,
            identity_mode,
        )
        .await?;
        let startup_started = Instant::now();
        let pool = Arc::new(
            Pool::new(BrowserOptions {
                common: BrowserCommonOptions {
                    instrumentation: shadowdriver::BrowserInstrumentation::InstrumentedCapture,
                    native_compatibility: shadowdriver::NativeCompatibilityMode::Disabled,
                    identity_mode,
                    headless: true,
                    workers,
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
                    backend: Some(shadowdriver::BrowserBackend::Native),
                    binary: startup.binary.clone(),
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
        let startup_elapsed = startup_started.elapsed();
        let started = Instant::now();
        let results = shadowdriver::rt::join_all((0..pages).map(|page| {
            let pool = Arc::clone(&pool);
            let url = page_urls[page].clone();
            let policy = pool.default_render_policy();
            async move {
                let request = RenderRequest::new(url, policy);
                let result = pool.render_with(request).await;
                (page, started.elapsed(), result)
            }
        }))
        .await;
        let capture_elapsed = started.elapsed();
        let mut page_completion_millis = Vec::with_capacity(pages);
        for (page, completed_after, result) in results {
            let result = result.inspect_err(|failure| {
                eprintln!(
                    "failed_page={page:03}\nerror={}\nbrowser_generation={:?}\ncompleted_stages={:?}\ntrace_dir={}",
                    failure.error,
                    failure.browser_generation,
                    failure.diagnostics.stage_timings,
                    trace_dir.display(),
                );
            })?;
            page_completion_millis.push(completed_after.as_secs_f64() * 1000.0);
            assert!(
                result
                    .html
                    .contains(&format!("Rendered stress page {page:03}"))
            );
            assert!(
                result.html.contains("shadowdriver-cdp-stress-payload-"),
                "page {page:03} omitted the stress payload",
            );
        }
        let stats = pool
            .chromium_stats()
            .await?
            .expect("Chromium stats are available");
        page_completion_millis.sort_by(f64::total_cmp);
        let page_p95_index = page_completion_millis
            .len()
            .saturating_mul(95)
            .div_ceil(100)
            .saturating_sub(1);
        let page_p95_millis = page_completion_millis[page_p95_index];
        let page_median_millis = if page_completion_millis.len() % 2 == 0 {
            let middle = page_completion_millis.len() / 2;
            (page_completion_millis[middle - 1] + page_completion_millis[middle]) / 2.0
        } else {
            page_completion_millis[page_completion_millis.len() / 2]
        };
        let page_max_millis = *page_completion_millis.last().expect("at least one page");
        eprintln!(
            "identity_mode={identity_mode:?}\npages={pages}\nworkers={workers}\nstartup_ms={:.3}\nelapsed_ms={}\npages_per_second={:.2}\npage_median_ms={page_median_millis:.3}\npage_p95_ms={page_p95_millis:.3}\npage_max_ms={page_max_millis:.3}\npage_completion_ms={page_completion_millis:?}\nactive_tabs_high_water={}\ncdp_connections_high_water={}\ncommands={}\npending_high_water={}\npending_lock_contentions={}\npending_lock_wait_ms={:.3}\npending_lock_max_wait_us={:.3}\nbody_commands={}\nbody_bytes={}\nbody_inflight_high_water={}\nlargest_message_bytes={}\njson_parse_ms={:.3}\njson_parse_max_us={:.3}\ntimeouts={}\nbody_timeouts={}\nother_timeouts={}\ntimeout_commands={:?}\ndropped_responses={}\ndropped_events={}\nlate_responses={}",
            startup_elapsed.as_secs_f64() * 1000.0,
            capture_elapsed.as_millis(),
            pages as f64 / capture_elapsed.as_secs_f64(),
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
        assert_eq!(stats.active_tab_high_water, workers);
        assert!(stats.cdp.tab_connections_created >= workers as u64);
        assert_eq!(stats.cdp.commands_timed_out, 0);
        assert_eq!(stats.cdp.dropped_responses, 0);
        assert_eq!(stats.cdp.dropped_events, 0);
        assert_eq!(stats.cdp.late_responses, 0);
        assert_eq!(stats.cdp.pending_commands, 0);
        pool.terminate().await;
        Ok(())
    })
}

fn data_url(document: &str) -> String {
    let mut url = String::with_capacity("data:text/html,".len() + document.len() * 3);
    url.push_str("data:text/html,");
    for byte in document.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            url.push(char::from(byte));
        } else {
            const HEX: &[u8; 16] = b"0123456789ABCDEF";
            url.push('%');
            url.push(char::from(HEX[(byte >> 4) as usize]));
            url.push(char::from(HEX[(byte & 0x0f) as usize]));
        }
    }
    url
}
