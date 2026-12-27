//! Query-oriented forensic explanation for one captured URL.
//!
//! `capture_manifest` answers what the current mirror contains. This module
//! joins it to immutable attempts, discovery rollups, and browser generations
//! so a user can answer why a URL was accepted, retried, rejected, or absent.

use std::path::Path;

use rusqlite::Connection;

use crate::urlx;

#[derive(Debug)]
pub(crate) struct ExplainReport {
    target: String,
    canonical_key: String,
    manifest: Option<ManifestExplanation>,
    attempts: Vec<AttemptExplanation>,
    discoveries: Vec<DiscoveryExplanation>,
    platform_detections: Vec<PlatformDetectionExplanation>,
}

#[derive(Debug)]
struct ManifestExplanation {
    kind: String,
    status: String,
    final_url: String,
    local_path: String,
    latest_attempt_id: Option<i64>,
    failure_kind: String,
    failure_reason: String,
}

#[derive(Debug)]
struct AttemptExplanation {
    id: i64,
    run_id: i64,
    attempt_index: i64,
    outcome: String,
    browser_generation: Option<i64>,
    capture_policy_hash: String,
    site_policy_hash: String,
    policy_contributors_json: String,
    failure_kind: String,
    failure_reason: String,
    classifier_id: String,
    classification_decision: String,
    readiness_termination: String,
    started_at: String,
    finished_at: Option<String>,
}

#[derive(Debug)]
struct DiscoveryExplanation {
    kind: String,
    accepted: bool,
    reason: String,
    source_url: String,
    source: String,
    occurrences: i64,
    first_seen_at: String,
    last_seen_at: String,
}

#[derive(Debug)]
struct PlatformDetectionExplanation {
    platform: String,
    detector_id: String,
    evidence: String,
    seed_recaptured: bool,
}

pub(crate) fn explain(root: &Path, target: &str) -> Result<ExplainReport, String> {
    let state_path = root.join("_grab").join("state.db");
    if !state_path.is_file() {
        return Err(format!(
            "{}: no state.db found at '{}'",
            root.display(),
            state_path.display()
        ));
    }
    let connection = Connection::open(&state_path)
        .map_err(|error| format!("{}: failed to open state.db: {error}", root.display()))?;
    let canonical_key = urlx::parse_seed(target, true, true, false)
        .map(|url| urlx::key(&url))
        .unwrap_or_else(|_| target.to_owned());
    // A mirror-local path is a durable operator-facing identifier after
    // finalization (and may no longer be derivable from the original URL), so
    // resolve it before loading immutable evidence keyed by canonical URL.
    let manifest = connection
        .query_row(
            "SELECT key,kind,status,final_url,local_path,latest_attempt_id,failure_kind,failure_reason
             FROM capture_manifest
             WHERE key=?1 OR key=?2 OR local_path=?2 OR url=?2
             ORDER BY CASE WHEN key=?1 THEN 0 WHEN local_path=?2 THEN 1 ELSE 2 END, kind
             LIMIT 1",
            rusqlite::params![&canonical_key, target],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    ManifestExplanation {
                        kind: row.get(1)?,
                        status: row.get(2)?,
                        final_url: row.get(3)?,
                        local_path: row.get(4)?,
                        latest_attempt_id: row.get(5)?,
                        failure_kind: row.get(6)?,
                        failure_reason: row.get(7)?,
                    },
                ))
            },
        )
        .ok();
    let canonical_key = manifest
        .as_ref()
        .map(|(key, _)| key.clone())
        .unwrap_or(canonical_key);
    let manifest = manifest.map(|(_, manifest)| manifest);
    let attempts = load_attempts(&connection, &canonical_key)?;
    let discoveries = load_discoveries(&connection, &canonical_key)?;
    let platform_detections = load_platform_detections(&connection, &canonical_key)?;
    Ok(ExplainReport {
        target: target.to_owned(),
        canonical_key,
        manifest,
        attempts,
        discoveries,
        platform_detections,
    })
}

