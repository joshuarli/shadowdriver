use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use shadowdriver::{
    BrowserCommonOptions, BrowserIdentityMode, BrowserOptions, ChromiumBackendOptions, Pool,
};

mod support;
use support::chromium::{
    browser_test_lock, startup_environment_with_http_only, startup_environment_with_identity_mode,
    temp_profile_dir,
};
use support::http::{LocalHttpServer, Response};

#[test]
#[ignore = "requires local Chromium"]
fn concurrent_chromium_renders_use_independent_tabs() -> Result<(), Box<dyn std::error::Error>> {
    let _browser_lock = browser_test_lock();
    async_io::block_on(async {
        let profile_dir = temp_profile_dir("shadowdriver-chromium-tabs");
        let fixture_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tabs");
        let server = LocalHttpServer::serve_dir(fixture_dir);
        let pool = Arc::new(
            Pool::new(chromium_options(profile_dir, BrowserIdentityMode::Emulated).await?).await?,
        );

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

#[test]
#[ignore = "requires local Chromium"]
fn browser_native_identity() -> Result<(), Box<dyn std::error::Error>> {
    let _browser_lock = browser_test_lock();
    async_io::block_on(async {
        let candidate_binary = std::env::var_os("SHADOWDRIVER_CHROMIUM_BINARY")
            .map(PathBuf::from)
            .ok_or("SHADOWDRIVER_CHROMIUM_BINARY must point to the staged candidate")?;
        assert!(candidate_binary.to_string_lossy().contains("/.work/"));
        assert!(!candidate_binary.starts_with("/Applications"));
        let server = LocalHttpServer::bind_handler(|request| match request.target.as_str() {
            "/" => Response::ok(
                "text/html; charset=utf-8",
                "<!doctype html><html><head><script>document.title = JSON.stringify({ userAgent: navigator.userAgent, webdriver: navigator.webdriver, documentStart: window.__shadowdriverHook });</script></head><body>native identity</body></html>",
            ),
            _ => Response::not_found(),
        });
        let profile_dir = temp_profile_dir("shadowdriver-browser-native");
        let options = chromium_options(profile_dir, BrowserIdentityMode::BrowserNative).await?;
        assert_eq!(options.backend.binary, candidate_binary);
        let pool = Pool::new(options).await?;
        let mut options =
            shadowdriver::RenderRequest::new(server.url("/"), pool.default_render_policy());
        options.policy.settle = Duration::ZERO;
        let result = pool.render_with(options).await?;
        let identity: deser_value::Value = deser_json::from_str(&result.title)?;
        let request = server
            .requests()
            .into_iter()
            .find(|record| record.request.target == "/")
            .ok_or("page request was not recorded")?;
        let header_user_agent = request
            .request
            .headers
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("user-agent"))
            .map(|(_, value)| value)
            .ok_or("page request has no User-Agent header")?;

        assert_eq!(
            identity["userAgent"].as_str(),
            Some(header_user_agent.as_str())
        );
        assert_ne!(identity["userAgent"], "shadowdriver-emulated-agent/1.0");
        assert!(identity["webdriver"].as_bool().is_some());
        assert_eq!(identity["documentStart"], "document-start");
        assert_eq!(result.readiness.visual_layout_width, 1920);
        let provenance = pool
            .provenance_for_generation(result.browser_generation)
            .ok_or("browser generation has no provenance")?;
        assert_eq!(provenance.identity_mode, BrowserIdentityMode::BrowserNative);
        assert_eq!(provenance.locale, None);
        assert_eq!(provenance.timezone, None);
        assert_eq!(
            provenance.user_agent,
            identity["userAgent"].as_str().unwrap()
        );
        pool.terminate().await;
        Ok(())
    })
}

async fn chromium_options(
    profile_dir: PathBuf,
    identity_mode: BrowserIdentityMode,
) -> Result<BrowserOptions, String> {
    let startup_environment = if identity_mode == BrowserIdentityMode::BrowserNative {
        startup_environment_with_identity_mode(
            profile_dir.clone(),
            Vec::new(),
            false,
            true,
            identity_mode,
        )
        .await?
    } else {
        startup_environment_with_http_only(profile_dir.clone(), Vec::new(), false, true).await?
    };
    let browser_native = identity_mode == BrowserIdentityMode::BrowserNative;
    Ok(BrowserOptions {
        common: BrowserCommonOptions {
            instrumentation: shadowdriver::BrowserInstrumentation::InstrumentedCapture,
            native_compatibility: shadowdriver::NativeCompatibilityMode::Disabled,
            identity_mode,
            headless: true,
            workers: 4,
            settle: Duration::ZERO,
            render_timeout: Duration::from_secs(60),
            scroll: false,
            locale: if browser_native { "fr-FR" } else { "en-US" }.to_string(),
            timezone_id: if browser_native {
                "Pacific/Kiritimati"
            } else {
                "America/Los_Angeles"
            }
            .to_string(),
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
            backend: Some(shadowdriver::BrowserBackend::Native),
            binary: startup_environment.binary.clone(),
            profile_dir,
            control_url: None,
            fresh_browser: true,
            extensions: Vec::new(),
            stealth: browser_native,
            debug_trace_dir: None,
            user_agent: if browser_native {
                "shadowdriver-emulated-agent/1.0"
            } else {
                "shadowdriver-test/1.0"
            }
            .to_string(),
            startup_environment: Some(startup_environment),
        },
    })
}
