use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use shadowdriver::{
    BrowserError, HookFailurePolicy, HookPhase, NetworkAccessPolicy, ReadinessReason, RenderRequest,
    RenderResult, ScriptHook, VisualStabilityMode,
};

#[path = "../grab/src/mirror_policy.rs"]
mod mirror_policy;
mod support;
use support::chromium::{browser_test_lock, render_pool, temp_profile_dir};
use support::http::{LocalHttpServer, Request, Response};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");

#[test]
#[ignore = "requires local Chromium"]
fn typed_render_policy_records_hook_stage_network_and_fingerprint_evidence()
-> Result<(), Box<dyn std::error::Error>> {
    let _browser_lock = browser_test_lock();
    let server = LocalHttpServer::serve_dir(Path::new(FIXTURES).join("document-start"));
    let pool = async_io::block_on(render_pool(
        temp_profile_dir("shadowdriver-typed-render-policy"),
        Duration::from_millis(100),
        false,
        VisualStabilityMode::Disabled,
    ))?;
    let mut policy = pool.default_render_policy();
    policy.hooks.push(ScriptHook {
        id: "fixture-mark-before-capture".to_owned(),
        phase: HookPhase::BeforeCapture,
        source: "document.documentElement.dataset.typedPolicyHook = 'yes'; 'fixture-result'"
            .to_owned(),
        failure_policy: HookFailurePolicy::FailRender,
    });
    let result = async_io::block_on(
        pool.render_with(RenderRequest::new(server.url("/index.html"), policy)),
    )?;
    assert!(result.html.contains("data-typed-policy-hook=\"yes\""));
    assert!(!result.diagnostics.render_policy_hash.is_empty());
    assert!(
        result
            .diagnostics
            .stage_timings
            .iter()
            .any(|timing| timing.stage.as_str() == "serialization")
    );
    assert!(
        result
            .diagnostics
            .hook_results
            .iter()
            .any(|hook| hook.id == "fixture-mark-before-capture" && hook.outcome == "success")
    );
    assert!(result.diagnostics.fingerprint.is_some());
    assert!(
        result
            .diagnostics
            .network_observations
            .iter()
            .any(|observation| observation.url.ends_with("/index.html"))
    );
    async_io::block_on(pool.terminate());
    Ok(())
}

#[test]
#[ignore = "requires local Chromium"]
fn render_network_access_policy_blocks_and_records_unapproved_http_egress()
-> Result<(), Box<dyn std::error::Error>> {
    let _browser_lock = browser_test_lock();
    let server = LocalHttpServer::bind_handler(|request| {
        if request.target == "/" {
            Response::ok(
                "text/html; charset=utf-8",
                "<!doctype html><html><body><p>offline replay fixture with enough ordinary text to make the capture contract unambiguous.</p><img src=\"https://outside.example.invalid/image.png\"></body></html>",
            )
        } else {
            Response::not_found()
        }
    });
    let pool = async_io::block_on(render_pool(
        temp_profile_dir("shadowdriver-render-network-access"),
        Duration::from_millis(100),
        false,
        VisualStabilityMode::Disabled,
    ))?;
    let mut policy = pool.default_render_policy();
    policy.network_access = NetworkAccessPolicy {
        block_unmatched_http: true,
        allowed_http_origins: vec![server.base_url()],
        blocked_http_url_prefixes: Vec::new(),
    };
    let result = async_io::block_on(pool.render_with(RenderRequest::new(server.url("/"), policy)))?;
    assert!(
        result
            .diagnostics
            .network_observations
            .iter()
            .any(|observation| {
                observation.url == "https://outside.example.invalid/image.png"
                    && observation.failed
                    && observation.failure_reason == "blocked by render network policy"
            })
    );
    async_io::block_on(pool.terminate());
    Ok(())
}

