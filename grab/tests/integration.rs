mod server;

use std::fs;
use std::path::PathBuf;
use std::os::unix::process::ExitStatusExt;
use std::process::{Child, Command, Output, Stdio};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rusqlite::Connection;
use server::{DocumentBarrier, HttpRequest, HttpResponse, LocalHttpServer};

const TEST_TIMEOUT: Duration = Duration::from_secs(30);
const LOCAL_TEST_TIMEOUT: Duration = Duration::from_secs(120);
const CONCURRENCY_TEST_TIMEOUT: Duration = Duration::from_secs(300);

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock is before the Unix epoch")
            .as_nanos();
        // Tests run in parallel, and two can read the same clock tick.
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "grab-integration-{}-{nonce}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).expect("create integration test temp directory");
        Self(path)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn local_check_cli_reports_broken_and_remote_references() {
    let temp_dir = TempDir::new();
    let mirror = temp_dir.path().join("mirror");
    fs::create_dir(&mirror).expect("create mirror root");
    fs::create_dir_all(mirror.join("nested")).expect("create nested directory");
    fs::write(
        mirror.join("index.html"),
        r#"<html><head><link rel="stylesheet" href="/app.css"></head><body><a href="https://outside.test/page">outside</a><a href="https://outside.test/page">outside again</a><img src="https://cdn.test/image.jpg"><img src="https://cdn.test/image.jpg"><img src="missing.png"><img src="missing.png"><a href="nested/">nested</a></body></html>"#,
    )
    .expect("write mirror index");
    fs::write(
        mirror.join("app.css"),
        ".hero{background:url(../escape.png)}",
    )
    .expect("write mirror stylesheet");
    fs::write(mirror.join("nested/index.html"), "<p>nested</p>").expect("write nested page");

    let output = Command::new(env!("CARGO_BIN_EXE_grab"))
        .args([
            "check",
            "--all-references",
            "--include-remote-links",
            "--verbose",
            mirror.to_str().expect("mirror path is UTF-8"),
        ])
        .output()
        .expect("run grab check");
    assert!(
        !output.status.success(),
        "grab check accepted broken or remote references\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Check: 3 files checked"));
    assert!(stdout.contains("2 broken local references"));
    assert!(stdout.contains("1 remote resource dependency"));
    assert!(stdout.contains("1 remote navigation link"));
    assert!(stdout.contains("missing-or-untracked-local-target"));
    assert!(stdout.contains("reference-escapes-mirror-root"));
    assert!(stdout.contains("remote-resource-dependency"));
    assert!(stdout.contains("remote navigation"));
    assert_eq!(
        stdout
            .matches("missing-or-untracked-local-target: missing.png")
            .count(),
        1
    );
    assert_eq!(
        stdout
            .matches("remote-resource-dependency: https://cdn.test/image.jpg")
            .count(),
        1
    );
    assert_eq!(
        stdout
            .matches("remote navigation    https://outside.test/page")
            .count(),
        1
    );
}

#[test]
fn local_check_cli_ignores_remote_references_by_default() {
    let temp_dir = TempDir::new();
    let mirror = temp_dir.path().join("mirror");
    fs::create_dir(&mirror).expect("create mirror root");
    fs::write(
        mirror.join("index.html"),
        r#"<a href="https://outside.test/page">outside</a><img src="https://cdn.test/image.jpg">"#,
    )
    .expect("write mirror index");

    let output = Command::new(env!("CARGO_BIN_EXE_grab"))
        .args(["check", mirror.to_str().expect("mirror path is UTF-8")])
        .output()
        .expect("run grab check");
    assert!(
        output.status.success(),
        "grab check rejected remote references by default\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("0 remote resource dependencies"));
    assert!(stdout.contains("0 remote navigation links"));
}

#[test]
fn local_check_cli_accepts_clean_mirror() {
    let temp_dir = TempDir::new();
    let mirror = temp_dir.path().join("mirror");
    fs::create_dir_all(mirror.join("about")).expect("create mirror directories");
    fs::write(
        mirror.join("index.html"),
        r#"<link rel="stylesheet" href="assets/site.css"><a href="about/">About</a>"#,
    )
    .expect("write mirror index");
    fs::create_dir_all(mirror.join("assets")).expect("create asset directory");
    fs::write(mirror.join("assets/site.css"), ".hero { color: black }")
        .expect("write mirror stylesheet");
    fs::write(mirror.join("about/index.html"), "<h1>About</h1>").expect("write mirror about page");

    let output = Command::new(env!("CARGO_BIN_EXE_grab"))
        .args(["check", mirror.to_str().expect("mirror path is UTF-8")])
        .output()
        .expect("run grab check");
    assert!(
        output.status.success(),
        "grab check rejected clean mirror\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains(
            "Check (visual only): 3 files checked, 0 broken local references, 0 remote resource dependencies, 0 remote navigation links"
        ),
        "stdout:\n{stdout}"
    );
    assert!(!stdout.contains("FAIL"));
    assert!(!stdout.contains("Resources:"));
}

#[test]
fn force_collision_fails_before_browser_start_or_output_removal() {
    let temp_dir = TempDir::new();
    let root = temp_dir.path().join("mirrors");
    let sentinel = root.join("example.com").join("sentinel");
    fs::create_dir_all(sentinel.parent().expect("sentinel has parent"))
        .expect("create collision output");
    fs::write(&sentinel, "must survive").expect("write collision sentinel");
    let output = Command::new(env!("CARGO_BIN_EXE_grab"))
        .args([
            "--force",
            "--binary",
            "/definitely/not/a/chromium-binary",
            "--out",
            root.to_str().expect("root path is UTF-8"),
            "https://example.com/one",
            "https://www.example.com/two",
        ])
        .output()
        .expect("run collision preflight");
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("same output directory"),
        "stderr:\n{}",
        String::from_utf8_lossy(&output.stderr),
    );
    assert!(sentinel.is_file(), "collision preflight removed output");
}

#[test]
#[ignore = "requires Chromium, uBlock Origin, and network access"]
fn chromium_adblock_tester_completes_with_ublock() {
    let temp_dir = TempDir::new();
    run_grab(&temp_dir, true);

    let index = temp_dir.path().join("adblock-tester.com/index.html");
    let html = read_index(&index);

    assert!(
        html.contains("AdBlock Tester"),
        "captured page is not the adblock tester"
    );
    assert!(
        html.matches("data-status=\"blocked\"").count() >= 10,
        "uBlock result markers are missing from {}",
        index.display()
    );
    assert!(
        !html.contains("data-status=\"unblocked\"")
            && !html.contains("data-status=\"likelyUnblocked\""),
        "captured page contains unblocked results; uBlock may be disabled"
    );
    assert!(
        html.contains("data-status=\"likelyBlocked\""),
        "uBlock likely-blocked result is missing from {}",
        index.display()
    );
}

#[test]
#[ignore = "requires Chromium and network access"]
fn chromium_adblock_tester_without_ublock_shows_unblocked_results() {
    let temp_dir = TempDir::new();
    run_grab(&temp_dir, false);

    let index = temp_dir.path().join("adblock-tester.com/index.html");
    let html = read_index(&index);

    assert!(
        html.contains("data-status=\"unblocked\"")
            || html.contains("data-status=\"likelyUnblocked\""),
        "disabling uBlock did not produce an unblocked result in {}",
        index.display()
    );
}

#[test]
#[ignore = "opt-in local Chromium integration test"]
fn chromium_local_capture_attempt_evidence_is_append_only_and_generation_linked() {
    let temp_dir = TempDir::new();
    let site = temp_dir.path().join("site");
    let output = temp_dir.path().join("output");
    fs::create_dir(&site).expect("create evidence fixture directory");
    fs::write(site.join("app.css"), "body { color: #123; }").expect("write evidence stylesheet");
    fs::write(
        site.join("index.html"),
        format!(
            "<!doctype html><title>evidence</title><link rel=\"stylesheet\" href=\"/app.css\"><main>{}</main>",
            "forensic capture evidence fixture ".repeat(40)
        ),
    )
    .expect("write evidence page");
    let mut server = LocalHttpServer::bind(site, temp_dir.path().join("server.log"));
    let url = format!("http://127.0.0.1:{}/", server.port());
    run_local_grab(&output, &url);

    let state =
        Connection::open(output.join("127.0.0.1/_grab/state.db")).expect("open evidence state");
    let page_attempt: (String, String, String, String, Option<i64>, String, String) = state
        .query_row(
            "SELECT outcome,capture_policy_hash,site_policy_hash,policy_contributors_json,
                    browser_session_id,stage_timings_json,fingerprint_json
             FROM capture_attempts WHERE kind='page' ORDER BY id DESC LIMIT 1",
            [],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                ))
            },
        )
        .expect("read page attempt");
    assert_eq!(page_attempt.0, "success");
    assert!(!page_attempt.1.is_empty());
    assert!(!page_attempt.2.is_empty());
    assert!(page_attempt.3.contains("generic.grab-defaults"));
    assert!(page_attempt.4.is_some());
    assert!(page_attempt.5.contains("serialization"));
    assert!(page_attempt.6.contains("visible_text_sha256"));
    let session_count: i64 = state
        .query_row("SELECT COUNT(*) FROM browser_sessions", [], |row| {
            row.get(0)
        })
        .expect("count browser generations");
    assert_eq!(
        session_count, 1,
        "one startup generation should be persisted once"
    );
    let asset_attempts: i64 = state
        .query_row(
            "SELECT COUNT(*) FROM capture_attempts WHERE kind='asset' AND outcome='success'",
            [],
            |row| row.get(0),
        )
        .expect("count asset attempts");
    assert!(asset_attempts >= 1);
    server.stop();
}

#[test]
#[ignore = "opt-in local Chromium integration test"]
fn chromium_local_verify_cli_fails_for_missing_local_resources_and_honors_page_target() {
    let temp_dir = TempDir::new();
    let site = temp_dir.path().join("site");
    let output = temp_dir.path().join("output");
    fs::create_dir(&site).expect("create verification fixture directory");
    fs::write(
        site.join("index.html"),
        format!(
            "<!doctype html><title>offline verifier fixture</title><link rel=\"stylesheet\" href=\"/present.css\"><main>{}<img src=\"/present.png\"></main>",
            "local verifier fixture text ".repeat(40),
        ),
    )
    .expect("write verification fixture page");
    fs::write(site.join("present.css"), "body { color: red; }\n").expect("write css fixture");
    fs::write(site.join("present.png"), b"local image\n").expect("write image fixture");
    let mut server = LocalHttpServer::bind(site, temp_dir.path().join("server.log"));
    let url = format!("http://127.0.0.1:{}/", server.port());
    run_local_grab(&output, &url);

    let mirror = output.join("127.0.0.1");
    fs::remove_file(mirror.join("_grab/127.0.0.1/present.css")).expect("remove mirrored css");
    fs::remove_file(mirror.join("_grab/127.0.0.1/present.png")).expect("remove mirrored image");
    let mut command = Command::new(env!("CARGO_BIN_EXE_grab"));
    command.args([
        "verify",
        mirror.to_str().expect("mirror path is UTF-8"),
        "--page",
        "index.html",
    ]);
    let verification = output_with_timeout(
        &mut command,
        LOCAL_TEST_TIMEOUT,
        "focused grab verification",
    );
    assert!(
        !verification.status.success(),
        "verify accepted missing local resources\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&verification.stdout),
        String::from_utf8_lossy(&verification.stderr),
    );
    let stdout = String::from_utf8_lossy(&verification.stdout);
    assert!(stdout.contains("Verification: 1 checked, 0 passed, 1 failed"));
    assert!(stdout.contains("local resource"), "verify output: {stdout}");

    let state =
        Connection::open(mirror.join("_grab/state.db")).expect("open verification evidence state");
    let failures: i64 = state
        .query_row(
            "SELECT COUNT(*) FROM verification_pages
             WHERE failure_kind='local_resource'",
            [],
            |row| row.get(0),
        )
        .expect("count persisted local resource failures");
    assert_eq!(failures, 1);
    server.stop();
}

