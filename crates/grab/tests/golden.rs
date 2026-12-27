#[path = "support/golden_server.rs"]
mod golden_server;
#[path = "support/golden_snapshot.rs"]
mod golden_snapshot;

use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use golden_server::GoldenSiteServer;
use golden_snapshot::{
    FinalizationExpectation, ManifestExpectation, assert_finalization, assert_fixture_egress,
    assert_manifest, assert_no_live_origin_references, compare_snapshots, normalize_grab_banner,
    snapshot_user_mirror, update_expected,
};
use rusqlite::{Connection, params};

const GOLDEN_USER_AGENT: &str = "grab-golden/1.0";

#[derive(Clone, Copy)]
struct GoldenConcurrency {
    page_workers: usize,
    asset_workers: usize,
    browser_pages: usize,
}

const SERIAL_GOLDEN: GoldenConcurrency = GoldenConcurrency {
    page_workers: 1,
    asset_workers: 1,
    browser_pages: 1,
};

const GOLDEN_COMMAND_TIMEOUT: Duration = Duration::from_secs(300);
const GOLDEN_STRESS_COMMAND_TIMEOUT: Duration = Duration::from_secs(20 * 60);

fn golden_concurrency() -> GoldenConcurrency {
    let Some(value) = std::env::var_os("GRAB_GOLDEN_JOBS") else {
        return SERIAL_GOLDEN;
    };
    let jobs = value
        .to_string_lossy()
        .parse::<usize>()
        .ok()
        .filter(|jobs| *jobs > 0)
        .expect("GRAB_GOLDEN_JOBS must be a positive integer");
    GoldenConcurrency {
        page_workers: jobs,
        asset_workers: jobs,
        browser_pages: jobs,
    }
}

/// Keep opt-in Chromium golden tests bounded. A timeout reaps the child and
/// includes its streams in the failure rather than leaving the suite blocked
/// behind a wedged browser process.
fn output_with_timeout(command: &mut Command, timeout: Duration, description: &str) -> Output {
    let child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|error| panic!("spawn {description}: {error}"));
    wait_for_output(child, timeout, description)
}

