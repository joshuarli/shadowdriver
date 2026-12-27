use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags};

#[derive(Debug, Default)]
struct LogSummary {
    duration: f64,
    page_completions: usize,
    asset_completions: usize,
    fallback_assets: usize,
    fallback_original_assets: usize,
    browser_assets: usize,
    first_page: Option<f64>,
    last_page: Option<f64>,
    first_asset: Option<f64>,
    last_asset: Option<f64>,
    sitemap_urls: Option<usize>,
    fallback_protocols: BTreeMap<String, usize>,
}

#[derive(Debug, Default, Clone, Copy)]
struct ChromiumSnapshot {
    timestamp_ms: u64,
    targets: u64,
    page_targets: u64,
    worker_targets: u64,
    active_tabs: u64,
    processes: u64,
    open_fds: u64,
    process_rss_bytes: u64,
    js_heap_used_bytes: u64,
    js_heap_total_bytes: u64,
    documents: u64,
    nodes: u64,
    js_event_listeners: u64,
    cpu_time_seconds: f64,
    cpu_delta_seconds: f64,
    cpu_percent: f64,
}

#[derive(Debug, Default)]
struct ChromiumLogSummary {
    snapshots: usize,
    first_timestamp_ms: Option<u64>,
    last_timestamp_ms: Option<u64>,
    shutdown: ChromiumSnapshot,
    last_active: Option<ChromiumSnapshot>,
    peak: ChromiumSnapshot,
    cpu: CpuSummary,
}

#[derive(Debug, Default)]
struct CpuSummary {
    samples: usize,
    cpu_seconds: f64,
    mean_percent: f64,
    time_weighted_percent: f64,
    median_percent: f64,
    p90_percent: f64,
    p95_percent: f64,
    p99_percent: f64,
    stddev_percent: f64,
    coefficient_of_variation: f64,
    max_to_mean: f64,
    at_least_10_percent: usize,
    at_least_50_percent: usize,
    at_least_100_percent: usize,
    buckets: Vec<CpuBucket>,
}

#[derive(Debug)]
struct CpuBucket {
    start_seconds: f64,
    end_seconds: f64,
    cpu_percent: f64,
}

struct CpuSample {
    timestamp_ms: u64,
    cpu_delta_seconds: f64,
    cpu_percent: f64,
}

#[derive(Debug, Default)]
struct WorkerConfig {
    workers: Option<usize>,
    asset_workers: Option<usize>,
    asset_per_host: Option<usize>,
    browser_pages: Option<usize>,
}

#[derive(Debug)]
pub(crate) struct StatusReport {
    root: PathBuf,
    workers: WorkerConfig,
    pages: BTreeMap<String, usize>,
    assets: BTreeMap<String, usize>,
    page_queue: QueueStats,
    asset_queue: QueueStats,
    log: LogSummary,
    chromium: Option<ChromiumLogSummary>,
    chromium_telemetry_mode: Option<String>,
    history: RunHistory,
    evidence: EvidenceSummary,
    site_policy: Option<SitePolicySummary>,
    verification: Option<VerificationSummary>,
    finalization: Option<FinalizationStatus>,
    required_resources: Option<crate::required::RequiredResourcesSummary>,
}

#[derive(Debug, Default)]
struct RunHistory {
    completed: usize,
    active: usize,
    interrupted: usize,
    runtime_budget: usize,
    pages: usize,
    assets: usize,
    page_errors: usize,
    asset_errors: usize,
    skipped: usize,
}

#[derive(Debug, Default)]
struct EvidenceSummary {
    page_attempts: usize,
    asset_attempts: usize,
    failed_attempts: usize,
    retry_attempts: usize,
    browser_generations: usize,
}

#[derive(Debug, Default)]
struct VerificationSummary {
    status: String,
    pages_checked: usize,
    pages_passed: usize,
    pages_failed: usize,
    external_request_failures: usize,
    browser_generation: Option<i64>,
    browser_product: String,
}

#[derive(Debug, Default)]
struct SitePolicySummary {
    hash: String,
    contributors: Vec<String>,
    platforms: Vec<String>,
}

#[derive(Debug, Default)]
struct QueueStats {
    seen: usize,
    retry: usize,
    failed: usize,
    attempts: usize,
    max_attempts: usize,
}

#[derive(Debug, Default)]
pub(crate) struct FinalizationStatus {
    pub(crate) images_converted: usize,
    pub(crate) images_kept_original: usize,
    pub(crate) images_skipped: usize,
    pub(crate) bytes_saved: u64,
    pub(crate) broken_local_references: usize,
    pub(crate) remote_resource_dependencies: usize,
    pub(crate) integrity_clean: bool,
}

pub(crate) fn status(root: &Path, show_cpu: bool) -> Result<StatusReport, String> {
    let grab_dir = root.join("_grab");
    let state_path = grab_dir.join("state.db");
    let log_path = grab_dir.join("grab.log");
    if !state_path.is_file() {
        return Err(format!(
            "{}: no state.db found at '{}'",
            root.display(),
            state_path.display()
        ));
    }
    let conn = Connection::open_with_flags(&state_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| format!("{}: failed to open state.db: {e}", root.display()))?;

    let (pages, assets) = load_counts(&conn)?;
    let (page_queue, asset_queue) = load_queue_stats(&conn)?;
    let workers = load_worker_config(&conn)?;
    let log = parse_latest_log(&log_path)?;
    let chromium = if show_cpu {
        parse_chromium_log(&grab_dir.join("chromium.log"))?
    } else {
        None
    };
    let chromium_telemetry_mode = if show_cpu {
        read_chromium_telemetry_mode(&grab_dir.join("chromium-telemetry.meta"))
    } else {
        None
    };
    let history = load_run_history(&conn)?;
    let evidence = load_evidence_summary(&conn)?;
    let site_policy = load_site_policy_summary(&conn)?;
    let verification = load_latest_verification(&conn)?;
    let required_resources = load_required_resources(&conn);
    let finalization = load_finalization_status(&grab_dir.join("diagnostics/integrity.json"))?;
    Ok(StatusReport {
        root: root.to_path_buf(),
        workers,
        pages,
        assets,
        page_queue,
        asset_queue,
        log,
        chromium,
        chromium_telemetry_mode,
        history,
        evidence,
        site_policy,
        verification,
        finalization,
        required_resources,
    })
}

fn load_required_resources(conn: &Connection) -> Option<crate::required::RequiredResourcesSummary> {
    let omitted = crate::seen::load_omitted_bodies(conn).ok()?;
    if omitted.pages_assessed == 0 {
        return None;
    }
    Some(crate::required::summarize(&omitted))
}

pub(crate) fn print_status(report: &StatusReport) {
    print!("{}", format_status(report));
}