#[test]
#[ignore = "opt-in local Chromium integration test"]
fn chromium_local_rendered_html_excludes_javascript() {
    let temp_dir = TempDir::new();
    let site = temp_dir.path().join("site");
    let output = temp_dir.path().join("output");
    fs::create_dir(&site).expect("create local site directory");
    for (name, contents) in [
        (
            "dynamic.css",
            include_str!("fixtures/rendering/dynamic.css"),
        ),
        ("render.js", include_str!("fixtures/rendering/render.js")),
        ("lazy.svg", include_str!("fixtures/rendering/lazy.svg")),
    ] {
        fs::write(site.join(name), contents).expect("write rendering fixture file");
    }
    fs::write(
        site.join("index.html"),
        include_str!("fixtures/rendering/index.html"),
    )
    .expect("write rendering fixture page");
    let mut server = LocalHttpServer::bind(site.clone(), temp_dir.path().join("server.log"));
    let url = format!("http://127.0.0.1:{}/", server.port());
    run_local_grab(&output, &url);

    let mirror = output.join("127.0.0.1");
    let html = read_index(&mirror.join("index.html"));
    assert!(
        html.contains("Rendered by fixture JavaScript"),
        "rendered DOM content is missing from {}",
        mirror.join("index.html").display()
    );
    assert!(
        html.contains("animate-on-scroll is-visible"),
        "scroll reveal fixture was not finalized"
    );
    assert!(
        html.contains("offline finalization fixture"),
        "content without a reveal class was not preserved"
    );
    assert!(
        html.contains("data-grab-reveal-finalized"),
        "offline reveal policy did not mark content without a reveal class"
    );
    assert!(
        html.contains("custom element upgraded"),
        "custom element did not upgrade before capture"
    );
    assert!(
        html.contains("data-grab-shadow-root=\"closed\"") && html.contains("closed shadow content"),
        "closed shadow root was not serialized"
    );
    assert!(
        html.contains("lazy.svg") && mirror.join("_grab/127.0.0.1/lazy.svg").exists(),
        "lazy image was not discovered and persisted"
    );
    assert!(
        !html.contains("scale3d(") && !html.contains("data-grab-temporary"),
        "capture-only lazy-load geometry leaked into the saved HTML"
    );
    assert!(
        html.contains("dynamic.css"),
        "dynamically inserted stylesheet was not preserved"
    );
    assert!(
        html.contains("data-grab-static-carousel")
            && html.contains("selected carousel slide")
            && !html.contains("translate3d(-240px"),
        "Flickity-like carousel geometry was not normalized for offline capture"
    );
    assert!(
        html.contains("closed modal fixture") && html.contains("id=\"closed-modal\""),
        "closed modal state was not preserved in the offline copy"
    );
    assert!(
        !html.contains("render.js"),
        "captured HTML still references the JavaScript file"
    );
    assert!(
        !mirror_snapshot(&mirror)
            .iter()
            .any(|(path, _)| path.ends_with("render.js")),
        "JavaScript file was included in the mirror"
    );
    let screenshot = temp_dir.path().join("rendering-local.png");
    let screenshot_url = format!(
        "file://{}",
        mirror
            .join("index.html")
            .to_str()
            .expect("mirror screenshot path is UTF-8")
    );
    capture_chromium_screenshot(
        &screenshot_url,
        &screenshot,
        temp_dir.path().join("screenshot-profile"),
    );
    let (width, height) = png_dimensions(&screenshot);
    assert!(width > 0 && height > 0, "offline screenshot has no layout");

    let repeat_output = temp_dir.path().join("repeat-output");
    run_local_grab(&repeat_output, &url);
    let repeat_mirror = repeat_output.join("127.0.0.1");
    assert_eq!(
        read_index(&repeat_mirror.join("index.html")),
        html,
        "repeated capture changed the saved HTML"
    );
    assert_eq!(
        mirror_snapshot(&repeat_mirror),
        mirror_snapshot(&mirror),
        "repeated capture changed the mirror asset/layout files"
    );
    let repeat_screenshot = temp_dir.path().join("rendering-local-repeat.png");
    let repeat_screenshot_url = format!(
        "file://{}",
        repeat_mirror
            .join("index.html")
            .to_str()
            .expect("repeat mirror screenshot path is UTF-8")
    );
    capture_chromium_screenshot(
        &repeat_screenshot_url,
        &repeat_screenshot,
        temp_dir.path().join("screenshot-repeat-profile"),
    );
    assert_eq!(
        fs::read(&repeat_screenshot).expect("read repeat screenshot"),
        fs::read(&screenshot).expect("read first screenshot"),
        "repeated offline carousel screenshot changed"
    );
    let state =
        Connection::open(output.join("127.0.0.1/_grab/state.db")).expect("open readiness manifest");
    let (termination, readiness_json): (String, String) = state
        .query_row(
            "SELECT readiness_termination, readiness_json FROM capture_manifest WHERE kind='page' LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("read readiness manifest");
    assert!(
        termination == "stable" || termination == "deadline",
        "unexpected readiness termination: {termination}"
    );
    assert!(
        readiness_json.contains("hidden_content_samples")
            && readiness_json.contains("activity_deadline_ms")
            && readiness_json.contains("stable_frames")
            && readiness_json.contains("layout_shifts")
            && readiness_json.contains("hidden_content_bounds")
            && readiness_json.contains("cdp_active_requests")
            && readiness_json.contains("cdp_seen_requests")
            && readiness_json.contains("cdp_request_types"),
        "readiness diagnostics are incomplete: {readiness_json}"
    );
    assert!(
        readiness_json.contains("stylesheet_details"),
        "stylesheet diagnostics do not include per-sheet metadata"
    );
    let (attempt_outcome, policy_hash, stage_timings, fingerprint, browser_session_id):
        (String, String, String, String, Option<i64>) = state
        .query_row(
            "SELECT outcome,capture_policy_hash,stage_timings_json,fingerprint_json,browser_session_id
             FROM capture_attempts WHERE kind='page' ORDER BY id DESC LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
        )
        .expect("read page capture attempt");
    assert_eq!(attempt_outcome, "success");
    assert!(!policy_hash.is_empty(), "render policy hash is missing");
    assert!(stage_timings.contains("serialization"));
    assert!(fingerprint.contains("visible_text_sha256"));
    assert!(
        browser_session_id.is_some(),
        "browser generation was not recorded"
    );
    let successful_asset_attempts: i64 = state
        .query_row(
            "SELECT COUNT(*) FROM capture_attempts WHERE kind='asset' AND outcome='success'",
            [],
            |row| row.get(0),
        )
        .expect("count successful asset attempts");
    assert!(
        successful_asset_attempts >= 2,
        "asset capture paths were not retained as attempts"
    );
    let policy_dir = mirror.join("_grab/diagnostics/policy");
    let policy_report = fs::read_dir(&policy_dir)
        .expect("offline CSS policy report directory")
        .filter_map(Result::ok)
        .map(|entry| fs::read_to_string(entry.path()).expect("read policy report"))
        .next()
        .expect("offline CSS policy report");
    assert!(
        policy_report.contains("css_rules_changed") && policy_report.contains("sanitizer_changes"),
        "offline CSS policy report is incomplete: {policy_report}"
    );
    assert!(
        readiness_json.contains("lazy_strategies")
            && readiness_json.contains("network_completed_requests")
            && readiness_json.contains("network_failed_requests")
            && readiness_json.contains("network_redirects")
            && readiness_json.contains("target_count")
            && readiness_json.contains("detached_target_count")
            && readiness_json.contains("policy_changes")
            && readiness_json.contains("active_network")
            && readiness_json.contains("content_elements")
            && readiness_json.contains("visual_layout_stable"),
        "network and lazy-load lifecycle diagnostics are incomplete: {readiness_json}"
    );

    let links = (0..32)
        .map(|index| format!("<a href=\"/fixture-{index}.html\">fixture {index}</a>"))
        .collect::<String>();
    fs::write(
        site.join("index.html"),
        format!("{}{}", include_str!("fixtures/rendering/index.html"), links),
    )
    .expect("add linked pages to concurrent fixture");
    for index in 0..32 {
        fs::write(
            site.join(format!("fixture-{index}.html")),
            format!(
                "<!doctype html><title>fixture {index}</title><p>{}</p>",
                "deterministic concurrent readiness fixture ".repeat(24)
            ),
        )
        .expect("write concurrent rendering fixture page");
    }

    let mut expected_snapshot = None;
    let mut high_mirror = None;
    for browser_pages in [1usize, 2, 8, 32] {
        let output = temp_dir
            .path()
            .join(format!("concurrency-{browser_pages}-output"));
        let pages = browser_pages.to_string();
        run_local_grab_args_with_timeout(
            &output,
            &url,
            &[
                "--workers",
                &pages,
                "--asset-workers",
                &pages,
                "--browser-pages",
                &pages,
            ],
            CONCURRENCY_TEST_TIMEOUT,
        );
        let mirror = output.join("127.0.0.1");
        let snapshot = mirror_snapshot(&mirror);
        if let Some(expected) = &expected_snapshot {
            assert_eq!(
                snapshot, *expected,
                "concurrency {browser_pages} changed the mirror"
            );
        } else {
            expected_snapshot = Some(snapshot);
        }
        if browser_pages == 32 {
            high_mirror = Some(mirror);
        }
    }
    let high_mirror = high_mirror.expect("high-concurrency mirror");
    let high_html = read_index(&high_mirror.join("index.html"));
    assert!(
        high_html.contains("animate-on-scroll is-visible")
            && high_html.contains("custom element upgraded"),
        "high-concurrency capture did not preserve finalized DOM state"
    );
    assert_eq!(
        mirror_snapshot(&high_mirror)
            .iter()
            .filter(|(path, _)| path.ends_with("index.html"))
            .count(),
        33,
        "high-concurrency fixture did not capture every linked page"
    );

    server.stop();
}

#[test]
#[ignore = "opt-in local Chromium integration test"]
fn chromium_local_focused_reveal_contract() {
    let temp_dir = TempDir::new();
    run_focused_mirror_fixture(&temp_dir, "capture-reveal", |mirror, html| {
        assert!(html.contains("Rendered reveal content"));
        assert!(html.contains("Reveal content remains readable offline"));
        assert!(html.contains("id=\"closed-dialog\""));
        assert!(!html.contains("<script") && !html.contains("setTimeout"));
        assert!(!html.contains("open=\"\""));
        assert_eq!(html.matches("id=\"revealed\"").count(), 1);
        assert_eq!(html.matches("id=\"closed-dialog\"").count(), 1);
        assert!(mirror.join("index.html").metadata().unwrap().len() > 0);
    });
}

#[test]
#[ignore = "opt-in local Chromium integration test"]
fn chromium_local_focused_resource_contract() {
    let temp_dir = TempDir::new();
    run_focused_mirror_fixture(&temp_dir, "capture-resources", |mirror, html| {
        assert!(html.contains("value=\"initial\""));
        assert!(html.contains("captured notes"));
        assert!(html.contains("data-grab-shadow-root=\"closed\""));
        assert!(html.contains("closed component content"));
        assert!(
            html.contains("data:image/png;base64,") || html.contains("data:image/webp;base64,")
        );
        assert!(!html.contains("<script") && !html.contains("javascript:"));
        assert_eq!(html.matches("<form").count(), 1);
        assert_eq!(html.matches("<video").count(), 1);
        assert_eq!(html.matches("<picture").count(), 0);
        assert_eq!(html.matches("alt=\"picture asset\"").count(), 1);
        assert!(html.contains("large.svg"));
        assert_eq!(html.matches("<canvas").count(), 0);
        assert_eq!(html.matches("data-grab-canvas-rasterized=\"0\"").count(), 1);
        for asset in [
            "asset.svg",
            "lazy.svg",
            "poster.svg",
            "large.svg",
            "dynamic.css",
        ] {
            assert!(
                mirror.join("_grab/127.0.0.1").join(asset).exists(),
                "missing local asset {asset}"
            );
        }
        assert!(html.contains("base.css") && html.contains("dynamic.css"));
    });
}

#[test]
#[ignore = "opt-in local Chromium integration test"]
fn chromium_local_focused_geometry_contract() {
    let temp_dir = TempDir::new();
    run_focused_mirror_fixture(&temp_dir, "capture-geometry", |mirror, html| {
        assert!(html.contains("Selected slide"));
        assert!(html.contains("data-grab-static-carousel"));
        assert!(!html.contains("translate3d(-240px"));
        assert!(!html.contains("aria-hidden=\"true\""));
        assert!(mirror.join("index.html").metadata().unwrap().len() > 0);
    });
}

#[test]
#[ignore = "opt-in local Chromium integration test"]
fn chromium_local_focused_deadline_contract() {
    let temp_dir = TempDir::new();
    run_focused_mirror_fixture(&temp_dir, "capture-deadline", |mirror, html| {
        assert!(html.contains("Deadline capture"));
        assert!(html.contains("id=\"marker\""));
        assert!(!html.contains("<script") && !html.contains("setInterval"));
        assert!(mirror.join("index.html").exists());
    });
}

#[test]
#[ignore = "opt-in local Chromium integration test"]
fn chromium_local_focused_concurrency_contract() {
    let temp_dir = TempDir::new();
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/capture-concurrency");
    let mut server = LocalHttpServer::bind(
        fixture,
        temp_dir.path().join("capture-concurrency-server.log"),
    );
    let url = format!("http://127.0.0.1:{}/", server.port());
    let mut expected = None;
    for browser_pages in [1usize, 8] {
        let output = temp_dir
            .path()
            .join(format!("capture-concurrency-{browser_pages}"));
        let pages = browser_pages.to_string();
        run_local_grab_args_with_timeout(
            &output,
            &url,
            &[
                "--no-sitemap",
                "--workers",
                &pages,
                "--asset-workers",
                &pages,
                "--browser-pages",
                &pages,
            ],
            CONCURRENCY_TEST_TIMEOUT,
        );
        let mirror = output.join("127.0.0.1");
        let snapshot = mirror_snapshot(&mirror);
        if let Some(expected) = &expected {
            assert_eq!(
                snapshot, *expected,
                "concurrency {browser_pages} changed the mirror"
            );
        } else {
            expected = Some(snapshot);
        }
        for marker in ["alpha", "beta", "gamma"] {
            let page = read_index(&mirror.join(format!("{marker}.html/index.html")));
            assert_eq!(
                page.matches(&format!("data-marker=\"{marker}\"")).count(),
                1
            );
            assert!(!page.contains("<script"));
        }
        assert!(mirror.join("_grab/127.0.0.1/shared.css").exists());
    }
    server.stop();
}

fn run_focused_mirror_fixture<F>(temp_dir: &TempDir, name: &str, assert_mirror: F)
where
    F: FnOnce(&std::path::Path, &str),
{
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    let output = temp_dir.path().join(format!("output-{name}"));
    let mut server =
        LocalHttpServer::bind(fixture, temp_dir.path().join(format!("{name}-server.log")));
    let url = format!("http://127.0.0.1:{}/", server.port());
    let extra = if name == "capture-deadline" {
        ["--no-sitemap", "--settle", "0", "--render-timeout", "8"].as_slice()
    } else {
        ["--no-sitemap"].as_slice()
    };
    run_local_grab_args(&output, &url, extra);
    let mirror = output.join("127.0.0.1");
    let html = read_index(&mirror.join("index.html"));
    assert_mirror(&mirror, &html);

    if name == "capture-geometry" {
        let screenshot = temp_dir.path().join("capture-geometry.png");
        let repeat = temp_dir.path().join("capture-geometry-repeat.png");
        for (path, profile) in [
            (&screenshot, "capture-geometry-profile"),
            (&repeat, "capture-geometry-repeat-profile"),
        ] {
            let url = format!(
                "file://{}",
                mirror
                    .join("index.html")
                    .to_str()
                    .expect("focused mirror path is UTF-8")
            );
            capture_chromium_screenshot(&url, path, temp_dir.path().join(profile));
            let (width, height) = png_dimensions(path);
            assert_eq!(
                (width, height),
                (1280, 1000),
                "unexpected visual baseline size"
            );
        }
        assert_eq!(
            fs::read(&screenshot).expect("read geometry screenshot"),
            fs::read(&repeat).expect("read repeated geometry screenshot"),
            "repeated focused geometry capture changed the visual output"
        );
        let baseline = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/capture-geometry")
            .join(if cfg!(target_os = "linux") {
                "baseline-linux.png"
            } else {
                "baseline.png"
            });
        if std::env::var_os("GRAB_UPDATE_VISUAL_BASELINE").is_some() {
            fs::copy(&screenshot, &baseline).expect("write focused geometry baseline");
        }
        let expected = fs::read(&baseline).unwrap_or_else(|error| {
            panic!(
                "read {}: {error}; set GRAB_UPDATE_VISUAL_BASELINE=1 to regenerate it",
                baseline.display()
            )
        });
        assert!(
            fs::read(&screenshot).expect("read geometry screenshot") == expected,
            "focused geometry screenshot differs from the reviewed baseline"
        );
    }

    let state = Connection::open(mirror.join("_grab/state.db")).expect("open fixture manifest");
    let (termination, readiness, content_hash, link_set_hash): (String, String, String, String) =
        state
            .query_row(
                "SELECT readiness_termination, readiness_json, content_hash, link_set_hash
             FROM capture_manifest WHERE kind='page' LIMIT 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .expect("read fixture manifest");
    assert!(
        matches!(
            termination.as_str(),
            "stable"
                | "deadline"
                | "navigation_error"
                | "network"
                | "xhr"
                | "images"
                | "videos"
                | "fonts"
                | "custom_elements"
                | "animation_frames"
                | "dom_mutations"
        ),
        "unexpected readiness termination {termination:?} with diagnostics {readiness}"
    );
    if name == "capture-deadline" {
        assert_eq!(
            termination, "deadline",
            "deadline fixture diagnostics: {readiness}"
        );
        assert!(
            readiness.contains("\"pending_custom_elements\":1"),
            "deadline fixture did not report its custom element: {readiness}"
        );
    }
    assert!(
        !content_hash.is_empty(),
        "page content hash was not recorded"
    );
    assert!(
        !link_set_hash.is_empty(),
        "page link-set hash was not recorded"
    );
    for field in [
        "content_elements",
        "control_elements",
        "hidden_content",
        "policy_changes",
        "stable_frames",
        "visual_layout_stable",
    ] {
        assert!(
            readiness.contains(field),
            "readiness is missing {field}: {readiness}"
        );
    }
    server.stop();
}

#[test]
#[ignore = "opt-in local Chromium integration test"]
fn chromium_local_srcset_keeps_only_highest_resolution() {
    let temp_dir = TempDir::new();
    let site = temp_dir.path().join("site");
    let output = temp_dir.path().join("output");
    fs::create_dir(&site).expect("create local site directory");
    fs::write(
        site.join("index.html"),
        r#"<!doctype html>
<title>srcset fixture</title>
<img srcset="/small.png 320w, /large.png 1280w" alt="srcset fixture">
<p>This deterministic fixture is long enough for the browser capture threshold and exercises the highest-resolution srcset selection path.</p>
<p>0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789</p>
<p>The additional text keeps this synthetic page above the browser renderer's minimum accepted document size while leaving the srcset behavior easy to inspect. The fixture has no links or other crawl work, and the two image candidates are intentionally distinct so the mirror assertions identify exactly which resolution was retained.</p>
<p>0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789</p>
"#,
    )
    .expect("write srcset fixture page");
    fs::write(site.join("small.png"), b"small image").expect("write small image");
    fs::write(site.join("large.png"), b"large image").expect("write large image");

    let mut server = LocalHttpServer::bind(site, temp_dir.path().join("server.log"));
    let url = format!("http://127.0.0.1:{}/", server.port());
    run_local_grab(&output, &url);

    let mirror = output.join("127.0.0.1");
    let html = read_index(&mirror.join("index.html"));
    assert!(
        html.contains("large.png"),
        "largest srcset candidate is missing"
    );
    assert!(
        !html.contains("small.png"),
        "smaller srcset candidate was retained"
    );
    assert!(
        mirror.join("_grab/127.0.0.1/large.png").exists(),
        "largest srcset asset is missing from the mirror"
    );
    assert!(
        !mirror.join("_grab/127.0.0.1/small.png").exists(),
        "smaller srcset asset was downloaded"
    );

    server.stop();
}

#[test]
#[ignore = "requires Chromium"]
fn chromium_local_status_summarizes_recovery_across_crawls() {
    let temp_dir = TempDir::new();
    let output = temp_dir.path().join("output");
    let serve_second = Arc::new(AtomicBool::new(false));
    let serve_second_for_server = Arc::clone(&serve_second);
    let page = |title: &str, body: &str| {
        format!(
            "<!doctype html><title>{title}</title><main>{body}</main><p>{}</p>",
            "This deterministic integration fixture is deliberately verbose enough for the browser renderer while keeping the crawl topology to exactly two pages. ".repeat(8)
        )
    };
    let index = page("index", "<a href=\"/second.html\">second page</a>");
    let second = page("second", "second page recovered");
    let mut server = LocalHttpServer::bind_dynamic(move |_method, target| {
        let path = target.split('?').next().unwrap_or(target);
        if path == "/second.html" && !serve_second_for_server.load(Ordering::Relaxed) {
            return server::HttpResponse {
                status: "404 Not Found",
                content_type: "text/html; charset=utf-8",
                headers: &[],
                body: b"not found\n".to_vec(),
            };
        }
        let body = if path == "/second.html" {
            &second
        } else {
            &index
        };
        server::HttpResponse {
            status: "200 OK",
            content_type: "text/html; charset=utf-8",
            headers: &[],
            body: body.as_bytes().to_vec(),
        }
    });
    let url = format!("http://127.0.0.1:{}/", server.port());

    run_local_grab_args(&output, &url, &["--no-sitemap"]);
    let first_status = run_local_status(&output.join("127.0.0.1"));
    assert!(first_status.contains("Crawl runs: 1 completed, 0 active, 0 interrupted"));
    assert!(first_status.contains("Pages: 1 visited, 1 not_found"));
    assert!(first_status.contains(
        "Cumulative run work: 1 pages, 0 assets, 0 skipped, 1 page errors, 0 asset errors"
    ));
    assert!(!first_status.contains("Chromium "));
    assert!(output.join("127.0.0.1/index.html").exists());
    assert!(!output.join("127.0.0.1/second.html/index.html").exists());

    serve_second.store(true, Ordering::Relaxed);
    run_local_grab_args(&output, &url, &["--update", "--no-sitemap"]);
    let second_status = run_local_status(&output.join("127.0.0.1"));
    assert!(second_status.contains("Crawl runs: 2 completed, 0 active, 0 interrupted"));
    assert!(second_status.contains("Pages: 2 visited"));
    assert!(second_status.contains(
        "Cumulative run work: 3 pages, 0 assets, 0 skipped, 1 page errors, 0 asset errors"
    ));
    assert!(!second_status.contains("Chromium "));
    assert!(output.join("127.0.0.1/index.html").exists());
    assert!(output.join("127.0.0.1/second.html/index.html").exists());

    server.stop();
}

#[test]
#[ignore = "opt-in local Chromium integration test"]
fn chromium_local_resume_does_not_fetch_www_or_change_the_mirror() {
    let temp_dir = TempDir::new();
    let site = temp_dir.path().join("site");
    let output = temp_dir.path().join("output");
    let server_log = temp_dir.path().join("server.log");
    fs::create_dir(&site).expect("create local site directory");
    fs::write(
        site.join("index.html"),
        r#"<!doctype html>
<title>local grab test</title>
<a href="http://www.grab-test.localhost:PORT/www-page.html">www page</a>
<img src="/image.png">
<p>This page is deliberately longer than the browser render minimum so the integration test exercises the complete capture and resume path.</p>
<p>Local integration fixtures should be boring and deterministic. This extra text ensures Chromium returns enough rendered HTML for grab to accept the page, while the links and sitemap remain the only sources of crawl work. The second invocation must load its persisted state, recognize every page and asset as complete, and avoid touching the server again.</p>
<p>0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789</p>
"#,
    )
    .expect("write local index");
    fs::write(
        site.join("www-page.html"),
        "<!doctype html><title>www page</title><p>This is a deliberately verbose local fixture page. The browser capture threshold must accept it so the test can verify that the www URL is rewritten, fetched through the bare host, and persisted for the resume run.</p><p>0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789</p>",
    )
    .expect("write local www page");
    fs::write(site.join("image.png"), b"local image\n").expect("write local image");
    fs::write(
        site.join("robots.txt"),
        "User-agent: *\nSitemap: http://grab-test.localhost:PORT/sitemap.xml\n",
    )
    .expect("write local robots.txt");
    fs::write(
        site.join("sitemap.xml"),
        r#"<?xml version="1.0"?><urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9"><url><loc>http://www.grab-test.localhost:PORT/www-page.html</loc></url></urlset>"#,
    )
    .expect("write local sitemap");

    let mut server = LocalHttpServer::bind(site.clone(), server_log.clone());
    let port = server.port();
    replace_port(&site.join("index.html"), port);
    replace_port(&site.join("robots.txt"), port);
    replace_port(&site.join("sitemap.xml"), port);

    let url = format!("http://grab-test.localhost:{port}/");
    run_local_grab(&output, &url);
    let first_mirror = mirror_snapshot(&output);
    let first_log = fs::read(&server_log).expect("read first server log");

    assert!(!first_mirror.iter().any(|(path, _)| {
        path.split('/')
            .any(|part| part == "www.grab-test.localhost")
    }));
    assert!(
        first_log
            .windows(b"GET /www-page.html".len())
            .any(|window| window == b"GET /www-page.html")
    );
    let state_path = output.join("grab-test.localhost/_grab/state.db");
    let state = Connection::open(&state_path).expect("open crawl state");
    let page_rows = state
        .prepare("SELECT key,url FROM pages")
        .expect("prepare page identity query")
        .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))
        .expect("query page identities")
        .collect::<Result<Vec<_>, _>>()
        .expect("read page identities");
    assert!(!page_rows.is_empty(), "the crawl recorded no pages");
    assert!(
        page_rows.iter().all(|(key, url)| {
            !key.contains("www.grab-test.localhost") && !url.contains("www.grab-test.localhost")
        }),
        "a raw www URL was persisted as a page identity: {page_rows:?}"
    );
    let canonical_www = format!("http://grab-test.localhost:{port}/www-page.html");
    assert!(
        page_rows
            .iter()
            .any(|(key, url)| key == &canonical_www && url == &canonical_www),
        "the bare-host page row is missing: {page_rows:?}"
    );
    drop(state);

    // Reproduce the old sitemap boundary bug: before the fix, a raw www URL
    // could be persisted as an unseen page and then re-enqueued verbatim on
    // resume. The fixed resume path canonicalizes this row to the already
    // visited bare-host key, so it must not trigger another browser request.
    let db = Connection::open(&state_path).expect("open crawl state for regression setup");
    let raw_www = format!("http://www.grab-test.localhost:{port}/www-page.html");
    db.execute(
        "INSERT OR REPLACE INTO pages
         (key, url, status, depth, referer, discovery_source)
         VALUES (?1, ?2, 'seen', 1, '', 'sitemap-regression')",
        (&raw_www, &raw_www),
    )
    .expect("insert raw www resume row");
    drop(db);

    run_local_grab(&output, &url);
    let second_mirror = mirror_snapshot(&output);
    let second_log = fs::read(&server_log).expect("read second server log");

    assert_eq!(first_mirror, second_mirror, "resume changed the mirror");
    assert!(
        second_log.starts_with(&first_log),
        "the resume rewrote the recorded request history"
    );
    let appended = &second_log[first_log.len()..];
    assert!(
        !appended.is_empty(),
        "the resume sent no requests at all: first={} second={} connections={}",
        first_log.len(),
        second_log.len(),
        server.connection_count()
    );
    let non_discovery = appended
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty())
        .filter(|line| {
            let target = line
                .split(|byte| *byte == b' ')
                .nth(1)
                .unwrap_or(&[]);
            let path = target.split(|byte| *byte == b'?').next().unwrap_or(&[]);
            !(path == b"/robots.txt"
                || path
                    .windows(b"sitemap".len())
                    .any(|window| window == b"sitemap"))
        })
        .collect::<Vec<_>>();
    assert!(
        non_discovery.is_empty(),
        "resume re-fetched a page or an asset: {non_discovery:?}"
    );
    let count_page = |log: &[u8]| {
        log.windows(b"GET /www-page.html".len())
            .filter(|window| *window == b"GET /www-page.html")
            .count()
    };
    assert_eq!(
        count_page(&second_log),
        count_page(&first_log),
        "the raw www row was re-enqueued as a browser request"
    );

    server.stop();
}

