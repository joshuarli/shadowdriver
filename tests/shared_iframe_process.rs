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

/// Frames of one site share a renderer process across tabs, and Chromium
/// accepts one locale override per process. A tab that lost that race used to
/// fail its iframe's setup and close the iframe's target, which closes the
/// whole page.
#[test]
#[ignore = "requires local Chromium"]
fn pages_that_embed_one_site_render_concurrently() -> Result<(), Box<dyn std::error::Error>> {
    let _browser_lock = browser_test_lock();
    async_io::block_on(async {
        let embed = LocalHttpServer::bind_handler(|_| html("<p>embedded</p>"));
        let embed_url = format!("http://localhost:{}/", embed.port());
        let main = LocalHttpServer::bind_handler(move |request| match request.target.as_str() {
            target if target.starts_with("/page-") => {
                html(&format!("<p>page text</p><iframe src='{embed_url}'></iframe>"))
            }
            "/worker" => html(
                "<script>const w = new Worker('/worker.js'); w.onmessage = e => { document.body.textContent = e.data; };</script>",
            ),
            "/worker.js" => Response::ok("text/javascript", b"postMessage('worker ran')".to_vec()),
            _ => Response::not_found(),
        });
        let base = main.base_url();

        let startup_environment = startup_environment_with_http_only(
            temp_profile_dir("shared-iframe-env"),
            Vec::new(),
            false,
            true,
        )
        .await?;
        let profile_dir = temp_profile_dir("shared-iframe");
        let pool = Arc::new(
            Pool::new(BrowserOptions {
                common: BrowserCommonOptions {
                    instrumentation:
                        shadowdriver::BrowserInstrumentation::InstrumentedCapture,
                    native_compatibility: shadowdriver::NativeCompatibilityMode::Disabled,
                    identity_mode: BrowserIdentityMode::Emulated,
                    headless: true,
                    workers: 3,
                    settle: Duration::from_millis(300),
                    render_timeout: Duration::from_secs(30),
                    scroll: false,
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
                    visual_stability: shadowdriver::VisualStabilityMode::Disabled,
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
                    debug_trace_dir: None,
                    user_agent: "shadowdriver-coverage/1.0".to_owned(),
                    startup_environment: Some(startup_environment),
                },
            })
            .await?,
        );

        let paths: Vec<String> = (0..9).map(|index| format!("/page-{index}")).collect();
        for batch in paths.chunks(3) {
            let results = shadowdriver::rt::join_all(batch.iter().map(|path| {
                let pool = Arc::clone(&pool);
                let url = format!("{base}{path}");
                async move { pool.render(&url).await }
            }))
            .await;
            for result in results {
                assert!(result?.html.contains("page text"));
            }
        }
        let worker = pool.render(&format!("{base}/worker")).await;
        pool.terminate().await;
        assert!(worker?.html.contains("worker ran"));

        let requests = main.requests();
        for path in &paths {
            let loads = requests
                .iter()
                .filter(|record| record.request.target == *path)
                .count();
            assert_eq!(loads, 1, "{path} was closed and loaded again");
        }
        Ok(())
    })
}