fn format_status(report: &StatusReport) -> String {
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
    println!("Crawl status: {}", report.root.display());
    let w = &report.workers;
    if w.workers.is_some() || w.asset_workers.is_some() || w.browser_pages.is_some() {
        let mut parts = Vec::new();
        if let Some(n) = w.workers {
            parts.push(format!("{n} page"));
        }
        if let Some(n) = w.asset_workers {
            parts.push(format!("{n} asset"));
        }
        if let Some(n) = w.asset_per_host {
            parts.push(format!("{n} per host"));
        }
        if let Some(n) = w.browser_pages {
            parts.push(format!("{n} browser pages"));
        }
        println!("Workers: {}", parts.join(", "));
    }
    let history = &report.history;
    if history.completed > 0 || history.active > 0 || history.interrupted > 0 {
        println!(
            "Crawl runs: {} completed, {} active, {} interrupted",
            history.completed, history.active, history.interrupted
        );
        if history.runtime_budget > 0 {
            println!(
                "Bounded runs: {} stopped by runtime budget (partial mirrors were not finalized)",
                history.runtime_budget
            );
        }
        println!(
            "Cumulative run work: {} pages, {} assets, {} skipped, {} page errors, {} asset errors",
            history.pages,
            history.assets,
            history.skipped,
            history.page_errors,
            history.asset_errors,
        );
    }
    let evidence = &report.evidence;
    if evidence.page_attempts > 0 || evidence.asset_attempts > 0 || evidence.browser_generations > 0
    {
        println!(
            "Capture evidence: {} page attempts, {} asset attempts, {} browser generations",
            evidence.page_attempts, evidence.asset_attempts, evidence.browser_generations
        );
        if evidence.failed_attempts > 0 || evidence.retry_attempts > 0 {
            println!(
                "Attempt outcomes: {} failed, {} retry records",
                evidence.failed_attempts, evidence.retry_attempts
            );
        }
    }
    if let Some(policy) = &report.site_policy {
        println!("Site policy: {}", policy.hash);
        if !policy.contributors.is_empty() {
            println!("Policy contributors: {}", policy.contributors.join(", "));
        }
        if !policy.platforms.is_empty() {
            println!("Detected platforms: {}", policy.platforms.join(", "));
        }
    }
    if let Some(verification) = &report.verification {
        println!(
            "Latest verification: {} — {} checked, {} passed, {} failed, {} external dependency failure{}",
            verification.status,
            verification.pages_checked,
            verification.pages_passed,
            verification.pages_failed,
            verification.external_request_failures,
            if verification.external_request_failures == 1 {
                ""
            } else {
                "s"
            },
        );
        println!(
            "Verification replay checks: {}",
            crate::verify::REPLAY_CHECKS
        );
        println!(
            "Verification does not check: {}",
            crate::verify::REPLAY_NOT_CHECKED
        );
        if let Some(generation) = verification.browser_generation {
            let product = if verification.browser_product.is_empty() {
                String::new()
            } else {
                format!(" ({})", verification.browser_product)
            };
            println!("Verification browser: generation {generation}{product}");
        }
    }
    write_counts(
        &mut out,
        "Pages",
        &report.pages,
        &["visited", "failed", "not_found", "skipped"],
    );
    write_counts(&mut out, "Assets", &report.assets, &["done", "failed", "skipped"]);
    write_retry_status(&mut out, "pages", &report.page_queue);
    write_retry_status(&mut out, "assets", &report.asset_queue);
    if let Some(finalization) = &report.finalization {
        println!(
            "Finalization: {} converted, {} kept, {} skipped, {} bytes saved",
            finalization.images_converted,
            finalization.images_kept_original,
            finalization.images_skipped,
            finalization.bytes_saved,
        );
        if finalization.integrity_clean {
            println!("Integrity: clean — 0 broken local refs, 0 remote resource dependencies");
        } else {
            println!(
                "Integrity: incomplete — {} broken local refs, {} remote resource dependencies",
                finalization.broken_local_references, finalization.remote_resource_dependencies,
            );
        }
    }

    if let Some(required_resources) = &report.required_resources {
        println!("Required resources: {}", required_resources.describe());
        for url in &required_resources.missing_samples {
            println!("  missing: {url}");
        }
    }

    let log = &report.log;
    println!("Latest run: {}", format_duration(log.duration));
    if let (Some(first), Some(last)) = (log.first_page, log.last_page) {
        println!(
            "Page completions: {} over {}",
            log.page_completions,
            format_duration(last - first)
        );
    }
    if let (Some(first), Some(last)) = (log.first_asset, log.last_asset) {
        println!(
            "Asset completions: {} over {}",
            log.asset_completions,
            format_duration(last - first)
        );
    }
    if log.fallback_assets > 0 || log.browser_assets > 0 {
        println!(
            "Asset sources: {} browser-captured, {} HTTP fallback ({} fallback original)",
            log.browser_assets, log.fallback_assets, log.fallback_original_assets
        );
    }
    if !log.fallback_protocols.is_empty() {
        let protocols = log
            .fallback_protocols
            .iter()
            .map(|(protocol, hosts)| format!("{protocol} ({hosts} hosts)"))
            .collect::<Vec<_>>()
            .join(", ");
        println!("HTTP fallback protocols: {protocols}");
    }
    if let (Some(last_page), Some(last_asset)) = (log.last_page, log.last_asset)
        && last_asset > last_page
    {
        println!(
            "Asset tail after last page: {}",
            format_duration(last_asset - last_page)
        );
    }
    if let Some(count) = log.sitemap_urls {
        println!("Sitemap URLs collected: {count}");
    }
    if let Some(chromium) = &report.chromium {
        write_chromium_summary(
            &mut out,
            chromium,
            report.chromium_telemetry_mode.as_deref(),
        );
    }
    out
}

fn write_chromium_summary(
    out: &mut String,
    summary: &ChromiumLogSummary,
    telemetry_mode: Option<&str>,
) {
    use std::fmt::Write as _;
    macro_rules! println {
        () => {
            out.push('\n');
        };
        ($($arg:tt)*) => {{
            let _ = writeln!(out, $($arg)*);
        }};
    }
    let Some(last) = summary.last_timestamp_ms else {
        return;
    };
    let duration = summary
        .first_timestamp_ms
        .map_or(0, |first| last.saturating_sub(first)) as f64
        / 1000.0;
    println!(
        "Chromium log: {} snapshots over {}",
        summary.snapshots,
        format_duration(duration)
    );
    let final_label = if telemetry_mode == Some("shared-process") {
        "final recorded shared-process sample"
    } else {
        "shutdown"
    };
    println!(
        "Chromium targets: peak {} total ({} pages, {} workers), last active {} total ({} pages, {} workers); {} {} total",
        summary.peak.targets,
        summary.peak.page_targets,
        summary.peak.worker_targets,
        summary.last_active.map_or(0, |snapshot| snapshot.targets),
        summary
            .last_active
            .map_or(0, |snapshot| snapshot.page_targets),
        summary
            .last_active
            .map_or(0, |snapshot| snapshot.worker_targets),
        final_label,
        summary.shutdown.targets,
    );
    println!(
        "Chromium memory: peak {} RSS, {} JS heap; last active {} RSS, {} JS heap",
        format_bytes(summary.peak.process_rss_bytes),
        format_bytes(summary.peak.js_heap_used_bytes),
        format_bytes(
            summary
                .last_active
                .map_or(0, |snapshot| snapshot.process_rss_bytes)
        ),
        format_bytes(
            summary
                .last_active
                .map_or(0, |snapshot| snapshot.js_heap_used_bytes)
        ),
    );
    println!(
        "Chromium CPU: last active {:.1}% ({:.2}s CPU / interval), peak {:.1}%, cumulative {:.1}s",
        summary
            .last_active
            .map_or(0.0, |snapshot| snapshot.cpu_percent),
        summary
            .last_active
            .map_or(0.0, |snapshot| snapshot.cpu_delta_seconds),
        summary.peak.cpu_percent,
        summary.cpu.cpu_seconds,
    );
    write_cpu_summary(out, &summary.cpu);
    println!(
        "Chromium processes: peak {}, last active {}; active tabs: peak {}, last active {}",
        summary.peak.processes,
        summary.last_active.map_or(0, |snapshot| snapshot.processes),
        summary.peak.active_tabs,
        summary
            .last_active
            .map_or(0, |snapshot| snapshot.active_tabs),
    );
    println!(
        "Chromium open file descriptors: peak {}, last active {}",
        summary.peak.open_fds,
        summary.last_active.map_or(0, |snapshot| snapshot.open_fds),
    );
    println!(
        "Chromium DOM: peak {} documents, {} nodes, {} event listeners; last active {} documents, {} nodes, {} event listeners",
        summary.peak.documents,
        summary.peak.nodes,
        summary.peak.js_event_listeners,
        summary.last_active.map_or(0, |snapshot| snapshot.documents),
        summary.last_active.map_or(0, |snapshot| snapshot.nodes),
        summary
            .last_active
            .map_or(0, |snapshot| snapshot.js_event_listeners),
    );
}

fn write_cpu_summary(out: &mut String, cpu: &CpuSummary) {
    use std::fmt::Write as _;
    macro_rules! println {
        () => {
            out.push('\n');
        };
        ($($arg:tt)*) => {{
            let _ = writeln!(out, $($arg)*);
        }};
    }
    if cpu.samples == 0 {
        return;
    }
    println!(
        "Chromium CPU distribution: {} samples, weighted average {:.1}%, mean {:.1}%, median {:.1}%, p90 {:.1}%, p95 {:.1}%, p99 {:.1}%, stddev {:.1}%, CV {:.2}, max/mean {:.1}x",
        cpu.samples,
        cpu.time_weighted_percent,
        cpu.mean_percent,
        cpu.median_percent,
        cpu.p90_percent,
        cpu.p95_percent,
        cpu.p99_percent,
        cpu.stddev_percent,
        cpu.coefficient_of_variation,
        cpu.max_to_mean,
    );
    println!(
        "Chromium CPU bursts: {} samples >=10%, {} >=50%, {} >=100%",
        cpu.at_least_10_percent, cpu.at_least_50_percent, cpu.at_least_100_percent,
    );
    for bucket in &cpu.buckets {
        println!(
            "Chromium CPU bucket: {}-{} {:.1}%",
            format_bucket_time(bucket.start_seconds),
            format_bucket_time(bucket.end_seconds),
            bucket.cpu_percent,
        );
    }
}

fn format_bucket_time(seconds: f64) -> String {
    format!("{seconds:.0}s")
}