#[test]
#[ignore = "requires local Chromium"]
fn render_network_access_policy_blocks_explicit_http_prefix_without_blocking_origin()
-> Result<(), Box<dyn std::error::Error>> {
    let _browser_lock = browser_test_lock();
    let server = LocalHttpServer::bind_handler(|request| match request.target.as_str() {
        "/" => Response::ok(
            "text/html; charset=utf-8",
            r#"<!doctype html><html><body><p>generic request-rule fixture</p><img src="/runtime/tracker.png"><script>
window.workerResult=(async()=>{
  await navigator.serviceWorker.register('/worker.js');
  const registration=await navigator.serviceWorker.ready;
  const channel=new MessageChannel();
  const result=new Promise(resolve=>channel.port1.onmessage=event=>{channel.port1.close();resolve(event.data)});
  registration.active.postMessage('start',[channel.port2]);
  const value=await result;
  if(value!=='blocked')throw new Error('service worker request escaped interception');
  document.body.dataset.serviceWorker=value;
  return value;
})();
</script></body></html>"#,
        ),
        "/worker.js" => Response::ok(
            "application/javascript",
            "oninstall=()=>self.skipWaiting();onactivate=event=>event.waitUntil(clients.claim());onmessage=event=>event.waitUntil(fetch('/runtime/service-tracker').then(()=>event.ports[0].postMessage('allowed'),()=>event.ports[0].postMessage('blocked')));",
        ),
        "/runtime/tracker.png" => Response::ok("image/png", "not-an-image"),
        _ => Response::not_found(),
    });
    let pool = async_io::block_on(render_pool(
        temp_profile_dir("shadowdriver-render-network-prefix"),
        Duration::from_millis(100),
        false,
        VisualStabilityMode::Disabled,
    ))?;
    let mut policy = pool.default_render_policy();
    policy.network_access = NetworkAccessPolicy {
        block_unmatched_http: false,
        allowed_http_origins: Vec::new(),
        blocked_http_url_prefixes: vec![server.url("/runtime/")],
    };
    policy.hooks.push(ScriptHook {
        id: "await-service-worker-policy".to_owned(),
        phase: HookPhase::BeforeCapture,
        source: "Promise.race([window.workerResult,new Promise((_,reject)=>setTimeout(()=>reject(new Error('service worker policy deadline')),10000))])".to_owned(),
        failure_policy: HookFailurePolicy::FailRender,
    });
    let result = async_io::block_on(pool.render_with(RenderRequest::new(server.url("/"), policy)))?;
    assert!(
        result
            .diagnostics
            .network_observations
            .iter()
            .any(|observation| {
                observation.url == server.url("/runtime/tracker.png")
                    && observation.failed
                    && observation.failure_reason == "blocked by render network policy"
            })
    );
    assert!(result.html.contains("data-service-worker=\"blocked\""));
    assert!(
        result
            .diagnostics
            .network_observations
            .iter()
            .any(|observation| {
                observation.url == server.url("/runtime/service-tracker")
                    && observation.failed
                    && observation.failure_reason == "blocked by render network policy"
            })
    );
    assert!(
        !server
            .requests()
            .iter()
            .any(|record| record.request.target.starts_with("/runtime/"))
    );
    async_io::block_on(pool.terminate());
    Ok(())
}

#[test]
#[ignore = "requires local Chromium"]
fn document_start_hooks_reveal_startup_observers() -> Result<(), Box<dyn std::error::Error>> {
    let (result, _) = render_fixture("document-start", true, VisualStabilityMode::LayoutOnly)?;
    assert!(
        result.html.contains("data-revealed=\"yes\""),
        "{}",
        result.html
    );
    assert!(result.html.contains("is-visible"), "{}", result.html);
    assert!(result.html.contains("startup observer content"));
    assert!(result.html.contains("id=\"closed-modal\""));
    assert!(!result.html.contains("data-grab-temporary"));
    assert!(result.readiness.dom_mutations > 0);
    assert!(result.readiness.stable_frames >= 3);
    assert_eq!(result.readiness.termination_reason, ReadinessReason::Stable);
    Ok(())
}

