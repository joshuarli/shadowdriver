//! Offline replay verification for an already captured mirror.
//!
//! The verifier never contacts the source site. It serves the mirror on a
//! loopback-only origin, asks Chromium to replay each saved page under a
//! generic egress guard, and compares compact fingerprints with the latest
//! successful source capture attempt.

use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OpenFlags};
use shadowdriver::{
    BrowserCommonOptions, BrowserOptions, ChromiumBackendOptions, HookFailurePolicy, HookPhase,
    NetworkAccessPolicy, PageFingerprint, Pool, RenderRequest, ScriptHook, VisualStabilityMode,
};
use url::Url;

use crate::config::{DEFAULT_USER_AGENT, TAB_START_JITTER};
use crate::seen::{Seen, VerificationFailureKind, VerificationPageStatus};

pub(crate) const REPLAY_CHECKS: &str = "no external HTTP(S) request, no failed mirror-local stylesheet or image, no gross visible-text loss";
pub(crate) const REPLAY_NOT_CHECKED: &str = "fonts, scripts, media, layout, visual fidelity, text equality, required-resource completeness";
const MAX_ISSUE_SAMPLES: usize = 20;
const VERIFIER_VERSION: &str = concat!(env!("CARGO_PKG_NAME"), "/", env!("CARGO_PKG_VERSION"));

#[derive(Debug)]
pub(crate) struct VerificationReport {
    pub pages_checked: usize,
    pub pages_passed: usize,
    pub pages_failed: usize,
    pages: Vec<PageVerification>,
}

#[derive(Debug)]
struct PageVerification {
    key: String,
    local_path: String,
    status: VerificationPageStatus,
    failure_kind: Option<VerificationFailureKind>,
    failure_reason: String,
    text_exact: Option<bool>,
    text_similarity: Option<f64>,
    source: Option<PageFingerprint>,
    replay: Option<PageFingerprint>,
    external_requests: Vec<String>,
    local_resource_failures: Vec<String>,
}

#[derive(Debug)]
struct SourcePage {
    key: String,
    url: String,
    local_path: String,
    fingerprint: Option<PageFingerprint>,
}

/// Replay all selected captured pages. The caller should turn a nonzero
/// `pages_failed` count into a nonzero process exit after printing the report.
pub(crate) async fn verify(
    root: &Path,
    target: Option<&str>,
) -> Result<VerificationReport, String> {
    let state_path = root.join("_grab").join("state.db");
    let pages = load_source_pages(&state_path, target)?;
    if pages.is_empty() {
        return Err(match target {
            Some(target) => format!("no captured page matches {target:?}"),
            None => "no captured pages available for verification".to_owned(),
        });
    }
    let source_missing = load_source_missing_assets(&state_path)?;

    let audit = Seen::new(0);
    audit.open_for_audit(&state_path)?;
    let verification_run_id = audit.begin_verification_run(VERIFIER_VERSION)?;

    let mut server = MirrorServer::start(root.to_path_buf())?;
    // Replay is an audit operation, not part of the mirror. Keep Chromium's
    // disposable profile outside the artifact so verification cannot leave
    // browser cache files under `_grab/`.
    let profile_dir = verification_profile_dir();
    let pool = match Pool::new(verification_browser_options(&profile_dir)).await {
        Ok(pool) => pool,
        Err(error) => {
            let _ = audit.finish_verification_run(verification_run_id, 0, 0, 1);
            server.stop();
            let _ = fs::remove_dir_all(&profile_dir);
            return Err(format!("start replay browser: {error}"));
        }
    };
    if let Ok(provenance) = pool.provenance().await
        && let Ok(session_id) =
            audit.record_verification_browser_session(verification_run_id, &provenance)
    {
        let _ = audit.set_verification_browser_session(verification_run_id, session_id);
    }

    let report = verify_pages(
        &pool,
        &server.origin,
        pages,
        verification_run_id,
        &audit,
        &source_missing,
    )
    .await;
    pool.terminate().await;
    let _ = fs::remove_dir_all(&profile_dir);
    server.stop();
    let report = report?;
    audit.finish_verification_run(
        verification_run_id,
        report.pages_checked,
        report.pages_passed,
        report.pages_failed,
    )?;
    Ok(report)
}

async fn verify_pages(
    pool: &Pool,
    origin: &str,
    pages: Vec<SourcePage>,
    verification_run_id: i64,
    audit: &Seen,
    source_missing: &rustc_hash::FxHashSet<String>,
) -> Result<VerificationReport, String> {
    let mut report = VerificationReport {
        pages_checked: 0,
        pages_passed: 0,
        pages_failed: 0,
        pages: Vec::with_capacity(pages.len()),
    };
    for page in pages {
        let verification = if let Some(source) = page.fingerprint.clone() {
            replay_page(pool, origin, &page, source, source_missing).await
        } else {
            PageVerification {
                key: page.key.clone(),
                local_path: page.local_path.clone(),
                status: VerificationPageStatus::Failed,
                failure_kind: Some(VerificationFailureKind::SourceFingerprintMissing),
                failure_reason: "no successful source fingerprint is available".to_owned(),
                text_exact: None,
                text_similarity: None,
                source: None,
                replay: None,
                external_requests: Vec::new(),
                local_resource_failures: Vec::new(),
            }
        };
        let diagnostics = verification_json(&verification);
        audit.record_verification_page(
            verification_run_id,
            &verification.key,
            &page.url,
            &verification.local_path,
            verification.status,
            verification.failure_kind,
            &verification.failure_reason,
            &diagnostics,
        )?;
        report.pages_checked += 1;
        match verification.status {
            VerificationPageStatus::Passed => report.pages_passed += 1,
            VerificationPageStatus::Failed | VerificationPageStatus::Skipped => {
                report.pages_failed += 1
            }
        }
        report.pages.push(verification);
    }
    Ok(report)
}