fn load_counts(
    conn: &Connection,
) -> Result<(BTreeMap<String, usize>, BTreeMap<String, usize>), String> {
    let mut stmt = conn
        .prepare("SELECT kind, status, COUNT(*) FROM capture_manifest GROUP BY kind, status")
        .map_err(|e| format!("query capture_manifest: {e}"))?;
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)? as usize,
            ))
        })
        .map_err(|e| format!("read capture_manifest: {e}"))?;

    let mut pages = BTreeMap::new();
    let mut assets = BTreeMap::new();
    for row in rows {
        let (kind, status, count) =
            row.map_err(|e| format!("collect capture_manifest rows: {e}"))?;
        match kind.as_str() {
            "page" => pages.insert(status, count),
            "asset" => assets.insert(status, count),
            _ => None,
        };
    }
    Ok((pages, assets))
}

fn load_worker_config(conn: &Connection) -> Result<WorkerConfig, String> {
    fn load(conn: &Connection, key: &str) -> Result<Option<usize>, String> {
        conn.query_row(
            "SELECT value FROM meta WHERE key = ?1",
            rusqlite::params![key],
            |row| row.get::<_, String>(0),
        )
        .ok()
        .and_then(|v| v.parse().ok())
        .map_or(Ok(None), |n| Ok(Some(n)))
    }
    Ok(WorkerConfig {
        workers: load(conn, "workers")?,
        asset_workers: load(conn, "asset_workers")?,
        asset_per_host: load(conn, "asset_per_host")?,
        browser_pages: load(conn, "browser_pages")?,
    })
}

fn load_run_history(conn: &Connection) -> Result<RunHistory, String> {
    let current_schema = conn.query_row(
        "SELECT
            COALESCE(SUM(status = 'completed'), 0),
            COALESCE(SUM(status = 'running'), 0),
            COALESCE(SUM(status = 'interrupted'), 0),
            COALESCE(SUM(termination_reason = 'runtime-budget'), 0),
            COALESCE(SUM(pages), 0),
            COALESCE(SUM(assets), 0),
            COALESCE(SUM(page_errors), 0),
            COALESCE(SUM(asset_errors), 0),
            COALESCE(SUM(skipped), 0)
         FROM crawl_runs",
        [],
        |row| {
            Ok(RunHistory {
                completed: row.get::<_, i64>(0)? as usize,
                active: row.get::<_, i64>(1)? as usize,
                interrupted: row.get::<_, i64>(2)? as usize,
                runtime_budget: row.get::<_, i64>(3)? as usize,
                pages: row.get::<_, i64>(4)? as usize,
                assets: row.get::<_, i64>(5)? as usize,
                page_errors: row.get::<_, i64>(6)? as usize,
                asset_errors: row.get::<_, i64>(7)? as usize,
                skipped: row.get::<_, i64>(8)? as usize,
            })
        },
    );
    match current_schema {
        Ok(history) => Ok(history),
        // `status` intentionally reads an existing mirror without mutating
        // it. Older state databases therefore have no v8 reason column yet;
        // retain their normal history instead of making inspection fail.
        Err(e) if e.to_string().contains("no such column: termination_reason") => conn
            .query_row(
                "SELECT
                    COALESCE(SUM(status = 'completed'), 0),
                    COALESCE(SUM(status = 'running'), 0),
                    COALESCE(SUM(status = 'interrupted'), 0),
                    COALESCE(SUM(pages), 0),
                    COALESCE(SUM(assets), 0),
                    COALESCE(SUM(page_errors), 0),
                    COALESCE(SUM(asset_errors), 0),
                    COALESCE(SUM(skipped), 0)
                 FROM crawl_runs",
                [],
                |row| {
                    Ok(RunHistory {
                        completed: row.get::<_, i64>(0)? as usize,
                        active: row.get::<_, i64>(1)? as usize,
                        interrupted: row.get::<_, i64>(2)? as usize,
                        runtime_budget: 0,
                        pages: row.get::<_, i64>(3)? as usize,
                        assets: row.get::<_, i64>(4)? as usize,
                        page_errors: row.get::<_, i64>(5)? as usize,
                        asset_errors: row.get::<_, i64>(6)? as usize,
                        skipped: row.get::<_, i64>(7)? as usize,
                    })
                },
            )
            .map_err(|error| format!("query legacy crawl_runs: {error}")),
        Err(e) if e.to_string().contains("no such table: crawl_runs") => Ok(RunHistory::default()),
        Err(e) => Err(format!("query crawl_runs: {e}")),
    }
}

fn load_evidence_summary(conn: &Connection) -> Result<EvidenceSummary, String> {
    let result = conn.query_row(
        "SELECT
            COALESCE(SUM(kind = 'page'), 0),
            COALESCE(SUM(kind = 'asset'), 0),
            COALESCE(SUM(outcome = 'failed'), 0),
            COALESCE(SUM(outcome = 'retry'), 0)
         FROM capture_attempts",
        [],
        |row| {
            Ok((
                row.get::<_, i64>(0)? as usize,
                row.get::<_, i64>(1)? as usize,
                row.get::<_, i64>(2)? as usize,
                row.get::<_, i64>(3)? as usize,
            ))
        },
    );
    let (page_attempts, asset_attempts, failed_attempts, retry_attempts) = match result {
        Ok(values) => values,
        Err(error)
            if error
                .to_string()
                .contains("no such table: capture_attempts") =>
        {
            return Ok(EvidenceSummary::default());
        }
        Err(error) => return Err(format!("query capture attempts: {error}")),
    };
    let browser_generations: usize = conn
        .query_row("SELECT COUNT(*) FROM browser_sessions", [], |row| {
            row.get::<_, i64>(0).map(|value| value as usize)
        })
        .map_err(|error| format!("query browser sessions: {error}"))?;
    Ok(EvidenceSummary {
        page_attempts,
        asset_attempts,
        failed_attempts,
        retry_attempts,
        browser_generations,
    })
}

fn load_latest_verification(conn: &Connection) -> Result<Option<VerificationSummary>, String> {
    let row = conn
        .query_row(
            "SELECT v.status,v.pages_checked,v.pages_passed,v.pages_failed,
                    b.generation,b.product
             FROM verification_runs v
             LEFT JOIN browser_sessions b ON b.id=v.browser_session_id
             ORDER BY v.id DESC LIMIT 1",
            [],
            |row| {
                Ok(VerificationSummary {
                    status: row.get(0)?,
                    pages_checked: row.get::<_, i64>(1)? as usize,
                    pages_passed: row.get::<_, i64>(2)? as usize,
                    pages_failed: row.get::<_, i64>(3)? as usize,
                    browser_generation: row.get(4)?,
                    browser_product: row.get(5)?,
                    external_request_failures: 0,
                })
            },
        )
        .ok();
    let Some(mut summary) = row else {
        return Ok(None);
    };
    summary.external_request_failures =
        conn.query_row(
            "SELECT COUNT(*) FROM verification_pages p
             JOIN verification_runs v ON v.id=p.verification_run_id
             WHERE v.id=(SELECT MAX(id) FROM verification_runs)
               AND p.failure_kind='external_request'",
            [],
            |row| row.get::<_, i64>(0),
        )
        .map_err(|error| format!("load verification external failures: {error}"))? as usize;
    Ok(Some(summary))
}

fn load_site_policy_summary(conn: &Connection) -> Result<Option<SitePolicySummary>, String> {
    let row = conn
        .query_row(
            "SELECT site_policy_hash,policy_contributors_json
             FROM capture_attempts
             WHERE kind='page' AND site_policy_hash != ''
             ORDER BY id DESC LIMIT 1",
            [],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )
        .ok();
    let Some((hash, contributors_json)) = row else {
        return Ok(None);
    };
    let mut platforms = conn
        .prepare(
            "SELECT DISTINCT platform FROM platform_detections
             WHERE run_id=(SELECT MAX(id) FROM crawl_runs) ORDER BY platform",
        )
        .map_err(|error| format!("prepare platform status: {error}"))?
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(|error| format!("read platform status: {error}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("collect platform status: {error}"))?;
    platforms.sort();
    Ok(Some(SitePolicySummary {
        hash,
        contributors: contributor_ids(&contributors_json),
        platforms,
    }))
}

fn contributor_ids(json: &str) -> Vec<String> {
    let mut values = Vec::new();
    let mut rest = json;
    while let Some((_, after)) = rest.split_once("\"id\":\"") {
        let Some((id, next)) = after.split_once('"') else {
            break;
        };
        values.push(id.to_owned());
        rest = next;
    }
    values
}

fn load_queue_stats(conn: &Connection) -> Result<(QueueStats, QueueStats), String> {
    fn load_table(conn: &Connection, table: &str) -> Result<QueueStats, String> {
        let query = format!(
            "SELECT status, COUNT(*), COALESCE(SUM(attempts), 0), \
                    COALESCE(MAX(attempts), 0) FROM {table} GROUP BY status"
        );
        let mut stmt = conn
            .prepare(&query)
            .map_err(|e| format!("query {table}: {e}"))?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)? as usize,
                    row.get::<_, i64>(2)? as usize,
                    row.get::<_, i64>(3)? as usize,
                ))
            })
            .map_err(|e| format!("read {table}: {e}"))?;
        let mut stats = QueueStats::default();
        for row in rows {
            let (status, count, attempts, max_attempts) =
                row.map_err(|e| format!("collect {table}: {e}"))?;
            match status.as_str() {
                "seen" => stats.seen = count,
                "retry" => stats.retry = count,
                "failed" => stats.failed = count,
                _ => {}
            }
            stats.attempts += attempts;
            stats.max_attempts = stats.max_attempts.max(max_attempts);
        }
        Ok(stats)
    }

    Ok((load_table(conn, "pages")?, load_table(conn, "assets")?))
}