fn wait_for_output(mut child: Child, timeout: Duration, description: &str) -> Output {
    let started = std::time::Instant::now();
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
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn golden_server_keeps_h1_connections_and_honors_head() {
    let fixture = fixture_root("example");
    let server = GoldenSiteServer::start(fixture.join("origin")).expect("start golden server");
    let mut stream = TcpStream::connect(("::1", server.port())).expect("connect golden server");
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .expect("set server test read timeout");
    let host = "example.golden.localhost";
    write_request(&mut stream, "GET", "/", host, true);
    let get = read_response(&mut stream, true);
    write_request(&mut stream, "HEAD", "/", host, true);
    let head = read_response(&mut stream, false);

    assert!(get.starts_with("HTTP/1.1 200"), "GET response: {get:?}");
    assert!(head.starts_with("HTTP/1.1 200"), "HEAD response: {head:?}");
    assert_eq!(
        header(&get, "content-length"),
        header(&head, "content-length")
    );
    assert!(
        server
            .requests()
            .iter()
            .any(|request| request.method == "GET" && request.status == 200)
    );
    assert!(
        server
            .requests()
            .iter()
            .any(|request| request.method == "HEAD" && request.status == 200)
    );
}

#[test]
fn grab_diff_check_rejects_different_captures() {
    let root = GoldenOutputs::new("diff-check");
    let first = root.root.join("first");
    let second = root.root.join("second");
    create_diff_state(&first, "first-hash");
    create_diff_state(&second, "second-hash");
    let output = Command::new(env!("CARGO_BIN_EXE_grab"))
        .args([
            "diff",
            "--check",
            first.to_str().expect("first diff path is valid UTF-8"),
            second.to_str().expect("second diff path is valid UTF-8"),
        ])
        .output()
        .expect("run grab diff --check");
    assert!(
        !output.status.success(),
        "grab diff --check accepted different captures\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("Changed pages"),
        "grab diff --check did not print its normal diff output"
    );
    root.cleanup();
}

#[test]
#[ignore = "requires Chromium"]
fn golden_example() {
    let _ = run_golden(
        "example",
        "example.golden.localhost",
        &[],
        &["https://www.iana.org/domains/example"],
        ManifestExpectation {
            pages: 1,
            assets: 0,
            sitemap_pages: 0,
            link_only_pages: 0,
        },
        None,
    );
}

#[test]
#[ignore = "requires Chromium"]
fn golden_sitemap_small() {
    let snapshot = run_golden(
        "sitemap-small",
        "sitemap.golden.localhost",
        &[],
        &[],
        ManifestExpectation {
            pages: 4,
            assets: 6,
            sitemap_pages: 1,
            link_only_pages: 2,
        },
        None,
    );
    let index = snapshot
        .iter()
        .find(|(path, _)| path == "index.html")
        .and_then(|(_, bytes)| std::str::from_utf8(bytes).ok())
        .expect("sitemap golden index HTML");
    assert!(
        index.contains("Rendered by fixture JavaScript at 2026-01-01T00:00:00.000Z"),
        "browser-rendered fixture content is missing from saved output"
    );
    assert!(
        !index.contains("<script") && !index.contains("fixture.js"),
        "saved output retained the fixture script"
    );
}

#[test]
#[ignore = "requires Chromium"]
fn golden_semianalysis() {
    let snapshot = run_golden(
        "semianalysis",
        "semianalysis.golden.localhost",
        &[("CDN_ORIGIN", "cdn.semianalysis.golden.localhost")],
        &[],
        ManifestExpectation {
            pages: 8,
            assets: 8,
            sitemap_pages: 7,
            link_only_pages: 0,
        },
        None,
    );
    assert!(
        snapshot
            .iter()
            .any(|(path, _)| path == "archive/index.html"),
        "SemiAnalysis archive page was not saved"
    );
    assert!(
        snapshot
            .iter()
            .any(|(path, _)| path.starts_with("p/openai-jalapeno")),
        "SemiAnalysis article path was not saved"
    );
}

#[test]
#[ignore = "requires Chromium"]
fn golden_storied_objects() {
    let snapshot = run_golden(
        "storied-objects",
        "storied.golden.localhost",
        &[("CDN_ORIGIN", "cdn.storied.golden.localhost")],
        &[],
        ManifestExpectation {
            pages: 15,
            assets: 13,
            sitemap_pages: 14,
            link_only_pages: 0,
        },
        None,
    );
    assert!(
        snapshot
            .iter()
            .any(|(path, _)| path == "products/lilith-rockett-egg-tea-cup/index.html"),
        "Storied Objects product page was not saved"
    );
    assert!(
        snapshot
            .iter()
            .any(|(path, _)| path == "blogs/journal/index.html"),
        "Storied Objects journal index was not saved"
    );
}

#[test]
#[ignore = "requires Chromium"]
fn golden_finalization() {
    let snapshot = run_golden(
        "finalization",
        "finalization.golden.localhost",
        &[],
        &[],
        ManifestExpectation {
            pages: 2,
            assets: 5,
            sitemap_pages: 0,
            link_only_pages: 1,
        },
        Some(FinalizationExpectation {
            minimum_webp_assets: 2,
            retained_source: "_grab/finalization.golden.localhost/unconvertible.jpg",
        }),
    );
    let index = snapshot
        .iter()
        .find(|(path, _)| path == "index.html")
        .and_then(|(_, bytes)| std::str::from_utf8(bytes).ok())
        .expect("finalization golden index HTML");
    assert!(
        index.contains(".webp"),
        "finalization fixture retained image source URLs"
    );
    assert!(
        index.contains("unconvertible.jpg"),
        "unsafe image reference was rewritten"
    );
}

#[test]
#[ignore = "requires Chromium; 32-tab stress"]
fn golden_cdp_stress_32() {
    run_cdp_stress_golden(32);
}

#[test]
#[ignore = "requires Chromium; 64-tab stress"]
fn golden_cdp_stress_64() {
    run_cdp_stress_golden(64);
}

#[test]
#[ignore = "requires Chromium; 256-tab stress"]
fn golden_cdp_stress_256() {
    run_cdp_stress_golden(256);
}

fn run_cdp_stress_golden(tabs: usize) {
    let name = "cdp-stress";
    let fixture = fixture_root(name);
    let origin = fixture.join("origin");
    assert_fixture_egress(&origin, &[]).expect("stress fixture has no external egress");
    let mut server = GoldenSiteServer::start(&origin).expect("start CDP stress fixture server");
    let pages = tabs.max(128);
    server.set_cdp_stress_page_count(pages);
    server.set_cdp_stress_hold(Duration::from_secs(match tabs {
        0..=32 => 30,
        33..=64 => 60,
        _ => 240,
    }));
    let outputs = GoldenOutputs::new(name);
    let concurrency = GoldenConcurrency {
        page_workers: tabs,
        asset_workers: tabs,
        browser_pages: tabs,
    };
    let capture_a = run_capture(
        name,
        &outputs,
        "capture-a",
        &server.origin("cdp-stress.golden.localhost"),
        concurrency,
        Some(Duration::ZERO),
        Some(Duration::from_secs(480)),
    );
    let capture_b = run_capture(
        name,
        &outputs,
        "capture-b",
        &server.origin("cdp-stress.golden.localhost"),
        concurrency,
        Some(Duration::ZERO),
        Some(Duration::from_secs(480)),
    );
    let root_a = mirror_root(&capture_a, "cdp-stress.golden.localhost");
    let root_b = mirror_root(&capture_b, "cdp-stress.golden.localhost");
    require_diff_check(name, &root_a, &root_b);
    let mut snapshot_a = snapshot_user_mirror(&root_a).expect("snapshot stress capture A");
    let mut snapshot_b = snapshot_user_mirror(&root_b).expect("snapshot stress capture B");
    normalize_grab_banner(&mut snapshot_a);
    normalize_grab_banner(&mut snapshot_b);
    compare_snapshots(name, &snapshot_a, &snapshot_b).expect("stress captures are deterministic");
    assert_manifest(
        &root_a,
        ManifestExpectation {
            pages: pages + 1,
            assets: pages * 2,
            sitemap_pages: 0,
            link_only_pages: pages,
        },
    )
    .expect("stress capture manifest");
    assert_manifest(
        &root_b,
        ManifestExpectation {
            pages: pages + 1,
            assets: pages * 2,
            sitemap_pages: 0,
            link_only_pages: pages,
        },
    )
    .expect("stress capture B manifest");
    assert_no_live_origin_references(&snapshot_a, &server.origin("cdp-stress.golden.localhost"))
        .expect("stress mirror has no live-origin references");
    assert_no_live_origin_references(&snapshot_b, &server.origin("cdp-stress.golden.localhost"))
        .expect("stress capture B mirror has no live-origin references");
    let markers = snapshot_a
        .iter()
        .filter(|(_, bytes)| {
            std::str::from_utf8(bytes).is_ok_and(|html| html.contains("Rendered stress page "))
        })
        .count();
    assert_eq!(markers, pages, "every page marker must be browser-rendered");
    assert!(
        snapshot_a
            .iter()
            .filter_map(|(_, bytes)| std::str::from_utf8(bytes).ok())
            .all(|html| !html.contains("<script"))
    );
    assert!(
        snapshot_b
            .iter()
            .filter_map(|(_, bytes)| std::str::from_utf8(bytes).ok())
            .all(|html| !html.contains("<script"))
    );
    assert_integrity_clean(&root_a);
    assert_integrity_clean(&root_b);
    for root in [&root_a, &root_b] {
        let (peak, final_snapshot) = chromium_log_fields(root);
        assert_eq!(
            peak.get("active_tabs_high_water").copied(),
            Some(tabs as u64)
        );
        assert!(
            peak.get("cdp_tab_connections_created")
                .copied()
                .unwrap_or_default()
                >= tabs as u64
        );
        assert_eq!(final_snapshot.get("cdp_pending").copied(), Some(0));
        for field in [
            "cdp_command_timeouts",
            "cdp_dropped_responses",
            "cdp_dropped_events",
            "cdp_late_responses",
        ] {
            assert_eq!(peak.get(field).copied(), Some(0), "{field} was nonzero");
        }
    }
    server.stop();
    outputs.cleanup();
}

fn chromium_log_fields(
    capture: &Path,
) -> (
    std::collections::BTreeMap<String, u64>,
    std::collections::BTreeMap<String, u64>,
) {
    let text =
        fs::read_to_string(capture.join("_grab/chromium.log")).expect("read Chromium stress log");
    let mut lines = text.lines();
    let header = lines
        .next()
        .expect("Chromium log header")
        .split('\t')
        .collect::<Vec<_>>();
    let mut output = std::collections::BTreeMap::new();
    let mut final_snapshot = std::collections::BTreeMap::new();
    for row in lines.filter(|row| row.split('\t').nth(1) == Some("snapshot")) {
        for (name, value) in header.iter().zip(row.split('\t')) {
            if let Ok(value) = value.parse::<u64>() {
                let slot = output.entry((*name).to_owned()).or_insert(0);
                *slot = (*slot).max(value);
                final_snapshot.insert((*name).to_owned(), value);
            }
        }
    }
    (output, final_snapshot)
}

fn assert_integrity_clean(root: &Path) {
    let report = fs::read_to_string(root.join("_grab/diagnostics/integrity.json"))
        .expect("read integrity report");
    assert!(
        report.contains("\"integrity_clean\":true"),
        "integrity report: {report}"
    );
}

fn run_golden(
    name: &str,
    seed_host: &str,
    template_hosts: &[(&str, &str)],
    allowed_external_urls: &[&str],
    manifest: ManifestExpectation,
    finalization: Option<FinalizationExpectation<'_>>,
) -> golden_snapshot::Snapshot {
    let fixture = fixture_root(name);
    let origin = fixture.join("origin");
    assert_fixture_egress(&origin, allowed_external_urls)
        .unwrap_or_else(|error| panic!("{name} fixture egress validation failed: {error}"));
    let mut server = GoldenSiteServer::start_with_templates(&origin, template_hosts)
        .unwrap_or_else(|error| panic!("start {name} fixture server: {error}"));
    let outputs = GoldenOutputs::new(name);
    eprintln!(
        "golden fixture '{name}' actual captures: {}",
        outputs.root.display()
    );

    let concurrency = golden_concurrency();
    let capture_a = run_capture(
        name,
        &outputs,
        "capture-a",
        &server.origin(seed_host),
        concurrency,
        None,
        None,
    );
    let capture_b = run_capture(
        name,
        &outputs,
        "capture-b",
        &server.origin(seed_host),
        concurrency,
        None,
        None,
    );
    let actual_a = mirror_root(&capture_a, seed_host);
    let actual_b = mirror_root(&capture_b, seed_host);
    require_diff_check(name, &actual_a, &actual_b);

    let mut snapshot_a = snapshot_user_mirror(&actual_a)
        .unwrap_or_else(|error| panic!("snapshot {name} capture A: {error}"));
    let mut snapshot_b = snapshot_user_mirror(&actual_b)
        .unwrap_or_else(|error| panic!("snapshot {name} capture B: {error}"));
    normalize_grab_banner(&mut snapshot_a);
    normalize_grab_banner(&mut snapshot_b);
    compare_snapshots(name, &snapshot_a, &snapshot_b).unwrap_or_else(|error| {
        panic!(
            "{error}\nactual outputs: {}\nfixture requests: {:?}",
            outputs.root.display(),
            server.requests()
        )
    });

    let expected = fixture.join("expected");
    if std::env::var_os("GRAB_UPDATE_GOLDENS").is_some() {
        update_expected(&expected, &snapshot_a)
            .unwrap_or_else(|error| panic!("update {name} expected output: {error}"));
    } else {
        let expected_snapshot = snapshot_user_mirror(&expected)
            .unwrap_or_else(|error| panic!("snapshot {name} expected output: {error}"));
        compare_snapshots(name, &expected_snapshot, &snapshot_a).unwrap_or_else(|error| {
            panic!(
                "{error}\nactual outputs preserved at {}\nfixture requests: {:?}",
                outputs.root.display(),
                server.requests()
            )
        });
    }

    let live_origin = server.origin(seed_host);
    assert_no_live_origin_references(&snapshot_a, &live_origin)
        .unwrap_or_else(|error| panic!("{name}: {error}"));
    assert_no_live_origin_references(&snapshot_b, &live_origin)
        .unwrap_or_else(|error| panic!("{name}: {error}"));
    assert_manifest(&actual_a, manifest)
        .unwrap_or_else(|error| panic!("{name} capture A: {error}"));
    assert_manifest(&actual_b, manifest)
        .unwrap_or_else(|error| panic!("{name} capture B: {error}"));
    if let Some(finalization) = finalization {
        assert_finalization(&actual_a, finalization)
            .unwrap_or_else(|error| panic!("{name} capture A: {error}"));
        assert_finalization(&actual_b, finalization)
            .unwrap_or_else(|error| panic!("{name} capture B: {error}"));
    }
    assert_platform_policy_evidence(name, &actual_a);
    if matches!(
        name,
        "example" | "sitemap-small" | "semianalysis" | "storied-objects"
    ) {
        require_offline_verification(name, &actual_a, None);
    }
    if name == "sitemap-small" {
        require_offline_verification(name, &actual_a, Some("sitemap-only/index.html"));
    }
    assert!(
        server
            .requests()
            .iter()
            .all(|request| request.host.ends_with(".golden.localhost")),
        "{name}: fixture server received a request for a non-fixture host: {:?}",
        server.requests()
    );

    server.stop();
    outputs.cleanup();
    snapshot_a
}

fn run_capture(
    name: &str,
    outputs: &GoldenOutputs,
    label: &str,
    seed: &str,
    concurrency: GoldenConcurrency,
    settle: Option<Duration>,
    render_timeout: Option<Duration>,
) -> PathBuf {
    let out = outputs.root.join(label);
    fs::create_dir_all(&out).expect("create golden capture output parent");
    let home = outputs.root.join(format!("{label}-home"));
    fs::create_dir_all(&home).expect("create isolated golden browser home");
    let args = vec![
        "--out".to_owned(),
        out.to_str()
            .expect("golden output is valid UTF-8")
            .to_owned(),
        "--workers".to_owned(),
        concurrency.page_workers.to_string(),
        "--asset-workers".to_owned(),
        concurrency.asset_workers.to_string(),
        "--browser-pages".to_owned(),
        concurrency.browser_pages.to_string(),
        "--traversal".to_owned(),
        "bfs".to_owned(),
        "--http-only".to_owned(),
        "--no-ublock".to_owned(),
        "--user-agent".to_owned(),
        GOLDEN_USER_AGENT.to_owned(),
        "--locale".to_owned(),
        "en-US".to_owned(),
        "--timezone".to_owned(),
        "UTC".to_owned(),
        "--robots".to_owned(),
        seed.to_owned(),
    ];
    let mut args = args;
    if let Some(settle) = settle {
        args.push("--settle".to_owned());
        args.push(settle.as_millis().to_string());
    }
    if let Some(render_timeout) = render_timeout {
        args.push("--render-timeout".to_owned());
        args.push(render_timeout.as_secs().to_string());
    }
    let mut command = Command::new(env!("CARGO_BIN_EXE_grab"));
    command
        .args(args)
        .env("HOME", home)
        .env("TZ", "UTC")
        .env("LANG", "en_US.UTF-8");
    if name == "cdp-stress" {
        command.env("SHADOWDRIVER_RENDERER_PROCESS_LIMIT", "512");
    }
    let output = output_with_timeout(
        &mut command,
        if name == "cdp-stress" {
            GOLDEN_STRESS_COMMAND_TIMEOUT
        } else {
            GOLDEN_COMMAND_TIMEOUT
        },
        &format!("{name} {label}"),
    );
    assert!(
        output.status.success(),
        "{name} {label} failed with {}\nstdout:\n{}\nstderr:\n{}\noutputs preserved at {}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
        outputs.root.display(),
    );
    out
}

fn require_diff_check(name: &str, first: &Path, second: &Path) {
    let output = Command::new(env!("CARGO_BIN_EXE_grab"))
        .args([
            "diff",
            "--check",
            first.to_str().expect("first capture path is valid UTF-8"),
            second.to_str().expect("second capture path is valid UTF-8"),
        ])
        .output()
        .unwrap_or_else(|error| panic!("run {name} grab diff --check: {error}"));
    assert!(
        output.status.success(),
        "{name} capture A/B grab diff --check failed with {}\nstdout:\n{}\nstderr:\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
}

/// Frozen fixtures are the concrete platform-detection corpus.  Assert the
/// captured evidence instead of treating a unit test containing a hand-made
/// attribute as proof that the browser-to-policy handoff works.
fn assert_platform_policy_evidence(name: &str, root: &Path) {
    let connection = Connection::open(root.join("_grab/state.db"))
        .unwrap_or_else(|error| panic!("{name}: open capture evidence: {error}"));
    let expected = match name {
        "semianalysis" => Some(("substack", "platform.substack")),
        "storied-objects" => Some(("shopify", "platform.shopify")),
        _ => None,
    };
    if let Some((platform, contributor)) = expected {
        let detections: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM platform_detections WHERE platform=?1",
                [platform],
                |row| row.get(0),
            )
            .unwrap_or_else(|error| panic!("{name}: query platform detections: {error}"));
        assert!(
            detections > 0,
            "{name}: did not persist {platform} detection evidence"
        );
        let policy_attempts: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM capture_attempts
                 WHERE kind='page' AND policy_contributors_json LIKE '%' || ?1 || '%'",
                [contributor],
                |row| row.get(0),
            )
            .unwrap_or_else(|error| panic!("{name}: query platform policy attempts: {error}"));
        assert!(
            policy_attempts > 0,
            "{name}: no page attempt records the {contributor} policy contributor"
        );
    } else {
        let detections: i64 = connection
            .query_row("SELECT COUNT(*) FROM platform_detections", [], |row| {
                row.get(0)
            })
            .unwrap_or_else(|error| {
                panic!("{name}: query unexpected platform detections: {error}")
            });
        assert_eq!(detections, 0, "{name}: generic fixture matched a platform");
    }
}