async fn replay_page(
    pool: &Pool,
    origin: &str,
    page: &SourcePage,
    source: PageFingerprint,
    source_missing: &rustc_hash::FxHashSet<String>,
) -> PageVerification {
    let replay_url = match replay_url(origin, &page.local_path) {
        Ok(url) => url,
        Err(error) => {
            return PageVerification {
                key: page.key.clone(),
                local_path: page.local_path.clone(),
                status: VerificationPageStatus::Failed,
                failure_kind: Some(VerificationFailureKind::OfflineLoad),
                failure_reason: error,
                text_exact: None,
                text_similarity: None,
                source: Some(source),
                replay: None,
                external_requests: Vec::new(),
                local_resource_failures: Vec::new(),
            };
        }
    };
    let mut policy = pool.default_render_policy();
    policy.collect_assets = false;
    // The normal capture preload script intentionally force-fetches every
    // anchor to surface image lightboxes and lazy content. During replay that
    // would turn an ordinary outbound navigation into synthetic egress. Keep
    // the link element and visible fingerprint, but neutralize only remote
    // HTTP(S) anchor destinations before that preload phase. Real resource
    // dependencies and script-driven requests remain subject to the egress
    // guard below.
    policy.hooks.push(ScriptHook {
        id: "verification-neutralize-remote-navigation".to_string(),
        phase: HookPhase::AfterInitialSettle,
        source: r#"
            (() => {
                for (const anchor of document.querySelectorAll('a[href], area[href]')) {
                    try {
                        const target = new URL(anchor.getAttribute('href'), location.href);
                        if ((target.protocol === 'http:' || target.protocol === 'https:')
                            && target.origin !== location.origin) {
                            anchor.setAttribute('href', '#');
                        }
                    } catch (_) {}
                }
            })();
        "#
        .to_string(),
        failure_policy: HookFailurePolicy::Continue,
    });
    policy.network_access = NetworkAccessPolicy {
        block_unmatched_http: true,
        allowed_http_origins: vec![origin.to_owned()],
        blocked_http_url_prefixes: Vec::new(),
    };
    let result = pool
        .render_with(RenderRequest::new(replay_url, policy))
        .await;
    let render = match result {
        Ok(render) => render,
        Err(failure) => {
            return PageVerification {
                key: page.key.clone(),
                local_path: page.local_path.clone(),
                status: VerificationPageStatus::Failed,
                failure_kind: Some(VerificationFailureKind::OfflineLoad),
                failure_reason: failure.error.to_string(),
                text_exact: None,
                text_similarity: None,
                source: Some(source),
                replay: failure.diagnostics.fingerprint,
                external_requests: blocked_external_requests(
                    &failure.diagnostics.network_observations,
                ),
                local_resource_failures: Vec::new(),
            };
        }
    };

    let external_requests = blocked_external_requests(&render.diagnostics.network_observations);
    let local_resource_failures = local_resource_failures(
        origin,
        &render.diagnostics.network_observations,
        source_missing,
    );
    let Some(replay) = render.diagnostics.fingerprint else {
        return PageVerification {
            key: page.key.clone(),
            local_path: page.local_path.clone(),
            status: VerificationPageStatus::Failed,
            failure_kind: Some(VerificationFailureKind::OfflineLoad),
            failure_reason: "offline render did not return a page fingerprint".to_owned(),
            text_exact: None,
            text_similarity: None,
            source: Some(source),
            replay: None,
            external_requests,
            local_resource_failures,
        };
    };

    let text_exact = source.visible_text_sha256 == replay.visible_text_sha256;
    let text_similarity =
        simhash_similarity(source.visible_text_simhash, replay.visible_text_simhash);
    let (failure_kind, failure_reason) = classify_replay(
        &source,
        &replay,
        &external_requests,
        &local_resource_failures,
    );
    PageVerification {
        key: page.key.clone(),
        local_path: page.local_path.clone(),
        status: if failure_kind.is_some() {
            VerificationPageStatus::Failed
        } else {
            VerificationPageStatus::Passed
        },
        failure_kind,
        failure_reason,
        text_exact: Some(text_exact),
        text_similarity: Some(text_similarity),
        source: Some(source),
        replay: Some(replay),
        external_requests,
        local_resource_failures,
    }
}

fn classify_replay(
    source: &PageFingerprint,
    replay: &PageFingerprint,
    external_requests: &[String],
    local_resource_failures: &[String],
) -> (Option<VerificationFailureKind>, String) {
    if !external_requests.is_empty() {
        return (
            Some(VerificationFailureKind::ExternalRequest),
            format!(
                "{} external HTTP(S) request{} blocked",
                external_requests.len(),
                plural(external_requests.len())
            ),
        );
    }
    if !local_resource_failures.is_empty() {
        return (
            Some(VerificationFailureKind::LocalResource),
            format!(
                "{} local stylesheet/image request{} failed",
                local_resource_failures.len(),
                plural(local_resource_failures.len())
            ),
        );
    }
    if gross_visible_content_loss(source, replay) {
        return (
            Some(VerificationFailureKind::VisibleContentLoss),
            format!(
                "visible text shrank from {} to {} bytes",
                source.visible_text_bytes, replay.visible_text_bytes
            ),
        );
    }
    (None, String::new())
}

