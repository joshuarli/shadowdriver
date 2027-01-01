use std::time::{Duration, Instant};

use miniserde::json::Value;
use shadowdriver::{ChromiumSessionOptions, CrawlerSession, TabOptions};

mod support;
use support::chromium::{ManagedChromium, browser_test_lock, temp_profile_dir};
use support::http::{LocalHttpServer, Response};

fn generated_sources() -> [(&'static str, &'static str); 14] {
    [
        (
            "document_start",
            include_str!("../ts/browser/generated/document_start.js"),
        ),
        (
            "dom_settle",
            include_str!("../ts/browser/generated/dom_settle.js"),
        ),
        (
            "final_readiness",
            include_str!("../ts/browser/generated/final_readiness.js"),
        ),
        (
            "force_lazy",
            include_str!("../ts/browser/generated/force_lazy.js"),
        ),
        (
            "pre_capture",
            include_str!("../ts/browser/generated/pre_capture.js"),
        ),
        (
            "preload",
            include_str!("../ts/browser/generated/preload.js"),
        ),
        (
            "chromium/scroll",
            include_str!("../ts/browser/generated/chromium/scroll.js"),
        ),
        (
            "chromium/stealth",
            include_str!("../ts/browser/generated/chromium/stealth.js"),
        ),
        (
            "chromium/page_fingerprint",
            include_str!("../ts/browser/generated/chromium/page_fingerprint.js"),
        ),
        (
            "chromium/serialize_page",
            include_str!("../ts/browser/generated/chromium/serialize_page.js"),
        ),
        (
            "crawler/fetch_bytes",
            include_str!("../ts/browser/generated/crawler/fetch_bytes.js"),
        ),
        (
            "crawler/scroll_y",
            include_str!("../ts/browser/generated/crawler/scroll_y.js"),
        ),
        (
            "crawler/stealth",
            include_str!("../ts/browser/generated/crawler/stealth.js"),
        ),
        (
            "crawler/tab_readiness",
            include_str!("../ts/browser/generated/crawler/tab_readiness.js"),
        ),
    ]
}

#[test]
fn generated_scripts_are_classic_scripts_without_template_placeholders() {
    for (name, source) in generated_sources() {
        assert!(!source.is_empty(), "{name} must embed generated JS");
        assert!(
            !source.contains("\nexport "),
            "{name} must remain a classic script"
        );
        assert!(
            !source.contains("\nimport "),
            "{name} must remain a classic script"
        );
        assert!(
            !source.contains("__SHADOWDRIVER_FINGERPRINT_LIMIT__"),
            "{name} must not contain fingerprint placeholders"
        );
        assert!(
            !source.contains("__SHADOWDRIVER_FETCH_URL__"),
            "{name} must not contain fetch placeholders"
        );
        assert!(
            !source.contains("{STABILITY}"),
            "{name} must not contain settle placeholders"
        );
    }
}

#[test]
fn public_browser_entry_points_expose_generated_bytes() {
    assert!(!shadowdriver::document_start_js().is_empty());
    assert!(!shadowdriver::force_lazy_load_js().is_empty());
    assert!(!shadowdriver::pre_capture_fixups_js().is_empty());
    assert!(!shadowdriver::final_readiness_js().is_empty());
}

fn dom_settle_expression(stability_ms: u64, max_ms: u64) -> String {
    format!(
        "(() => {{\n{}\nreturn __shadowdriverDomSettle({}, {});\n}})()",
        include_str!("../ts/browser/generated/dom_settle.js"),
        stability_ms,
        max_ms,
    )
}

fn fingerprint_expression(limit: u64) -> String {
    format!(
        "(() => {{\n{}\nreturn __shadowdriverPageFingerprint({});\n}})()",
        include_str!("../ts/browser/generated/chromium/page_fingerprint.js"),
        limit,
    )
}

fn fetch_bytes_expression(url: &str) -> String {
    format!(
        "(() => {{\n{}\nreturn __shadowdriverFetchBytes({});\n}})()",
        include_str!("../ts/browser/generated/crawler/fetch_bytes.js"),
        miniserde::json::to_string(&Value::String(url.to_owned())),
    )
}

async fn browser_session(
    profile: &str,
) -> Result<(ManagedChromium, CrawlerSession), Box<dyn std::error::Error>> {
    let browser = ManagedChromium::launch(temp_profile_dir(profile), Vec::new(), false).await?;
    let mut options = ChromiumSessionOptions::new(
        browser.environment.binary.clone(),
        browser.environment.profile_dir.clone(),
    );
    options.control_url = Some(browser.environment.control_url());
    let session = CrawlerSession::ensure_chromium(options).await?;
    Ok((browser, session))
}