/// Replay the same freshly captured mirror that was compared with the golden
/// tree.  The binary exit status is part of the contract: external egress,
/// local resource failures, and gross content loss must make verification
/// fail rather than merely print a warning.
fn require_offline_verification(name: &str, root: &Path, page: Option<&str>) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_grab"));
    command
        .arg("verify")
        .arg(root.to_str().expect("golden mirror path is valid UTF-8"));
    if let Some(page) = page {
        command.arg("--page").arg(page);
    }
    let output = output_with_timeout(
        &mut command,
        GOLDEN_COMMAND_TIMEOUT,
        &format!("{name}: offline verification"),
    );
    assert!(
        output.status.success(),
        "{name}: offline verification{} failed with {}\nstdout:\n{}\nstderr:\n{}",
        page.map(|page| format!(" for {page}")).unwrap_or_default(),
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("Verification:") && stdout.contains("0 failed"),
        "{name}: verification did not report a clean summary:\n{stdout}"
    );
    let connection = Connection::open(root.join("_grab/state.db"))
        .unwrap_or_else(|error| panic!("{name}: reopen verification evidence: {error}"));
    let (status, checked, passed, failed, browser_session_id): (
        String,
        i64,
        i64,
        i64,
        Option<i64>,
    ) = connection
        .query_row(
            "SELECT status,pages_checked,pages_passed,pages_failed,browser_session_id
             FROM verification_runs ORDER BY id DESC LIMIT 1",
            [],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            },
        )
        .unwrap_or_else(|error| panic!("{name}: query latest verification run: {error}"));
    assert_eq!(
        status, "completed",
        "{name}: verification run was not finalized"
    );
    assert_eq!(
        failed, 0,
        "{name}: persisted verification failures differ from CLI result"
    );
    assert_eq!(
        checked, passed,
        "{name}: persisted verification pass count is incomplete"
    );
    assert!(
        browser_session_id.is_some(),
        "{name}: verification did not retain browser provenance"
    );
    if page.is_some() {
        assert_eq!(
            checked, 1,
            "{name}: focused verification checked more than one page"
        );
    }
}