pub(crate) fn print_explain(report: &ExplainReport) {
    print!("{}", format_explain(report));
}

fn format_explain(report: &ExplainReport) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    macro_rules! line {
        ($($arg:tt)*) => {{
            let _ = writeln!(out, $($arg)*);
        }};
    }
    line!("Explain: {}", report.target);
    line!("Canonical key: {}", report.canonical_key);
    if let Some(manifest) = &report.manifest {
        line!(
            "Current state: {} {}{}",
            manifest.kind,
            manifest.status,
            manifest
                .latest_attempt_id
                .map(|id| format!(" (latest attempt {id})"))
                .unwrap_or_default(),
        );
        if !manifest.final_url.is_empty() {
            line!("Final URL: {}", manifest.final_url);
        }
        if !manifest.local_path.is_empty() {
            line!("Local path: {}", manifest.local_path);
        }
        if !manifest.failure_kind.is_empty() {
            line!(
                "Current failure: {}{}",
                manifest.failure_kind,
                nonempty_suffix(&manifest.failure_reason)
            );
        }
    } else {
        line!("Current state: no manifest row");
    }

    if report.attempts.is_empty() {
        line!("Attempts: none");
    } else {
        line!("Attempts:");
        for attempt in &report.attempts {
            let browser = attempt
                .browser_generation
                .map(|generation| format!(", browser generation {generation}"))
                .unwrap_or_default();
            line!(
                "  run {} attempt {}: {}{}",
                attempt.run_id, attempt.attempt_index, attempt.outcome, browser
            );
            line!("    started: {}", attempt.started_at);
            if let Some(finished_at) = &attempt.finished_at {
                line!("    finished: {finished_at}");
            }
            if !attempt.capture_policy_hash.is_empty() {
                line!("    capture policy: {}", attempt.capture_policy_hash);
            }
            if !attempt.site_policy_hash.is_empty() {
                line!("    site policy: {}", attempt.site_policy_hash);
            }
            if !attempt.policy_contributors_json.is_empty()
                && attempt.policy_contributors_json != "[]"
            {
                line!(
                    "    policy contributors: {}",
                    attempt.policy_contributors_json
                );
            }
            if !attempt.readiness_termination.is_empty() {
                line!("    readiness: {}", attempt.readiness_termination);
            }
            if !attempt.failure_kind.is_empty() {
                line!(
                    "    failure: {}{}",
                    attempt.failure_kind,
                    nonempty_suffix(&attempt.failure_reason)
                );
            }
            if !attempt.classifier_id.is_empty() {
                line!(
                    "    classification: {} ({})",
                    attempt.classification_decision, attempt.classifier_id,
                );
            }
        }
    }

    if report.discoveries.is_empty() {
        line!("Discovery decisions: none recorded");
    } else {
        line!("Discovery decisions:");
        for discovery in &report.discoveries {
            let decision = if discovery.accepted {
                "accepted"
            } else {
                "rejected"
            };
            line!(
                "  {} {} ({}, {} occurrence{})",
                discovery.kind,
                decision,
                discovery.reason,
                discovery.occurrences,
                if discovery.occurrences == 1 { "" } else { "s" },
            );
            if !discovery.source_url.is_empty() || !discovery.source.is_empty() {
                line!(
                    "    from {} via {}",
                    display_or_dash(&discovery.source_url),
                    display_or_dash(&discovery.source),
                );
            }
            line!(
                "    first seen: {}; last seen: {}",
                discovery.first_seen_at, discovery.last_seen_at
            );
        }
    }

    if !report.platform_detections.is_empty() {
        line!("Platform detection:");
        for detection in &report.platform_detections {
            line!(
                "  {} via {} ({}){}",
                detection.platform,
                detection.detector_id,
                detection.evidence,
                if detection.seed_recaptured {
                    "; seed recaptured"
                } else {
                    ""
                },
            );
        }
    }
    out
}