async fn new_tab_with_stealth(
    session: &CrawlerSession,
    stealth: bool,
) -> Result<shadowdriver::CrawlerTab, Box<dyn std::error::Error>> {
    let options = TabOptions {
        apply_stealth: stealth,
        ..TabOptions::default()
    };
    Ok(session.new_tab(options).await?)
}

async fn install_document_start(
    tab: &shadowdriver::CrawlerTab,
) -> Result<(), Box<dyn std::error::Error>> {
    use miniserde::json as mjson;
    let mut params = mjson::Object::new();
    params.insert(
        "source".to_owned(),
        Value::String(shadowdriver::document_start_js().to_owned()),
    );
    tab.command(
        "Page.addScriptToEvaluateOnNewDocument",
        Value::Object(params),
    )
    .await?;
    Ok(())
}

#[test]
#[ignore = "requires Chromium"]
fn scroll_awaits_async_work_and_returns_completion_value() -> Result<(), Box<dyn std::error::Error>>
{
    let _browser_lock = browser_test_lock();
    async_io::block_on(async {
        let server = LocalHttpServer::bind_handler(|request| match request.target.as_str() {
            "/" => Response::ok(
                "text/html; charset=utf-8",
                "<!doctype html><html><body><div style=\"height:5000px\">tall fixture</div></body></html>",
            ),
            _ => Response::not_found(),
        });
        let (_browser, session) = browser_session("shadowdriver-scripts-scroll").await?;
        let tab = new_tab_with_stealth(&session, false).await?;
        tab.navigate(&server.url("/"), "complete", Duration::from_secs(10))
            .await?;
        let value = tab
            .evaluate(include_str!("../ts/browser/generated/chromium/scroll.js"))
            .await?;
        assert!(
            matches!(value, Value::Bool(true)),
            "scroll must resolve true, got {value:?}"
        );
        // Control: wrapping the promise so the outer expression returns
        // undefined must be observable as a null completion value.
        let broken = tab.evaluate("(() => { (async () => true)(); })()").await?;
        assert!(
            matches!(broken, Value::Null),
            "broken wrapper must complete as null, got {broken:?}"
        );
        session.close(true).await;
        Ok(())
    })
}

#[test]
#[ignore = "requires Chromium"]
fn dom_settle_waits_for_quiet_and_does_not_leak_helper() -> Result<(), Box<dyn std::error::Error>> {
    let _browser_lock = browser_test_lock();
    async_io::block_on(async {
        let server = LocalHttpServer::bind_handler(|request| match request.target.as_str() {
            "/" => Response::ok(
                "text/html; charset=utf-8",
                "<!doctype html><html><body><p>static</p></body></html>",
            ),
            _ => Response::not_found(),
        });
        let (_browser, session) = browser_session("shadowdriver-scripts-settle").await?;
        let tab = new_tab_with_stealth(&session, false).await?;
        tab.navigate(&server.url("/"), "complete", Duration::from_secs(10))
            .await?;
        let expression = dom_settle_expression(100, 2000);
        assert!(!expression.contains("{STABILITY}"));
        let started = Instant::now();
        tab.evaluate(&expression).await?;
        assert!(
            started.elapsed() >= Duration::from_millis(80),
            "dom settle must await the quiet period, elapsed={:?}",
            started.elapsed()
        );
        let leaked = tab
            .evaluate("typeof window.__shadowdriverDomSettle")
            .await?;
        assert!(
            matches!(leaked, Value::String(ref value) if value == "undefined"),
            "helper must not leak, got {leaked:?}"
        );
        session.close(true).await;
        Ok(())
    })
}

#[test]
#[ignore = "requires Chromium"]
fn preload_awaits_batched_fetches() -> Result<(), Box<dyn std::error::Error>> {
    let _browser_lock = browser_test_lock();
    async_io::block_on(async {
        let server = LocalHttpServer::bind_handler(|request| match request.target.as_str() {
            "/" => Response::ok(
                "text/html; charset=utf-8",
                concat!(
                    "<!doctype html><html><body><img src=\"/asset.png\">",
                    "<a href=\"/full.png\">image</a><a href=\"/logout\">page</a></body></html>"
                ),
            ),
            "/asset.png" | "/full.png" => {
                Response::ok("image/png", b"fake-png-bytes".to_vec())
            }
            _ => Response::not_found(),
        });
        let (_browser, session) = browser_session("shadowdriver-scripts-preload").await?;
        let tab = new_tab_with_stealth(&session, false).await?;
        tab.navigate(&server.url("/"), "complete", Duration::from_secs(10))
            .await?;
        let started = Instant::now();
        tab.evaluate(include_str!("../ts/browser/generated/preload.js"))
            .await?;
        assert!(
            started.elapsed() >= Duration::from_millis(150),
            "preload must await batched fetches, elapsed={:?}",
            started.elapsed()
        );
        let requested = |target: &str| {
            server
                .requests()
                .iter()
                .any(|record| record.request.target == target)
        };
        assert!(requested("/asset.png"), "preload must fetch the page asset");
        assert!(requested("/full.png"), "preload must fetch a linked image");
        assert!(!requested("/logout"), "preload must not follow page links");
        session.close(true).await;
        Ok(())
    })
}