fn fixture_root(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/golden")
        .join(name)
}

fn mirror_root(capture: &Path, host: &str) -> PathBuf {
    capture.join(host)
}

fn write_request(stream: &mut TcpStream, method: &str, path: &str, host: &str, keep_alive: bool) {
    let connection = if keep_alive { "keep-alive" } else { "close" };
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: {connection}\r\n\r\n"
    )
    .expect("write request to golden server");
    stream.flush().expect("flush request to golden server");
}

fn read_response(stream: &mut TcpStream, expect_body: bool) -> String {
    let mut bytes = Vec::new();
    let mut buffer = [0; 1024];
    loop {
        let count = stream
            .read(&mut buffer)
            .expect("read golden server response");
        assert!(count > 0, "golden server closed the persistent connection");
        bytes.extend_from_slice(&buffer[..count]);
        let Some(headers_end) = bytes.windows(4).position(|window| window == b"\r\n\r\n") else {
            continue;
        };
        let header_text = String::from_utf8_lossy(&bytes[..headers_end + 4]);
        let content_length = header(&header_text, "content-length")
            .expect("response content length")
            .parse::<usize>()
            .expect("numeric response content length");
        if !expect_body || bytes.len() >= headers_end + 4 + content_length {
            return String::from_utf8(bytes).expect("UTF-8 example fixture response");
        }
    }
}