#[test]
#[ignore = "requires local Chromium"]
fn a_document_start_state_isolated_between_tabs_and_navigations()
-> Result<(), Box<dyn std::error::Error>> {
    let _browser_lock = browser_test_lock();
    let server = LocalHttpServer::serve_dir(Path::new(FIXTURES).join("document-lifecycle"));
    let mut pool = async_io::block_on(render_pool(
        temp_profile_dir("shadowdriver-document-lifecycle"),
        Duration::from_millis(100),
        false,
        VisualStabilityMode::Disabled,
    ))?;
    let first = match async_io::block_on(pool.render(&server.url("/tab-a.html"))) {
        Ok(result) => result,
        Err(shadowdriver::BrowserError::ConnectionDead { .. }) => {
            async_io::block_on(pool.terminate());
            pool = async_io::block_on(render_pool(
                temp_profile_dir("shadowdriver-document-lifecycle-retry"),
                Duration::from_millis(100),
                false,
                VisualStabilityMode::Disabled,
            ))?;
            async_io::block_on(pool.render(&server.url("/tab-a.html")))?
        }
        Err(error) => return Err(error.into()),
    };
    let second = async_io::block_on(pool.render(&server.url("/tab-b.html")))?;
    assert!(first.html.contains("tab-a"), "{}", first.html);
    assert!(second.html.contains("tab-b"), "{}", second.html);
    assert!(!first.html.contains("tab-b"));
    assert!(!second.html.contains("tab-a"));

    let navigated = async_io::block_on(pool.render(&server.url("/first.html")))?;
    assert!(
        navigated.html.contains("second document"),
        "{}",
        navigated.html
    );
    assert!(!navigated.html.contains("first document"));
    async_io::block_on(pool.terminate());
    Ok(())
}

#[test]
#[ignore = "requires local Chromium"]
fn finalization_reveals_content_without_opening_modal_ui() -> Result<(), Box<dyn std::error::Error>>
{
    let _browser_lock = browser_test_lock();
    let server = LocalHttpServer::serve_dir(Path::new(FIXTURES).join("reveal-finalization"));
    let pool = async_io::block_on(render_pool(
        temp_profile_dir("shadowdriver-reveal-finalization"),
        Duration::from_millis(250),
        false,
        VisualStabilityMode::LayoutOnly,
    ))?;
    let url = server.url("/index.html");
    let plain = async_io::block_on(pool.render(&url))?;
    assert!(plain.html.contains("content without reveal callback"));
    assert!(!plain.html.contains("data-grab-reveal-finalized"));
    assert!(!plain.html.contains("data-grab-static-carousel"));
    let mut policy = pool.default_render_policy();
    let hook = mirror_policy::offline_reveal_hook();
    let id = hook.id.clone();
    policy.hooks.push(hook);
    let result = async_io::block_on(pool.render_with(RenderRequest::new(url, policy)))?;
    async_io::block_on(pool.terminate());
    assert!(result.diagnostics.hook_results.iter().any(|hook| {
        hook.id == id && hook.outcome == "success"
    }));
    assert!(result.html.contains("data-grab-reveal-finalized"));
    assert!(result.html.contains("content without reveal callback"));
    assert!(result.html.contains("id=\"closed-modal\""));
    let modal_id = result
        .html
        .find("id=\"closed-modal\"")
        .expect("closed modal");
    let modal_start = result.html[..modal_id]
        .rfind("<div")
        .expect("closed modal element");
    assert!(!result.html[modal_start..modal_id].contains("data-grab-reveal-finalized"));
    assert!(result.readiness.component_finalizations >= 1);
    assert!(
        result
            .readiness
            .policy_changes
            .iter()
            .any(|change| change.starts_with("reveal:"))
    );
    assert!(result.readiness.overlay_elements >= 1);
    assert!(
        result
            .readiness
            .hidden_content_samples
            .iter()
            .any(|sample| sample == "#content")
    );
    assert!(
        result
            .readiness
            .hidden_content_bounds
            .iter()
            .any(|bounds| bounds.selector == "#content")
    );
    assert!(
        result.html.contains("data-grab-static-carousel"),
        "{}",
        result.html
    );
    assert!(
        result
            .html
            .contains("data-grab-offline-policy=\"reveal-finalization\"")
    );
    assert!(
        result
            .readiness
            .policy_changes
            .iter()
            .any(|change| change == "carousel:static-gallery")
    );
    Ok(())
}