pub(crate) fn load_finalization_status(path: &Path) -> Result<Option<FinalizationStatus>, String> {
    if !path.is_file() {
        return Ok(None);
    }
    let json = fs::read_to_string(path)
        .map_err(|error| format!("{}: read integrity report: {error}", path.display()))?;
    let Some(integrity_clean) = json_bool(&json, "integrity_clean") else {
        return Ok(None);
    };
    Ok(Some(FinalizationStatus {
        images_converted: json_usize(&json, "images_converted").unwrap_or_default(),
        images_kept_original: json_usize(&json, "images_kept_original").unwrap_or_default(),
        images_skipped: json_usize(&json, "images_skipped").unwrap_or_default(),
        bytes_saved: json_usize(&json, "bytes_saved").unwrap_or_default() as u64,
        broken_local_references: json_usize(&json, "broken_local_references").unwrap_or_default(),
        remote_resource_dependencies: json_usize(&json, "remote_resource_dependencies")
            .unwrap_or_default(),
        integrity_clean,
    }))
}

fn json_usize(json: &str, key: &str) -> Option<usize> {
    let needle = format!("\"{key}\":");
    let value = json.split_once(&needle)?.1;
    let digits: String = value.chars().take_while(|ch| ch.is_ascii_digit()).collect();
    digits.parse().ok()
}

fn json_bool(json: &str, key: &str) -> Option<bool> {
    let needle = format!("\"{key}\":");
    match json.split_once(&needle)?.1.trim_start() {
        value if value.starts_with("true") => Some(true),
        value if value.starts_with("false") => Some(false),
        _ => None,
    }
}

fn write_retry_status(out: &mut String, label: &str, stats: &QueueStats) {
    use std::fmt::Write as _;
    macro_rules! println {
        () => {
            out.push('\n');
        };
        ($($arg:tt)*) => {{
            let _ = writeln!(out, $($arg)*);
        }};
    }
    println!(
        "Retries ({label}): {} queued, {} failed; {} recorded attempts (max {})",
        stats.retry, stats.failed, stats.attempts, stats.max_attempts
    );
    if stats.seen > 0 {
        println!("Pending ({label}): {} queued", stats.seen);
    }
}

fn parse_latest_log(path: &Path) -> Result<LogSummary, String> {
    let text = fs::read_to_string(path)
        .map_err(|e| format!("{}: failed to read grab.log: {e}", path.display()))?;
    let mut current = LogSummary::default();
    let mut latest = LogSummary::default();
    let mut previous_time = None;

    for line in text.lines() {
        let Some(time) = parse_log_time(line) else {
            continue;
        };
        if previous_time.is_some_and(|previous| time < previous) {
            latest = current;
            current = LogSummary::default();
        }
        previous_time = Some(time);
        current.duration = current.duration.max(time);

        if line.contains("INFO cloner::conn:")
            && let Some(version) = line
                .split_whitespace()
                .find_map(|field| field.strip_prefix("version="))
        {
            *current
                .fallback_protocols
                .entry(version.to_string())
                .or_default() += 1;
        }

        if line.contains("sitemap:")
            && line.contains("URLs collected")
            && let Some(count) = line
                .split("sitemap:")
                .nth(1)
                .and_then(|s| s.split_whitespace().next())
                .and_then(|s| s.parse().ok())
        {
            current.sitemap_urls = Some(count);
        }
        if !line.contains("INFO cloner::progress:") {
            continue;
        }
        if line.contains("_grab/") {
            current.asset_completions += 1;
            current.first_asset.get_or_insert(time);
            current.last_asset = Some(time);
            if line.contains("(fallback)") || line.contains("(fallback original)") {
                current.fallback_assets += 1;
            }
            if line.contains("(fallback original)") {
                current.fallback_original_assets += 1;
            }
            if !line.contains("(fallback)") && !line.contains("(fallback original)") {
                current.browser_assets += 1;
            }
        } else {
            current.page_completions += 1;
            current.first_page.get_or_insert(time);
            current.last_page = Some(time);
        }
    }
    if current.duration > 0.0 || previous_time.is_some() {
        latest = current;
    }
    Ok(latest)
}

fn parse_chromium_log(path: &Path) -> Result<Option<ChromiumLogSummary>, String> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(format!(
                "{}: failed to read chromium.log: {error}",
                path.display()
            ));
        }
    };

    let mut lines = text.lines();
    let Some(header) = lines.next() else {
        return Ok(Some(ChromiumLogSummary::default()));
    };
    let columns = header.split('\t').collect::<Vec<_>>();
    let index = |name: &str| columns.iter().position(|column| *column == name);
    let field = |fields: &[&str], name: &str| {
        index(name)
            .and_then(|position| fields.get(position).copied())
            .filter(|value| !value.is_empty())
            .and_then(|value| value.parse::<u64>().ok())
    };
    let field_f64 = |fields: &[&str], name: &str| {
        index(name)
            .and_then(|position| fields.get(position).copied())
            .filter(|value| !value.is_empty())
            .and_then(|value| value.parse::<f64>().ok())
    };

    let mut summary = ChromiumLogSummary::default();
    let mut cpu_samples = Vec::new();
    for line in lines {
        let fields = line.split('\t').collect::<Vec<_>>();
        if fields.get(index("kind").unwrap_or(1)).copied() != Some("snapshot") {
            continue;
        }
        let Some(timestamp_ms) = field(&fields, "timestamp_ms") else {
            continue;
        };
        let snapshot = ChromiumSnapshot {
            timestamp_ms,
            targets: field(&fields, "targets").unwrap_or_default(),
            page_targets: field(&fields, "page_targets").unwrap_or_default(),
            worker_targets: field(&fields, "worker_targets").unwrap_or_default(),
            active_tabs: field(&fields, "active_tabs").unwrap_or_default(),
            processes: field(&fields, "processes").unwrap_or_default(),
            open_fds: field(&fields, "open_fds").unwrap_or_default(),
            process_rss_bytes: field(&fields, "process_rss_bytes").unwrap_or_default(),
            js_heap_used_bytes: field(&fields, "js_heap_used_bytes").unwrap_or_default(),
            js_heap_total_bytes: field(&fields, "js_heap_total_bytes").unwrap_or_default(),
            documents: field(&fields, "documents").unwrap_or_default(),
            nodes: field(&fields, "nodes").unwrap_or_default(),
            js_event_listeners: field(&fields, "js_event_listeners").unwrap_or_default(),
            cpu_time_seconds: field_f64(&fields, "cpu_time_seconds").unwrap_or_default(),
            cpu_delta_seconds: field_f64(&fields, "cpu_delta_seconds").unwrap_or_default(),
            cpu_percent: field_f64(&fields, "cpu_percent").unwrap_or_default(),
        };
        if index("cpu_percent").is_some() {
            cpu_samples.push(CpuSample {
                timestamp_ms,
                cpu_delta_seconds: snapshot.cpu_delta_seconds,
                cpu_percent: snapshot.cpu_percent,
            });
        }
        summary.snapshots += 1;
        summary.first_timestamp_ms.get_or_insert(timestamp_ms);
        summary.last_timestamp_ms = Some(timestamp_ms);
        summary.shutdown = snapshot;
        if snapshot.active_tabs > 0 {
            summary.last_active = Some(snapshot);
        }
        summary.peak.targets = summary.peak.targets.max(snapshot.targets);
        summary.peak.page_targets = summary.peak.page_targets.max(snapshot.page_targets);
        summary.peak.worker_targets = summary.peak.worker_targets.max(snapshot.worker_targets);
        summary.peak.active_tabs = summary.peak.active_tabs.max(snapshot.active_tabs);
        summary.peak.processes = summary.peak.processes.max(snapshot.processes);
        summary.peak.open_fds = summary.peak.open_fds.max(snapshot.open_fds);
        summary.peak.process_rss_bytes = summary
            .peak
            .process_rss_bytes
            .max(snapshot.process_rss_bytes);
        summary.peak.js_heap_used_bytes = summary
            .peak
            .js_heap_used_bytes
            .max(snapshot.js_heap_used_bytes);
        summary.peak.js_heap_total_bytes = summary
            .peak
            .js_heap_total_bytes
            .max(snapshot.js_heap_total_bytes);
        summary.peak.documents = summary.peak.documents.max(snapshot.documents);
        summary.peak.nodes = summary.peak.nodes.max(snapshot.nodes);
        summary.peak.js_event_listeners = summary
            .peak
            .js_event_listeners
            .max(snapshot.js_event_listeners);
        summary.peak.cpu_time_seconds =
            summary.peak.cpu_time_seconds.max(snapshot.cpu_time_seconds);
        summary.peak.cpu_delta_seconds = summary
            .peak
            .cpu_delta_seconds
            .max(snapshot.cpu_delta_seconds);
        summary.peak.cpu_percent = summary.peak.cpu_percent.max(snapshot.cpu_percent);
    }
    summary.cpu = summarize_cpu(&cpu_samples);
    Ok(Some(summary))
}