fn gross_visible_content_loss(source: &PageFingerprint, replay: &PageFingerprint) -> bool {
    // Hash mismatches are informative but not a hard failure by themselves:
    // browser layout/whitespace details can change compact text metrics. A
    // forty-percent visible-text loss is intentionally conservative and is
    // paired with exact hashes/similarity in the persisted diagnostics.
    source.visible_text_bytes >= 200
        && replay.visible_text_bytes.saturating_mul(100)
            < source.visible_text_bytes.saturating_mul(60)
}

fn blocked_external_requests(observations: &[shadowdriver::NetworkObservation]) -> Vec<String> {
    unique_limited(
        observations
            .iter()
            .filter(|observation| {
                observation.failed
                    && observation.failure_reason == "blocked by render network policy"
            })
            .map(|observation| observation.url.clone()),
    )
}

fn local_resource_failures(
    origin: &str,
    observations: &[shadowdriver::NetworkObservation],
    source_missing: &rustc_hash::FxHashSet<String>,
) -> Vec<String> {
    unique_limited(observations.iter().filter_map(|observation| {
        let is_critical = matches!(observation.resource_type.as_str(), "Stylesheet" | "Image");
        let local = Url::parse(&observation.url)
            .ok()
            .is_some_and(|url| url.origin().ascii_serialization() == origin);
        let unsuccessful =
            observation.failed || observation.status.is_some_and(|status| status >= 400);
        if is_critical
            && local
            && unsuccessful
            && !source_missing.is_empty()
            && mirror_path(&observation.url, origin)
                .is_some_and(|path| source_missing.contains(&path))
        {
            return None;
        }
        (is_critical && local && unsuccessful).then(|| {
            let outcome = observation
                .status
                .map(|status| format!("HTTP {status}"))
                .unwrap_or_else(|| observation.failure_reason.clone());
            format!("{} ({outcome})", observation.url)
        })
    }))
}

fn mirror_path(url: &str, origin: &str) -> Option<String> {
    let target = url.strip_prefix(origin)?;
    let target = target.split('?').next().unwrap_or(target);
    let target = target.split('#').next().unwrap_or(target);
    safe_mirror_relative(target)
        .ok()
        .map(|path| path.to_string_lossy().into_owned())
}

fn load_source_missing_assets(state_path: &Path) -> Result<rustc_hash::FxHashSet<String>, String> {
    let connection = Connection::open_with_flags(state_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|error| format!("open {}: {error}", state_path.display()))?;
    let mut statement = connection
        .prepare(
            "SELECT url FROM capture_manifest
             WHERE kind='asset' AND status='failed' AND http_status BETWEEN 400 AND 499 AND url != ''",
        )
        .map_err(|error| format!("read failed assets: {error}"))?;
    let rows = statement
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(|error| format!("read failed assets: {error}"))?;
    let mut missing = rustc_hash::FxHashSet::default();
    for url in rows {
        let Ok(url) = url else {
            continue;
        };
        let Ok(parsed) = Url::parse(&url) else {
            continue;
        };
        missing.insert(crate::urlx::local_path(
            "",
            &parsed,
            crate::urlx::Kind::Asset,
            "",
        ));
    }
    Ok(missing)
}

fn unique_limited(values: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut values = values.into_iter().collect::<Vec<_>>();
    values.sort();
    values.dedup();
    values.truncate(MAX_ISSUE_SAMPLES);
    values
}

fn simhash_similarity(source: u64, replay: u64) -> f64 {
    1.0 - (source ^ replay).count_ones() as f64 / 64.0
}

fn plural(count: usize) -> &'static str {
    if count == 1 { "" } else { "s" }
}

fn replay_url(origin: &str, local_path: &str) -> Result<String, String> {
    let base = Url::parse(&format!("{origin}/"))
        .map_err(|error| format!("invalid replay origin: {error}"))?;
    let path = crate::urlx::rel("", if local_path.is_empty() { "index.html" } else { local_path });
    base.join(&path)
        .map(|url| url.into())
        .map_err(|error| format!("invalid mirror-local path {path:?}: {error}"))
}

fn verification_browser_options(profile_dir: &Path) -> BrowserOptions {
    let native = std::env::var_os("SHADOWDRIVER_CHROMIUM_BINARY")
        .is_some_and(|value| !value.is_empty());
    let binary = if native {
        shadowdriver::default_chromium_binary()
    } else {
        PathBuf::new()
    };
    BrowserOptions {
        common: BrowserCommonOptions {
            native_compatibility: shadowdriver::NativeCompatibilityMode::Disabled,
            instrumentation: shadowdriver::BrowserInstrumentation::InstrumentedCapture,
            identity_mode: shadowdriver::BrowserIdentityMode::Emulated,
            headless: true,
            workers: 1,
            settle: Duration::from_millis(1500),
            render_timeout: Duration::from_secs(120),
            scroll: true,
            locale: "en-US".to_owned(),
            timezone_id: "America/Los_Angeles".to_owned(),
            load_deferred_before_frames: true,
            document_start_hooks: Vec::new(),
            pre_capture_hooks: Vec::new(),
            http_only: native,
            collect_assets: false,
            body_concurrency_per_tab: 1,
            ignored_target_url_prefixes: Vec::new(),
            tab_jitter: TAB_START_JITTER,
            visual_stability: VisualStabilityMode::LayoutOnly,
            visual_stability_tolerance_bytes: 0,
        },
        backend: ChromiumBackendOptions {
            backend: Some(if native {
                shadowdriver::BrowserBackend::Native
            } else {
                shadowdriver::BrowserBackend::Bctl
            }),
            binary,
            profile_dir: if native {
                profile_dir.to_owned()
            } else {
                PathBuf::new()
            },
            control_url: None,
            fresh_browser: true,
            extensions: Vec::new(),
            stealth: true,
            debug_trace_dir: None,
            user_agent: DEFAULT_USER_AGENT.to_owned(),
            startup_environment: None,
        },
    }
}