#[test]
#[ignore = "requires local Chromium"]
fn readiness_waits_for_fetch_xhr_timers_and_custom_elements()
-> Result<(), Box<dyn std::error::Error>> {
    let (result, requests) =
        render_fixture("activity-settle", false, VisualStabilityMode::LayoutOnly)?;
    assert!(result.html.contains("fetch complete"));
    assert!(result.html.contains("xhr complete"));
    assert!(result.html.contains("timer complete"));
    assert!(result.html.contains("custom complete"));
    assert!(result.html.contains("data-frame=\"complete\""));
    assert!(
        requests
            .iter()
            .any(|record| record.request.target == "/fetch.txt")
    );
    assert!(
        requests
            .iter()
            .any(|record| record.request.target == "/xhr.txt")
    );
    assert!(
        requests
            .iter()
            .any(|record| record.request.target == "/events")
    );
    assert!(
        requests
            .iter()
            .any(|record| record.request.target == "/socket")
    );
    assert_eq!(result.readiness.pending_network, 0);
    assert_eq!(result.readiness.pending_intervals, 0);
    assert_eq!(result.readiness.pending_idle_callbacks, 0);
    assert_eq!(result.readiness.pending_animation_frames, 0);
    assert_eq!(result.readiness.pending_images, 0);
    assert_eq!(result.readiness.pending_videos, 0);
    assert_eq!(result.readiness.pending_xhr, 0);
    assert_eq!(result.readiness.pending_custom_elements, 0);
    assert_eq!(result.readiness.pending_web_sockets, 0);
    assert_eq!(result.readiness.pending_event_sources, 0);
    assert_eq!(result.readiness.pending_fonts, 0);
    assert_eq!(result.readiness.pending_microtasks, 0);
    assert_eq!(result.readiness.termination_reason, ReadinessReason::Stable);
    Ok(())
}

#[test]
#[ignore = "requires local Chromium"]
fn pre_capture_serializes_resources_and_shadow_dom() -> Result<(), Box<dyn std::error::Error>> {
    let (result, requests) =
        render_fixture("resource-snapshot", false, VisualStabilityMode::LayoutOnly)?;
    assert!(result.html.contains("dynamic.css"), "{}", result.html);
    assert!(result.html.contains("id=\"saved-input\" value=\"changed\""));
    assert!(
        result
            .html
            .contains("id=\"saved-textarea\" value=\"changed textarea\"")
    );
    assert!(result.html.contains("id=\"saved-select\""));
    assert!(result.html.contains("selected") && result.html.contains(">two</option>"));
    assert!(!result.html.contains("<picture"), "{}", result.html);
    assert!(result.html.contains("poster=\"/poster.svg\""));
    assert!(result.html.contains("data-grab-canvas=\"0\""));
    assert!(result.html.contains("open shadow content"));
    assert!(result.html.contains("data-grab-shadow-root=\"closed\""));
    assert!(result.html.contains("closed shadow content"));
    assert!(result.html.contains("data-grab-adopted-cssom"));
    assert!(
        requests
            .iter()
            .any(|record| record.request.target.ends_with("/asset.svg"))
    );
    for target in [
        "/generated.svg",
        "/replacement.svg",
        "/srcset-high.svg",
        "/picture-high.svg",
    ] {
        assert!(
            requests
                .iter()
                .any(|record| record.request.target == target),
            "missing preload request for {target}: {:?}",
            requests
                .iter()
                .map(|record| &record.request.target)
                .collect::<Vec<_>>()
        );
    }
    assert!(
        result
            .collected_responses
            .iter()
            .any(|response| response.url.ends_with("/base.css")),
        "collected URLs: {:?}; requests: {:?}",
        result
            .collected_responses
            .iter()
            .map(|response| &response.url)
            .collect::<Vec<_>>(),
        requests
    );
    assert!(
        result
            .collected_responses
            .iter()
            .any(|response| response.url.ends_with("/dynamic.css"))
    );
    assert!(result.readiness.stylesheet_count >= 3);
    assert!(
        result
            .readiness
            .stylesheet_order
            .first()
            .is_some_and(|url| url.ends_with("/base.css")),
        "{:?}",
        result.readiness.stylesheet_order
    );
    assert!(result.readiness.hidden_content_samples.is_empty());
    assert!(result.html.contains("id=\"generated-image\""));
    assert!(result.html.contains("id=\"replaced-image\""));
    Ok(())
}

