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
    println!("Explain: {}", report.target);
    println!("Canonical key: {}", report.canonical_key);
    if let Some(manifest) = &report.manifest {
        println!(
            "Current state: {} {}{}",
            manifest.kind,
            manifest.status,
            manifest
                .latest_attempt_id
                .map(|id| format!(" (latest attempt {id})"))
                .unwrap_or_default(),
        );
        if !manifest.final_url.is_empty() {
            println!("Final URL: {}", manifest.final_url);
        }
        if !manifest.local_path.is_empty() {
            println!("Local path: {}", manifest.local_path);
        }
        if !manifest.failure_kind.is_empty() {
            println!(
                "Current failure: {}{}",
                manifest.failure_kind,
                nonempty_suffix(&manifest.failure_reason)
            );
        }
    } else {
        println!("Current state: no manifest row");
    }

    if report.attempts.is_empty() {
        println!("Attempts: none");
    } else {
        println!("Attempts:");
        for attempt in &report.attempts {
            let browser = attempt
                .browser_generation
                .map(|generation| format!(", browser generation {generation}"))
                .unwrap_or_default();
            println!(
                "  run {} attempt {}: {}{}",
                attempt.run_id, attempt.attempt_index, attempt.outcome, browser
            );
            println!("    started: {}", attempt.started_at);
            if let Some(finished_at) = &attempt.finished_at {
                println!("    finished: {finished_at}");
            }
            if !attempt.capture_policy_hash.is_empty() {
                println!("    capture policy: {}", attempt.capture_policy_hash);
            }
            if !attempt.site_policy_hash.is_empty() {
                println!("    site policy: {}", attempt.site_policy_hash);
            }
            if !attempt.policy_contributors_json.is_empty()
                && attempt.policy_contributors_json != "[]"
            {
                println!(
                    "    policy contributors: {}",
                    attempt.policy_contributors_json
                );
            }
            if !attempt.readiness_termination.is_empty() {
                println!("    readiness: {}", attempt.readiness_termination);
            }
            if !attempt.failure_kind.is_empty() {
                println!(
                    "    failure: {}{}",
                    attempt.failure_kind,
                    nonempty_suffix(&attempt.failure_reason)
                );
            }
            if !attempt.classifier_id.is_empty() {
                println!(
                    "    classification: {} ({})",
                    attempt.classification_decision, attempt.classifier_id,
                );
            }
        }
    }

    if report.discoveries.is_empty() {
        println!("Discovery decisions: none recorded");
    } else {
        println!("Discovery decisions:");
        for discovery in &report.discoveries {
            let decision = if discovery.accepted {
                "accepted"
            } else {
                "rejected"
            };
            println!(
                "  {} {} ({}, {} occurrence{})",
                discovery.kind,
                decision,
                discovery.reason,
                discovery.occurrences,
                if discovery.occurrences == 1 { "" } else { "s" },
            );
            if !discovery.source_url.is_empty() || !discovery.source.is_empty() {
                println!(
                    "    from {} via {}",
                    display_or_dash(&discovery.source_url),
                    display_or_dash(&discovery.source),
                );
            }
            println!(
                "    first seen: {}; last seen: {}",
                discovery.first_seen_at, discovery.last_seen_at
            );
        }
    }

    if !report.platform_detections.is_empty() {
        println!("Platform detection:");
        for detection in &report.platform_detections {
            println!(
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
}