/// The batch path must use one invocation and a caller-selected `GRAB_HOME`,
/// while retaining independent output/state surfaces for every virtual host.
#[test]
#[ignore = "requires Chromium"]
fn chromium_local_batch_crawls_four_mock_websites_under_grab_root() {
    let temp_dir = TempDir::new();
    let mut server = LocalHttpServer::bind_dynamic(|_method, target| server::HttpResponse {
        status: "200 OK",
        content_type: "text/html; charset=utf-8",
        headers: &[],
        body: format!(
            "<!doctype html><title>batch fixture</title><main data-request={target:?}>{}</main>",
            "four-site batch fixture ".repeat(40),
        )
        .into_bytes(),
    });
    let grab_home = temp_dir.path().join("custom-grab-root");
    let root = grab_home.join(".grab");
    let hosts = [
        "batch-a.localhost",
        "batch-b.localhost",
        "batch-c.localhost",
        "batch-d.localhost",
    ];
    for host in hosts {
        let sentinel = root.join(host).join("sentinel");
        fs::create_dir_all(sentinel.parent().expect("sentinel has parent"))
            .expect("create stale output");
        fs::write(sentinel, "stale output").expect("write stale sentinel");
    }
    let port = server.port();
    let mut args = vec![
        "--force".to_owned(),
        "--no-ublock".to_owned(),
        "--single".to_owned(),
        "--no-sitemap".to_owned(),
        "--http-only".to_owned(),
        "--workers".to_owned(),
        "2".to_owned(),
        "--asset-workers".to_owned(),
        "1".to_owned(),
        "--browser-pages".to_owned(),
        "2".to_owned(),
    ];
    args.extend(hosts.iter().map(|host| format!("http://{host}:{port}/")));
    let mut command = Command::new(env!("CARGO_BIN_EXE_grab"));
    command.env("GRAB_HOME", &grab_home).args(&args);
    let output = output_with_timeout(&mut command, LOCAL_TEST_TIMEOUT, "four-site grab batch");
    assert!(
        output.status.success(),
        "four-site batch failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    for host in hosts {
        let mirror = root.join(host);
        assert!(mirror.join("index.html").is_file(), "missing {host} output");
        assert!(
            mirror.join("_grab/state.db").is_file(),
            "missing {host} state"
        );
        assert!(
            mirror.join("_grab/grab.log").is_file(),
            "missing {host} log"
        );
        assert!(
            mirror.join("_grab/diagnostics/integrity.json").is_file(),
            "missing {host} integrity report"
        );
        assert!(
            !mirror.join("sentinel").exists(),
            "stale {host} output remains"
        );
        assert!(
            mirror.join("_grab/grab.log").metadata().unwrap().len() > 0,
            "empty {host} log"
        );
    }
    server.stop();
}