#[test]
#[ignore = "requires local Chromium"]
fn frame_and_worker_targets_are_reported() -> Result<(), Box<dyn std::error::Error>> {
    let (result, _) = render_fixture("frame-routing", false, VisualStabilityMode::LayoutOnly)?;
    assert!(result.html.contains("child.html"));
    assert!(
        result.readiness.frame_target_count >= 1,
        "{:?}",
        result.readiness
    );
    assert!(
        result.readiness.worker_target_count >= 1,
        "{:?}",
        result.readiness
    );
    assert!(result.readiness.target_count >= 2, "{:?}", result.readiness);
    Ok(())
}

#[test]
#[ignore = "requires local Chromium"]
fn strict_visual_capture_waits_for_stability() -> Result<(), Box<dyn std::error::Error>> {
    let (result, _) = render_fixture(
        "visual-stability",
        false,
        VisualStabilityMode::StrictScreenshot,
    )?;
    assert_eq!(result.readiness.visual_capture_count, 2);
    assert!(result.readiness.visual_stable);
    assert!(result.readiness.visual_layout_stable);
    assert_eq!(result.readiness.visual_hashes.len(), 2);
    assert!(result.readiness.visual_width > 0);
    assert!(result.readiness.visual_height > 0);
    assert!(result.readiness.visual_layout_width > 0);
    assert!(result.readiness.visual_layout_height > 0);
    assert!(result.readiness.layout_shifts > 0, "{:?}", result.readiness);
    Ok(())
}

#[test]
#[ignore = "requires local Chromium"]
fn pre_capture_failure_restores_temporary_mutations() -> Result<(), Box<dyn std::error::Error>> {
    let (result, _) = render_fixture(
        "pre-capture-failure",
        false,
        VisualStabilityMode::LayoutOnly,
    )?;
    assert!(
        !result.html.contains("data-grab-temporary"),
        "{}",
        result.html
    );
    assert!(!result.html.contains("transform: scale"), "{}", result.html);
    Ok(())
}

#[test]
#[ignore = "requires local Chromium"]
fn stylesheet_order_and_unreadable_sheets_are_reported() -> Result<(), Box<dyn std::error::Error>> {
    let _browser_lock = browser_test_lock();
    let cross_origin = LocalHttpServer::bind_handler(|request| match request.target.as_str() {
        "/cross.css" => Response::ok("text/css", b"body { color: red; }"),
        _ => Response::not_found(),
    });
    let cross_url = cross_origin.url("/cross.css");
    let fixture = fs::read_to_string(Path::new(FIXTURES).join("stylesheet-order/index.html"))?;
    let server = LocalHttpServer::bind_handler(move |request| {
        let html = fixture.replace("CROSS_ORIGIN_URL", &cross_url);
        match request.target.as_str() {
            "/" | "/stylesheet-order/index.html" => {
                Response::ok("text/html; charset=utf-8", html.clone())
            }
            "/first.css" => Response::ok("text/css", b"body { background: white; }"),
            _ => Response::not_found(),
        }
    });
    let pool = async_io::block_on(render_pool(
        temp_profile_dir("shadowdriver-stylesheet-order"),
        Duration::from_millis(100),
        false,
        VisualStabilityMode::LayoutOnly,
    ))?;
    let result = async_io::block_on(pool.render(&server.url("/")))?;
    async_io::block_on(pool.terminate());
    assert!(result.readiness.stylesheet_order[0].ends_with("/first.css"));
    assert!(result.readiness.unreadable_stylesheets >= 1);
    assert!(
        result
            .readiness
            .stylesheet_details
            .iter()
            .any(|sheet| !sheet.readable)
    );
    Ok(())
}

#[test]
#[ignore = "requires local Chromium"]
fn unfinished_custom_element_reaches_a_diagnostic_deadline()
-> Result<(), Box<dyn std::error::Error>> {
    let fixture = PathBuf::from(FIXTURES).join("activity-deadline/index.html");
    let html = fs::read(fixture)?;
    let server =
        LocalHttpServer::bind_handler(move |request: &Request| match request.target.as_str() {
            "/" | "/activity-deadline/index.html" => {
                Response::ok("text/html; charset=utf-8", html.clone())
            }
            "/never.txt" => Response::ok("text/plain; charset=utf-8", b"late".to_vec())
                .with_delay(Duration::from_secs(7)),
            _ => Response::not_found(),
        });
    let pool = async_io::block_on(render_pool(
        temp_profile_dir("shadowdriver-activity-deadline"),
        Duration::from_millis(100),
        false,
        VisualStabilityMode::Disabled,
    ))?;
    let result = async_io::block_on(pool.render(&server.url("/")))?;
    async_io::block_on(pool.terminate());
    assert_eq!(result.readiness.termination, "deadline");
    assert_eq!(
        result.readiness.termination_reason,
        ReadinessReason::CustomElements
    );
    assert!(result.readiness.pending_custom_elements > 0);
    Ok(())
}

