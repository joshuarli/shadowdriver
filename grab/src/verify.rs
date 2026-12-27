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
    NetworkAccessPolicy, PageFingerprint, Pool, RenderPolicy, RenderRequest, ScriptHook,
    VisualStabilityMode,
};
use url::Url;

use crate::cloner::RuntimeBudget;
use crate::config::{DEFAULT_USER_AGENT, TAB_START_JITTER};
use crate::coordinator::{Interruption, RunError, install_shutdown};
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
) -> Result<VerificationReport, RunError> {
    let state_path = root.join("_grab").join("state.db");
    let pages = load_source_pages(&state_path, target)?;
    if pages.is_empty() {
        return Err(match target {
            Some(target) => format!("no captured page matches {target:?}"),
            None => "no captured pages available for verification".to_owned(),
        }
        .into());
    }
    let source_missing = load_source_missing_assets(&state_path)?;

    let interruption = Arc::new(Interruption::new(Arc::new(RuntimeBudget::new())));
    let _shutdown_guard = install_shutdown(&interruption)
        .map_err(|()| "failed to install shutdown signal handlers")?;
    let mut server = MirrorServer::start(root.to_path_buf())?;
    let audit = Seen::new(0);
    audit.open_for_audit(&state_path)?;
    let verification_run_id = audit.begin_verification_run(VERIFIER_VERSION)?;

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
            return Err(format!("start replay browser: {error}").into());
        }
    };
    if let Ok(provenance) = pool.provenance().await
        && let Ok(session_id) =
            audit.record_verification_browser_session(verification_run_id, &provenance)
    {
        let _ = audit.set_verification_browser_session(verification_run_id, session_id);
    }

    let report = interruption
        .unless_interrupted(verify_pages(
            &pool,
            &server.origin,
            pages,
            verification_run_id,
            &audit,
            &source_missing,
        ))
        .await;
    pool.terminate().await;
    let _ = fs::remove_dir_all(&profile_dir);
    server.stop();
    let report = match report {
        Ok(report) => report,
        Err(error) => {
            let _ = audit.finish_verification_run(verification_run_id, 0, 0, 1);
            return Err(error);
        }
    };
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

struct ReplayObservation {
    fingerprint: Option<PageFingerprint>,
    network_observations: Vec<shadowdriver::NetworkObservation>,
}

struct ReplayFailureObservation {
    error: String,
    fingerprint: Option<PageFingerprint>,
    network_observations: Vec<shadowdriver::NetworkObservation>,
}

fn neutralize_remote_navigation_hook() -> ScriptHook {
    ScriptHook {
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
    }
}

fn loopback_only_network_access(origin: &str) -> NetworkAccessPolicy {
    NetworkAccessPolicy {
        block_unmatched_http: true,
        allowed_http_origins: vec![origin.to_owned()],
        blocked_http_url_prefixes: Vec::new(),
    }
}

fn configure_replay_policy(mut policy: RenderPolicy, origin: &str) -> RenderPolicy {
    policy.collect_assets = false;
    policy.hooks.push(neutralize_remote_navigation_hook());
    policy.network_access = loopback_only_network_access(origin);
    policy
}

fn offline_replay_target(
    page: &SourcePage,
    source: PageFingerprint,
    error: String,
) -> PageVerification {
    PageVerification {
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
    }
}

fn replay_page_from_render(
    page: &SourcePage,
    origin: &str,
    source: PageFingerprint,
    source_missing: &rustc_hash::FxHashSet<String>,
    result: Result<ReplayObservation, ReplayFailureObservation>,
) -> PageVerification {
    let render = match result {
        Ok(render) => render,
        Err(failure) => {
            return PageVerification {
                key: page.key.clone(),
                local_path: page.local_path.clone(),
                status: VerificationPageStatus::Failed,
                failure_kind: Some(VerificationFailureKind::OfflineLoad),
                failure_reason: failure.error,
                text_exact: None,
                text_similarity: None,
                source: Some(source),
                replay: failure.fingerprint,
                external_requests: blocked_external_requests(&failure.network_observations),
                local_resource_failures: Vec::new(),
            };
        }
    };
    let external_requests = blocked_external_requests(&render.network_observations);
    let local_failures =
        local_resource_failures(origin, &render.network_observations, source_missing);
    let Some(replay) = render.fingerprint else {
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
            local_resource_failures: local_failures,
        };
    };
    let text_exact = source.visible_text_sha256 == replay.visible_text_sha256;
    let text_similarity =
        simhash_similarity(source.visible_text_simhash, replay.visible_text_simhash);
    let (failure_kind, failure_reason) = classify_replay(
        &source,
        &replay,
        &external_requests,
        &local_failures,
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
        local_resource_failures: local_failures,
    }
}

async fn replay_page(
    pool: &Pool,
    origin: &str,
    page: &SourcePage,
    source: PageFingerprint,
    source_missing: &rustc_hash::FxHashSet<String>,
) -> PageVerification {
    let replay_target = match replay_url(origin, &page.local_path) {
        Ok(url) => url,
        Err(error) => return offline_replay_target(page, source, error),
    };
    let policy = configure_replay_policy(pool.default_render_policy(), origin);
    let result = match pool
        .render_with(RenderRequest::new(replay_target, policy))
        .await
    {
        Ok(render) => Ok(ReplayObservation {
            fingerprint: render.diagnostics.fingerprint,
            network_observations: render.diagnostics.network_observations,
        }),
        Err(failure) => Err(ReplayFailureObservation {
            error: failure.error.to_string(),
            fingerprint: failure.diagnostics.fingerprint,
            network_observations: failure.diagnostics.network_observations,
        }),
    };
    replay_page_from_render(page, origin, source, source_missing, result)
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
    print!("{}", format_verification(report));
}