fn verification_profile_dir() -> PathBuf {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    std::env::temp_dir().join(format!(
        "grab-verify-profile-{}-{unique}",
        std::process::id()
    ))
}

fn load_source_pages(state_path: &Path, target: Option<&str>) -> Result<Vec<SourcePage>, String> {
    if !state_path.is_file() {
        return Err(format!("no state.db found at '{}'", state_path.display()));
    }
    let connection = Connection::open_with_flags(state_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|error| format!("open {}: {error}", state_path.display()))?;
    let normalized_target = target.and_then(normalized_target_key);
    let mut statement = connection
        .prepare(
            "SELECT m.key,m.url,m.local_path,a.fingerprint_json
             FROM capture_manifest m
             LEFT JOIN capture_attempts a ON a.id=(
                 SELECT candidate.id FROM capture_attempts candidate
                 WHERE candidate.kind='page' AND candidate.key=m.key
                   AND candidate.outcome='success' AND candidate.fingerprint_json != 'null'
                 ORDER BY candidate.id DESC LIMIT 1
             )
             WHERE m.kind='page' AND m.status='visited'
               AND (?1 IS NULL OR m.key=?1 OR m.key=?2 OR m.local_path=?2 OR m.url=?2)
             ORDER BY m.key",
        )
        .map_err(|error| format!("prepare captured pages: {error}"))?;
    let exact_target = target.unwrap_or("");
    statement
        .query_map(rusqlite::params![normalized_target, exact_target], |row| {
            let fingerprint_json: Option<String> = row.get(3)?;
            Ok(SourcePage {
                key: row.get(0)?,
                url: row.get(1)?,
                local_path: row.get(2)?,
                fingerprint: fingerprint_json.and_then(|json| fingerprint_from_json(&json)),
            })
        })
        .map_err(|error| format!("query captured pages: {error}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("read captured pages: {error}"))
}

fn normalized_target_key(target: &str) -> Option<String> {
    crate::urlx::parse_seed(target, true, true, false)
        .ok()
        .map(|url| crate::urlx::key(&url))
}

fn fingerprint_from_json(value: &str) -> Option<PageFingerprint> {
    if value == "null" || value.is_empty() {
        return None;
    }
    Some(PageFingerprint {
        visible_text_sha256: json_string(value, "visible_text_sha256")?,
        visible_text_simhash: json_u64(value, "visible_text_simhash")?,
        visible_text_bytes: json_u64(value, "visible_text_bytes")?,
        visible_text_words: json_u64(value, "visible_text_words")?,
        element_count: json_u64(value, "element_count")?,
        link_count: json_u64(value, "link_count")?,
        image_count: json_u64(value, "image_count")?,
        loaded_image_count: json_u64(value, "loaded_image_count")?,
        stylesheet_count: json_u64(value, "stylesheet_count")?,
        control_count: json_u64(value, "control_count")?,
        document_width: json_u64(value, "document_width")?,
        document_height: json_u64(value, "document_height")?,
        viewport_width: json_u64(value, "viewport_width")?,
        viewport_height: json_u64(value, "viewport_height")?,
        text_truncated: json_bool(value, "text_truncated")?,
    })
}

fn json_string(value: &str, field: &str) -> Option<String> {
    let needle = format!("\"{field}\":\"");
    let rest = value.split_once(&needle)?.1;
    let mut escaped = false;
    let mut result = String::new();
    for character in rest.chars() {
        if escaped {
            result.push(character);
            escaped = false;
        } else if character == '\\' {
            escaped = true;
        } else if character == '"' {
            return Some(result);
        } else {
            result.push(character);
        }
    }
    None
}

fn json_u64(value: &str, field: &str) -> Option<u64> {
    let needle = format!("\"{field}\":");
    let digits = value
        .split_once(&needle)?
        .1
        .chars()
        .take_while(|character| character.is_ascii_digit())
        .collect::<String>();
    (!digits.is_empty()).then(|| digits.parse().ok()).flatten()
}

fn json_bool(value: &str, field: &str) -> Option<bool> {
    let needle = format!("\"{field}\":");
    match value.split_once(&needle)?.1 {
        rest if rest.starts_with("true") => Some(true),
        rest if rest.starts_with("false") => Some(false),
        _ => None,
    }
}

fn verification_json(verification: &PageVerification) -> String {
    let source = verification
        .source
        .as_ref()
        .map(fingerprint_summary)
        .unwrap_or_else(|| "null".to_owned());
    let replay = verification
        .replay
        .as_ref()
        .map(fingerprint_summary)
        .unwrap_or_else(|| "null".to_owned());
    format!(
        "{{\"text_exact\":{},\"text_similarity\":{},\"source\":{},\"replay\":{},\"external_requests\":{},\"local_resource_failures\":{}}}",
        verification
            .text_exact
            .map(|value| value.to_string())
            .unwrap_or_else(|| "null".to_owned()),
        verification
            .text_similarity
            .map(|value| format!("{value:.6}"))
            .unwrap_or_else(|| "null".to_owned()),
        source,
        replay,
        json_string_array(&verification.external_requests),
        json_string_array(&verification.local_resource_failures),
    )
}

fn fingerprint_summary(fingerprint: &PageFingerprint) -> String {
    format!(
        "{{\"visible_text_sha256\":\"{}\",\"visible_text_simhash\":{},\"visible_text_bytes\":{},\"element_count\":{},\"link_count\":{},\"image_count\":{},\"loaded_image_count\":{},\"stylesheet_count\":{},\"document_height\":{}}}",
        json_escape(&fingerprint.visible_text_sha256),
        fingerprint.visible_text_simhash,
        fingerprint.visible_text_bytes,
        fingerprint.element_count,
        fingerprint.link_count,
        fingerprint.image_count,
        fingerprint.loaded_image_count,
        fingerprint.stylesheet_count,
        fingerprint.document_height,
    )
}

fn json_string_array(values: &[String]) -> String {
    format!(
        "[{}]",
        values
            .iter()
            .map(|value| format!("\"{}\"", json_escape(value)))
            .collect::<Vec<_>>()
            .join(",")
    )
}

fn json_escape(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t")
}

pub(crate) fn print_verification(report: &VerificationReport) {
    for page in &report.pages {
        println!("{}", page.local_path);
        println!(
            "{}",
            match page.status {
                VerificationPageStatus::Passed => "PASS",
                VerificationPageStatus::Failed => "FAIL",
                VerificationPageStatus::Skipped => "SKIP",
            }
        );
        if let (Some(source), Some(replay)) = (&page.source, &page.replay) {
            let text = if page.text_exact == Some(true) {
                "exact"
            } else {
                "different"
            };
            println!("text                 {text}");
            if let Some(similarity) = page.text_similarity {
                println!("text similarity      {:.3}", similarity);
            }
            println!(
                "elements             {} -> {}",
                source.element_count, replay.element_count
            );
            println!(
                "images loaded        {} -> {}",
                source.loaded_image_count, replay.loaded_image_count
            );
            println!(
                "stylesheets          {} -> {}",
                source.stylesheet_count, replay.stylesheet_count
            );
            println!(
                "document height      {} -> {}",
                source.document_height, replay.document_height
            );
        }
        if let Some(kind) = page.failure_kind {
            println!(
                "failure              {}: {}",
                kind.as_str(),
                page.failure_reason
            );
        }
        for request in &page.external_requests {
            println!("external request     {request}");
        }
        for failure in &page.local_resource_failures {
            println!("local resource       {failure}");
        }
        println!();
    }
    println!(
        "Verification: {} checked, {} passed, {} failed",
        report.pages_checked, report.pages_passed, report.pages_failed
    );
}

/// Minimal loopback-only static server. It is intentionally private to
/// verification so the crawler does not gain a production serving surface.
struct MirrorServer {
    origin: String,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl MirrorServer {
    fn start(root: PathBuf) -> Result<Self, String> {
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .map_err(|error| format!("bind loopback replay server: {error}"))?;
        listener
            .set_nonblocking(true)
            .map_err(|error| format!("configure replay listener: {error}"))?;
        let port = listener
            .local_addr()
            .map_err(|error| format!("read replay listener address: {error}"))?
            .port();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_for_thread = Arc::clone(&stop);
        let thread = thread::spawn(move || {
            while !stop_for_thread.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let root = root.clone();
                        thread::spawn(move || serve_mirror_connection(stream, root));
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        });
        Ok(Self {
            origin: format!("http://127.0.0.1:{port}"),
            stop,
            thread: Some(thread),
        })
    }

    fn stop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for MirrorServer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn serve_mirror_connection(mut stream: TcpStream, root: PathBuf) {
    // Accepted sockets inherit the listener's non-blocking mode on macOS and BSD.
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let mut request = [0_u8; 16 * 1024];
    let read = match stream.read(&mut request) {
        Ok(read) => read,
        Err(_) => return,
    };
    let request = String::from_utf8_lossy(&request[..read]);
    let mut fields = request
        .lines()
        .next()
        .unwrap_or_default()
        .split_whitespace();
    let method = fields.next().unwrap_or("");
    let target = fields.next().unwrap_or("/");
    let (status, content_type, body) = match mirror_response(&root, method, target) {
        Ok((content_type, body)) => ("200 OK", content_type, body),
        Err(()) => (
            "404 Not Found",
            "text/plain; charset=utf-8",
            b"not found\n".to_vec(),
        ),
    };
    let headers = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nContent-Type: {content_type}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    if stream.write_all(headers.as_bytes()).is_ok() && method != "HEAD" {
        let _ = stream.write_all(&body);
    }
}

fn mirror_response(root: &Path, method: &str, target: &str) -> Result<(&'static str, Vec<u8>), ()> {
    if !matches!(method, "GET" | "HEAD") {
        return Err(());
    }
    let path = target.split('?').next().unwrap_or("/");
    let relative = safe_mirror_relative(path)?;
    let served_relative = if relative.as_os_str().is_empty() {
        PathBuf::from("index.html")
    } else {
        let path = root.join(&relative);
        if path.is_dir() {
            relative.join("index.html")
        } else {
            relative
        }
    };
    let body = fs::read(root.join(&served_relative)).map_err(|_| ())?;
    Ok((
        content_type_for(served_relative.to_string_lossy().as_ref()),
        body,
    ))
}

fn safe_mirror_relative(target: &str) -> Result<PathBuf, ()> {
    let decoded = percent_decode_once(target.trim_start_matches('/'))?;
    if decoded
        .split('/')
        .any(|part| matches!(part, "" | "." | ".."))
        && !decoded.is_empty()
    {
        return Err(());
    }
    let path = PathBuf::from(decoded);
    (!path.is_absolute()).then_some(path).ok_or(())
}

fn percent_decode_once(value: &str) -> Result<String, ()> {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            if index + 2 >= bytes.len() {
                return Err(());
            }
            let high = hex(bytes[index + 1]).ok_or(())?;
            let low = hex(bytes[index + 2]).ok_or(())?;
            decoded.push(high << 4 | low);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(decoded).map_err(|_| ())
}

fn hex(value: u8) -> Option<u8> {
    match value {
        b'0'..=b'9' => Some(value - b'0'),
        b'a'..=b'f' => Some(value - b'a' + 10),
        b'A'..=b'F' => Some(value - b'A' + 10),
        _ => None,
    }
}

fn content_type_for(path: &str) -> &'static str {
    match path
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "json" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "html" | "htm" | "" => "text/html; charset=utf-8",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seen::{
        CaptureAttemptFinish, CaptureAttemptKind, CaptureAttemptOutcome, CaptureAttemptStart,
        ResourceMeta,
    };

    fn fingerprint(text_bytes: u64) -> PageFingerprint {
        PageFingerprint {
            visible_text_sha256: "source".to_owned(),
            visible_text_simhash: 0,
            visible_text_bytes: text_bytes,
            visible_text_words: 10,
            element_count: 10,
            link_count: 1,
            image_count: 1,
            loaded_image_count: 1,
            stylesheet_count: 1,
            control_count: 0,
            document_width: 100,
            document_height: 100,
            viewport_width: 100,
            viewport_height: 100,
            text_truncated: false,
        }
    }

    fn fixture_root(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "grab-verify-{name}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
        ))
    }

    fn fingerprint_json(fingerprint: &PageFingerprint) -> String {
        format!(
            "{{\"visible_text_sha256\":\"{}\",\"visible_text_simhash\":{},\"visible_text_bytes\":{},\"visible_text_words\":{},\"element_count\":{},\"link_count\":{},\"image_count\":{},\"loaded_image_count\":{},\"stylesheet_count\":{},\"control_count\":{},\"document_width\":{},\"document_height\":{},\"viewport_width\":{},\"viewport_height\":{},\"text_truncated\":{}}}",
            fingerprint.visible_text_sha256,
            fingerprint.visible_text_simhash,
            fingerprint.visible_text_bytes,
            fingerprint.visible_text_words,
            fingerprint.element_count,
            fingerprint.link_count,
            fingerprint.image_count,
            fingerprint.loaded_image_count,
            fingerprint.stylesheet_count,
            fingerprint.control_count,
            fingerprint.document_width,
            fingerprint.document_height,
            fingerprint.viewport_width,
            fingerprint.viewport_height,
            fingerprint.text_truncated,
        )
    }

    fn seed_replay_fixture(root: &Path, html: &str, source: &PageFingerprint) {
        fs::create_dir_all(root.join("_grab")).unwrap();
        fs::write(root.join("index.html"), html).unwrap();
        let state_path = root.join("_grab/state.db");
        let seen = Seen::new(0);
        seen.open(&state_path).unwrap();
        seen.begin_run("crawl").unwrap();
        let key = "https://source.example.test/";
        assert!(seen.offer_page(key, key, 0, "", "seed"));
        seen.mark_visited_meta(
            key,
            key,
            ResourceMeta {
                local_path: "index.html",
                content_type: "text/html",
                content_length: Some(html.len() as u64),
                content_hash: "fixture",
                etag: None,
                last_modified: None,
            },
        );
        let attempt = seen
            .begin_capture_attempt(CaptureAttemptStart {
                kind: CaptureAttemptKind::Page,
                key,
                url: key,
                browser_session_id: None,
                capture_policy_hash: "fixture",
                site_policy_hash: "fixture",
                policy_contributors_json: "[]",
            })
            .unwrap();
        seen.finish_capture_attempt(
            attempt,
            CaptureAttemptFinish {
                outcome: CaptureAttemptOutcome::Success,
                final_url: key,
                http_status: Some(200),
                content_type: "text/html",
                content_length: Some(html.len() as u64),
                content_hash: "fixture",
                failure_kind: "",
                failure_reason: "",
                readiness_termination: "stable",
                readiness_json: "{}",
                stage_timings_json: "[]",
                hook_results_json: "[]",
                fingerprint_json: &fingerprint_json(source),
                network_observations_truncated: false,
                classifier_id: "fixture",
                classification_decision: "accept",
            },
        )
        .unwrap();
        seen.set_manifest_latest_attempt(CaptureAttemptKind::Page, key, attempt)
            .unwrap();
    }

    #[test]
    fn replay_comparison_keeps_minor_text_differences_diagnostic_only() {
        let source = fingerprint(1_000);
        let replay = fingerprint(800);
        assert_eq!(
            classify_replay(&source, &replay, &[], &[]),
            (None, String::new())
        );
        assert_eq!(
            classify_replay(&source, &fingerprint(500), &[], &[]).0,
            Some(VerificationFailureKind::VisibleContentLoss)
        );
    }

    #[test]
    fn replay_comparison_prioritizes_egress_and_local_resource_failures() {
        let source = fingerprint(1_000);
        let replay = fingerprint(1_000);
        assert_eq!(
            classify_replay(
                &source,
                &replay,
                &["https://example.test/a".to_owned()],
                &[]
            )
            .0,
            Some(VerificationFailureKind::ExternalRequest)
        );
        assert_eq!(
            classify_replay(&source, &replay, &[], &["/main.css (HTTP 404)".to_owned()]).0,
            Some(VerificationFailureKind::LocalResource)
        );
    }

    #[test]
    fn mirror_path_decodes_once_and_rejects_traversal() {
        assert_eq!(
            safe_mirror_relative("folder/a%20b.html").unwrap(),
            PathBuf::from("folder/a b.html")
        );
        assert_eq!(
            safe_mirror_relative("folder/a%252Fb.html").unwrap(),
            PathBuf::from("folder/a%2Fb.html")
        );
        assert!(safe_mirror_relative("../state.db").is_err());
        assert!(safe_mirror_relative("%2e%2e/state.db").is_err());
    }

    #[test]
    fn fingerprint_json_round_trip_reads_persisted_shape() {
        let encoded = "{\"visible_text_sha256\":\"hash\",\"visible_text_simhash\":1,\"visible_text_bytes\":2,\"visible_text_words\":3,\"element_count\":4,\"link_count\":5,\"image_count\":6,\"loaded_image_count\":7,\"stylesheet_count\":8,\"control_count\":9,\"document_width\":10,\"document_height\":11,\"viewport_width\":12,\"viewport_height\":13,\"text_truncated\":false}";
        let fingerprint = fingerprint_from_json(encoded).unwrap();
        assert_eq!(fingerprint.visible_text_sha256, "hash");
        assert_eq!(fingerprint.document_height, 11);
    }

    #[test]
    #[ignore = "requires local Chromium"]
    fn loopback_replay_persists_a_passing_verification_run() {
        let root =
            std::env::temp_dir().join(format!("grab-verify-loopback-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("_grab")).unwrap();
        fs::write(
            root.join("index.html"),
            "<!doctype html><html><head><title>Replay</title></head><body><main><h1>Offline replay fixture</h1><p>This page has enough stable local text for Chromium to serialize an offline replay without consulting any live origin.</p></main></body></html>",
        )
        .unwrap();
        let state_path = root.join("_grab/state.db");
        let seen = Seen::new(0);
        seen.open(&state_path).unwrap();
        seen.begin_run("crawl").unwrap();
        let key = "https://source.example.test/";
        assert!(seen.offer_page(key, key, 0, "", "seed"));
        seen.mark_visited_meta(
            key,
            key,
            ResourceMeta {
                local_path: "index.html",
                content_type: "text/html",
                content_length: Some(220),
                content_hash: "fixture",
                etag: None,
                last_modified: None,
            },
        );
        let attempt = seen
            .begin_capture_attempt(CaptureAttemptStart {
                kind: CaptureAttemptKind::Page,
                key,
                url: key,
                browser_session_id: None,
                capture_policy_hash: "fixture",
                site_policy_hash: "fixture",
                policy_contributors_json: "[]",
            })
            .unwrap();
        seen.finish_capture_attempt(
            attempt,
            CaptureAttemptFinish {
                outcome: CaptureAttemptOutcome::Success,
                final_url: key,
                http_status: Some(200),
                content_type: "text/html",
                content_length: Some(220),
                content_hash: "fixture",
                failure_kind: "",
                failure_reason: "",
                readiness_termination: "stable",
                readiness_json: "{}",
                stage_timings_json: "[]",
                hook_results_json: "[]",
                fingerprint_json: "{\"visible_text_sha256\":\"fixture\",\"visible_text_simhash\":0,\"visible_text_bytes\":0,\"visible_text_words\":0,\"element_count\":0,\"link_count\":0,\"image_count\":0,\"loaded_image_count\":0,\"stylesheet_count\":0,\"control_count\":0,\"document_width\":0,\"document_height\":0,\"viewport_width\":0,\"viewport_height\":0,\"text_truncated\":false}",
                network_observations_truncated: false,
                classifier_id: "fixture",
                classification_decision: "accept",
            },
        )
        .unwrap();
        seen.set_manifest_latest_attempt(CaptureAttemptKind::Page, key, attempt)
            .unwrap();

        let report = async_io::block_on(verify(&root, None)).unwrap();
        assert_eq!(report.pages_checked, 1);
        assert_eq!(report.pages_passed, 1);

        let connection = Connection::open(&state_path).unwrap();
        let rows: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM verification_pages WHERE status='passed'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(rows, 1);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    #[ignore = "requires local Chromium"]
    fn loopback_replay_reports_blocked_remote_image() {
        let root = fixture_root("external-image");
        let _ = fs::remove_dir_all(&root);
        seed_replay_fixture(
            &root,
            "<!doctype html><main>offline content<img src=\"https://outside.example.invalid/pixel.png\"></main>",
            &fingerprint(1_000),
        );

        let report = async_io::block_on(verify(&root, None)).unwrap();
        let page = &report.pages[0];
        assert_eq!(
            page.failure_kind,
            Some(VerificationFailureKind::ExternalRequest)
        );
        assert_eq!(
            page.external_requests,
            ["https://outside.example.invalid/pixel.png"]
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    #[ignore = "requires local Chromium"]
    fn loopback_replay_reports_missing_local_css_and_image() {
        let root = fixture_root("missing-resources");
        let _ = fs::remove_dir_all(&root);
        seed_replay_fixture(
            &root,
            "<!doctype html><link rel=\"stylesheet\" href=\"/missing.css\"><main>offline content<img src=\"/missing.png\"></main>",
            &fingerprint(1_000),
        );

        let report = async_io::block_on(verify(&root, None)).unwrap();
        let page = &report.pages[0];
        assert_eq!(
            page.failure_kind,
            Some(VerificationFailureKind::LocalResource)
        );
        assert!(
            page.local_resource_failures
                .iter()
                .any(|failure| failure.contains("missing.css"))
        );
        assert!(
            page.local_resource_failures
                .iter()
                .any(|failure| failure.contains("missing.png"))
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    #[ignore = "requires local Chromium"]
    fn loopback_replay_reports_gross_visible_content_loss() {
        let root = fixture_root("content-loss");
        let _ = fs::remove_dir_all(&root);
        seed_replay_fixture(
            &root,
            "<!doctype html><main>tiny</main>",
            &fingerprint(1_000),
        );

        let report = async_io::block_on(verify(&root, None)).unwrap();
        let page = &report.pages[0];
        assert_eq!(
            page.failure_kind,
            Some(VerificationFailureKind::VisibleContentLoss)
        );
        let _ = fs::remove_dir_all(&root);
    }

    fn observation(
        url: &str,
        resource_type: &str,
        status: Option<u16>,
        failed: bool,
        failure_reason: &str,
    ) -> shadowdriver::NetworkObservation {
        shadowdriver::NetworkObservation {
            url: url.to_owned(),
            resource_type: resource_type.to_owned(),
            status,
            failed,
            failure_reason: failure_reason.to_owned(),
            from_cache: false,
            body_collected: false,
        }
    }

    #[test]
    fn mirror_server_waits_for_a_request_sent_after_the_connection_opens() {
        let root = fixture_root("late-request");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("index.html"), "late").unwrap();
        let mut server = MirrorServer::start(root.clone()).unwrap();
        let mut stream = TcpStream::connect(server.origin.strip_prefix("http://").unwrap()).unwrap();
        thread::sleep(Duration::from_millis(200));
        stream.write_all(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        assert!(response.starts_with("HTTP/1.1 200 OK"), "{response}");
        assert!(response.ends_with("\r\n\r\nlate"), "{response}");
        server.stop();
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn replay_url_builds_loopback_targets() {
        assert_eq!(replay_url("http://127.0.0.1:9", "").unwrap(), "http://127.0.0.1:9/index.html");
        assert_eq!(
            replay_url("http://127.0.0.1:9", "index.html").unwrap(),
            "http://127.0.0.1:9/index.html"
        );
        assert_eq!(
            replay_url("http://127.0.0.1:9", "nested/page.html").unwrap(),
            "http://127.0.0.1:9/nested/page.html"
        );
        assert_eq!(
            replay_url("http://127.0.0.1:9", "a b.html").unwrap(),
            "http://127.0.0.1:9/a%20b.html"
        );
        assert!(
            replay_url("not a url", "index.html")
                .unwrap_err()
                .starts_with("invalid replay origin:")
        );
    }

    #[test]
    fn source_4xx_assets_do_not_fail_the_replay() {
        let root = fixture_root("source-missing");
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&root);
        seed_replay_fixture(&root, "<html>one</html>", &fingerprint(1_000));
        let state_path = root.join("_grab/state.db");
        let seen = Seen::new(0);
        seen.open(&state_path).unwrap();
        let key = "https://source.example.test/";
        let gone = "https://source.example.test/cdn/assets/vendor.css?v=2869";
        let flaky = "https://source.example.test/cdn/assets/flaky.png";
        for (url, status) in [(gone, 404u16), (flaky, 503u16)] {
            assert!(seen.offer_asset(url, key));
            seen.mark_asset_failed_reason(
                url,
                key,
                crate::errors::ErrorKind::AssetHttp,
                &format!("HTTP {status}"),
                Some(status),
            );
        }
        let missing = load_source_missing_assets(&state_path).unwrap();
        assert!(missing.contains("_grab/source.example.test/cdn/assets/vendor__q-15996b.css"));
        let origin = "http://127.0.0.1:9";
        let failures = local_resource_failures(
            origin,
            &[
                observation(
                    &format!("{origin}/_grab/source.example.test/cdn/assets/vendor__q-15996b.css"),
                    "Stylesheet",
                    Some(404),
                    false,
                    "",
                ),
                observation(
                    &format!("{origin}/_grab/source.example.test/cdn/assets/flaky.png"),
                    "Image",
                    Some(404),
                    false,
                    "",
                ),
            ],
            &missing,
        );
        assert_eq!(
            failures,
            [format!("{origin}/_grab/source.example.test/cdn/assets/flaky.png (HTTP 404)")]
        );
        let _ = fs::remove_dir_all(&root);
    }
}