#[test]
#[ignore = "requires Chromium"]
fn pre_capture_fixups_run_before_return() -> Result<(), Box<dyn std::error::Error>> {
    let _browser_lock = browser_test_lock();
    async_io::block_on(async {
        let server = LocalHttpServer::bind_handler(|request| match request.target.as_str() {
            "/" => Response::ok(
                "text/html; charset=utf-8",
                "<!doctype html><html><body><input id=\"x\" value=\"orig\"><canvas id=\"c\" width=\"2\" height=\"2\"></canvas><script>document.getElementById('x').value = 'changed';</script></body></html>",
            ),
            _ => Response::not_found(),
        });
        let (_browser, session) = browser_session("shadowdriver-scripts-precapture").await?;
        let tab = new_tab_with_stealth(&session, false).await?;
        tab.navigate(&server.url("/"), "complete", Duration::from_secs(10))
            .await?;
        tab.evaluate(include_str!("../ts/browser/generated/pre_capture.js"))
            .await?;
        let saved = tab
            .evaluate("document.getElementById('x').getAttribute('value')")
            .await?;
        assert!(
            matches!(saved, Value::String(ref value) if value == "changed"),
            "input value must survive, got {saved:?}"
        );
        let canvases = tab.evaluate("Array.isArray(window._grabCanvases)").await?;
        assert!(
            matches!(canvases, Value::Bool(true)),
            "canvases must be collected, got {canvases:?}"
        );
        session.close(true).await;
        Ok(())
    })
}

#[test]
#[ignore = "requires Chromium"]
fn final_readiness_sets_termination_after_await() -> Result<(), Box<dyn std::error::Error>> {
    let _browser_lock = browser_test_lock();
    async_io::block_on(async {
        let server = LocalHttpServer::bind_handler(|request| match request.target.as_str() {
            "/" => Response::ok(
                "text/html; charset=utf-8",
                "<!doctype html><html><body><p>ready</p></body></html>",
            ),
            _ => Response::not_found(),
        });
        let (_browser, session) = browser_session("shadowdriver-scripts-readiness").await?;
        let tab = new_tab_with_stealth(&session, false).await?;
        install_document_start(&tab).await?;
        tab.navigate(&server.url("/"), "complete", Duration::from_secs(10))
            .await?;
        tab.evaluate(include_str!("../ts/browser/generated/pre_capture.js"))
            .await?;
        tab.evaluate(include_str!("../ts/browser/generated/final_readiness.js"))
            .await?;
        let termination = tab
            .evaluate("window.__grabReadinessSnapshot().termination")
            .await?;
        match termination {
            Value::String(value) => assert!(
                value == "stable" || value == "deadline",
                "unexpected termination {value}"
            ),
            other => return Err(format!("termination was not a string: {other:?}").into()),
        }
        session.close(true).await;
        Ok(())
    })
}

#[test]
#[ignore = "requires Chromium"]
fn document_start_runs_before_page_scripts() -> Result<(), Box<dyn std::error::Error>> {
    let _browser_lock = browser_test_lock();
    async_io::block_on(async {
        let server = LocalHttpServer::bind_handler(|request| match request.target.as_str() {
            "/" => Response::ok(
                "text/html; charset=utf-8",
                "<!doctype html><html><head><script>document.title = window.__grabDocumentStart ? 'early-yes' : 'early-no';</script></head><body></body></html>",
            ),
            _ => Response::not_found(),
        });
        let (_browser, session) = browser_session("shadowdriver-scripts-docstart").await?;
        let tab = new_tab_with_stealth(&session, false).await?;
        install_document_start(&tab).await?;
        tab.navigate(&server.url("/"), "complete", Duration::from_secs(10))
            .await?;
        let title = tab.evaluate("document.title").await?;
        assert!(
            matches!(title, Value::String(ref value) if value == "early-yes"),
            "document-start must run first, got {title:?}"
        );
        let snapshot = tab
            .evaluate("typeof window.__grabReadinessSnapshot")
            .await?;
        assert!(
            matches!(snapshot, Value::String(ref value) if value == "function"),
            "snapshot helper must exist, got {snapshot:?}"
        );
        session.close(true).await;
        Ok(())
    })
}

