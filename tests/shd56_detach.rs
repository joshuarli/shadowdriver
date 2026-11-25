use std::sync::Arc;
use std::time::Duration;

use shadowdriver::{
    BrowserCommonOptions, BrowserIdentityMode, BrowserOptions, ChromiumBackendOptions, Pool,
};

mod support;
use support::chromium::{browser_test_lock, startup_environment_with_http_only, temp_profile_dir};
use support::http::{LocalHttpServer, Response};

fn html(body: &str) -> Response {
    Response::ok("text/html; charset=utf-8", body.as_bytes().to_vec())
}

/// SHD-56: an out-of-process iframe promotion swaps the frame tree, and
/// Chromium answers with `Target.detachedFromTarget` for the page's own
/// session. Every later `Runtime.evaluate` then failed with "CDP session
/// <id> was detached", which the render loop reported as
/// `BrowserError::ConnectionDead` — an infrastructure failure that opened
/// Grab's browser circuit and requeued the whole site.
///
/// The detach is a page-level target event, not a dead connection: the render
/// must retry on a fresh tab and the surviving error must classify as a
/// transient page failure (`!is_infrastructure()`), which is what keeps the
/// circuit closed and the page on the normal retry path.
///
/// The fixture reproduces the production crawl shape: several pages rendered
/// concurrently (Grab runs two page workers) where each page carries a
/// cross-site iframe that keeps reloading while the page itself navigates
/// cross-site. Under that load Chromium's OOPIF promotion lands inside the
/// render window often enough that a batch of renders reliably records
/// root-session detaches in the debug traces.
#[test]
#[ignore = "requires local Chromium"]
fn detached_page_session_is_a_page_retry_not_a_dead_connection(
) -> Result<(), Box<dyn std::error::Error>> {
    let _browser_lock = browser_test_lock();
    async_io::block_on(async {
        let cross = LocalHttpServer::bind_handler(|request| {
            let path = request.target.split('?').next().unwrap_or("");
            match path {
                "/oopif" => html(
                    "<html><body><script>setInterval(() => { location.reload(); }, 900);</script>oopif churn</body></html>",
                ),
                "/final" => html("<html><body>cross final</body></html>"),
                _ => Response::not_found(),
            }
        });
        let cross_port = cross.port();
        let localhost_oopif = format!("http://localhost:{cross_port}/oopif");
        let localhost_final = format!("http://localhost:{cross_port}/final");

        let oopif = localhost_oopif.clone();
        let final_url = localhost_final.clone();
        let main = LocalHttpServer::bind_handler(move |request| {
            let path = request.target.split('?').next().unwrap_or("");
            match path {
                "/combo" => html(&format!(
                    "<html><body><iframe src='{oopif}'></iframe><script>setTimeout(() => {{ location.href = '{final_url}'; }}, 700);</script>combo</body></html>"
                )),
                "/worker" => html(
                    "<html><body><script>const w = new Worker('/worker.js'); w.onmessage = (e) => { document.body.textContent = e.data; };</script>worker page</body></html>",
                ),
                "/worker.js" => Response::ok(
                    "text/javascript",
                    b"postMessage('worker ran')".to_vec(),
                ),
                _ => Response::not_found(),
            }
        });
        let base = main.base_url();

        let startup_environment = startup_environment_with_http_only(
            temp_profile_dir("shd56-detach-env"),
            Vec::new(),
            false,
            true,
        )
        .await?;
        let profile_dir = temp_profile_dir("shd56-detach");
        let trace_dir = temp_profile_dir("shd56-detach-traces");
        let pool = Arc::new(
            Pool::new(BrowserOptions {
                common: BrowserCommonOptions {
                    instrumentation:
                        shadowdriver::BrowserInstrumentation::InstrumentedCapture,
                    native_compatibility: shadowdriver::NativeCompatibilityMode::Disabled,
                    identity_mode: BrowserIdentityMode::Emulated,
                    headless: true,
                    workers: 2,
                    settle: Duration::from_millis(1200),
                    render_timeout: Duration::from_secs(30),
                    scroll: true,
                    locale: "en-US".to_string(),
                    timezone_id: "America/Los_Angeles".to_string(),
                    load_deferred_before_frames: true,
                    document_start_hooks: Vec::new(),
                    pre_capture_hooks: Vec::new(),
                    http_only: true,
                    collect_assets: true,
                    body_concurrency_per_tab: 2,
                    ignored_target_url_prefixes: Vec::new(),
                    tab_jitter: Duration::ZERO,
                    visual_stability: shadowdriver::VisualStabilityMode::StrictScreenshot,
                    visual_stability_tolerance_bytes: 0,
                },
                backend: ChromiumBackendOptions {
                    backend: Some(shadowdriver::BrowserBackend::Native),
                    binary: startup_environment.binary.clone(),
                    profile_dir,
                    control_url: None,
                    fresh_browser: true,
                    extensions: Vec::new(),
                    stealth: false,
                    debug_trace_dir: Some(trace_dir.clone()),
                    user_agent: "shadowdriver-coverage/1.0".to_owned(),
                    startup_environment: Some(startup_environment),
                },
            })
            .await?,
        );

        let mut succeeded = 0usize;
        let mut failed = 0usize;
        for round in 0..4 {
            let results = shadowdriver::rt::join_all((0..3).map(|i| {
                let pool = Arc::clone(&pool);
                let url = format!("{base}/combo?r={round}-{i}");
                async move { pool.render(&url).await }
            }))
            .await;
            for result in results {
                match result {
                    Ok(_) => succeeded += 1,
                    Err(error) => {
                        failed += 1;
                        assert!(
                            !error.is_infrastructure(),
                            "detached page session surfaced as infrastructure: {error}"
                        );
                        assert!(
                            error.is_transient_render_error(),
                            "detached page session is not a retryable page failure: {error}"
                        );
                    }
                }
            }
        }
        assert!(succeeded > 0, "every combo render failed");

        // A dedicated worker target used to fail child setup with
        // "Page.enable wasn't found"; it must render like any other page.
        let worker = pool.render(&format!("{base}/worker")).await;
        pool.terminate().await;

        // Prove the fixture really detached page sessions: failed attempts
        // record a root-session Target.detachedFromTarget in their traces.
        let mut saw_root_detach = false;
        for entry in std::fs::read_dir(&trace_dir)? {
            let path = entry?.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let text = std::fs::read_to_string(&path)?;
            if text.contains("\"rootSession\":true") {
                saw_root_detach = true;
            }
        }
        assert!(
            saw_root_detach,
            "fixture never detached a page session; the regression is untested \
             (succeeded={succeeded} failed={failed})"
        );
        let worker = worker?;
        assert!(worker.html.contains("worker"));
        Ok(())
    })
}