fn header(response: &str, name: &str) -> Option<String> {
    response.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        key.eq_ignore_ascii_case(name)
            .then(|| value.trim().to_string())
    })
}

fn create_diff_state(root: &Path, hash: &str) {
    let grab_dir = root.join("_grab");
    fs::create_dir_all(&grab_dir).expect("create diff state directory");
    let connection = Connection::open(grab_dir.join("state.db")).expect("open diff state database");
    connection
        .execute_batch(
            "CREATE TABLE capture_manifest (
                kind TEXT NOT NULL,
                key TEXT NOT NULL,
                status TEXT NOT NULL,
                content_hash TEXT NOT NULL
            );",
        )
        .expect("create diff capture manifest");
    connection
        .execute(
            "INSERT INTO capture_manifest(kind, key, status, content_hash) VALUES(?1, ?2, ?3, ?4)",
            params!["page", "http://example.golden.localhost/", "visited", hash],
        )
        .expect("insert diff manifest entry");
}

struct GoldenOutputs {
    root: PathBuf,
}

impl GoldenOutputs {
    fn new(name: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock before Unix epoch")
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "grab-golden-{name}-{}-{nonce}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).expect("create golden temporary root");
        Self { root }
    }

    fn cleanup(self) {
        fs::remove_dir_all(&self.root)
            .unwrap_or_else(|error| panic!("remove {}: {error}", self.root.display()));
    }
}