#[test]
#[ignore = "requires local Chromium"]
fn unfinished_interval_reaches_a_diagnostic_deadline() -> Result<(), Box<dyn std::error::Error>> {
    let (result, _) = render_fixture("interval-deadline", false, VisualStabilityMode::Disabled)?;
    assert_eq!(result.readiness.termination, "deadline");
    assert_eq!(
        result.readiness.termination_reason,
        ReadinessReason::Intervals
    );
    assert!(result.readiness.pending_intervals > 0);
    assert!(result.readiness.layout_shifts > 0, "{:?}", result.readiness);
    assert!(result.readiness.decision_matches_recorded_reason());
    Ok(())
}

#[test]
#[ignore = "requires local Chromium"]
fn browser_termination_is_recovered_by_pool_relaunch() -> Result<(), Box<dyn std::error::Error>> {
    let _browser_lock = browser_test_lock();
    let fixture_dir = Path::new(FIXTURES).join("document-start");
    let server = LocalHttpServer::serve_dir(fixture_dir);
    let profile_root = temp_profile_dir("shadowdriver-reconnect");
    let profile_dir = profile_root.join("profile");
    let pool = async_io::block_on(render_pool(
        profile_root,
        Duration::from_millis(100),
        false,
        VisualStabilityMode::Disabled,
    ))?;
    let first = async_io::block_on(pool.render(&server.url("/")))?;
    assert!(first.html.contains("startup observer content"));
    let first_generation = first.browser_generation;
    let first_browser = pool
        .provenance_for_generation(first_generation)
        .expect("first render generation has startup provenance");
    assert_eq!(first_browser.generation, first_generation);
    assert!(!first_browser.product.is_empty());
    assert!(!first_browser.capture_build_hash.is_empty());
    assert!(profile_dir.join("browser-pid").exists());
    assert!(profile_dir.join("devtools-port").exists());
    shadowdriver::process::terminate_profile_processes(&profile_dir);
    assert!(!profile_dir.join("browser-pid").exists());
    assert!(!profile_dir.join("devtools-port").exists());
    let second = async_io::block_on(pool.render(&server.url("/")))?;
    assert!(second.html.contains("startup observer content"));
    assert!(
        second.browser_generation > first_generation,
        "process relaunch must create a new browser generation"
    );
    assert_eq!(
        pool.provenance_for_generation(first_generation)
            .expect("replacement preserves prior generation provenance")
            .capture_build_hash,
        first_browser.capture_build_hash
    );
    assert!(profile_dir.join("browser-pid").exists());
    assert!(profile_dir.join("devtools-port").exists());
    pool.force_terminate();
    assert!(matches!(
        async_io::block_on(pool.render(&server.url("/"))),
        Err(BrowserError::PoolClosed)
    ));
    assert!(
        !profile_dir.join("browser-pid").exists(),
        "force termination must clear the browser-pid tracking marker"
    );
    assert!(
        !profile_dir.join("devtools-port").exists(),
        "force termination must clear the devtools-port tracking marker"
    );
    Ok(())
}

fn render_fixture(
    name: &str,
    scroll: bool,
    visual_stability: VisualStabilityMode,
) -> Result<(RenderResult, Vec<support::http::RequestRecord>), Box<dyn std::error::Error>> {
    let _browser_lock = browser_test_lock();
    let fixture_dir = Path::new(FIXTURES).join(name);
    let server = LocalHttpServer::serve_dir(fixture_dir);
    let pool = async_io::block_on(render_pool(
        temp_profile_dir(&format!("shadowdriver-{name}")),
        Duration::from_millis(250),
        scroll,
        visual_stability,
    ))?;
    let result = async_io::block_on(pool.render(&server.url("/")))?;
    let requests = server.requests();
    async_io::block_on(pool.terminate());
    Ok((result, requests))
}