fn read_chromium_telemetry_mode(path: &Path) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    text.lines()
        .find_map(|line| line.strip_prefix("mode="))
        .filter(|mode| matches!(*mode, "single-site-process" | "shared-process"))
        .map(ToOwned::to_owned)
}

fn summarize_cpu(samples: &[CpuSample]) -> CpuSummary {
    if samples.is_empty() {
        return CpuSummary::default();
    }

    let mut values = samples
        .iter()
        .map(|sample| sample.cpu_percent)
        .collect::<Vec<_>>();
    values.sort_by(f64::total_cmp);
    let count = values.len();
    let sum = values.iter().sum::<f64>();
    let mean = sum / count as f64;
    let variance = values
        .iter()
        .map(|value| (value - mean).powi(2))
        .sum::<f64>()
        / count as f64;
    let stddev = variance.sqrt();

    let percentile = |percentile: f64| {
        let rank = ((count as f64 * percentile).ceil() as usize).max(1) - 1;
        values[rank.min(count - 1)]
    };

    let mut weighted_cpu = 0.0;
    let mut weighted_time = 0.0;
    let first_timestamp = samples[0].timestamp_ms;
    let mut buckets = BTreeMap::<u64, (f64, f64)>::new();
    for pair in samples.windows(2) {
        let elapsed = pair[1].timestamp_ms.saturating_sub(pair[0].timestamp_ms) as f64 / 1000.0;
        if elapsed <= 0.0 {
            continue;
        }
        weighted_cpu += pair[1].cpu_delta_seconds;
        weighted_time += elapsed;
        let bucket = pair[1].timestamp_ms.saturating_sub(first_timestamp) / 30_000;
        let entry = buckets.entry(bucket).or_default();
        entry.0 += pair[1].cpu_delta_seconds;
        entry.1 += elapsed;
    }

    let buckets = buckets
        .into_iter()
        .map(|(bucket, (cpu, elapsed))| CpuBucket {
            start_seconds: bucket as f64 * 30.0,
            end_seconds: (bucket + 1) as f64 * 30.0,
            cpu_percent: if elapsed > 0.0 {
                cpu / elapsed * 100.0
            } else {
                0.0
            },
        })
        .collect();

    CpuSummary {
        samples: count,
        cpu_seconds: weighted_cpu,
        mean_percent: mean,
        time_weighted_percent: if weighted_time > 0.0 {
            weighted_cpu / weighted_time * 100.0
        } else {
            0.0
        },
        median_percent: percentile(0.50),
        p90_percent: percentile(0.90),
        p95_percent: percentile(0.95),
        p99_percent: percentile(0.99),
        stddev_percent: stddev,
        coefficient_of_variation: if mean > 0.0 { stddev / mean } else { 0.0 },
        max_to_mean: if mean > 0.0 {
            values.last().copied().unwrap_or_default() / mean
        } else {
            0.0
        },
        at_least_10_percent: values.iter().filter(|value| **value >= 10.0).count(),
        at_least_50_percent: values.iter().filter(|value| **value >= 50.0).count(),
        at_least_100_percent: values.iter().filter(|value| **value >= 100.0).count(),
        buckets,
    }
}

fn parse_log_time(line: &str) -> Option<f64> {
    let value = line.strip_prefix('+')?.split_once('s')?.0;
    value.parse().ok()
}

fn write_counts(
    out: &mut String,
    label: &str,
    counts: &BTreeMap<String, usize>,
    statuses: &[&str],
) {
    use std::fmt::Write as _;
    macro_rules! println {
        () => {
            out.push('\n');
        };
        ($($arg:tt)*) => {{
            let _ = writeln!(out, $($arg)*);
        }};
    }
    let values: Vec<String> = statuses
        .iter()
        .filter_map(|status| counts.get(*status).map(|count| format!("{count} {status}")))
        .collect();
    if values.is_empty() {
        println!("{label}: none");
    } else {
        println!("{label}: {}", values.join(", "));
    }
}

fn format_duration(seconds: f64) -> String {
    let total = seconds.max(0.0).round() as u64;
    let hours = total / 3600;
    let minutes = (total % 3600) / 60;
    let seconds = total % 60;
    if hours > 0 {
        format!("{hours}h {minutes}m {seconds}s")
    } else if minutes > 0 {
        format!("{minutes}m {seconds}s")
    } else {
        format!("{seconds}s")
    }
}

fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KiB", "MiB", "GiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_root(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "grab-status-{name}-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&path);
        path
    }

    const CHROMIUM_LOG_HEADER: &str = "timestamp_ms\tkind\ttargets\tpage_targets\tworker_targets\tactive_tabs\tactive_tabs_high_water\tcdp_live_connections\tcdp_live_connections_high_water\tcdp_tab_connections_created\tcdp_commands\tcdp_pending\tcdp_pending_high_water\tcdp_pending_lock_contentions\tcdp_pending_lock_wait_ns\tcdp_pending_lock_max_wait_ns\tcdp_handler_lock_contentions\tcdp_handler_lock_wait_ns\tcdp_handler_lock_max_wait_ns\tcdp_bytes_sent\tcdp_bytes_received\tcdp_largest_received_message_bytes\tcdp_write_queue_depth\tcdp_write_queue_high_water\tcdp_response_body_commands\tcdp_response_body_bytes\tcdp_response_body_in_flight\tcdp_response_body_in_flight_high_water\tcdp_json_parse_ns\tcdp_json_parse_max_ns\tcdp_command_timeouts\tcdp_dropped_responses\tcdp_dropped_events\tcdp_late_responses\tprocesses\topen_fds\tprocess_memory_reports\tprocess_memory_bytes\tprocess_rss_reports\tprocess_rss_bytes\tjs_heap_used_bytes\tjs_heap_total_bytes\tdocuments\tnodes\tjs_event_listeners\tcpu_time_seconds\tcpu_delta_seconds\tcpu_percent\tprocess_type\tpid\tprocess_cpu_time_seconds\tprocess_rss_bytes\ttarget_id\turl\theap_used_bytes\theap_total_bytes";

    fn snapshot_row(fields: &[(&str, &str)]) -> String {
        let mut row = vec![String::new(); 56];
        row[1] = "snapshot".to_string();
        for (name, value) in fields {
            let index = match *name {
                "timestamp_ms" => 0,
                "targets" => 2,
                "page_targets" => 3,
                "worker_targets" => 4,
                "active_tabs" => 5,
                "processes" => 34,
                "open_fds" => 35,
                "process_rss_bytes" => 39,
                "js_heap_used_bytes" => 40,
                "documents" => 42,
                "nodes" => 43,
                "js_event_listeners" => 44,
                "cpu_time_seconds" => 45,
                "cpu_delta_seconds" => 46,
                "cpu_percent" => 47,
                "per_process_rss_bytes" => 51,
                other => panic!("unknown field {other}"),
            };
            row[index] = (*value).to_string();
        }
        row.join("\t")
    }

    fn create_state_db(root: &Path) -> Connection {
        let grab_dir = root.join("_grab");
        fs::create_dir_all(&grab_dir).unwrap();
        let state_path = grab_dir.join("state.db");
        let seen = crate::seen::Seen::new(0);
        seen.open(&state_path).unwrap();
        let connection = Connection::open(&state_path).unwrap();
        for (kind, key, status) in [
            ("page", "https://ex.test/", "visited"),
            ("page", "https://ex.test/bad", "failed"),
            ("page", "https://ex.test/gone", "not_found"),
            ("page", "https://ex.test/skip", "skipped"),
            ("asset", "https://ex.test/a.css", "done"),
            ("asset", "https://ex.test/b.png", "failed"),
            ("asset", "https://ex.test/c.js", "skipped"),
        ] {
            connection
                .execute(
                    "INSERT INTO capture_manifest(kind, key, status) VALUES(?1, ?2, ?3)",
                    rusqlite::params![kind, key, status],
                )
                .unwrap();
        }
        connection
            .execute(
                "INSERT INTO pages(key, status, attempts) VALUES('https://ex.test/pending', 'seen', 0)",
                [],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO pages(key, status, attempts) VALUES('https://ex.test/retry', 'retry', 3)",
                [],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO pages(key, status, attempts) VALUES('https://ex.test/failed', 'failed', 2)",
                [],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO assets(key, status, attempts) VALUES('https://ex.test/r.css', 'retry', 1)",
                [],
            )
            .unwrap();
        for (status_value, reason, pages, assets, page_errors, asset_errors, skipped) in [
            ("completed", "", 6, 12, 1, 2, 1),
            ("completed", "", 3, 6, 1, 1, 0),
            ("running", "", 1, 2, 0, 0, 0),
            ("interrupted", "runtime-budget", 0, 0, 0, 0, 0),
        ] {
            connection
                .execute(
                    "INSERT INTO crawl_runs(status, mode, pages, assets, page_errors, asset_errors, skipped, termination_reason) VALUES(?1, 'crawl', ?2, ?3, ?4, ?5, ?6, ?7)",
                    rusqlite::params![
                        status_value,
                        pages,
                        assets,
                        page_errors,
                        asset_errors,
                        skipped,
                        reason
                    ],
                )
                .unwrap();
        }
        for (key, value) in [
            ("workers", "4"),
            ("asset_workers", "8"),
            ("asset_per_host", "2"),
            ("browser_pages", "3"),
        ] {
            connection
                .execute(
                    "INSERT INTO meta(key, value) VALUES(?1, ?2)",
                    rusqlite::params![key, value],
                )
                .unwrap();
        }
        connection
    }

    fn latest_run_log(root: &Path) {
        fs::create_dir_all(root.join("_grab")).unwrap();
        fs::write(
            root.join("_grab/grab.log"),
            "+2.0s INFO cloner::progress:   index.html\n\
             +3.0s INFO cloner::progress:   _grab/image.png (1 KB) (fallback)\n\
             +3.2s INFO cloner::progress:   _grab/original.png (1 MB) (fallback original)\n\
             +3.5s INFO cloner::conn: server does not support HTTP/2; requests will serialise per-host version=HTTP/1.1\n\
             +4.0s INFO grab::cloner: sitemap: 12 URLs collected, all enqueued\n",
        )
        .unwrap();
    }

    #[test]
    fn test_load_finalization_status() {
        let root = temp_root("integrity");
        fs::create_dir_all(&root).unwrap();
        let path = root.join("grab-status-integrity.json");
        fs::write(
            &path,
            "{\"image_candidates\":4,\"images_converted\":2,\"images_kept_original\":1,\"images_skipped\":1,\"bytes_saved\":42,\"broken_local_references\":3,\"remote_resource_dependencies\":1,\"integrity_clean\":false}",
        )
        .unwrap();
        let report = load_finalization_status(&path).unwrap().unwrap();
        assert_eq!(report.images_converted, 2);
        assert_eq!(report.bytes_saved, 42);
        assert_eq!(report.broken_local_references, 3);
        assert!(!report.integrity_clean);
        assert_eq!(report.images_kept_original, 1);
        assert_eq!(report.images_skipped, 1);
        assert_eq!(report.remote_resource_dependencies, 1);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_load_finalization_status_is_optional_and_needs_the_clean_flag() {
        let root = temp_root("integrity-optional");
        fs::create_dir_all(&root).unwrap();
        assert!(load_finalization_status(&root.join("absent.json")).unwrap().is_none());
        let path = root.join("integrity.json");
        fs::write(&path, "{\"images_converted\":1}").unwrap();
        assert!(load_finalization_status(&path).unwrap().is_none());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_parse_latest_log_ignores_previous_runs() {
        let root = temp_root("latest-log");
        fs::create_dir_all(&root).unwrap();
        let path = root.join("grab-status-test.log");
        fs::write(
            &path,
            "+10.0s INFO cloner::progress:   old.html\n\
             +0.0s INFO grab: starting\n\
             +2.0s INFO cloner::progress:   index.html\n\
             +3.0s INFO cloner::progress:   _grab/image.png (1 KB) (fallback)\n\
             +3.2s INFO cloner::progress:   _grab/original.png (1 MB) (fallback original)\n\
             +3.5s INFO cloner::conn: server does not support HTTP/2; requests will serialise per-host host=example.com version=HTTP/1.1\n\
             +4.0s INFO grab::cloner: sitemap: 12 URLs collected, all enqueued\n\
             +4.0s INFO grab::cloner: sitemap https://example.com/sitemap.xml collected 12 URLs\n",
        )
        .unwrap();
        let result = parse_latest_log(&path).unwrap();
        assert_eq!(result.page_completions, 1);
        assert_eq!(result.asset_completions, 2);
        assert_eq!(result.fallback_assets, 2);
        assert_eq!(result.fallback_original_assets, 1);
        assert_eq!(result.browser_assets, 0);
        assert_eq!(result.fallback_protocols.get("HTTP/1.1"), Some(&1));
        assert_eq!(result.sitemap_urls, Some(12));
        assert_eq!(result.duration, 4.0);
        assert_eq!(result.first_page, Some(2.0));
        assert_eq!(result.last_page, Some(2.0));
        assert_eq!(result.first_asset, Some(3.0));
        assert_eq!(result.last_asset, Some(3.2));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_parse_latest_log_empty_file_is_an_empty_summary() {
        let root = temp_root("empty-log");
        fs::create_dir_all(&root).unwrap();
        let path = root.join("empty.log");
        fs::write(&path, "").unwrap();
        let result = parse_latest_log(&path).unwrap();
        assert_eq!(result.duration, 0.0);
        assert_eq!(result.page_completions, 0);
        assert_eq!(result.asset_completions, 0);
        assert_eq!(result.fallback_assets, 0);
        assert_eq!(result.fallback_original_assets, 0);
        assert_eq!(result.browser_assets, 0);
        assert_eq!(result.first_page, None);
        assert_eq!(result.last_page, None);
        assert_eq!(result.first_asset, None);
        assert_eq!(result.last_asset, None);
        assert_eq!(result.sitemap_urls, None);
        assert!(result.fallback_protocols.is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_parse_latest_log_missing_file_reports_the_failure() {
        let root = temp_root("missing-log");
        let error = parse_latest_log(&root.join("grab.log")).unwrap_err();
        assert!(error.contains("failed to read grab.log"), "{error}");
    }

    #[test]
    fn test_parse_chromium_log_summarizes_snapshots() {
        let root = temp_root("chromium-log");
        fs::create_dir_all(&root).unwrap();
        let path = root.join("grab-status-test-chromium.log");
        fs::write(
            &path,
            "timestamp_ms\tkind\ttargets\tpage_targets\tworker_targets\tactive_tabs\tprocesses\topen_fds\tprocess_memory_reports\tprocess_memory_bytes\tprocess_rss_reports\tprocess_rss_bytes\tjs_heap_used_bytes\tjs_heap_total_bytes\tdocuments\tnodes\tjs_event_listeners\tprocess_type\tpid\tcpu_time_seconds\tprocess_rss_bytes\ttarget_id\turl\theap_used_bytes\theap_total_bytes\n\
              1000\tsnapshot\t2\t1\t0\t1\t7\t20\t0\t0\t7\t1024\t512\t1024\t2\t3\t4\n\
             2000\tprocess\t\t\t\t\t\t\t\t\t\t\t\t\t\t\t\tbrowser\t1\n\
              3000\tsnapshot\t9\t4\t2\t3\t3\t30\t0\t0\t10\t4096\t2048\t4096\t5\t6\t7\n",
        )
        .unwrap();
        let result = parse_chromium_log(&path).unwrap().unwrap();
        assert_eq!(result.snapshots, 2);
        assert_eq!(result.first_timestamp_ms, Some(1000));
        assert_eq!(result.last_timestamp_ms, Some(3000));
        assert_eq!(result.shutdown.targets, 9);
        assert_eq!(result.last_active.unwrap().active_tabs, 3);
        assert_eq!(result.peak.process_rss_bytes, 4096);
        assert_eq!(result.peak.open_fds, 30);
        assert_eq!(result.peak.js_heap_used_bytes, 2048);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_parse_chromium_log_is_optional() {
        let root = temp_root("chromium-missing");
        let path = root.join("grab-status-test-missing-chromium.log");
        assert!(parse_chromium_log(&path).unwrap().is_none());
    }

    #[test]
    fn test_parse_chromium_log_reads_the_frozen_header_contract() {
        let root = temp_root("chromium-header");
        fs::create_dir_all(&root).unwrap();
        let path = root.join("chromium.log");
        fs::write(
            &path,
            format!(
                "{CHROMIUM_LOG_HEADER}\n{}\n",
                snapshot_row(&[
                    ("timestamp_ms", "1000"),
                    ("targets", "2"),
                    ("page_targets", "1"),
                    ("worker_targets", "0"),
                    ("active_tabs", "1"),
                    ("processes", "7"),
                    ("open_fds", "20"),
                    ("process_rss_bytes", "4096"),
                    ("js_heap_used_bytes", "2048"),
                    ("documents", "2"),
                    ("nodes", "3"),
                    ("js_event_listeners", "4"),
                    ("cpu_time_seconds", "1.5"),
                    ("cpu_delta_seconds", "0.5"),
                    ("cpu_percent", "10.0"),
                    ("per_process_rss_bytes", "999"),
                ])
            ),
        )
        .unwrap();
        let result = parse_chromium_log(&path).unwrap().unwrap();
        assert_eq!(result.snapshots, 1);
        assert_eq!(result.peak.process_rss_bytes, 4096);
        assert_eq!(result.peak.open_fds, 20);
        assert_eq!(result.peak.targets, 2);
        assert_eq!(result.shutdown.js_event_listeners, 4);
        assert_eq!(result.cpu.samples, 1);
        assert_eq!(result.cpu.mean_percent, 10.0);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn shared_chromium_telemetry_metadata_is_recognized() {
        let root = temp_root("telemetry-mode");
        fs::create_dir_all(&root).unwrap();
        let path = root.join("chromium-telemetry.meta");
        fs::write(&path, "mode=shared-process\n").unwrap();
        assert_eq!(
            read_chromium_telemetry_mode(&path).as_deref(),
            Some("shared-process")
        );
        fs::write(&path, "mode=unknown\n").unwrap();
        assert_eq!(read_chromium_telemetry_mode(&path), None);
        fs::write(&path, "mode=single-site-process\n").unwrap();
        assert_eq!(
            read_chromium_telemetry_mode(&path).as_deref(),
            Some("single-site-process")
        );
        assert_eq!(
            read_chromium_telemetry_mode(&root.join("absent.meta")),
            None
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_summarize_cpu_uses_weighted_average_and_buckets() {
        let samples = vec![
            CpuSample {
                timestamp_ms: 0,
                cpu_delta_seconds: 0.0,
                cpu_percent: 0.0,
            },
            CpuSample {
                timestamp_ms: 10_000,
                cpu_delta_seconds: 1.0,
                cpu_percent: 10.0,
            },
            CpuSample {
                timestamp_ms: 40_000,
                cpu_delta_seconds: 3.0,
                cpu_percent: 10.0,
            },
        ];
        let summary = summarize_cpu(&samples);
        assert_eq!(summary.samples, 3);
        assert!((summary.cpu_seconds - 4.0).abs() < 1e-12);
        assert!((summary.time_weighted_percent - 10.0).abs() < 1e-12);
        assert_eq!(summary.buckets.len(), 2);
        assert!((summary.buckets[0].cpu_percent - 10.0).abs() < 1e-12);
        assert!((summary.buckets[1].cpu_percent - 10.0).abs() < 1e-12);
        assert_eq!(
            (summary.buckets[0].start_seconds, summary.buckets[0].end_seconds),
            (0.0, 30.0)
        );
        assert_eq!(
            (summary.buckets[1].start_seconds, summary.buckets[1].end_seconds),
            (30.0, 60.0)
        );
        assert_eq!(summary.median_percent, 10.0);
        assert_eq!(summary.p99_percent, 10.0);
        assert_eq!(summary.at_least_10_percent, 2);
    }

    #[test]
    fn test_summarize_cpu_without_samples_is_empty() {
        let summary = summarize_cpu(&[]);
        assert_eq!(summary.samples, 0);
        assert!(summary.buckets.is_empty());
    }

    #[test]
    fn test_format_duration_and_bytes() {
        assert_eq!(format_duration(0.0), "0s");
        assert_eq!(format_duration(59.4), "59s");
        assert_eq!(format_duration(0.5), "1s");
        assert_eq!(format_duration(61.0), "1m 1s");
        assert_eq!(format_duration(3661.0), "1h 1m 1s");
        assert_eq!(format_duration(-5.0), "0s");
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(1023), "1023 B");
        assert_eq!(format_bytes(1024), "1.0 KiB");
        assert_eq!(format_bytes(1024 * 1024), "1.0 MiB");
        assert_eq!(format_bytes(3 * 1024 * 1024 * 1024), "3.0 GiB");
    }

    #[test]
    fn test_json_helpers_require_compact_values() {
        let document = "{\"a\":1,\"b\":true,\"c\":false,\"d\":-3,\"e\": 4,\"integrity_clean\":true}";
        assert_eq!(json_usize(document, "a"), Some(1));
        assert_eq!(json_usize(document, "e"), None);
        assert_eq!(json_usize(document, "d"), None);
        assert_eq!(json_usize(document, "missing"), None);
        assert_eq!(json_bool(document, "b"), Some(true));
        assert_eq!(json_bool(document, "c"), Some(false));
        assert_eq!(json_bool(document, "a"), None);
    }

    #[test]
    fn test_contributor_ids_reads_the_id_fields() {
        assert_eq!(
            contributor_ids("[{\"id\":\"shopify\",\"version\":\"1\"},{\"id\":\"substack\"}]"),
            ["shopify", "substack"]
        );
        assert!(contributor_ids("[]").is_empty());
        assert!(contributor_ids("{\"id\":\"truncated").is_empty());
    }

    #[test]
    fn test_a_mirror_path_with_uri_metacharacters_still_opens() {
        let root = temp_root("uri-metacharacters");
        let mirror = root.join("ex%61mple.com?x");
        let connection = create_state_db(&mirror);
        drop(connection);
        fs::write(mirror.join("_grab/grab.log"), "").unwrap();
        let report = status(&mirror, false).unwrap();
        assert!(!report.pages.is_empty());
        assert!(!root.join("example.com").exists());
        assert!(!root.join("ex%61mple.com").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_status_reports_manifest_queue_and_log_state() {
        let root = temp_root("full-report");
        let connection = create_state_db(&root);
        latest_run_log(&root);
        drop(connection);
        let report = status(&root, false).unwrap();
        assert_eq!(
            report.pages,
            BTreeMap::from([
                ("visited".to_string(), 1),
                ("failed".to_string(), 1),
                ("not_found".to_string(), 1),
                ("skipped".to_string(), 1),
            ])
        );
        assert_eq!(
            report.assets,
            BTreeMap::from([
                ("done".to_string(), 1),
                ("failed".to_string(), 1),
                ("skipped".to_string(), 1),
            ])
        );
        assert_eq!(
            (
                report.page_queue.seen,
                report.page_queue.retry,
                report.page_queue.failed,
                report.page_queue.attempts,
                report.page_queue.max_attempts
            ),
            (1, 1, 1, 5, 3)
        );
        assert_eq!(
            (
                report.asset_queue.seen,
                report.asset_queue.retry,
                report.asset_queue.failed,
                report.asset_queue.attempts,
                report.asset_queue.max_attempts
            ),
            (0, 1, 0, 1, 1)
        );
        assert_eq!(
            (
                report.workers.workers,
                report.workers.asset_workers,
                report.workers.asset_per_host,
                report.workers.browser_pages
            ),
            (Some(4), Some(8), Some(2), Some(3))
        );
        assert_eq!(
            (
                report.history.completed,
                report.history.active,
                report.history.interrupted,
                report.history.runtime_budget,
                report.history.pages,
                report.history.assets,
                report.history.page_errors,
                report.history.asset_errors,
                report.history.skipped
            ),
            (2, 1, 1, 1, 10, 20, 2, 3, 1)
        );
        assert!(report.chromium.is_none());
        assert!(report.chromium_telemetry_mode.is_none());
        assert_eq!(report.log.sitemap_urls, Some(12));
        assert!(report.finalization.is_none());
        assert_eq!(
            format_status(&report).lines().collect::<Vec<_>>(),
            vec![
                format!("Crawl status: {}", root.display()),
                "Workers: 4 page, 8 asset, 2 per host, 3 browser pages".to_string(),
                "Crawl runs: 2 completed, 1 active, 1 interrupted".to_string(),
                "Bounded runs: 1 stopped by runtime budget (partial mirrors were not finalized)".to_string(),
                "Cumulative run work: 10 pages, 20 assets, 1 skipped, 2 page errors, 3 asset errors".to_string(),
                "Pages: 1 visited, 1 failed, 1 not_found, 1 skipped".to_string(),
                "Assets: 1 done, 1 failed, 1 skipped".to_string(),
                "Retries (pages): 1 queued, 1 failed; 5 recorded attempts (max 3)".to_string(),
                "Pending (pages): 1 queued".to_string(),
                "Retries (assets): 1 queued, 0 failed; 1 recorded attempts (max 1)".to_string(),
                "Latest run: 4s".to_string(),
                "Page completions: 1 over 0s".to_string(),
                "Asset completions: 2 over 0s".to_string(),
                "Asset sources: 0 browser-captured, 2 HTTP fallback (1 fallback original)".to_string(),
                "HTTP fallback protocols: HTTP/1.1 (1 hosts)".to_string(),
                "Asset tail after last page: 1s".to_string(),
                "Sitemap URLs collected: 12".to_string(),
            ]
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_status_reports_evidence_policy_and_verification() {
        let root = temp_root("evidence");
        let connection = create_state_db(&root);
        latest_run_log(&root);
        connection
            .execute(
                "INSERT INTO browser_sessions(run_id, generation, product) VALUES(1, 7, 'Chrome/140')",
                [],
            )
            .unwrap();
        for (kind, outcome) in [("page", "failed"), ("page", "retry"), ("asset", "success")] {
            connection
                .execute(
                    "INSERT INTO capture_attempts(run_id, kind, key, attempt_index, outcome, site_policy_hash, policy_contributors_json) VALUES(1, ?1, ?2, 1, ?3, 'site-policy', '[{\"id\":\"shopify\"},{\"id\":\"substack\"}]')",
                    rusqlite::params![kind, format!("https://ex.test/{kind}-{outcome}"), outcome],
                )
                .unwrap();
        }
        connection
            .execute(
                "INSERT INTO platform_detections(run_id, page_key, host, platform, detector_id, evidence) VALUES((SELECT MAX(id) FROM crawl_runs), 'https://ex.test/', 'ex.test', 'substack', 'meta-generator', 'substack.com')",
                [],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO verification_runs(id, status, browser_session_id, pages_checked, pages_passed, pages_failed) VALUES(1, 'failed', 1, 3, 2, 1)",
                [],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO verification_pages(verification_run_id, page_key, status, failure_kind) VALUES(1, 'https://ex.test/', 'failed', 'external_request')",
                [],
            )
            .unwrap();
        drop(connection);
        let report = status(&root, false).unwrap();
        assert_eq!(
            (
                report.evidence.page_attempts,
                report.evidence.asset_attempts,
                report.evidence.failed_attempts,
                report.evidence.retry_attempts,
                report.evidence.browser_generations
            ),
            (2, 1, 1, 1, 1)
        );
        let site_policy = report.site_policy.as_ref().unwrap();
        assert_eq!(site_policy.hash, "site-policy");
        assert_eq!(site_policy.contributors, ["shopify", "substack"]);
        assert_eq!(site_policy.platforms, ["substack"]);
        let verification = report.verification.as_ref().unwrap();
        assert_eq!(verification.status, "failed");
        assert_eq!(verification.external_request_failures, 1);
        assert_eq!(verification.browser_generation, Some(7));
        assert_eq!(verification.browser_product, "Chrome/140");
        let printed = format_status(&report);
        for needle in [
            "Capture evidence: 2 page attempts, 1 asset attempts, 1 browser generations",
            "Attempt outcomes: 1 failed, 1 retry records",
            "Site policy: site-policy",
            "Policy contributors: shopify, substack",
            "Detected platforms: substack",
            "Latest verification: failed — 3 checked, 2 passed, 1 failed, 1 external dependency failure",
            "Verification browser: generation 7 (Chrome/140)",
        ] {
            assert!(printed.contains(needle), "{needle}\n{printed}");
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_status_reports_finalization_when_integrity_json_exists() {
        let root = temp_root("finalization");
        let connection = create_state_db(&root);
        latest_run_log(&root);
        drop(connection);
        let diagnostics = root.join("_grab/diagnostics");
        fs::create_dir_all(&diagnostics).unwrap();
        fs::write(
            diagnostics.join("integrity.json"),
            "{\"schema_version\":1,\"images_converted\":2,\"images_kept_original\":1,\"images_skipped\":1,\"bytes_saved\":42,\"broken_local_references\":0,\"remote_resource_dependencies\":0,\"integrity_clean\":true}",
        )
        .unwrap();
        let report = status(&root, false).unwrap();
        assert!(report.finalization.as_ref().unwrap().integrity_clean);
        let printed = format_status(&report);
        assert!(printed.contains("Finalization: 2 converted, 1 kept, 1 skipped, 42 bytes saved"));
        assert!(printed.contains("Integrity: clean — 0 broken local refs, 0 remote resource dependencies"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_status_cpu_block_reads_chromium_log_and_telemetry_mode() {
        let root = temp_root("cpu-block");
        let connection = create_state_db(&root);
        latest_run_log(&root);
        drop(connection);
        let grab_dir = root.join("_grab");
        fs::write(
            grab_dir.join("chromium.log"),
            format!(
                "{CHROMIUM_LOG_HEADER}\n{}\n{}\n",
                snapshot_row(&[
                    ("timestamp_ms", "1000"),
                    ("targets", "2"),
                    ("active_tabs", "1"),
                    ("processes", "7"),
                    ("open_fds", "20"),
                    ("cpu_percent", "10.0"),
                ]),
                snapshot_row(&[
                    ("timestamp_ms", "31000"),
                    ("targets", "4"),
                    ("active_tabs", "2"),
                    ("processes", "7"),
                    ("open_fds", "22"),
                    ("cpu_delta_seconds", "6.0"),
                    ("cpu_percent", "20.0"),
                ]),
            ),
        )
        .unwrap();
        fs::write(grab_dir.join("chromium-telemetry.meta"), "mode=shared-process\n").unwrap();
        let without_cpu = status(&root, false).unwrap();
        assert!(without_cpu.chromium.is_none());
        let printed_without = format_status(&without_cpu);
        assert!(!printed_without.contains("Chromium"), "{printed_without}");
        let report = status(&root, true).unwrap();
        assert_eq!(report.chromium_telemetry_mode.as_deref(), Some("shared-process"));
        assert_eq!(report.chromium.as_ref().unwrap().snapshots, 2);
        let printed = format_status(&report);
        for needle in [
            "Chromium log: 2 snapshots over 30s",
            "final recorded shared-process sample 4 total",
            "Chromium CPU distribution: 2 samples",
            "Chromium CPU bucket: 30s-60s 20.0%",
        ] {
            assert!(printed.contains(needle), "{needle}\n{printed}");
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_status_survives_a_state_db_without_the_run_reason_column() {
        let root = temp_root("legacy-runs");
        let grab_dir = root.join("_grab");
        fs::create_dir_all(&grab_dir).unwrap();
        let connection = Connection::open(grab_dir.join("state.db")).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE crawl_runs (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    status TEXT NOT NULL DEFAULT 'running',
                    pages INTEGER NOT NULL DEFAULT 0,
                    assets INTEGER NOT NULL DEFAULT 0,
                    page_errors INTEGER NOT NULL DEFAULT 0,
                    asset_errors INTEGER NOT NULL DEFAULT 0,
                    skipped INTEGER NOT NULL DEFAULT 0);
                 INSERT INTO crawl_runs(status, pages, assets, skipped) VALUES('completed', 1, 2, 3);",
            )
            .unwrap();
        let history = load_run_history(&connection).unwrap();
        assert_eq!(
            (
                history.completed,
                history.active,
                history.interrupted,
                history.runtime_budget,
                history.pages,
                history.assets,
                history.page_errors,
                history.asset_errors,
                history.skipped
            ),
            (1, 0, 0, 0, 1, 2, 0, 0, 3)
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_status_without_a_state_db_reports_the_failure() {
        let root = temp_root("no-state");
        fs::create_dir_all(root.join("_grab")).unwrap();
        let error = status(&root, false).unwrap_err();
        assert!(error.contains("no state.db found"), "{error}");
        assert!(!root.join("_grab/state.db").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_status_without_an_output_directory_reports_the_failure() {
        let root = temp_root("absent");
        let error = status(&root.join("absent"), false).unwrap_err();
        assert!(error.contains("no state.db found"), "{error}");
    }

    #[test]
    fn test_print_status_labels_every_section_when_empty() {
        let root = temp_root("empty-manifest");
        let connection = create_state_db(&root);
        connection.execute("DELETE FROM capture_manifest", []).unwrap();
        latest_run_log(&root);
        drop(connection);
        let report = status(&root, false).unwrap();
        let printed = format_status(&report);
        assert!(printed.contains("Pages: none"), "{printed}");
        assert!(printed.contains("Assets: none"), "{printed}");
        assert!(printed.contains("Retries (pages): 1 queued, 1 failed; 5 recorded attempts (max 3)"), "{printed}");
        let _ = fs::remove_dir_all(&root);
    }
}