/// Structural proof that aggregate browser capacity is the sum of the two
/// per-site `-j2` limits, while neither site receives a third document tab or
/// churns CDP tab connections beyond the eight rendered documents.
#[test]
#[ignore = "requires local Chromium"]
fn chromium_multi_site_document_concurrency_is_per_site_and_aggregate() {
    let temp_dir = TempDir::new();
    let barrier = DocumentBarrier::new(4);
    let barrier_for_server = barrier.clone();
    let (mut server, observer) = LocalHttpServer::bind_observed(move |request: &HttpRequest| {
        let body = match request.path.as_str() {
            // Grab opens an origin one document at a time until two succeed.
            "/" => format!(
                "<!doctype html><title>{}</title><a href=/second>second</a><main>{}</main>",
                request.host,
                "concurrency fixture ".repeat(40),
            ),
            "/second" => format!(
                "<!doctype html><title>{}</title><a href=/child-one>one</a><a href=/child-two>two</a><main>{}</main>",
                request.host,
                "concurrency fixture ".repeat(40),
            ),
            "/child-one" | "/child-two" => {
                barrier_for_server.wait();
                format!(
                    "<!doctype html><title>child</title><main>{}</main>",
                    "slow child fixture ".repeat(40),
                )
            }
            _ => "<!doctype html><main>fixture</main>".to_string(),
        };
        HttpResponse {
            status: "200 OK",
            content_type: "text/html; charset=utf-8",
            headers: &[],
            body: body.into_bytes(),
        }
    });
    let root = temp_dir.path().join("custom-grab-root");
    let port = server.port();
    let sites = ["a.localhost", "b.localhost"];
    let mut child = Command::new(env!("CARGO_BIN_EXE_grab"))
        .args([
            "--no-ublock",
            "-j2",
            "--http-only",
            "--no-sitemap",
            "--out",
            root.to_str().expect("root path is UTF-8"),
            &format!("http://{}:{port}/", sites[0]),
            &format!("http://{}:{port}/", sites[1]),
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn multi-site grab");

    if !barrier.wait_until_arrived(Duration::from_secs(60)) {
        let snapshot = observer.snapshot();
        barrier.release();
        let _ = child.kill();
        let output = child.wait_with_output().expect("reap timed-out grab");
        panic!(
            "four child documents did not reach the barrier; requests: {:?}; stdout:\n{}\nstderr:\n{}",
            snapshot.requests,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
        );
    }
    let snapshot = observer.snapshot();
    assert!(snapshot.active_documents >= 4, "snapshot: {snapshot:?}");
    assert!(
        observer.wait_for_document_peak(4, Duration::from_secs(1)),
        "snapshot: {snapshot:?}"
    );
    assert!(snapshot.peak_documents >= 4, "snapshot: {snapshot:?}");
    for host in sites {
        let host_with_port = format!("{host}:{port}");
        let per_host = snapshot
            .by_host
            .get(&host_with_port)
            .expect("document requests recorded for fixture host");
        assert_eq!(per_host.peak_documents, 2, "snapshot: {snapshot:?}");
        assert!(per_host.active_documents <= 2, "snapshot: {snapshot:?}");
    }
    barrier.release();

    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().expect("poll multi-site grab") {
            break status;
        }
        if started.elapsed() >= LOCAL_TEST_TIMEOUT {
            let snapshot = observer.snapshot();
            let _ = child.kill();
            let output = child.wait_with_output().expect("reap timed-out grab");
            panic!(
                "multi-site grab did not finish; requests: {:?}; stdout:\n{}\nstderr:\n{}",
                snapshot.requests,
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr),
            );
        }
        thread::sleep(Duration::from_millis(50));
    };
    let output = child
        .wait_with_output()
        .expect("collect multi-site grab output");
    assert!(
        status.success(),
        "multi-site grab failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    for host in sites {
        let mirror = root.join(host);
        assert!(mirror.join("child-one/index.html").is_file());
        assert!(mirror.join("child-two/index.html").is_file());
        assert!(mirror.join("_grab/state.db").is_file());
        assert!(
            mirror.join("_grab/diagnostics/integrity.json").is_file(),
            "missing integrity report for {host}"
        );
        let log = fs::read_to_string(mirror.join("_grab/grab.log")).expect("read site log");
        assert!(
            log.contains(host),
            "site log did not retain site context: {log}"
        );
        assert!(stderr.contains(&format!("[{host}]")), "stderr: {stderr}");
        let chromium_log = fs::read_to_string(mirror.join("_grab/chromium.log"))
            .expect("read shared Chromium telemetry");
        let mut rows = chromium_log.lines();
        let header = rows.next().expect("Chromium telemetry header");
        assert_eq!(
            chromium_log
                .lines()
                .filter(|line| line.starts_with("timestamp_ms\t"))
                .count(),
            1,
        );
        let fields = header.split('\t').collect::<Vec<_>>();
        let targets = fields
            .iter()
            .position(|field| *field == "targets")
            .expect("target column");
        let tab_connections_created = fields
            .iter()
            .position(|field| *field == "cdp_tab_connections_created")
            .expect("CDP tab-connection column");
        let snapshots = rows
            .map(|line| line.split('\t').collect::<Vec<_>>())
            .inspect(|row| {
                assert_eq!(
                    row.len(),
                    fields.len(),
                    "telemetry row is structurally incomplete: {row:?}",
                );
            })
            .filter(|row| row[1] == "snapshot")
            .collect::<Vec<_>>();
        assert!(
            snapshots.iter().any(|row| {
                row[targets]
                    .parse::<usize>()
                    .is_ok_and(|value| value >= 4)
            }),
            "shared completion telemetry did not preserve four concurrent targets: {chromium_log}",
        );
        assert!(
            snapshots.iter().all(|row| {
                row[tab_connections_created]
                    .parse::<usize>()
                    .is_ok_and(|value| value <= 8)
            }),
            "eight rendered documents caused unbounded CDP tab churn: {chromium_log}",
        );
        assert_eq!(
            fs::read_to_string(mirror.join("_grab/chromium-telemetry.meta"))
                .expect("read telemetry metadata"),
            "mode=shared-process\n"
        );
    }
    server.stop();
}