#[test]
#[ignore = "requires Chromium"]
fn stealth_hides_webdriver_flag() -> Result<(), Box<dyn std::error::Error>> {
    let _browser_lock = browser_test_lock();
    async_io::block_on(async {
        let server = LocalHttpServer::bind_handler(|request| match request.target.as_str() {
            "/" => Response::ok(
                "text/html; charset=utf-8",
                "<!doctype html><html><body><p>stealth probe</p></body></html>",
            ),
            _ => Response::not_found(),
        });
        let (_browser, session) = browser_session("shadowdriver-scripts-stealth").await?;
        let stealthy = new_tab_with_stealth(&session, false).await?;
        stealthy
            .navigate(&server.url("/"), "complete", Duration::from_secs(10))
            .await?;
        stealthy
            .evaluate(&format!(
                "(() => {{\n{}\nreturn __shadowdriverCrawlerStealth();\n}})()",
                include_str!("../ts/browser/generated/crawler/stealth.js")
            ))
            .await?;
        let webdriver = stealthy.evaluate("navigator.webdriver").await?;
        assert!(
            matches!(webdriver, Value::Null),
            "stealth must hide webdriver"
        );
        let plain = new_tab_with_stealth(&session, false).await?;
        plain
            .navigate(&server.url("/"), "complete", Duration::from_secs(10))
            .await?;
        let plain_value = plain.evaluate("navigator.webdriver").await?;
        assert!(
            matches!(plain_value, Value::Bool(false)),
            "plain tab must expose unpatched webdriver flag, got {plain_value:?}"
        );
        session.close(true).await;
        Ok(())
    })
}

#[test]
#[ignore = "requires Chromium"]
fn fetch_bytes_helper_returns_decoded_body() -> Result<(), Box<dyn std::error::Error>> {
    use base64::Engine;
    let _browser_lock = browser_test_lock();
    async_io::block_on(async {
        let server = LocalHttpServer::bind_handler(|request| match request.target.as_str() {
            "/" => Response::ok(
                "text/html; charset=utf-8",
                "<!doctype html><html><body></body></html>",
            ),
            "/bytes.bin" => Response::ok("application/octet-stream", b"hello-bytes".to_vec()),
            _ => Response::not_found(),
        });
        let (_browser, session) = browser_session("shadowdriver-scripts-fetch").await?;
        let tab = new_tab_with_stealth(&session, false).await?;
        tab.navigate(&server.url("/"), "complete", Duration::from_secs(10))
            .await?;
        let expression = fetch_bytes_expression(&server.url("/bytes.bin"));
        let value = tab.evaluate(&expression).await?;
        let Value::String(encoded) = value else {
            return Err("fetch_bytes did not return a string".into());
        };
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .map_err(|error| format!("decode fetch_bytes result: {error}"))?;
        assert_eq!(decoded, b"hello-bytes");
        session.close(true).await;
        Ok(())
    })
}

#[test]
#[ignore = "requires Chromium"]
fn fingerprint_and_serialization_return_json_strings() -> Result<(), Box<dyn std::error::Error>> {
    let _browser_lock = browser_test_lock();
    async_io::block_on(async {
        let server = LocalHttpServer::bind_handler(|request| match request.target.as_str() {
            "/" => Response::ok(
                "text/html; charset=utf-8",
                "<!doctype html><html><head><title>fp</title></head><body><p>hello</p></body></html>",
            ),
            _ => Response::not_found(),
        });
        let (_browser, session) = browser_session("shadowdriver-scripts-fp").await?;
        let tab = new_tab_with_stealth(&session, false).await?;
        tab.navigate(&server.url("/"), "complete", Duration::from_secs(10))
            .await?;
        let fingerprint = tab.evaluate(&fingerprint_expression(10_000)).await?;
        let Value::String(fingerprint) = fingerprint else {
            return Err("fingerprint did not return a string".into());
        };
        assert!(fingerprint.contains("elementCount"));
        let serialized = tab
            .evaluate(include_str!(
                "../ts/browser/generated/chromium/serialize_page.js"
            ))
            .await?;
        let Value::String(serialized) = serialized else {
            return Err("serialize did not return a string".into());
        };
        assert!(serialized.contains("html"));
        assert!(serialized.contains("readiness"));
        session.close(true).await;
        Ok(())
    })
}