fn format_verification(report: &VerificationReport) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    macro_rules! println {
        () => {
            out.push('\n');
        };
        ($($arg:tt)*) => {{
            let _ = writeln!(out, $($arg)*);
        }};
    }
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
            println!("text                 {text} (diagnostic)");
            if let Some(similarity) = page.text_similarity {
                println!("text similarity      {:.3} (diagnostic)", similarity);
            }
            println!(
                "elements             {} -> {} (diagnostic)",
                source.element_count, replay.element_count
            );
            println!(
                "images loaded        {} -> {} (diagnostic)",
                source.loaded_image_count, replay.loaded_image_count
            );
            println!(
                "stylesheets          {} -> {} (diagnostic)",
                source.stylesheet_count, replay.stylesheet_count
            );
            println!(
                "document height      {} -> {} (diagnostic)",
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
    println!("Replay checks: {REPLAY_CHECKS}");
    println!("Not checked: {REPLAY_NOT_CHECKED}");
    out
}

/// Minimal loopback-only static server. It is intentionally private to
/// verification so the crawler does not gain a production serving surface.
struct MirrorServer {
    origin: String,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

fn is_loopback_address(address: &str) -> bool {
    address
        .parse::<std::net::IpAddr>()
        .is_ok_and(|address| address.is_loopback())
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
    let Some(request) = read_request_head(&mut stream) else {
        return;
    };
    let request = String::from_utf8_lossy(&request);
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

/// Reads to the end of the request head. Closing a socket with unread bytes
/// resets the connection, which can discard the response.
fn read_request_head(stream: &mut TcpStream) -> Option<Vec<u8>> {
    const MAX_HEAD_BYTES: usize = 64 * 1024;
    let mut head = Vec::new();
    let mut chunk = [0_u8; 4096];
    while !head.windows(4).any(|window| window == b"\r\n\r\n") {
        let read = stream.read(&mut chunk).ok()?;
        if read == 0 || head.len() + read > MAX_HEAD_BYTES {
            return None;
        }
        head.extend_from_slice(&chunk[..read]);
    }
    Some(head)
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

    static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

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

    fn seed_visited_page(
        root: &Path,
        html: &str,
        source: &PageFingerprint,
        key: &str,
        local_path: &str,
    ) {
        fs::create_dir_all(root.join("_grab")).unwrap();
        if let Some(parent) = root.join(local_path).parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(root.join(local_path), html).unwrap();
        let state_path = root.join("_grab/state.db");
        let seen = Seen::new(0);
        seen.open(&state_path).unwrap();
        seen.begin_run("crawl").unwrap();
        assert!(seen.offer_page(key, key, 0, "", "seed"));
        seen.mark_visited_meta(
            key,
            key,
            ResourceMeta {
                local_path,
                content_type: "text/html",
                content_length: Some(html.len() as u64),
                content_hash: "fixture",
                etag: None,
                last_modified: None,
            },
        )
        .unwrap();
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

    fn seed_replay_fixture(root: &Path, html: &str, source: &PageFingerprint) {
        seed_visited_page(
            root,
            html,
            source,
            "https://source.example.test/",
            "index.html",
        );
    }

    fn replayed_fingerprint(root: &Path) -> PageFingerprint {
        async_io::block_on(verify(root, None)).unwrap().pages[0]
            .replay
            .clone()
            .unwrap()
    }

    const KEY: &str = "https://source.example.test/";
    const ORIGIN: &str = "http://127.0.0.1:9";

    fn blocked(url: &str, resource_type: &str) -> shadowdriver::NetworkObservation {
        observation(
            url,
            resource_type,
            None,
            true,
            "blocked by render network policy",
        )
    }

    fn source_page(local_path: &str) -> SourcePage {
        SourcePage {
            key: KEY.to_owned(),
            url: KEY.to_owned(),
            local_path: local_path.to_owned(),
            fingerprint: Some(fingerprint(1_000)),
        }
    }

    fn empty_missing() -> rustc_hash::FxHashSet<String> {
        rustc_hash::FxHashSet::default()
    }

    fn render_ok(
        page: &SourcePage,
        replay: Option<PageFingerprint>,
        observations: Vec<shadowdriver::NetworkObservation>,
    ) -> PageVerification {
        replay_page_from_render(
            page,
            ORIGIN,
            fingerprint(1_000),
            &empty_missing(),
            Ok(ReplayObservation {
                fingerprint: replay,
                network_observations: observations,
            }),
        )
    }

    fn default_render_policy(hooks: Vec<ScriptHook>) -> RenderPolicy {
        RenderPolicy {
            settle: Duration::from_millis(1500),
            render_timeout: Duration::from_secs(120),
            scroll: true,
            load_deferred_before_frames: true,
            collect_assets: true,
            ignored_target_url_prefixes: Vec::new(),
            network_access: NetworkAccessPolicy {
                block_unmatched_http: false,
                allowed_http_origins: Vec::new(),
                blocked_http_url_prefixes: vec!["https://blocked.example.test/".to_owned()],
            },
            visual_stability: VisualStabilityMode::LayoutOnly,
            visual_stability_tolerance_bytes: 0,
            hooks,
        }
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
        assert_eq!(
            classify_replay(
                &source,
                &replay,
                &["https://example.test/a".to_owned()],
                &["/main.css (HTTP 404)".to_owned()]
            )
            .0,
            Some(VerificationFailureKind::ExternalRequest)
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
        assert!(safe_mirror_relative("folder/../state.db").is_err());
        assert!(safe_mirror_relative("bad%zz.html").is_err());
        assert_eq!(
            safe_mirror_relative("/index.html").unwrap(),
            PathBuf::from("index.html")
        );
        assert_eq!(safe_mirror_relative("/").unwrap(), PathBuf::new());
    }

    #[test]
    fn fingerprint_json_round_trip_reads_persisted_shape() {
        let encoded = "{\"visible_text_sha256\":\"hash\",\"visible_text_simhash\":1,\"visible_text_bytes\":2,\"visible_text_words\":3,\"element_count\":4,\"link_count\":5,\"image_count\":6,\"loaded_image_count\":7,\"stylesheet_count\":8,\"control_count\":9,\"document_width\":10,\"document_height\":11,\"viewport_width\":12,\"viewport_height\":13,\"text_truncated\":false}";
        let fingerprint = fingerprint_from_json(encoded).unwrap();
        assert_eq!(fingerprint.visible_text_sha256, "hash");
        assert_eq!(fingerprint.document_height, 11);
        assert!(!fingerprint.text_truncated);
        assert!(fingerprint_from_json("null").is_none());
        assert!(fingerprint_from_json("").is_none());
        assert!(
            fingerprint_from_json(&encoded.replace("\"link_count\":5,", "")).is_none()
        );
        assert!(
            fingerprint_from_json(&encoded.replace("\"link_count\":5", "\"link_count\":-5"))
                .is_none()
        );
        assert!(
            fingerprint_from_json(
                &encoded.replace(
                    "\"link_count\":5",
                    "\"link_count\":18446744073709551616"
                )
            )
            .is_none()
        );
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
        )
        .unwrap();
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
    fn test_an_asset_the_source_answered_4xx_does_not_fail_the_replay() {
        let root = fixture_root("source-missing");
        let _ = fs::remove_dir_all(&root);
        seed_replay_fixture(&root, "<html>one</html>", &fingerprint(1_000));
        let state_path = root.join("_grab/state.db");
        let seen = Seen::new(0);
        seen.open(&state_path).unwrap();
        let key = KEY;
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
        assert_eq!(
            missing,
            rustc_hash::FxHashSet::from_iter([
                "_grab/source.example.test/cdn/assets/vendor__q-15996b.css".to_owned()
            ])
        );
        let failures = local_resource_failures(
            ORIGIN,
            &[
                observation(
                    &format!("{ORIGIN}/_grab/source.example.test/cdn/assets/vendor__q-15996b.css"),
                    "Stylesheet",
                    Some(404),
                    false,
                    "",
                ),
                observation(
                    &format!("{ORIGIN}/_grab/source.example.test/cdn/assets/flaky.png"),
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
            [format!("{ORIGIN}/_grab/source.example.test/cdn/assets/flaky.png (HTTP 404)")]
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_replay_neutralizes_remote_navigation_before_the_preload_phase() {
        let policy = configure_replay_policy(default_render_policy(Vec::new()), ORIGIN);
        assert!(!policy.collect_assets);
        assert_eq!(policy.hooks.len(), 1);
        let hook = &policy.hooks[0];
        assert_eq!(hook.id, "verification-neutralize-remote-navigation");
        assert_eq!(hook.phase, HookPhase::AfterInitialSettle);
        assert_ne!(hook.phase, HookPhase::DocumentStart);
        assert_ne!(hook.phase, HookPhase::BeforeCapture);
        assert_eq!(hook.failure_policy, HookFailurePolicy::Continue);
        assert!(hook.source.contains("a[href], area[href]"));
        assert!(hook.source.contains("target.origin !== location.origin"));
        assert!(hook.source.contains("anchor.setAttribute('href', '#')"));
        assert!(policy.network_access.block_unmatched_http);
        assert_eq!(policy.network_access.allowed_http_origins, [ORIGIN]);
        assert!(policy.network_access.blocked_http_url_prefixes.is_empty());
    }

    #[test]
    fn test_replay_appends_the_hook_to_the_pool_default_policy() {
        let existing = ScriptHook {
            id: "pool-default".to_owned(),
            phase: HookPhase::DocumentStart,
            source: "1;".to_owned(),
            failure_policy: HookFailurePolicy::Continue,
        };
        let policy = configure_replay_policy(default_render_policy(vec![existing]), ORIGIN);
        assert_eq!(
            policy
                .hooks
                .iter()
                .map(|hook| hook.id.as_str())
                .collect::<Vec<_>>(),
            ["pool-default", "verification-neutralize-remote-navigation"]
        );
    }

    #[test]
    fn test_verification_options_select_the_backend() {
        let _lock = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let old = std::env::var_os("SHADOWDRIVER_CHROMIUM_BINARY");
        unsafe { std::env::remove_var("SHADOWDRIVER_CHROMIUM_BINARY") };
        let bctl = verification_browser_options(Path::new("/host/profile"));
        unsafe {
            match &old {
                Some(value) => std::env::set_var("SHADOWDRIVER_CHROMIUM_BINARY", value),
                None => std::env::remove_var("SHADOWDRIVER_CHROMIUM_BINARY"),
            }
        }
        assert_eq!(
            bctl.backend.backend,
            Some(shadowdriver::BrowserBackend::Bctl)
        );
        assert!(bctl.backend.binary.as_os_str().is_empty());
        assert!(bctl.backend.profile_dir.as_os_str().is_empty());
        assert!(!bctl.common.http_only);

        unsafe { std::env::set_var("SHADOWDRIVER_CHROMIUM_BINARY", "/host/chromium") };
        let native = verification_browser_options(Path::new("/host/profile"));
        unsafe {
            match old {
                Some(value) => std::env::set_var("SHADOWDRIVER_CHROMIUM_BINARY", value),
                None => std::env::remove_var("SHADOWDRIVER_CHROMIUM_BINARY"),
            }
        }
        assert_eq!(
            native.backend.backend,
            Some(shadowdriver::BrowserBackend::Native)
        );
        assert_eq!(native.backend.binary, PathBuf::from("/host/chromium"));
        assert_eq!(native.backend.profile_dir, PathBuf::from("/host/profile"));
        assert!(native.common.http_only);
    }

    #[test]
    fn test_verification_browser_options_are_single_worker_and_headless() {
        let _lock = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let old = std::env::var_os("SHADOWDRIVER_CHROMIUM_BINARY");
        unsafe { std::env::set_var("SHADOWDRIVER_CHROMIUM_BINARY", "/host/chromium") };
        let options = verification_browser_options(Path::new("/tmp/grab-verify-test"));
        unsafe {
            match old {
                Some(value) => std::env::set_var("SHADOWDRIVER_CHROMIUM_BINARY", value),
                None => std::env::remove_var("SHADOWDRIVER_CHROMIUM_BINARY"),
            }
        }
        let common = &options.common;
        assert!(common.headless);
        assert_eq!(common.workers, 1);
        assert!(!common.collect_assets);
        assert!(common.http_only);
        assert_eq!(common.settle, Duration::from_millis(1500));
        assert_eq!(common.render_timeout, Duration::from_secs(120));
        assert_eq!(common.body_concurrency_per_tab, 1);
        assert_eq!(common.tab_jitter, Duration::ZERO);
        assert!(options.backend.stealth);
        assert_eq!(
            options.backend.profile_dir,
            PathBuf::from("/tmp/grab-verify-test")
        );
        assert_eq!(
            options.backend.backend,
            Some(shadowdriver::BrowserBackend::Native)
        );
    }

    #[test]
    fn test_replay_reports_blocked_external_image() {
        let url = "https://outside.example.invalid/pixel.png";
        let page = render_ok(
            &source_page("index.html"),
            Some(fingerprint(1_000)),
            vec![blocked(url, "Image")],
        );
        assert_eq!(page.status, VerificationPageStatus::Failed);
        assert_eq!(
            page.failure_kind,
            Some(VerificationFailureKind::ExternalRequest)
        );
        assert_eq!(page.failure_reason, "1 external HTTP(S) request blocked");
        assert_eq!(page.external_requests, [url]);
    }

    #[test]
    fn test_replay_reports_missing_local_css_and_image() {
        let page = render_ok(
            &source_page("index.html"),
            Some(fingerprint(1_000)),
            vec![
                observation(
                    &format!("{ORIGIN}/missing.css"),
                    "Stylesheet",
                    Some(404),
                    false,
                    "",
                ),
                observation(
                    &format!("{ORIGIN}/missing.png"),
                    "Image",
                    None,
                    true,
                    "net::ERR_FAILED",
                ),
            ],
        );
        assert_eq!(
            page.failure_kind,
            Some(VerificationFailureKind::LocalResource)
        );
        assert_eq!(
            page.failure_reason,
            "2 local stylesheet/image requests failed"
        );
        assert!(page
            .local_resource_failures
            .contains(&format!("{ORIGIN}/missing.css (HTTP 404)")));
        assert!(page
            .local_resource_failures
            .contains(&format!("{ORIGIN}/missing.png (net::ERR_FAILED)")));
    }

    #[test]
    fn test_replay_reports_gross_visible_content_loss() {
        let mut replay = fingerprint(100);
        replay.visible_text_sha256 = "replayed".to_owned();
        let page = render_ok(
            &source_page("index.html"),
            Some(replay),
            Vec::new(),
        );
        assert_eq!(page.status, VerificationPageStatus::Failed);
        assert_eq!(
            page.failure_kind,
            Some(VerificationFailureKind::VisibleContentLoss)
        );
        assert_eq!(
            page.failure_reason,
            "visible text shrank from 1000 to 100 bytes"
        );
        assert_eq!(page.text_exact, Some(false));
        assert_eq!(page.text_similarity, Some(1.0));
    }

    #[test]
    fn test_replay_passes_when_only_text_metrics_shift() {
        let mut replay = fingerprint(800);
        replay.visible_text_sha256 = "replayed".to_owned();
        replay.visible_text_simhash = 3;
        let page = render_ok(
            &source_page("index.html"),
            Some(replay),
            Vec::new(),
        );
        assert_eq!(page.status, VerificationPageStatus::Passed);
        assert_eq!(page.failure_kind, None);
        assert_eq!(page.failure_reason, "");
        assert_eq!(page.text_exact, Some(false));
        assert!(
            (page.text_similarity.unwrap() - (1.0 - 2.0 / 64.0)).abs() < 1e-12
        );
    }

    #[test]
    fn test_replay_reports_offline_load_when_the_render_fails() {
        let url = "https://outside.example.invalid/pixel.png";
        let page = replay_page_from_render(
            &source_page("index.html"),
            ORIGIN,
            fingerprint(1_000),
            &empty_missing(),
            Err(ReplayFailureObservation {
                error: "net::ERR_CONNECTION_REFUSED".to_owned(),
                fingerprint: Some(fingerprint(10)),
                network_observations: vec![blocked(url, "Image")],
            }),
        );
        assert_eq!(page.status, VerificationPageStatus::Failed);
        assert_eq!(page.failure_kind, Some(VerificationFailureKind::OfflineLoad));
        assert_eq!(page.failure_reason, "net::ERR_CONNECTION_REFUSED");
        assert_eq!(page.replay.unwrap().visible_text_bytes, 10);
        assert_eq!(page.external_requests, [url]);
        assert!(page.local_resource_failures.is_empty());
        assert_eq!(page.text_exact, None);
        assert_eq!(page.text_similarity, None);
    }

    #[test]
    fn test_replay_reports_offline_load_without_a_replay_fingerprint() {
        let url = "https://outside.example.invalid/pixel.png";
        let page = render_ok(
            &source_page("index.html"),
            None,
            vec![blocked(url, "Image")],
        );
        assert_eq!(page.failure_kind, Some(VerificationFailureKind::OfflineLoad));
        assert_eq!(
            page.failure_reason,
            "offline render did not return a page fingerprint"
        );
        assert!(page.replay.is_none());
        assert_eq!(page.external_requests, [url]);
    }

    #[test]
    fn test_replay_reports_offline_load_for_an_unusable_replay_url() {
        let error = replay_url("not a url", "index.html").unwrap_err();
        let page = offline_replay_target(&source_page("index.html"), fingerprint(1_000), error);
        assert_eq!(page.failure_kind, Some(VerificationFailureKind::OfflineLoad));
        assert!(page.failure_reason.starts_with("invalid replay origin:"));
        assert!(page.replay.is_none());
    }

    #[test]
    fn test_blocked_external_requests_deduplicates_and_bounds_samples() {
        let observations = vec![
            blocked("https://b.example.test/", "Image"),
            blocked("https://a.example.test/", "Image"),
            blocked("https://a.example.test/", "Image"),
            observation(
                "https://c.example.test/",
                "Image",
                None,
                true,
                "net::ERR_FAILED",
            ),
            observation("https://d.example.test/", "Image", Some(200), false, ""),
        ];
        assert_eq!(
            blocked_external_requests(&observations),
            ["https://a.example.test/", "https://b.example.test/"]
        );
        let many: Vec<_> = (0..30)
            .map(|index| blocked(&format!("https://host.test/{index}"), "Image"))
            .collect();
        assert_eq!(blocked_external_requests(&many).len(), MAX_ISSUE_SAMPLES);
        assert_eq!(
            unique_limited(["b", "a", "b"].map(str::to_owned)),
            ["a", "b"]
        );
    }

    #[test]
    fn test_simhash_similarity_is_the_normalized_hamming_distance() {
        assert_eq!(simhash_similarity(0, 0), 1.0);
        assert_eq!(simhash_similarity(0, 1), 1.0 - 1.0 / 64.0);
        assert_eq!(
            simhash_similarity(0, 0xFFFF_FFFF_FFFF_FFFF),
            0.0
        );
    }

    #[test]
    fn test_gross_visible_content_loss_ignores_small_pages() {
        assert!(!gross_visible_content_loss(&fingerprint(199), &fingerprint(0)));
        assert!(gross_visible_content_loss(&fingerprint(200), &fingerprint(119)));
        assert!(!gross_visible_content_loss(&fingerprint(200), &fingerprint(120)));
    }

    #[test]
    fn test_replay_url_reaches_the_file_grab_saved() {
        let root = fixture_root("replay-url-file");
        let _ = fs::remove_dir_all(&root);
        for local_path in [
            "blogs/journal/hitotoki-%E6%99%82-recap/index.html",
            "a%20b.html",
            "blogs/journal/hitotoki-時-recap/index.html",
            "a b.html",
        ] {
            let saved = root.join(local_path);
            fs::create_dir_all(saved.parent().unwrap()).unwrap();
            fs::write(&saved, "<html></html>").unwrap();
            let url = replay_url(ORIGIN, local_path).unwrap();
            let target = url.strip_prefix(ORIGIN).unwrap();
            assert_eq!(
                mirror_response(&root, "GET", target).unwrap(),
                ("text/html; charset=utf-8", b"<html></html>".to_vec()),
                "{local_path}"
            );
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_verification_json_persists_compact_diagnostics() {
        let verification = PageVerification {
            key: KEY.to_owned(),
            local_path: "index.html".to_owned(),
            status: VerificationPageStatus::Failed,
            failure_kind: Some(VerificationFailureKind::ExternalRequest),
            failure_reason: "1 external HTTP(S) request blocked".to_owned(),
            text_exact: Some(true),
            text_similarity: Some(1.0),
            source: Some(fingerprint(1_000)),
            replay: Some(fingerprint(1_000)),
            external_requests: vec!["https://outside.test/a\"b".to_owned()],
            local_resource_failures: Vec::new(),
        };
        assert_eq!(
            verification_json(&verification),
            "{\"text_exact\":true,\"text_similarity\":1.000000,\"source\":{\"visible_text_sha256\":\"source\",\"visible_text_simhash\":0,\"visible_text_bytes\":1000,\"element_count\":10,\"link_count\":1,\"image_count\":1,\"loaded_image_count\":1,\"stylesheet_count\":1,\"document_height\":100},\"replay\":{\"visible_text_sha256\":\"source\",\"visible_text_simhash\":0,\"visible_text_bytes\":1000,\"element_count\":10,\"link_count\":1,\"image_count\":1,\"loaded_image_count\":1,\"stylesheet_count\":1,\"document_height\":100},\"external_requests\":[\"https://outside.test/a\\\"b\"],\"local_resource_failures\":[]}"
        );
        let empty = PageVerification {
            key: KEY.to_owned(),
            local_path: String::new(),
            status: VerificationPageStatus::Failed,
            failure_kind: Some(VerificationFailureKind::SourceFingerprintMissing),
            failure_reason: "no successful source fingerprint is available".to_owned(),
            text_exact: None,
            text_similarity: None,
            source: None,
            replay: None,
            external_requests: Vec::new(),
            local_resource_failures: Vec::new(),
        };
        assert_eq!(
            verification_json(&empty),
            "{\"text_exact\":null,\"text_similarity\":null,\"source\":null,\"replay\":null,\"external_requests\":[],\"local_resource_failures\":[]}"
        );
    }

    #[test]
    fn test_print_verification_reports_pages_and_the_summary() {
        let passed = PageVerification {
            key: KEY.to_owned(),
            local_path: "index.html".to_owned(),
            status: VerificationPageStatus::Passed,
            failure_kind: None,
            failure_reason: String::new(),
            text_exact: Some(true),
            text_similarity: Some(1.0),
            source: Some(fingerprint(1_000)),
            replay: Some(fingerprint(1_000)),
            external_requests: Vec::new(),
            local_resource_failures: Vec::new(),
        };
        let failed = PageVerification {
            key: KEY.to_owned(),
            local_path: "about/index.html".to_owned(),
            status: VerificationPageStatus::Failed,
            failure_kind: Some(VerificationFailureKind::ExternalRequest),
            failure_reason: "1 external HTTP(S) request blocked".to_owned(),
            text_exact: None,
            text_similarity: None,
            source: None,
            replay: None,
            external_requests: vec!["https://outside.test/".to_owned()],
            local_resource_failures: vec![format!("{ORIGIN}/missing.css (HTTP 404)")],
        };
        let report = VerificationReport {
            pages_checked: 2,
            pages_passed: 1,
            pages_failed: 1,
            pages: vec![passed, failed],
        };
        let expected = format!(
            "index.html\nPASS\ntext                 exact (diagnostic)\ntext similarity      1.000 (diagnostic)\nelements             10 -> 10 (diagnostic)\nimages loaded        1 -> 1 (diagnostic)\nstylesheets          1 -> 1 (diagnostic)\ndocument height      100 -> 100 (diagnostic)\n\nabout/index.html\nFAIL\nfailure              external_request: 1 external HTTP(S) request blocked\nexternal request     https://outside.test/\nlocal resource       {ORIGIN}/missing.css (HTTP 404)\n\nVerification: 2 checked, 1 passed, 1 failed\nReplay checks: {REPLAY_CHECKS}\nNot checked: {REPLAY_NOT_CHECKED}\n"
        );
        assert_eq!(format_verification(&report), expected);
    }

    #[test]
    fn test_load_source_pages_selects_by_key_local_path_and_url() {
        let root = fixture_root("select-pages");
        let _ = fs::remove_dir_all(&root);
        seed_visited_page(
            &root,
            "<html>one</html>",
            &fingerprint(1_000),
            KEY,
            "index.html",
        );
        seed_visited_page(
            &root,
            "<html>two</html>",
            &fingerprint(2_000),
            "https://source.example.test/about",
            "about/index.html",
        );
        let state_path = root.join("_grab/state.db");
        let pages = load_source_pages(&state_path, None).unwrap();
        assert_eq!(
            pages.iter().map(|page| page.key.as_str()).collect::<Vec<_>>(),
            [KEY, "https://source.example.test/about"]
        );
        assert_eq!(
            pages
                .iter()
                .map(|page| page.local_path.as_str())
                .collect::<Vec<_>>(),
            ["index.html", "about/index.html"]
        );
        assert_eq!(pages[0].fingerprint.as_ref().unwrap().visible_text_bytes, 1_000);
        for target in [
            "https://source.example.test/about",
            "about/index.html",
            "source.example.test/about",
        ] {
            let selected = load_source_pages(&state_path, Some(target)).unwrap();
            assert_eq!(
                selected
                    .iter()
                    .map(|page| page.local_path.as_str())
                    .collect::<Vec<_>>(),
                ["about/index.html"],
                "{target}"
            );
        }
        assert!(load_source_pages(&state_path, Some("https://missing.test/"))
            .unwrap()
            .is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_load_source_pages_reads_a_mirror_path_with_uri_metacharacters() {
        let base = fixture_root("uri-metacharacters");
        let _ = fs::remove_dir_all(&base);
        let root = base.join("ex%61mple.com?x");
        seed_visited_page(
            &root,
            "<html>one</html>",
            &fingerprint(1_000),
            KEY,
            "index.html",
        );
        let pages = load_source_pages(&root.join("_grab/state.db"), None).unwrap();
        assert_eq!(
            pages
                .iter()
                .map(|page| page.local_path.as_str())
                .collect::<Vec<_>>(),
            ["index.html"]
        );
        assert!(!base.join("example.com").exists());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_load_source_pages_keeps_pages_without_a_successful_fingerprint() {
        let root = fixture_root("missing-fingerprint");
        let _ = fs::remove_dir_all(&root);
        seed_visited_page(
            &root,
            "<html>one</html>",
            &fingerprint(1_000),
            KEY,
            "index.html",
        );
        let state_path = root.join("_grab/state.db");
        let seen = Seen::new(0);
        seen.open(&state_path).unwrap();
        seen.begin_run("crawl").unwrap();
        let failed_key = "https://source.example.test/failed";
        let attempt = seen
            .begin_capture_attempt(CaptureAttemptStart {
                kind: CaptureAttemptKind::Page,
                key: failed_key,
                url: failed_key,
                browser_session_id: None,
                capture_policy_hash: "fixture",
                site_policy_hash: "fixture",
                policy_contributors_json: "[]",
            })
            .unwrap();
        assert!(seen.offer_page(failed_key, failed_key, 1, KEY, "html"));
        seen.mark_visited_meta(
            failed_key,
            failed_key,
            ResourceMeta {
                local_path: "failed/index.html",
                content_type: "text/html",
                content_length: None,
                content_hash: "",
                etag: None,
                last_modified: None,
            },
        )
        .unwrap();
        let pages = load_source_pages(&state_path, None).unwrap();
        assert_eq!(pages.len(), 2);
        let failed = &pages[1];
        assert_eq!(failed.key, failed_key);
        assert!(failed.fingerprint.is_none());
        assert!(attempt > 0);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_verify_runs_without_captured_pages() {
        let root = fixture_root("no-pages");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("_grab")).unwrap();
        let state_path = root.join("_grab/state.db");
        let seen = Seen::new(0);
        seen.open(&state_path).unwrap();
        let error = async_io::block_on(verify(&root, None)).unwrap_err();
        assert!(
            matches!(&error, RunError::Failed(message) if message == "no captured pages available for verification"),
            "{error:?}"
        );
        let error = async_io::block_on(verify(&root, Some("https://x.test/"))).unwrap_err();
        assert!(
            matches!(&error, RunError::Failed(message) if message == "no captured page matches \"https://x.test/\""),
            "{error:?}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    fn http_request(origin: &str, method: &str, path: &str) -> (u16, Vec<u8>, Option<String>) {
        let address = origin.strip_prefix("http://").unwrap();
        let mut stream = TcpStream::connect(address).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        write!(
            stream,
            "{method} {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        let mut response = Vec::new();
        stream.read_to_end(&mut response).unwrap();
        let split = response
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .unwrap();
        let head = String::from_utf8_lossy(&response[..split]).into_owned();
        let body = response[split + 4..].to_vec();
        let status = head
            .lines()
            .next()
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap()
            .parse::<u16>()
            .unwrap();
        let content_type = head.lines().skip(1).find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("content-type")
                .then(|| value.trim().to_owned())
        });
        (status, body, content_type)
    }

    #[test]
    fn mirror_server_waits_for_a_request_that_arrives_in_pieces() {
        let root = fixture_root("mirror-pieces");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("index.html"), "<html>root</html>").unwrap();
        let mut server = MirrorServer::start(root.clone()).unwrap();
        let mut stream = TcpStream::connect(server.origin.trim_start_matches("http://")).unwrap();
        stream.write_all(b"GET /index.ht").unwrap();
        thread::sleep(Duration::from_millis(100));
        stream
            .write_all(b"ml HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        assert!(response.starts_with("HTTP/1.1 200 OK"), "{response}");
        assert!(response.ends_with("<html>root</html>"), "{response}");
        server.stop();
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_mirror_server_serves_the_mirror_and_404s_everything_else() {
        let root = fixture_root("mirror-server");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("nested")).unwrap();
        fs::write(root.join("index.html"), "<html>root</html>").unwrap();
        fs::write(root.join("nested/index.html"), "<html>nested</html>").unwrap();
        fs::write(root.join("app.css"), "body{}").unwrap();
        fs::write(root.join("photo.bin"), b"\x00\x01").unwrap();
        let mut server = MirrorServer::start(root.clone()).unwrap();
        assert_eq!(
            http_request(&server.origin, "GET", "/"),
            (
                200,
                b"<html>root</html>".to_vec(),
                Some("text/html; charset=utf-8".to_owned())
            )
        );
        assert_eq!(
            http_request(&server.origin, "GET", "/nested").1,
            b"<html>nested</html>"
        );
        assert_eq!(http_request(&server.origin, "GET", "/nested/").0, 404);
        assert_eq!(
            http_request(&server.origin, "GET", "/app.css").2.as_deref(),
            Some("text/css; charset=utf-8")
        );
        assert_eq!(
            http_request(&server.origin, "GET", "/photo.bin")
                .2
                .as_deref(),
            Some("application/octet-stream")
        );
        assert_eq!(
            http_request(&server.origin, "GET", "/app.css?v=2").1,
            b"body{}"
        );
        assert_eq!(
            http_request(&server.origin, "HEAD", "/app.css"),
            (
                200,
                Vec::new(),
                Some("text/css; charset=utf-8".to_owned())
            )
        );
        assert_eq!(
            http_request(&server.origin, "GET", "/missing.html"),
            (
                404,
                b"not found\n".to_vec(),
                Some("text/plain; charset=utf-8".to_owned())
            )
        );
        assert_eq!(http_request(&server.origin, "POST", "/").0, 404);
        assert_eq!(http_request(&server.origin, "GET", "/../state.db").0, 404);
        assert_eq!(http_request(&server.origin, "GET", "/%2e%2e/state.db").0, 404);
        assert_eq!(
            http_request(&server.origin, "GET", "/nested//index.html").0,
            404
        );
        assert_eq!(http_request(&server.origin, "GET", "/%00").0, 404);
        server.stop();
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_mirror_server_is_loopback_only() {
        assert!(is_loopback_address("127.0.0.1"));
        assert!(is_loopback_address("127.4.5.6"));
        assert!(is_loopback_address("::1"));
        assert!(!is_loopback_address("0.0.0.0"));
        assert!(!is_loopback_address("10.0.0.1"));
        assert!(!is_loopback_address("example.test"));
    }

    #[test]
    fn test_mirror_server_binds_a_loopback_port_and_stops() {
        let mut server = MirrorServer::start(PathBuf::from("/")).unwrap();
        assert!(server.origin.starts_with("http://127.0.0.1:"));
        let port: u16 = server
            .origin
            .rsplit(':')
            .next()
            .unwrap()
            .parse()
            .unwrap();
        assert!(port > 0);
        server.stop();
        server.stop();
    }

    #[test]
    fn test_a_pass_says_nothing_about_layout_text_equality_or_media() {
        let source = fingerprint(1_000);
        let mut replay = source.clone();
        replay.visible_text_sha256 = "different".to_owned();
        replay.visible_text_simhash = 0xFFFF_FFFF;
        replay.visible_text_bytes = 600;
        replay.element_count = 3;
        replay.loaded_image_count = 0;
        replay.stylesheet_count = 0;
        replay.document_height = 10;
        assert_eq!(classify_replay(&source, &replay, &[], &[]), (None, String::new()));
        assert!(simhash_similarity(source.visible_text_simhash, replay.visible_text_simhash) < 0.6);
    }

    #[test]
    fn test_only_failed_mirror_local_stylesheets_and_images_are_graded() {
        let failed = vec![
            observation(&format!("{ORIGIN}/ok.css"), "Stylesheet", Some(200), false, ""),
            observation(
                "https://cdn.example.test/a.css",
                "Stylesheet",
                None,
                true,
                "net::ERR_FAILED",
            ),
            observation(&format!("{ORIGIN}/font.woff2"), "Font", Some(404), false, ""),
            observation(
                &format!("{ORIGIN}/font-blocked.woff2"),
                "Font",
                None,
                true,
                "net::ERR_FAILED",
            ),
            observation(&format!("{ORIGIN}/app.js"), "Script", Some(500), false, ""),
            observation(&format!("{ORIGIN}/clip.mp4"), "Media", Some(404), false, ""),
            observation(&format!("{ORIGIN}/api"), "Fetch", Some(500), false, ""),
            observation(&format!("{ORIGIN}/other.html"), "Document", Some(404), false, ""),
            observation(&format!("{ORIGIN}/app.css"), "Stylesheet", Some(404), false, ""),
            observation(
                &format!("{ORIGIN}/logo.png"),
                "Image",
                None,
                true,
                "net::ERR_FAILED",
            ),
            observation(&format!("{ORIGIN}:not-a-url"), "Image", Some(500), false, ""),
        ];
        assert_eq!(
            local_resource_failures(ORIGIN, &failed, &empty_missing()),
            [
                format!("{ORIGIN}/app.css (HTTP 404)"),
                format!("{ORIGIN}/logo.png (net::ERR_FAILED)")
            ]
        );
    }

    #[test]
    #[ignore = "requires local Chromium"]
    fn test_verify_records_and_finishes_a_run_without_chromium() {
        let root = fixture_root("records-pass");
        let _ = fs::remove_dir_all(&root);
        let html = "<!doctype html><html><head><title>Replay</title></head><body><main><h1>Offline replay fixture</h1><p>This page has enough stable local text for Chromium to serialize an offline replay without consulting any live origin.</p></main></body></html>";
        let source_root = root.join("source");
        seed_replay_fixture(&source_root, html, &fingerprint(0));
        let source = replayed_fingerprint(&source_root);
        let root = root.join("mirror");
        seed_replay_fixture(&root, html, &source);
        let report = async_io::block_on(verify(&root, None)).unwrap();
        assert_eq!(
            (report.pages_checked, report.pages_passed, report.pages_failed),
            (1, 1, 0)
        );
        let connection = Connection::open(root.join("_grab/state.db")).unwrap();
        let run: (String, String, i64, i64, i64, Option<i64>) = connection
            .query_row(
                "SELECT status,verifier_version,pages_checked,pages_passed,pages_failed,browser_session_id FROM verification_runs",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?)),
            )
            .unwrap();
        assert_eq!(
            run,
            (
                "completed".to_owned(),
                VERIFIER_VERSION.to_owned(),
                1,
                1,
                0,
                Some(1)
            )
        );
        let page: (String, String, String, String, String, String) = connection
            .query_row(
                "SELECT page_key,local_path,status,failure_kind,failure_reason,diagnostics_json FROM verification_pages",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?)),
            )
            .unwrap();
        assert_eq!(page.0, KEY);
        assert_eq!(page.1, "index.html");
        assert_eq!(page.2, "passed");
        assert_eq!(page.3, "");
        assert_eq!(page.4, "");
        assert!(page.5.contains("\"text_exact\":true"));
        let session: (i64, Option<i64>) = connection
            .query_row(
                "SELECT generation,verification_run_id FROM browser_sessions",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(session, (1, Some(1)));
        drop(connection);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    #[ignore = "requires local Chromium"]
    fn test_verify_records_a_failed_page_and_closes_the_run_as_failed() {
        let root = fixture_root("records-fail");
        let _ = fs::remove_dir_all(&root);
        seed_replay_fixture(
            &root,
            "<html><body>offline content<img src=\"https://outside.example.invalid/pixel.png\"></body></html>",
            &fingerprint(1_000),
        );
        let report = async_io::block_on(verify(&root, None)).unwrap();
        assert_eq!(
            (report.pages_checked, report.pages_passed, report.pages_failed),
            (1, 0, 1)
        );
        assert_eq!(
            report.pages[0].failure_kind,
            Some(VerificationFailureKind::ExternalRequest)
        );
        let connection = Connection::open(root.join("_grab/state.db")).unwrap();
        let run: (String, i64) = connection
            .query_row(
                "SELECT status,pages_failed FROM verification_runs",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(run, ("failed".to_owned(), 1));
        let page: (String, String) = connection
            .query_row(
                "SELECT status,failure_kind FROM verification_pages",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(page, ("failed".to_owned(), "external_request".to_owned()));
        drop(connection);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    #[ignore = "requires local Chromium"]
    fn test_verify_starts_no_browser_for_a_page_whose_fingerprint_is_missing() {
        let root = fixture_root("records-missing-fingerprint");
        let _ = fs::remove_dir_all(&root);
        seed_replay_fixture(&root, "<html>one</html>", &fingerprint(1_000));
        Connection::open(root.join("_grab/state.db"))
            .unwrap()
            .execute("UPDATE capture_attempts SET fingerprint_json='null'", [])
            .unwrap();
        let report = async_io::block_on(verify(&root, None)).unwrap();
        assert_eq!(
            (report.pages_checked, report.pages_passed, report.pages_failed),
            (1, 0, 1)
        );
        let page = &report.pages[0];
        assert_eq!(
            page.failure_kind,
            Some(VerificationFailureKind::SourceFingerprintMissing)
        );
        assert_eq!(
            page.failure_reason,
            "no successful source fingerprint is available"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    #[ignore = "requires local Chromium"]
    fn test_replay_passes_a_page_whose_web_font_was_lost() {
        let root = fixture_root("web-font-lost");
        let _ = fs::remove_dir_all(&root);
        seed_replay_fixture(
            &root,
            "<!doctype html><html><head><style>@font-face { font-family: \"Fixture\"; src: url(\"/missing.woff2\") format(\"woff2\"); } body { font-family: \"Fixture\", serif; }</style></head><body><main><h1>Replay font fixture</h1><p>This page has enough stable local text for the visible-text comparison to be meaningful, and it asks for a web font the mirror does not hold. Nothing else leaves the mirror.</p></main></body></html>",
            &fingerprint(0),
        );
        let report = async_io::block_on(verify(&root, None)).unwrap();
        assert_eq!(report.pages_failed, 0);
        let page = &report.pages[0];
        assert_eq!(page.failure_kind, None);
        assert!(page.local_resource_failures.is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    #[ignore = "requires local Chromium"]
    fn test_replay_passes_a_page_whose_layout_rules_were_lost_but_not_one_missing_its_stylesheet() {
        let root = fixture_root("layout-rules");
        let _ = fs::remove_dir_all(&root);
        let html = "<!doctype html><html><head><link rel=\"stylesheet\" href=\"/layout.css\"></head><body><main><h1>Replay layout fixture</h1><div class=\"column\"><p>This page has enough stable local text for the visible-text comparison to be meaningful, and its look comes from one stylesheet. Nothing on it is interactive and nothing leaves the mirror.</p></div></main></body></html>";
        let source_root = root.join("source");
        seed_replay_fixture(&source_root, html, &fingerprint(0));
        fs::write(
            source_root.join("layout.css"),
            ".column { height: 3000px; background: #eee; } h1 { font-size: 48px; }",
        )
        .unwrap();
        let source = replayed_fingerprint(&source_root);
        assert!(source.document_height > 3000);
        let lost_root = root.join("lost-rules");
        seed_replay_fixture(&lost_root, html, &source);
        fs::write(lost_root.join("layout.css"), "/* every rule was lost */").unwrap();
        let absent_root = root.join("absent-stylesheet");
        seed_replay_fixture(&absent_root, html, &source);
        let lost = async_io::block_on(verify(&lost_root, None)).unwrap();
        let lost_page = &lost.pages[0];
        assert_eq!(lost_page.text_exact, Some(true));
        assert!(
            lost_page.replay.as_ref().unwrap().document_height < source.document_height / 2
        );
        assert_eq!(lost_page.failure_kind, None);
        assert!(lost_page.local_resource_failures.is_empty());
        let absent = async_io::block_on(verify(&absent_root, None)).unwrap();
        assert_eq!(
            absent.pages[0].failure_kind,
            Some(VerificationFailureKind::LocalResource)
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    #[ignore = "requires local Chromium"]
    fn test_replay_survives_the_document_navigating_during_a_render_step() {
        let root = fixture_root("navigating");
        let _ = fs::remove_dir_all(&root);
        seed_replay_fixture(
            &root,
            "<!doctype html><html><head><meta http-equiv=\"refresh\" content=\"0;url=/landed.html\"><title>Redirecting</title></head><body><main><h1>Redirecting soon</h1><p>This page replaces itself after a short delay.</p><a href=\"/slow\">slow</a></main></body></html>",
            &fingerprint(0),
        );
        fs::write(
            root.join("landed.html"),
            "<!doctype html><html><head><title>Landed</title></head><body><main><h1>Landed</h1><p>The page the redirect lands on.</p></main></body></html>",
        )
        .unwrap();
        let report = async_io::block_on(verify(&root, None)).unwrap();
        let page = &report.pages[0];
        assert_eq!(page.failure_reason, "");
        assert_eq!(page.failure_kind, None);
        assert!(page.replay.is_some());
        let _ = fs::remove_dir_all(&root);
    }
}