#[test]
#[ignore = "requires local Chromium"]
fn chromium_fast_site_completion_does_not_stop_a_slow_site() {
    let temp_dir = TempDir::new();
    let slow_seed = DocumentBarrier::new(1);
    let slow_seed_for_server = slow_seed.clone();
    let (mut server, observer) = LocalHttpServer::bind_observed(move |request: &HttpRequest| {
        let body = if request.host.starts_with("slow.localhost") && request.path == "/" {
            slow_seed_for_server.wait();
            format!(
                "<!doctype html><a href=/after-slow>after</a><main>{}</main>",
                "slow seed fixture ".repeat(40)
            )
        } else if request.host.starts_with("slow.localhost") && request.path == "/after-slow" {
            format!(
                "<!doctype html><main>{}</main>",
                "slow child fixture ".repeat(40)
            )
        } else {
            format!("<!doctype html><main>{}</main>", "fast fixture ".repeat(40))
        };
        HttpResponse {
            status: "200 OK",
            content_type: "text/html; charset=utf-8",
            headers: &[],
            body: body.into_bytes(),
        }
    });
    let root = temp_dir.path().join("fast-slow-output");
    let port = server.port();
    let mut child = Command::new(env!("CARGO_BIN_EXE_grab"))
        .args([
            "--no-ublock",
            "-j1",
            "--http-only",
            "--no-sitemap",
            "--out",
            root.to_str().expect("root path is UTF-8"),
            &format!("http://fast.localhost:{port}/"),
            &format!("http://slow.localhost:{port}/"),
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn fast/slow crawl");
    if !slow_seed.wait_until_arrived(Duration::from_secs(60)) {
        let snapshot = observer.snapshot();
        slow_seed.release();
        let _ = child.kill();
        let output = child.wait_with_output().expect("reap fast/slow crawl");
        panic!(
            "slow seed never became active; requests: {:?}; stdout:\n{}\nstderr:\n{}",
            snapshot.requests,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
        );
    }
    let fast_root = root.join("fast.localhost");
    let started = Instant::now();
    loop {
        let snapshot = observer.snapshot();
        let fast_completed = fast_root.join("_grab/state.db").is_file()
            && fast_root.join("_grab/diagnostics/integrity.json").is_file();
        let slow_active = snapshot
            .by_host
            .get(&format!("slow.localhost:{port}"))
            .is_some_and(|host| host.active_documents > 0);
        if fast_completed && slow_active {
            assert!(child.try_wait().expect("poll fast/slow crawl").is_none());
            // Completion acknowledgements deactivate the fast site only after
            // its final telemetry sample is durable. Once that small handoff
            // settles, a later periodic sample while the slow site remains
            // blocked must not append to the completed site's file.
            thread::sleep(Duration::from_millis(500));
            let fast_telemetry = fast_root.join("_grab/chromium.log");
            let before = fs::read(&fast_telemetry).expect("fast final telemetry");
            thread::sleep(Duration::from_secs(6));
            assert!(child.try_wait().expect("poll slow crawl").is_none());
            assert!(
                observer
                    .snapshot()
                    .by_host
                    .get(&format!("slow.localhost:{port}"))
                    .is_some_and(|host| host.active_documents > 0),
                "slow site stopped before the telemetry interval elapsed",
            );
            assert_eq!(
                fs::read(&fast_telemetry).expect("fast telemetry after slow interval"),
                before,
                "completed fast site received a later shared-process telemetry row",
            );
            break;
        }
        if started.elapsed() >= LOCAL_TEST_TIMEOUT {
            slow_seed.release();
            let _ = child.kill();
            let output = child.wait_with_output().expect("reap fast/slow crawl");
            panic!(
                "fast site did not complete while slow site was active; requests: {:?}; stdout:\n{}\nstderr:\n{}",
                snapshot.requests,
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr),
            );
        }
        thread::sleep(Duration::from_millis(50));
    }
    slow_seed.release();
    let status = wait_for_child(&mut child, LOCAL_TEST_TIMEOUT, "fast/slow crawl");
    let output = child
        .wait_with_output()
        .expect("collect fast/slow crawl output");
    assert!(
        status.success(),
        "fast/slow crawl failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    assert!(root.join("slow.localhost/after-slow/index.html").is_file());
    server.stop();
}

/// A batch runtime budget is a cooperative, evidence-preserving stop: a site
/// that has already drained can finalize, while a slow peer retains resumable
/// scheduler state and never leaves open attempts or a fake completed run.
#[test]
#[ignore = "requires local Chromium"]
fn chromium_runtime_budget_stops_slow_site_without_unfinalizing_fast_peer() {
    let temp_dir = TempDir::new();
    let slow_response_blocked = Arc::new(AtomicBool::new(true));
    let slow_response_blocked_for_server = Arc::clone(&slow_response_blocked);
    let (mut server, _observer) = LocalHttpServer::bind_observed(move |request: &HttpRequest| {
        if request.host.starts_with("slow.localhost") && request.path == "/" {
            while slow_response_blocked_for_server.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(25));
            }
        }
        HttpResponse {
            status: "200 OK",
            content_type: "text/html; charset=utf-8",
            headers: &[],
            body: format!(
                "<!doctype html><main>{}</main>",
                "runtime budget fixture ".repeat(80)
            )
            .into_bytes(),
        }
    });
    let root = temp_dir.path().join("runtime-budget-output");
    let port = server.port();
    let mut command = Command::new(env!("CARGO_BIN_EXE_grab"));
    command.args([
        "--no-ublock",
        "-j1",
        "--http-only",
        "--no-sitemap",
        "--single",
        "--settle",
        "0",
        "--render-timeout",
        "30",
        "--max-runtime",
        "6",
        "--out",
        root.to_str().expect("root path is UTF-8"),
        &format!("http://fast.localhost:{port}/"),
        &format!("http://slow.localhost:{port}/"),
    ]);
    let output = output_with_timeout(&mut command, Duration::from_secs(16), "runtime-budget crawl");
    assert!(
        output.status.success(),
        "runtime-budget crawl failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );

    let fast = root.join("fast.localhost");
    let slow = root.join("slow.localhost");
    assert!(
        fast.join("_grab/diagnostics/integrity.json").is_file(),
        "naturally completed fast site was not finalized"
    );
    assert!(slow.join("_grab/state.db").is_file());
    assert!(
        !slow.join("_grab/diagnostics/integrity.json").exists(),
        "runtime-budget partial mirror must not be finalized"
    );

    let slow_state = Connection::open(slow.join("_grab/state.db")).expect("open slow state");
    let run: (String, String, Option<String>) = slow_state
        .query_row(
            "SELECT status,termination_reason,finished_at FROM crawl_runs ORDER BY id DESC LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .expect("read budgeted run");
    assert_eq!(run.0, "interrupted");
    assert_eq!(run.1, "runtime-budget");
    assert!(run.2.is_some());
    let unfinished_attempts: i64 = slow_state
        .query_row(
            "SELECT COUNT(*) FROM capture_attempts WHERE finished_at IS NULL",
            [],
            |row| row.get(0),
        )
        .expect("count open attempts");
    assert_eq!(unfinished_attempts, 0);
    let resumable_pages: i64 = slow_state
        .query_row("SELECT COUNT(*) FROM pages WHERE status='seen'", [], |row| row.get(0))
        .expect("count resumable pages");
    assert!(resumable_pages >= 1, "slow seed was not left resumable");
    assert!(slow.join("_grab/chromium.log").is_file());

    let status = run_local_status(&slow);
    assert!(status.contains("Bounded runs: 1 stopped by runtime budget"));

    // The next run must consume the persisted `seen` page and produce an
    // ordinary finalized mirror once the origin can serve it again.
    slow_response_blocked.store(false, Ordering::SeqCst);
    let mut resume = Command::new(env!("CARGO_BIN_EXE_grab"));
    resume.args([
        "--no-ublock",
        "-j1",
        "--http-only",
        "--no-sitemap",
        "--single",
        "--settle",
        "0",
        "--render-timeout",
        "30",
        "--out",
        root.to_str().expect("root path is UTF-8"),
        &format!("http://slow.localhost:{port}/"),
    ]);
    let resumed = output_with_timeout(&mut resume, Duration::from_secs(16), "resume budgeted slow crawl");
    assert!(
        resumed.status.success(),
        "resumed slow crawl failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&resumed.stdout),
        String::from_utf8_lossy(&resumed.stderr),
    );
    assert!(
        slow.join("_grab/diagnostics/integrity.json").is_file(),
        "resumed site did not finalize"
    );
    let resumed_state = Connection::open(slow.join("_grab/state.db")).expect("reopen resumed slow state");
    let resumed_run: (String, String, Option<String>) = resumed_state
        .query_row(
            "SELECT status,termination_reason,finished_at FROM crawl_runs ORDER BY id DESC LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .expect("read resumed run");
    assert_eq!(resumed_run.0, "completed");
    assert!(resumed_run.1.is_empty());
    assert!(resumed_run.2.is_some());
    server.stop();
}

/// A deadline must close a busy high-worker crawl without waiting for every
/// ordinary work claim to drain. This is the local counterpart to the paired
/// canary that left Shop's run active after the runtime budget fired.
#[test]
#[ignore = "requires local Chromium"]
fn chromium_runtime_budget_closes_busy_high_worker_crawl() {
    const PAGE_COUNT: usize = 48;
    const ASSETS_PER_PAGE: usize = 12;

    let temp_dir = TempDir::new();
    let (mut server, _observer) = LocalHttpServer::bind_observed(|request: &HttpRequest| {
        if request.path.starts_with("/asset-") {
            // Keep enough asset work in flight to make deadline shutdown
            // exercise queue cancellation rather than an already-drained run.
            thread::sleep(Duration::from_millis(75));
            return HttpResponse {
                status: "200 OK",
                content_type: "image/png",
                headers: &[],
                body: vec![0; 256],
            };
        }
        let links = if request.path == "/" {
            (0..PAGE_COUNT)
                .map(|page| format!("<a href=\"/page-{page}\">page {page}</a>"))
                .collect::<String>()
        } else {
            String::new()
        };
        let assets = (0..ASSETS_PER_PAGE)
            .map(|asset| format!("<img src=\"/asset-{}-{asset}.png\">", request.path))
            .collect::<String>();
        HttpResponse {
            status: "200 OK",
            content_type: "text/html; charset=utf-8",
            headers: &[],
            body: format!(
                "<!doctype html><main>{links}{assets}{}</main>",
                "busy deadline fixture ".repeat(80)
            )
            .into_bytes(),
        }
    });
    let root = temp_dir.path().join("busy-runtime-budget-output");
    let port = server.port();
    let mut command = Command::new(env!("CARGO_BIN_EXE_grab"));
    command.args([
        "--no-ublock",
        "-j16",
        "--asset-workers",
        "64",
        "--browser-pages",
        "16",
        "--http-only",
        "--no-sitemap",
        "--settle",
        "0",
        "--render-timeout",
        "20",
        "--max-runtime",
        "4",
        "--out",
        root.to_str().expect("root path is UTF-8"),
        &format!("http://127.0.0.1:{port}/"),
    ]);
    let output = output_with_timeout(
        &mut command,
        Duration::from_secs(16),
        "busy runtime-budget crawl",
    );
    assert!(
        output.status.success(),
        "busy runtime-budget crawl failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );

    let site = root.join("127.0.0.1");
    let state = Connection::open(site.join("_grab/state.db")).expect("open busy deadline state");
    let run: (String, String, Option<String>) = state
        .query_row(
            "SELECT status,termination_reason,finished_at FROM crawl_runs ORDER BY id DESC LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .expect("read busy deadline run");
    assert_eq!(run.0, "interrupted");
    assert_eq!(run.1, "runtime-budget");
    assert!(run.2.is_some());
    let open_attempts: i64 = state
        .query_row("SELECT COUNT(*) FROM capture_attempts WHERE finished_at IS NULL", [], |row| row.get(0))
        .expect("count busy deadline open attempts");
    assert_eq!(open_attempts, 0);
    assert!(
        !site.join("_grab/diagnostics/integrity.json").exists(),
        "budgeted busy mirror must not claim final integrity"
    );
    server.stop();
}

/// Ctrl-C must use the same evidence-preserving path as a runtime budget.
/// A process exit before that path runs leaves a false active crawl and open
/// capture attempts that no subsequent resume can audit correctly.
#[test]
#[ignore = "requires local Chromium and Unix SIGINT"]
fn chromium_ctrl_c_records_resumable_terminal_state() {
    let temp_dir = TempDir::new();
    let response_blocked = Arc::new(AtomicBool::new(true));
    let response_blocked_for_server = Arc::clone(&response_blocked);
    let (mut server, observer) = LocalHttpServer::bind_observed(move |request: &HttpRequest| {
        if request.path == "/" {
            while response_blocked_for_server.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(25));
            }
        }
        HttpResponse {
            status: "200 OK",
            content_type: "text/html; charset=utf-8",
            headers: &[],
            body: format!("<!doctype html><main>{}</main>", "signal fixture ".repeat(80))
                .into_bytes(),
        }
    });
    let root = temp_dir.path().join("ctrl-c-output");
    let port = server.port();
    let child = Command::new(env!("CARGO_BIN_EXE_grab"))
        .args([
            "--no-ublock",
            "--single",
            "--http-only",
            "--no-sitemap",
            "--settle",
            "0",
            "--render-timeout",
            "30",
            "--out",
            root.to_str().expect("root path is UTF-8"),
            &format!("http://interrupted.localhost:{port}/"),
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn Ctrl-C crawl");
    assert!(
        observer.wait_for_document_peak(1, Duration::from_secs(30)),
        "interrupted crawl never reached its blocked document"
    );
    let signal_status = Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status()
        .expect("send SIGINT to crawl");
    assert!(signal_status.success(), "SIGINT command failed: {signal_status}");
    let output = wait_for_output(child, Duration::from_secs(20), "Ctrl-C crawl");
    response_blocked.store(false, Ordering::SeqCst);
    assert_eq!(
        output.status.signal(),
        Some(2),
        "Ctrl-C crawl exited unexpectedly:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );

    let site = root.join("interrupted.localhost");
    assert!(site.join("_grab/state.db").is_file());
    assert!(
        !site.join("_grab/diagnostics/integrity.json").exists(),
        "interrupted mirror must not claim final integrity"
    );
    let state = Connection::open(site.join("_grab/state.db")).expect("open interrupted state");
    let run: (String, String, Option<String>) = state
        .query_row(
            "SELECT status,termination_reason,finished_at FROM crawl_runs ORDER BY id DESC LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .expect("read interrupted run");
    assert_eq!(run.0, "interrupted");
    assert_eq!(run.1, "interrupted");
    assert!(run.2.is_some());
    let open_attempts: i64 = state
        .query_row("SELECT COUNT(*) FROM capture_attempts WHERE finished_at IS NULL", [], |row| row.get(0))
        .expect("count open attempts");
    assert_eq!(open_attempts, 0);
    let status = run_local_status(&site);
    assert!(status.contains("Crawl runs: 0 completed, 0 active, 1 interrupted"));
    let log = fs::read_to_string(site.join("_grab/grab.log")).expect("read interrupted log");
    assert!(
        !log.contains("site browser circuit opened"),
        "deliberate Ctrl-C must not be recorded as a browser circuit failure: {log}"
    );
    server.stop();
}

/// Chromium runs in its own process group, so a signal that arrives before the
/// crawl starts reaches only grab, which must close the browser it launched.
#[test]
#[ignore = "requires local Chromium"]
fn chromium_ctrl_c_during_startup_closes_the_browser() {
    let temp_dir = TempDir::new();
    let mut child = Command::new(env!("CARGO_BIN_EXE_grab"))
        .env("HOME", temp_dir.path())
        .args([
            "--no-ublock",
            "--single",
            "--http-only",
            "--no-sitemap",
            "--out",
            temp_dir.path().join("out").to_str().expect("path is UTF-8"),
            "http://127.0.0.1:9/",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn crawl");
    let marker = temp_dir
        .path()
        .join(".cache/grab/profile-chromium/profile/browser-pid");
    let deadline = Instant::now() + Duration::from_secs(60);
    let browser_pid = loop {
        if let Ok(pid) = fs::read_to_string(&marker)
            && !pid.trim().is_empty()
        {
            break pid.trim().to_owned();
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            panic!("Chromium never started");
        }
        thread::sleep(Duration::from_millis(5));
    };
    let signal_status = Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status()
        .expect("send SIGINT");
    assert!(signal_status.success());
    let output = wait_for_output(child, Duration::from_secs(60), "interrupted startup");
    assert_eq!(
        output.status.signal(),
        Some(2),
        "stderr:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let alive = Command::new("kill")
        .args(["-0", &browser_pid])
        .stderr(Stdio::null())
        .status()
        .expect("probe browser");
    assert!(!alive.success(), "Chromium {browser_pid} outlived grab");
}

#[test]
#[ignore = "requires local Chromium"]
fn chromium_ctrl_c_during_verify_closes_the_browser() {
    let temp_dir = TempDir::new();
    let site = temp_dir.path().join("site");
    let output = temp_dir.path().join("output");
    let scratch = temp_dir.path().join("scratch");
    fs::create_dir(&site).expect("create site");
    fs::create_dir(&scratch).expect("create scratch");
    fs::write(
        site.join("index.html"),
        format!("<!doctype html><title>page</title><main>{}</main>", "fixture text ".repeat(40)),
    )
    .expect("write page");
    let mut server = LocalHttpServer::bind(site, temp_dir.path().join("server.log"));
    run_local_grab(&output, &format!("http://127.0.0.1:{}/", server.port()));
    server.stop();
    let mirror = output.join("127.0.0.1");

    let mut child = Command::new(env!("CARGO_BIN_EXE_grab"))
        .env("TMPDIR", &scratch)
        .arg("verify")
        .arg(&mirror)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn verify");
    let deadline = Instant::now() + Duration::from_secs(60);
    let browser_pid = loop {
        let started = fs::read_dir(&scratch)
            .expect("read scratch")
            .flatten()
            .find_map(|entry| fs::read_to_string(entry.path().join("profile/browser-pid")).ok())
            .filter(|pid| !pid.trim().is_empty());
        if let Some(pid) = started {
            break pid.trim().to_owned();
        }
        if Instant::now() >= deadline || child.try_wait().expect("poll verify").is_some() {
            let _ = child.kill();
            let output = child.wait_with_output().expect("collect verify");
            panic!(
                "Chromium never started\nstdout:\n{}\nstderr:\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
        }
        thread::sleep(Duration::from_millis(5));
    };
    let signalled = Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status()
        .expect("send SIGINT");
    assert!(signalled.success());
    let output = wait_for_output(child, Duration::from_secs(60), "interrupted verify");
    assert_eq!(
        output.status.signal(),
        Some(2),
        "stderr:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let alive = Command::new("kill")
        .args(["-0", &browser_pid])
        .stderr(Stdio::null())
        .status()
        .expect("probe browser");
    assert!(!alive.success(), "Chromium {browser_pid} outlived grab");
    assert_eq!(fs::read_dir(&scratch).expect("read scratch").count(), 0);
    let running: i64 = Connection::open(mirror.join("_grab/state.db"))
        .expect("open state")
        .query_row(
            "SELECT COUNT(*) FROM verification_runs WHERE status='running'",
            [],
            |row| row.get(0),
        )
        .expect("count running verifications");
    assert_eq!(running, 0);
}

/// A broken site's incomplete documents exercise the browser-infrastructure
/// recovery path without taking the healthy site down with the shared pool.
#[test]
#[ignore = "requires local Chromium"]
fn chromium_incomplete_document_isolated_by_site_circuit_breaker() {
    let temp_dir = TempDir::new();
    let (mut server, observer) = LocalHttpServer::bind_observed(|request: &HttpRequest| {
        let broken = request.host.starts_with("broken.localhost");
        HttpResponse {
            status: "200 OK",
            content_type: "text/html; charset=utf-8",
            headers: if broken {
                &[("X-Grab-Test-Close-After-Headers", "1")]
            } else {
                &[]
            },
            body: format!(
                "<!doctype html><main>{}</main>",
                "browser circuit fixture ".repeat(80)
            )
            .into_bytes(),
        }
    });
    let root = temp_dir.path().join("browser-circuit-output");
    let port = server.port();
    let mut command = Command::new(env!("CARGO_BIN_EXE_grab"));
    command.args([
        "--no-ublock",
        "-j1",
        "--http-only",
        "--no-sitemap",
        "--settle",
        "0",
        "--render-timeout",
        "20",
        "--max-runtime",
        "8",
        "--out",
        root.to_str().expect("root path is UTF-8"),
        &format!("http://healthy.localhost:{port}/"),
        &format!("http://broken.localhost:{port}/"),
    ]);
    let output = output_with_timeout(&mut command, Duration::from_secs(16), "browser circuit crawl");
    assert!(
        output.status.success(),
        "browser circuit crawl failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    let healthy = root.join("healthy.localhost");
    let broken = root.join("broken.localhost");
    assert!(
        healthy.join("_grab/diagnostics/integrity.json").is_file(),
        "healthy site did not finalize while broken peer recovered"
    );
    let observed = observer.snapshot();
    assert!(observed.peak_documents <= 2, "observer: {observed:?}");

    let state = Connection::open(broken.join("_grab/state.db")).expect("open broken state");
    let run: (String, String, Option<String>) = state
        .query_row(
            "SELECT status,termination_reason,finished_at FROM crawl_runs ORDER BY id DESC LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .expect("read broken run");
    assert_eq!(run.0, "interrupted");
    assert_eq!(run.1, "runtime-budget");
    assert!(run.2.is_some());
    let open_attempts: i64 = state
        .query_row("SELECT COUNT(*) FROM capture_attempts WHERE finished_at IS NULL", [], |row| row.get(0))
        .expect("count open attempts");
    assert_eq!(open_attempts, 0);
    let failure_kinds = state
        .prepare("SELECT failure_kind,COUNT(*) FROM capture_attempts GROUP BY failure_kind")
        .expect("prepare failure-kind evidence")
        .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)))
        .expect("query failure-kind evidence")
        .collect::<Result<Vec<_>, _>>()
        .expect("read failure-kind evidence");
    let log = fs::read_to_string(broken.join("_grab/grab.log")).expect("read broken log");
    assert!(
        log.contains("site browser circuit opened"),
        "fixture did not open the circuit; failure kinds: {failure_kinds:?}; log: {log}"
    );
    server.stop();
}

/// The local adversarial oracle for LONGCRAWL: one origin keeps delivering
/// ordinary documents while another returns explicit 429s with Retry-After.
/// The runtime budget is a safety bound; the fixture itself releases the
/// throttle only after healthy progress is durably observable.
#[test]
#[ignore = "requires local Chromium"]
fn chromium_adversarial_rate_limit_keeps_healthy_site_progressing() {
    let temp_dir = TempDir::new();
    // Keep the pathological origin throttled until the healthy origin has
    // persisted every page. This makes fair progress an observable invariant,
    // rather than inferring it from how quickly Retry-After happens to expire.
    let throttle_open = Arc::new(AtomicBool::new(true));
    let throttle_observed = Arc::new(AtomicBool::new(false));
    let throttle_open_for_server = Arc::clone(&throttle_open);
    let throttle_observed_for_server = Arc::clone(&throttle_observed);
    let (mut server, observer) = LocalHttpServer::bind_observed(move |request: &HttpRequest| {
        let is_pathological = request.host.starts_with("pathological.localhost");
        if is_pathological
            && request.path.starts_with("/throttled-")
            && throttle_open_for_server.load(Ordering::SeqCst)
        {
            throttle_observed_for_server.store(true, Ordering::SeqCst);
            return HttpResponse {
                status: "429 Too Many Requests",
                content_type: "text/html; charset=utf-8",
                headers: &[("Retry-After", "1")],
                body: b"Too many requests".to_vec(),
            };
        }
        let children = (0..2)
            .map(|index| {
                if is_pathological {
                    format!("<a href=/throttled-{index}>throttled {index}</a>")
                } else {
                    format!("<a href=/healthy-{index}>healthy {index}</a>")
                }
            })
            .collect::<String>();
        HttpResponse {
            status: "200 OK",
            content_type: "text/html; charset=utf-8",
            headers: &[],
            body: format!(
                "<!doctype html><main>{children}{}</main>",
                "local adversarial fixture ".repeat(80)
            )
            .into_bytes(),
        }
    });
    let root = temp_dir.path().join("adversarial-rate-limit-output");
    let port = server.port();
    let mut command = Command::new(env!("CARGO_BIN_EXE_grab"));
    command.args([
        "--no-ublock",
        "-j2",
        "--http-only",
        "--no-sitemap",
        "--settle",
        "0",
        "--render-timeout",
        "20",
        "--max-runtime",
        "24",
        "--out",
        root.to_str().expect("root path is UTF-8"),
        &format!("http://healthy.localhost:{port}/"),
        &format!("http://pathological.localhost:{port}/"),
    ]);
    let healthy = root.join("healthy.localhost");
    let pathological = root.join("pathological.localhost");
    let healthy_pages = [
        healthy.join("index.html"),
        healthy.join("healthy-0/index.html"),
        healthy.join("healthy-1/index.html"),
    ];
    let child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn adversarial rate-limit crawl");
    let mut child = wait_for_paths_while_running(
        child,
        &healthy_pages,
        Duration::from_secs(18),
        "healthy origin pages while pathological origin remains rate-limited",
    );
    assert!(
        throttle_observed.load(Ordering::SeqCst),
        "fixture did not emit a 429 before healthy progress"
    );
    throttle_open.store(false, Ordering::SeqCst);
    let status = wait_for_child(
        &mut child,
        Duration::from_secs(16),
        "adversarial rate-limit crawl after throttle release",
    );
    let output = child
        .wait_with_output()
        .expect("collect adversarial rate-limit crawl");
    assert_eq!(status, output.status, "child status changed while collecting output");
    assert!(
        output.status.success(),
        "adversarial crawl failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );

    let healthy_pages: i64 = Connection::open(healthy.join("_grab/state.db"))
        .expect("open healthy state")
        .query_row("SELECT COUNT(*) FROM pages WHERE status='visited'", [], |row| row.get(0))
        .expect("count healthy pages");
    assert_eq!(healthy_pages, 3, "healthy site did not drain every page");
    let observed = observer.snapshot();
    assert!(observed.peak_documents <= 4, "observer: {observed:?}");
    for host in ["healthy.localhost", "pathological.localhost"] {
        let host = format!("{host}:{port}");
        assert!(
            observed
                .by_host
                .get(&host)
                .is_some_and(|snapshot| snapshot.peak_documents <= 2),
            "per-site browser concurrency exceeded: {observed:?}"
        );
    }
    let state = Connection::open(pathological.join("_grab/state.db")).expect("open pathological state");
    assert!(
        pathological.join("_grab/diagnostics/integrity.json").is_file(),
        "pathological site did not recover and finalize after throttle release"
    );
    let run: (String, String, Option<String>) = state
        .query_row(
            "SELECT status,termination_reason,finished_at FROM crawl_runs ORDER BY id DESC LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .expect("read pathological run");
    assert_eq!(run.0, "completed");
    assert!(run.1.is_empty());
    assert!(run.2.is_some());
    let open_attempts: i64 = state
        .query_row("SELECT COUNT(*) FROM capture_attempts WHERE finished_at IS NULL", [], |row| row.get(0))
        .expect("count open attempts");
    assert_eq!(open_attempts, 0);
    server.stop();
}

/// The origin-window regression for LONGCRAWL. Only the cautious initial
/// window may reach the first 429; after Retry-After, exactly one recovery
/// probe may cross the window before normal additive recovery resumes.
#[test]
#[ignore = "requires local Chromium"]
fn chromium_rate_limit_recovery_serializes_post_window_probes() {
    const RECOVERY_PAGES: usize = 4;
    const INITIAL_ORIGIN_WINDOW: usize = 2;

    let temp_dir = TempDir::new();
    let initial_429_barrier = DocumentBarrier::new(INITIAL_ORIGIN_WINDOW);
    let initial_429_barrier_for_server = initial_429_barrier.clone();
    let initial_window = Arc::new(AtomicBool::new(true));
    let initial_window_for_server = Arc::clone(&initial_window);
    let recovery_active = Arc::new(AtomicUsize::new(0));
    let recovery_active_for_server = Arc::clone(&recovery_active);
    let recovery_peak = Arc::new(AtomicUsize::new(0));
    let recovery_peak_for_server = Arc::clone(&recovery_peak);
    let first_recovery = Arc::new(AtomicBool::new(true));
    let first_recovery_for_server = Arc::clone(&first_recovery);
    let sitemap = Arc::new(std::sync::Mutex::new(String::new()));
    let sitemap_for_server = Arc::clone(&sitemap);
    let robots = Arc::new(std::sync::Mutex::new(String::new()));
    let robots_for_server = Arc::clone(&robots);
    let (mut server, _observer) = LocalHttpServer::bind_observed(move |request: &HttpRequest| {
        if request.path == "/robots.txt" {
            return HttpResponse {
                status: "200 OK",
                content_type: "text/plain; charset=utf-8",
                headers: &[],
                body: robots_for_server
                    .lock()
                    .expect("lock serialized rate-limit robots")
                    .as_bytes()
                    .to_vec(),
            };
        }
        if request.path == "/sitemap.xml" {
            return HttpResponse {
                status: "200 OK",
                content_type: "application/xml",
                headers: &[],
                body: sitemap_for_server
                    .lock()
                    .expect("lock serialized rate-limit sitemap")
                    .as_bytes()
                    .to_vec(),
            };
        }
        if request.path.starts_with("/throttled-") {
            if initial_window_for_server.load(Ordering::SeqCst) {
                // Only the initial origin window may observe the first 429
                // before any page is allowed to schedule recovery.
                initial_429_barrier_for_server.wait();
                initial_window_for_server.store(false, Ordering::SeqCst);
                return HttpResponse {
                    // Some production rate limiters (including the historical
                    // DigitalFire failure) return a tiny 200 error document.
                    // That is the classifier path grab itself must gate.
                    status: "200 OK",
                    content_type: "text/html; charset=utf-8",
                    headers: &[("Retry-After", "1")],
                    body: b"<!doctype html><title>Too many requests</title><main>Too many requests</main>"
                        .to_vec(),
                };
            }
            if first_recovery_for_server.swap(false, Ordering::SeqCst) {
                let active = recovery_active_for_server.fetch_add(1, Ordering::SeqCst) + 1;
                recovery_peak_for_server.fetch_max(active, Ordering::SeqCst);
                thread::sleep(Duration::from_millis(100));
                recovery_active_for_server.fetch_sub(1, Ordering::SeqCst);
            }
        }
        let body = if request.path == "/" {
            format!("<!doctype html><main>{}</main>", "probe fixture ".repeat(80))
        } else {
            format!("<!doctype html><main>{}</main>", "recovered probe ".repeat(80))
        };
        HttpResponse {
            status: "200 OK",
            content_type: "text/html; charset=utf-8",
            headers: &[],
            body: body.into_bytes(),
        }
    });
    let root = temp_dir.path().join("serialized-rate-limit-output");
    let port = server.port();
    *robots
        .lock()
        .expect("lock serialized rate-limit robots") =
        format!("User-agent: *\nSitemap: http://127.0.0.1:{port}/sitemap.xml\n");
    *sitemap
        .lock()
        .expect("lock serialized rate-limit sitemap") = format!(
        "<?xml version=\"1.0\"?><urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">{}</urlset>",
        (0..RECOVERY_PAGES)
            .map(|index| format!("<url><loc>http://127.0.0.1:{port}/throttled-{index}</loc></url>"))
            .collect::<String>()
    );
    let mut command = Command::new(env!("CARGO_BIN_EXE_grab"));
    command.args([
        "--no-ublock",
        "-j4",
        "--browser-pages",
        "4",
        "--http-only",
        "--settle",
        "0",
        "--render-timeout",
        "20",
        "--out",
        root.to_str().expect("root path is UTF-8"),
        &format!("http://127.0.0.1:{port}/"),
    ]);
    let child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn serialized rate-limit crawl");
    if !initial_429_barrier.wait_until_arrived(Duration::from_secs(30)) {
        initial_429_barrier.release();
        let output = wait_for_output(child, Duration::from_secs(20), "serialized rate-limit crawl");
        panic!(
            "the cautious initial origin window did not reach the barrier\\nstdout:\\n{}\\nstderr:\\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
        );
    }
    initial_429_barrier.release();
    let output = wait_for_output(child, Duration::from_secs(60), "serialized rate-limit crawl");
    assert!(
        output.status.success(),
        "serialized rate-limit crawl failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    let site = root.join("127.0.0.1");
    let state = Connection::open(site.join("_grab/state.db"))
        .expect("open serialized rate-limit state");
    let attempt_evidence = state
        .prepare(
            "SELECT outcome,COALESCE(failure_kind,''),COUNT(*) FROM capture_attempts GROUP BY outcome,failure_kind ORDER BY outcome,failure_kind",
        )
        .expect("prepare serialized rate-limit evidence")
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })
        .expect("query serialized rate-limit evidence")
        .collect::<Result<Vec<_>, _>>()
        .expect("read serialized rate-limit evidence");
    assert_eq!(
        recovery_peak.load(Ordering::SeqCst),
        1,
        "backoff expiry allowed concurrent first recovery probes; attempts: {attempt_evidence:?}\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    let visited: i64 = state
        .query_row("SELECT COUNT(*) FROM pages WHERE status='visited'", [], |row| row.get(0))
        .expect("count recovered pages");
    assert_eq!(visited, (RECOVERY_PAGES + 1) as i64);
    assert!(site.join("_grab/diagnostics/integrity.json").is_file());
    server.stop();
}

fn replace_port(path: &std::path::Path, port: u16) {
    let contents = fs::read_to_string(path).expect("read fixture");
    fs::write(path, contents.replace("PORT", &port.to_string())).expect("update fixture port");
}

fn run_local_grab(output: &std::path::Path, url: &str) {
    run_local_grab_args(output, url, &[]);
}

fn run_local_grab_args(output: &std::path::Path, url: &str, extra: &[&str]) {
    run_local_grab_args_with_timeout(output, url, extra, LOCAL_TEST_TIMEOUT);
}

fn run_local_grab_args_with_timeout(
    output: &std::path::Path,
    url: &str,
    extra: &[&str],
    timeout: Duration,
) {
    let mut args = vec![
        "--out",
        output.to_str().expect("output path is UTF-8"),
        "--workers",
        "1",
        "--asset-workers",
        "1",
        "--browser-pages",
        "1",
        "--http-only",
        "--robots",
    ];
    args.extend(extra);
    // Chromium is the render backend for an ordered seed list, not a
    // positional subcommand.
    args.push(url);
    let mut command = Command::new(env!("CARGO_BIN_EXE_grab"));
    command.arg("--no-ublock").args(args);
    let output = output_with_timeout(&mut command, timeout, "local grab");
    assert!(
        output.status.success(),
        "local grab failed with {}\nstdout:\n{}\nstderr:\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
}

/// Every Chromium subprocess is bounded and reaped by the test. On timeout,
/// preserve its captured output so a deadlock is actionable instead of hanging
/// the ignored test suite indefinitely.
fn output_with_timeout(command: &mut Command, timeout: Duration, description: &str) -> Output {
    let child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|error| panic!("spawn {description}: {error}"));
    wait_for_output(child, timeout, description)
}

fn wait_for_output(mut child: Child, timeout: Duration, description: &str) -> Output {
    let started = Instant::now();
    loop {
        if child
            .try_wait()
            .unwrap_or_else(|error| panic!("poll {description}: {error}"))
            .is_some()
        {
            return child
                .wait_with_output()
                .unwrap_or_else(|error| panic!("collect {description}: {error}"));
        }
        if started.elapsed() >= timeout {
            let _ = child.kill();
            let output = child
                .wait_with_output()
                .unwrap_or_else(|error| panic!("reap timed-out {description}: {error}"));
            panic!(
                "{description} exceeded {timeout:?}\nstdout:\n{}\nstderr:\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr),
            );
        }
        thread::sleep(Duration::from_millis(50));
    }
}

fn wait_for_child(
    child: &mut std::process::Child,
    timeout: Duration,
    description: &str,
) -> std::process::ExitStatus {
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait().expect("poll child process") {
            return status;
        }
        if started.elapsed() >= timeout {
            let _ = child.kill();
            let _ = child.wait();
            panic!("{description} exceeded {timeout:?}");
        }
        thread::sleep(Duration::from_millis(50));
    }
}

/// Wait for a fixture invariant without letting a failing assertion leak a
/// Chromium child. Captured child output turns a premature exit into evidence.
fn wait_for_paths_while_running(
    mut child: Child,
    paths: &[PathBuf],
    timeout: Duration,
    description: &str,
) -> Child {
    let started = Instant::now();
    loop {
        if paths.iter().all(|path| path.is_file()) {
            return child;
        }
        if child
            .try_wait()
            .unwrap_or_else(|error| panic!("poll {description}: {error}"))
            .is_some()
        {
            let output = child
                .wait_with_output()
                .unwrap_or_else(|error| panic!("collect {description}: {error}"));
            panic!(
                "{description} exited before every path was written\\nstdout:\\n{}\\nstderr:\\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr),
            );
        }
        if started.elapsed() >= timeout {
            let _ = child.kill();
            let output = child
                .wait_with_output()
                .unwrap_or_else(|error| panic!("reap timed-out {description}: {error}"));
            panic!(
                "{description} exceeded {timeout:?}\\nstdout:\\n{}\\nstderr:\\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr),
            );
        }
        thread::sleep(Duration::from_millis(50));
    }
}

fn run_local_status(root: &std::path::Path) -> String {
    let mut command = Command::new(env!("CARGO_BIN_EXE_grab"));
    command.args(["status", root.to_str().expect("root path is UTF-8")]);
    let output = output_with_timeout(&mut command, TEST_TIMEOUT, "grab status");
    assert!(output.status.success(), "grab status failed: {:?}", output);
    String::from_utf8(output.stdout).expect("status output is UTF-8")
}

fn mirror_snapshot(root: &std::path::Path) -> Vec<(String, Vec<u8>)> {
    let mut files = Vec::new();
    collect_mirror_files(root, root, &mut files);
    files.sort_by(|a, b| a.0.cmp(&b.0));
    files
}

fn collect_mirror_files(
    root: &std::path::Path,
    dir: &std::path::Path,
    out: &mut Vec<(String, Vec<u8>)>,
) {
    for entry in fs::read_dir(dir).expect("read mirror directory") {
        let path = entry.expect("read mirror entry").path();
        if path.file_name().is_some_and(|name| name == "_grab") {
            continue;
        }
        if path.is_dir() {
            collect_mirror_files(root, &path, out);
        } else {
            let relative = path
                .strip_prefix(root)
                .expect("mirror path is under root")
                .to_string_lossy()
                .into_owned();
            out.push((relative, fs::read(path).expect("read mirror file")));
        }
    }
}

fn run_grab(temp_dir: &TempDir, with_ublock: bool) {
    let mut args = vec![
        "--out",
        temp_dir.path().to_str().expect("temporary path is UTF-8"),
        "--force",
        "--single",
    ];
    if !with_ublock {
        args.push("--no-ublock");
    }
    args.push("adblock-tester.com");

    let mut command = Command::new(env!("CARGO_BIN_EXE_grab"));
    command.args(args);
    let output = output_with_timeout(&mut command, TEST_TIMEOUT, "adblock tester crawl");
    assert!(
        output.status.success(),
        "grab failed with {}\nstdout:\n{}\nstderr:\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
}

fn read_index(index: &std::path::Path) -> String {
    fs::read_to_string(index).unwrap_or_else(|error| {
        panic!("read {}: {error}", index.display());
    })
}

fn capture_chromium_screenshot(url: &str, output: &std::path::Path, profile: PathBuf) {
    let mut startup_options = shadowdriver::ChromiumStartupOptions::new(profile);
    startup_options.binary = std::env::var_os("SHADOWDRIVER_CHROMIUM_BINARY").map_or_else(
        || PathBuf::from(shadowdriver::DEFAULT_CHROMIUM_BINARY),
        PathBuf::from,
    );
    startup_options.headless = true;
    startup_options.ublock = false;
    let startup = async_io::block_on(shadowdriver::chromium_startup_environment(startup_options))
        .expect("resolve Chromium screenshot startup environment");
    assert!(
        startup.args.iter().any(|arg| arg == "--use-mock-keychain"),
        "Chromium screenshot launch must use shadowdriver's mock keychain flag"
    );
    let mut args = startup
        .args
        .into_iter()
        .filter(|arg| !arg.starts_with("--window-size=") && arg != "about:blank")
        .collect::<Vec<_>>();
    let screenshot_arg = format!("--screenshot={}", output.display());
    args.extend([
        "--hide-scrollbars".to_string(),
        "--run-all-compositor-stages-before-draw".to_string(),
        "--virtual-time-budget=1000".to_string(),
        "--window-size=1280,1000".to_string(),
        screenshot_arg,
        url.to_string(),
    ]);
    let mut child = Command::new(&startup.binary)
        .args(args)
        .spawn()
        .expect("run Chromium screenshot");
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(status) = child.try_wait().expect("poll Chromium screenshot") {
            assert!(status.success(), "Chromium screenshot exited with {status}");
            break;
        }
        // Some Chromium builds leave their headless browser process alive
        // after writing the requested screenshot. Once the PNG is complete,
        // terminate that helper rather than letting the fixture hang.
        if output.exists()
            && let Ok(bytes) = fs::read(output)
            && bytes.len() >= 24
            && bytes.starts_with(b"\x89PNG\r\n\x1a\n")
            && bytes.ends_with(b"IEND\xaeB`\x82")
        {
            child.kill().expect("stop Chromium screenshot helper");
            child.wait().expect("reap Chromium screenshot helper");
            break;
        }
        assert!(Instant::now() < deadline, "Chromium screenshot timed out");
        thread::sleep(Duration::from_millis(100));
    }
    assert!(
        output.exists(),
        "Chromium did not write {}",
        output.display()
    );
}

fn png_dimensions(path: &std::path::Path) -> (u32, u32) {
    let bytes = fs::read(path).expect("read screenshot");
    assert!(
        bytes.len() >= 24 && &bytes[..8] == b"\x89PNG\r\n\x1a\n",
        "invalid PNG screenshot"
    );
    (
        u32::from_be_bytes(bytes[16..20].try_into().expect("PNG width bytes")),
        u32::from_be_bytes(bytes[20..24].try_into().expect("PNG height bytes")),
    )
}