fn load_attempts(connection: &Connection, key: &str) -> Result<Vec<AttemptExplanation>, String> {
    let mut statement = connection
        .prepare(
            "SELECT a.id,a.run_id,a.attempt_index,a.outcome,b.generation,a.capture_policy_hash,
                    a.site_policy_hash,a.policy_contributors_json,a.failure_kind,a.failure_reason,
                    a.classifier_id,a.classification_decision,a.readiness_termination,a.started_at,a.finished_at
             FROM capture_attempts a
             LEFT JOIN browser_sessions b ON b.id=a.browser_session_id
             WHERE a.key=?1 ORDER BY a.run_id,a.attempt_index",
        )
        .map_err(|error| format!("query attempts: {error}"))?;
    statement
        .query_map([key], |row| {
            Ok(AttemptExplanation {
                id: row.get(0)?,
                run_id: row.get(1)?,
                attempt_index: row.get(2)?,
                outcome: row.get(3)?,
                browser_generation: row.get(4)?,
                capture_policy_hash: row.get(5)?,
                site_policy_hash: row.get(6)?,
                policy_contributors_json: row.get(7)?,
                failure_kind: row.get(8)?,
                failure_reason: row.get(9)?,
                classifier_id: row.get(10)?,
                classification_decision: row.get(11)?,
                readiness_termination: row.get(12)?,
                started_at: row.get(13)?,
                finished_at: row.get(14)?,
            })
        })
        .map_err(|error| format!("read attempts: {error}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("collect attempts: {error}"))
}

fn load_discoveries(
    connection: &Connection,
    key: &str,
) -> Result<Vec<DiscoveryExplanation>, String> {
    let mut statement = connection
        .prepare(
            "SELECT kind,accepted,reason,source_url,discovery_source,occurrences,first_seen_at,last_seen_at
             FROM discovery_events WHERE canonical_key=?1
             ORDER BY accepted,kind,reason,source_url",
        )
        .map_err(|error| format!("query discovery events: {error}"))?;
    statement
        .query_map([key], |row| {
            Ok(DiscoveryExplanation {
                kind: row.get(0)?,
                accepted: row.get::<_, i64>(1)? != 0,
                reason: row.get(2)?,
                source_url: row.get(3)?,
                source: row.get(4)?,
                occurrences: row.get(5)?,
                first_seen_at: row.get(6)?,
                last_seen_at: row.get(7)?,
            })
        })
        .map_err(|error| format!("read discovery events: {error}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("collect discovery events: {error}"))
}

fn load_platform_detections(
    connection: &Connection,
    key: &str,
) -> Result<Vec<PlatformDetectionExplanation>, String> {
    let mut statement = connection
        .prepare(
            "SELECT platform,detector_id,evidence,seed_recaptured
             FROM platform_detections WHERE page_key=?1
             ORDER BY platform,detector_id",
        )
        .map_err(|error| format!("query platform detections: {error}"))?;
    statement
        .query_map([key], |row| {
            Ok(PlatformDetectionExplanation {
                platform: row.get(0)?,
                detector_id: row.get(1)?,
                evidence: row.get(2)?,
                seed_recaptured: row.get::<_, i64>(3)? != 0,
            })
        })
        .map_err(|error| format!("read platform detections: {error}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("collect platform detections: {error}"))
}

fn nonempty_suffix(value: &str) -> String {
    if !value.is_empty() {
        format!(": {value}")
    } else {
        Default::default()
    }
}

fn display_or_dash(value: &str) -> &str {
    if value.is_empty() { "-" } else { value }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seen::{
        CaptureAttemptFinish, CaptureAttemptKind, CaptureAttemptOutcome, CaptureAttemptStart,
        CrawlRunProvenance, Seen,
    };

    #[test]
    fn explain_joins_current_state_attempts_and_discovery_rollups() {
        let root = std::env::temp_dir().join(format!("grab-explain-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("_grab")).unwrap();
        let state_path = root.join("_grab/state.db");
        let seen = Seen::new(0);
        seen.open(&state_path).unwrap();
        seen.begin_run_with_provenance(
            "crawl",
            &CrawlRunProvenance {
                package_version: "fixture".to_owned(),
                config_hash: "config".to_owned(),
                config_snapshot: "cookies_configured=false".to_owned(),
                seed_origin: "https://example.test".to_owned(),
            },
        )
        .unwrap();
        let key = "https://example.test/about";
        seen.offer_page(key, key, 1, "https://example.test/", "html");
        let attempt = seen
            .begin_capture_attempt(CaptureAttemptStart {
                kind: CaptureAttemptKind::Page,
                key,
                url: key,
                browser_session_id: None,
                capture_policy_hash: "policy",
                site_policy_hash: "site-policy",
                policy_contributors_json: "[]",
            })
            .unwrap();
        seen.finish_capture_attempt(
            attempt,
            CaptureAttemptFinish {
                outcome: CaptureAttemptOutcome::Failed,
                final_url: "",
                http_status: None,
                content_type: "",
                content_length: None,
                content_hash: "",
                failure_kind: "page-render",
                failure_reason: "fixture failure",
                readiness_termination: "deadline",
                readiness_json: "{}",
                stage_timings_json: "[]",
                hook_results_json: "[]",
                fingerprint_json: "null",
                network_observations_truncated: false,
                classifier_id: "fixture",
                classification_decision: "failed",
            },
        )
        .unwrap();
        seen.mark_failed_reason(
            key,
            key,
            crate::errors::ErrorKind::PageRender,
            "fixture failure",
        );
        seen.set_manifest_latest_attempt(CaptureAttemptKind::Page, key, attempt)
            .unwrap();
        Connection::open(&state_path)
            .unwrap()
            .execute(
                "UPDATE capture_manifest SET local_path='about/index.html' WHERE key=?1",
                [key],
            )
            .unwrap();
        seen.record_discovery(
            "page",
            key,
            key,
            Some(1),
            "html",
            "https://example.test/",
            false,
            "duplicate",
        );

        let report = explain(&root, key).unwrap();
        assert_eq!(report.canonical_key, key);
        assert_eq!(
            report.manifest.as_ref().unwrap().latest_attempt_id,
            Some(attempt)
        );
        assert_eq!(report.attempts.len(), 1);
        assert_eq!(report.attempts[0].failure_kind, "page-render");
        assert_eq!(report.discoveries.len(), 1);
        assert_eq!(report.discoveries[0].reason, "duplicate");

        let local_path_report = explain(&root, "about/index.html").unwrap();
        assert_eq!(local_path_report.canonical_key, key);
        assert_eq!(local_path_report.attempts.len(), 1);

        let _ = std::fs::remove_dir_all(root);
    }

    fn temporary_root(name: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!(
            "grab-explain-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("_grab")).unwrap();
        root
    }

    fn seed_joined_fixture(root: &std::path::Path) -> i64 {
        let state_path = root.join("_grab/state.db");
        let seen = Seen::new(0);
        seen.open(&state_path).unwrap();
        seen.begin_run_with_provenance(
            "crawl",
            &CrawlRunProvenance {
                package_version: "fixture".to_owned(),
                config_hash: "config".to_owned(),
                config_snapshot: "cookies_configured=false".to_owned(),
                seed_origin: "https://example.test".to_owned(),
            },
        )
        .unwrap();
        let key = "https://example.test/about";
        seen.offer_page(key, key, 1, "https://example.test/", "html");
        let attempt = seen
            .begin_capture_attempt(CaptureAttemptStart {
                kind: CaptureAttemptKind::Page,
                key,
                url: key,
                browser_session_id: None,
                capture_policy_hash: "policy",
                site_policy_hash: "site-policy",
                policy_contributors_json: "[]",
            })
            .unwrap();
        seen.finish_capture_attempt(
            attempt,
            CaptureAttemptFinish {
                outcome: CaptureAttemptOutcome::Failed,
                final_url: "",
                http_status: None,
                content_type: "",
                content_length: None,
                content_hash: "",
                failure_kind: "page-render",
                failure_reason: "fixture failure",
                readiness_termination: "deadline",
                readiness_json: "{}",
                stage_timings_json: "[]",
                hook_results_json: "[]",
                fingerprint_json: "null",
                network_observations_truncated: false,
                classifier_id: "fixture",
                classification_decision: "failed",
            },
        )
        .unwrap();
        seen.mark_failed_reason(
            key,
            key,
            crate::errors::ErrorKind::PageRender,
            "fixture failure",
        );
        seen.set_manifest_latest_attempt(CaptureAttemptKind::Page, key, attempt)
            .unwrap();
        Connection::open(&state_path)
            .unwrap()
            .execute(
                "UPDATE capture_manifest SET local_path='about/index.html' WHERE key=?1",
                [key],
            )
            .unwrap();
        seen.record_discovery(
            "page",
            key,
            key,
            Some(1),
            "html",
            "https://example.test/",
            false,
            "duplicate",
        );
        attempt
    }

    const KEY: &str = "https://example.test/about";

    #[test]
    fn test_explain_prints_the_joined_record() {
        let root = temporary_root("joined-print");
        let attempt = seed_joined_fixture(&root);
        let report = explain(&root, KEY).unwrap();
        assert!(report.manifest.is_some());
        let printed = format_explain(&report);
        let lines: Vec<&str> = printed.lines().collect();
        assert_eq!(lines[0], format!("Explain: {KEY}"));
        assert_eq!(lines[1], format!("Canonical key: {KEY}"));
        assert_eq!(
            lines[2],
            format!("Current state: page failed (latest attempt {attempt})")
        );
        assert_eq!(lines[3], "Local path: about/index.html");
        assert_eq!(lines[4], "Current failure: page-render: fixture failure");
        assert!(!printed.contains("Final URL:"));
        for needle in [
            "  run 1 attempt 1: failed",
            "    capture policy: policy",
            "    site policy: site-policy",
            "    readiness: deadline",
            "    failure: page-render: fixture failure",
            "    classification: failed (fixture)",
            "Discovery decisions:",
            "  page rejected (duplicate, 1 occurrence)",
            "    from https://example.test/ via html",
        ] {
            assert!(printed.contains(needle), "{needle}\n{printed}");
        }
        assert!(!printed.contains("browser generation"));
        let _ = std::fs::remove_dir_all(&root);
    }

    fn raw_fixture(root: &std::path::Path) {
        let state_path = root.join("_grab/state.db");
        let seen = Seen::new(0);
        seen.open(&state_path).unwrap();
        let connection = Connection::open(&state_path).unwrap();
        connection
            .execute(
                "INSERT INTO capture_manifest(kind, key, status, final_url, local_path, latest_attempt_id, failure_kind, failure_reason) VALUES('page', ?1, 'visited', 'https://ex.test/final', 'index.html', 1, '', '')",
                [KEY],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO browser_sessions(id, run_id, generation, product) VALUES(1, 1, 3, 'Chrome/141')",
                [],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO capture_attempts(id, run_id, kind, key, attempt_index, outcome, browser_session_id, capture_policy_hash, site_policy_hash, policy_contributors_json, started_at, finished_at, readiness_termination, classifier_id, classification_decision) VALUES(1, 1, 'page', ?1, 1, 'success', 1, 'capture-policy', 'site-policy', '[{\"id\":\"shopify\"}]', '2024-01-01T00:00:00.000Z', '2024-01-01T00:00:01.000Z', 'stable', 'classifier', 'accepted')",
                [KEY],
            )
            .unwrap();
        for (platform, detector, evidence, recaptured) in [
            ("shopify", "meta-generator", "substack.com", 0),
            ("woocommerce", "script-src", "cdn.example", 1),
        ] {
            connection
                .execute(
                    "INSERT INTO platform_detections(run_id, page_key, host, platform, detector_id, evidence, seed_recaptured) VALUES(1, ?1, 'example.test', ?2, ?3, ?4, ?5)",
                    rusqlite::params![KEY, platform, detector, evidence, recaptured],
                )
                .unwrap();
        }
    }

    #[test]
    fn test_explain_prints_final_url_policy_contributors_and_detections() {
        let root = temporary_root("raw-print");
        raw_fixture(&root);
        let report = explain(&root, KEY).unwrap();
        assert_eq!(report.manifest.as_ref().unwrap().kind, "page");
        assert_eq!(
            format_explain(&report).lines().collect::<Vec<_>>(),
            vec![
                format!("Explain: {KEY}"),
                format!("Canonical key: {KEY}"),
                "Current state: page visited (latest attempt 1)".to_string(),
                "Final URL: https://ex.test/final".to_string(),
                "Local path: index.html".to_string(),
                "Attempts:".to_string(),
                "  run 1 attempt 1: success, browser generation 3".to_string(),
                "    started: 2024-01-01T00:00:00.000Z".to_string(),
                "    finished: 2024-01-01T00:00:01.000Z".to_string(),
                "    capture policy: capture-policy".to_string(),
                "    site policy: site-policy".to_string(),
                "    policy contributors: [{\"id\":\"shopify\"}]".to_string(),
                "    readiness: stable".to_string(),
                "    classification: accepted (classifier)".to_string(),
                "Discovery decisions: none recorded".to_string(),
                "Platform detection:".to_string(),
                "  shopify via meta-generator (substack.com)".to_string(),
                "  woocommerce via script-src (cdn.example); seed recaptured".to_string(),
            ]
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn test_explain_reports_an_unknown_target() {
        let root = temporary_root("unknown");
        raw_fixture(&root);
        let report = explain(&root, "https://ex.test/never-crawled").unwrap();
        assert!(report.manifest.is_none());
        assert!(report.attempts.is_empty());
        assert!(report.discoveries.is_empty());
        assert!(report.platform_detections.is_empty());
        assert_eq!(
            format_explain(&report).lines().collect::<Vec<_>>(),
            vec![
                "Explain: https://ex.test/never-crawled",
                "Canonical key: https://ex.test/never-crawled",
                "Current state: no manifest row",
                "Attempts: none",
                "Discovery decisions: none recorded",
            ]
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn test_explain_reports_a_missing_state_db() {
        let root = temporary_root("missing");
        let error = explain(&root, KEY).unwrap_err();
        assert!(error.contains("no state.db found at"), "{error}");
        assert!(!root.join("_grab/state.db").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn test_load_attempts_reports_a_database_without_the_evidence_tables() {
        let root = temporary_root("bare-db");
        let path = root.join("bare.db");
        let connection = Connection::open(&path).unwrap();
        connection
            .execute(
                "CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL)",
                [],
            )
            .unwrap();
        let error = load_attempts(&connection, KEY).unwrap_err();
        assert!(error.contains("query attempts"), "{error}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn test_discoveries_sort_rejections_before_acceptances() {
        let root = temporary_root("discoveries");
        seed_joined_fixture(&root);
        let state_path = root.join("_grab/state.db");
        Connection::open(&state_path)
            .unwrap()
            .execute(
                "INSERT INTO discovery_events(run_id, kind, raw_url, canonical_key, source_url, discovery_source, accepted, reason, occurrences) VALUES(1, 'page', ?1, ?1, 'https://example.test/', 'html', 1, 'linked', 3)",
                [KEY],
            )
            .unwrap();
        let report = explain(&root, KEY).unwrap();
        assert_eq!(
            report
                .discoveries
                .iter()
                .map(|entry| (entry.accepted, entry.reason.as_str()))
                .collect::<Vec<_>>(),
            [(false, "duplicate"), (true, "linked")]
        );
        assert_eq!(report.discoveries[1].occurrences, 3);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn test_manifest_canonical_key_prefers_the_matched_row() {
        let root = temporary_root("matched-row");
        raw_fixture(&root);
        let report = explain(&root, "index.html").unwrap();
        assert_eq!(report.target, "index.html");
        assert_eq!(report.canonical_key, KEY);
        let _ = std::fs::remove_dir_all(&root);
    }
}
