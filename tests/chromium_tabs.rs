use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use shadowdriver::{
    BrowserCommonOptions, BrowserOptions, ChromiumBackendOptions, DEFAULT_CHROMIUM_BINARY, Pool,
};

mod support;
use support::chromium::{browser_test_lock, startup_environment_with_http_only, temp_profile_dir};
use support::http::LocalHttpServer;

#[test]
#[ignore = "requires local Chromium"]
fn concurrent_chromium_renders_use_independent_tabs() -> Result<(), Box<dyn std::error::Error>> {
    let _browser_lock = browser_test_lock();
    async_io::block_on(async {
        let profile_dir = temp_profile_dir("shadowdriver-chromium-tabs");
        let fixture_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tabs");
        let server = LocalHttpServer::serve_dir(fixture_dir);
        let pool = Arc::new(Pool::new(chromium_options(profile_dir).await?).await?);

        let results = shadowdriver::rt::join_all((0..4).map(|tab| {
            let pool = Arc::clone(&pool);
            let url = format!("{}?tab={tab}", server.url("/"));
            async move { pool.render(&url).await }
        }))
        .await;

        let mut generation = None;
        for (tab, result) in results.into_iter().enumerate() {
            let result = result?;
            if let Some(generation) = generation {
                assert_eq!(result.browser_generation, generation);
            } else {
                generation = Some(result.browser_generation);
            }
            assert!(result.html.contains("shadowdriver tab fixture"));
            assert!(result.html.contains(&format!("data-tab=\"{tab}\"")));
            assert_eq!(result.title, "tab fixture");
            assert!(
                result
                    .html
                    .contains("data-shadowdriver-hook=\"document-start\"")
            );
            assert_eq!(result.readiness.visual_capture_count, 2);
            assert!(result.readiness.visual_stable);
            assert!(result.readiness.visual_layout_stable);
            assert!(result.readiness.visual_layout_width > 0);
            assert!(result.readiness.visual_layout_height > 0);
            assert_eq!(result.readiness.visual_hashes.len(), 2);
            assert!(
                result.readiness.target_count >= 1,
                "target diagnostics: {:?}",
                result.readiness
            );
            assert!(result.readiness.frame_target_count >= 1);
        }

        let generation = generation.expect("concurrent renders returned results");
        assert_eq!(
            pool.provenance_for_generation(generation)
                .expect("render generation has stored provenance")
                .generation,
            generation
        );

        pool.terminate().await;
        Ok(())
    })
}

async fn chromium_options(profile_dir: PathBuf) -> Result<BrowserOptions, String> {
    let startup_environment =
        startup_environment_with_http_only(profile_dir.clone(), Vec::new(), false, true).await?;
    Ok(BrowserOptions {
        common: BrowserCommonOptions {
            headless: true,
            workers: 4,
            settle: Duration::ZERO,
            render_timeout: Duration::from_secs(60),
            scroll: false,
            locale: "en-US".to_string(),
            timezone_id: "America/Los_Angeles".to_string(),
            load_deferred_before_frames: true,
            document_start_hooks: vec![
                "(() => { window.__shadowdriverHook = 'document-start'; })()".to_string(),
            ],
            pre_capture_hooks: vec![
                "(() => { document.documentElement.dataset.shadowdriverHook = window.__shadowdriverHook || 'missing'; })()".to_string(),
            ],
            http_only: true,
            collect_assets: true,
            body_concurrency_per_tab: 2,
            ignored_target_url_prefixes: Vec::new(),
            tab_jitter: Duration::ZERO,
            visual_stability: shadowdriver::VisualStabilityMode::StrictScreenshot,
            visual_stability_tolerance_bytes: 0,
        },
        backend: ChromiumBackendOptions {
            binary: PathBuf::from(DEFAULT_CHROMIUM_BINARY),
            profile_dir,
            control_url: None,
            fresh_browser: true,
            extensions: Vec::new(),
            stealth: false,
            debug_trace_dir: None,
            user_agent: "shadowdriver-test/1.0".to_string(),
            startup_environment: Some(startup_environment),
        },
    })
}
