use std::path::Path;
use std::sync::Mutex;

use rusqlite::Connection;

use crate::errors::ErrorKind;
use crate::stats::Progress;

/// The current schema is intentionally self-contained. It is reset as a whole
/// when a persisted database has another version.
pub const SCHEMA_VERSION: i64 = 1;
const MAX_DISCOVERY_EVIDENCE_BYTES: usize = 2048;
const MAX_ATTEMPT_DIAGNOSTIC_BYTES: usize = 256 * 1024;

/// Resource family attached to immutable capture attempts. It deliberately
/// mirrors the manifest's narrow page/asset split so the latest-state and
/// history surfaces can be joined without a translation layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureAttemptKind {
    Page,
    Asset,
}

impl CaptureAttemptKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Page => "page",
            Self::Asset => "asset",
        }
    }
}

/// Terminal result of one execution attempt. Scheduler retries are retained
/// as their own terminal rows rather than overwriting the preceding failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureAttemptOutcome {
    Success,
    Retry,
    Failed,
    Skipped,
    Rejected,
}

/// The terminal state of one offline replay. A verifier records one row for
/// every page it considered rather than mutating the capture attempt that
/// supplied the source fingerprint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerificationPageStatus {
    Passed,
    Failed,
    Skipped,
}

impl VerificationPageStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Passed => "passed",
            Self::Failed => "failed",
            Self::Skipped => "skipped",
        }
    }
}

/// Stable primary categories for replay failures. Detailed diagnostics retain
/// all observed causes when a page has more than one problem.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerificationFailureKind {
    SourceFingerprintMissing,
    OfflineLoad,
    ExternalRequest,
    LocalResource,
    VisibleContentLoss,
}

impl VerificationFailureKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SourceFingerprintMissing => "source_fingerprint_missing",
            Self::OfflineLoad => "offline_load",
            Self::ExternalRequest => "external_request",
            Self::LocalResource => "local_resource",
            Self::VisibleContentLoss => "visible_content_loss",
        }
    }
}

impl CaptureAttemptOutcome {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Success => "success",
            Self::Retry => "retry",
            Self::Failed => "failed",
            Self::Skipped => "skipped",
            Self::Rejected => "rejected",
        }
    }
}

/// Stable, bounded fields written when a capture attempt begins. Browser
/// provenance is stored separately and referenced by its crawl-local row ID.
pub struct CaptureAttemptStart<'a> {
    pub kind: CaptureAttemptKind,
    pub key: &'a str,
    pub url: &'a str,
    pub browser_session_id: Option<i64>,
    pub capture_policy_hash: &'a str,
    /// Stable hash of grab's resolved generic/platform/site/CLI policy.
    pub site_policy_hash: &'a str,
    /// Compact, deterministic JSON of contributor IDs and contribution hashes.
    pub policy_contributors_json: &'a str,
}

/// The immutable terminal facts for a capture attempt. Structured diagnostic
/// payloads are already JSON produced by the capture layer; this state module
/// bounds them before persistence so a hostile document cannot bloat state.db.
pub struct CaptureAttemptFinish<'a> {
    pub outcome: CaptureAttemptOutcome,
    pub final_url: &'a str,
    pub http_status: Option<u16>,
    pub content_type: &'a str,
    pub content_length: Option<u64>,
    pub content_hash: &'a str,
    pub failure_kind: &'a str,
    pub failure_reason: &'a str,
    pub readiness_termination: &'a str,
    pub readiness_json: &'a str,
    pub stage_timings_json: &'a str,
    pub hook_results_json: &'a str,
    pub fingerprint_json: &'a str,
    pub network_observations_truncated: bool,
    pub classifier_id: &'a str,
    pub classification_decision: &'a str,
}

impl<'a> CaptureAttemptFinish<'a> {
    pub fn success(
        final_url: &'a str,
        content_type: &'a str,
        content_length: Option<u64>,
        content_hash: &'a str,
    ) -> Self {
        Self {
            outcome: CaptureAttemptOutcome::Success,
            final_url,
            http_status: Some(200),
            content_type,
            content_length,
            content_hash,
            failure_kind: "",
            failure_reason: "",
            readiness_termination: "",
            readiness_json: "",
            stage_timings_json: "",
            hook_results_json: "",
            fingerprint_json: "",
            network_observations_truncated: false,
            classifier_id: "",
            classification_decision: "",
        }
    }
}

/// Metadata-only resource observation retained beneath an attempt. Response
/// bytes continue to be owned by the capture cache and mirror writer; evidence
/// stores just enough to explain why a resource did or did not materialize.
pub struct CaptureAttemptResource<'a> {
    pub resource_url: &'a str,
    pub canonical_key: &'a str,
    pub resource_kind: &'a str,
    pub outcome: &'a str,
    pub http_status: Option<u16>,
    pub content_type: &'a str,
    pub content_length: Option<u64>,
    pub content_hash: &'a str,
    pub local_path: &'a str,
    pub failed: bool,
    pub failure_reason: &'a str,
    pub from_cache: bool,
    pub body_collected: bool,
}

pub struct ResourceMeta<'a> {
    pub local_path: &'a str,
    pub content_type: &'a str,
    pub content_length: Option<u64>,
    pub content_hash: &'a str,
    pub etag: Option<&'a str>,
    pub last_modified: Option<&'a str>,
}

/// Non-secret, canonical identity for one crawl invocation. The snapshot is
/// intentionally supplied by `Config` rather than derived from `Debug`, so
/// credentials and machine-local cookie contents cannot leak into state.db.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrawlRunProvenance {
    pub package_version: String,
    pub config_hash: String,
    pub config_snapshot: String,
    pub seed_origin: String,
}

impl CrawlRunProvenance {
    pub fn empty() -> Self {
        Self {
            package_version: String::new(),
            config_hash: String::new(),
            config_snapshot: String::new(),
            seed_origin: String::new(),
        }
    }
}

/// A terminal manifest resource made available to the narrow finalization
/// stage. Finalization deliberately queries this audit surface instead of
/// rediscovering files by walking the mirror.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapturedResource {
    pub kind: String,
    pub key: String,
    pub local_path: String,
    pub content_type: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BodyOmissionRecord {
    pub url: String,
    pub asset_key: String,
    pub resource_type: String,
    pub reason: String,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OmittedBodyRow {
    pub page_key: String,
    pub url: String,
    pub resource_type: String,
    pub reason: String,
    pub detail: String,
    pub asset_status: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OmittedBodies {
    pub rows: Vec<OmittedBodyRow>,
    pub pages_assessed: i64,
    pub pages_visited: i64,
    pub pages_truncated: i64,
}

/// Current asset facts copied into the terminal immutable attempt after the
/// mirror writer has published bytes. The manifest remains the current-state
/// materialization; this narrow read avoids duplicating file/hash logic in
/// each asset source path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetAttemptEvidence {
    pub status: String,
    pub final_url: String,
    pub content_type: String,
    pub content_length: Option<u64>,
    pub content_hash: String,
    pub http_status: Option<u16>,
    pub failure_kind: String,
    pub failure_reason: String,
}

pub struct Seen {
    db: Mutex<Connection>,
    max_attempts: u32,
    run_id: Mutex<Option<i64>>,
}

impl Seen {
    pub fn new(max_attempts: u32) -> Self {
        let conn = Connection::open_in_memory().expect("sqlite in-memory");
        init_schema(&conn).expect("sqlite schema");
        Seen {
            db: Mutex::new(conn),
            max_attempts,
            run_id: Mutex::new(None),
        }
    }

    pub fn begin_run(&self, mode: &str) -> Result<(), String> {
        self.begin_run_with_provenance(mode, &CrawlRunProvenance::empty())
    }

    pub fn begin_run_with_provenance(
        &self,
        mode: &str,
        provenance: &CrawlRunProvenance,
    ) -> Result<(), String> {
        let id = {
            let db = self.db.lock().unwrap();
            db.execute(
                "UPDATE crawl_runs SET status='interrupted', termination_reason='abandoned',
                 finished_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE status='running'",
                [],
            )
            .map_err(|e| format!("close abandoned crawl runs: {e}"))?;
            db.execute(
                "INSERT INTO crawl_runs(
                    mode,max_attempts,package_version,config_hash,config_snapshot,seed_origin
                 ) VALUES(?1,?2,?3,?4,?5,?6)",
                rusqlite::params![
                    mode,
                    self.max_attempts,
                    provenance.package_version,
                    provenance.config_hash,
                    provenance.config_snapshot,
                    provenance.seed_origin,
                ],
            )
            .map_err(|e| format!("record crawl start: {e}"))?;
            db.last_insert_rowid()
        };
        *self.run_id.lock().unwrap() = Some(id);
        Ok(())
    }

    /// Store one immutable browser-generation snapshot for the current run.
    /// This receives a snapshot already captured by shadowdriver at process
    /// startup or replacement; it never asks Chromium for provenance itself.
    pub fn record_browser_session(
        &self,
        provenance: &shadowdriver::BrowserSessionProvenance,
    ) -> Result<i64, String> {
        let run_id = self.current_run_id()?;
        self.record_browser_session_owned(provenance, Some(run_id), None)
    }

    /// Store the Chromium provenance used for an offline replay. Replay owns
    /// a separate browser process from the source crawl, so its snapshot is
    /// linked to `verification_runs`, never retrofitted into a crawl row.
    pub fn record_verification_browser_session(
        &self,
        verification_run_id: i64,
        provenance: &shadowdriver::BrowserSessionProvenance,
    ) -> Result<i64, String> {
        self.record_browser_session_owned(provenance, None, Some(verification_run_id))
    }

    fn record_browser_session_owned(
        &self,
        provenance: &shadowdriver::BrowserSessionProvenance,
        run_id: Option<i64>,
        verification_run_id: Option<i64>,
    ) -> Result<i64, String> {
        debug_assert!(run_id.is_some() ^ verification_run_id.is_some());
        let mut db = self.db.lock().unwrap();
        let tx = db
            .transaction()
            .map_err(|error| format!("begin browser-session record: {error}"))?;
        tx.execute(
            "INSERT OR IGNORE INTO browser_sessions(
                run_id,generation,product,revision,protocol_version,user_agent,js_version,
                headless,viewport_width,viewport_height,locale,timezone,
                launch_policy_hash,capture_build_hash,verification_run_id
             ) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15)",
            rusqlite::params![
                run_id,
                provenance.generation as i64,
                provenance.product,
                provenance.revision,
                provenance.protocol_version,
                provenance.user_agent,
                provenance.js_version,
                if provenance.headless { 1_i64 } else { 0_i64 },
                provenance.viewport_width as i64,
                provenance.viewport_height as i64,
                provenance.locale.as_deref().unwrap_or(""),
                provenance.timezone.as_deref().unwrap_or(""),
                provenance.launch_policy_hash,
                provenance.capture_build_hash,
                verification_run_id,
            ],
        )
        .map_err(|error| format!("insert browser session: {error}"))?;
        let session_id = tx
            .query_row(
                "SELECT id FROM browser_sessions
                 WHERE run_id IS ?1 AND verification_run_id IS ?2 AND generation=?3",
                rusqlite::params![run_id, verification_run_id, provenance.generation as i64],
                |row| row.get(0),
            )
            .map_err(|error| format!("load browser session: {error}"))?;
        for extension in &provenance.extensions {
            tx.execute(
                "INSERT OR IGNORE INTO browser_extensions(
                    browser_session_id,extension_key,manifest_version,name,version,content_hash,enabled
                 ) VALUES(?1,?2,?3,?4,?5,?6,1)",
                rusqlite::params![
                    session_id,
                    extension.content_hash,
                    extension.manifest_version as i64,
                    extension.name,
                    extension.version,
                    extension.content_hash,
                ],
            )
            .map_err(|error| format!("insert browser extension: {error}"))?;
        }
        for extension_id in &provenance.observed_extension_ids {
            tx.execute(
                "INSERT OR IGNORE INTO browser_observed_extension_ids(browser_session_id,extension_id)
                 VALUES(?1,?2)",
                rusqlite::params![session_id, extension_id],
            )
            .map_err(|error| format!("insert observed extension id: {error}"))?;
        }
        for component in &provenance.capture_components {
            tx.execute(
                "INSERT OR IGNORE INTO browser_capture_components(
                    browser_session_id,component_name,component_hash
                 ) VALUES(?1,?2,?3)",
                rusqlite::params![session_id, component.name, component.content_hash],
            )
            .map_err(|error| format!("insert capture component: {error}"))?;
        }
        tx.commit()
            .map_err(|error| format!("commit browser-session record: {error}"))?;
        Ok(session_id)
    }

    /// Start a new append-only attempt. The database mutex makes allocation of
    /// its crawl-local attempt index atomic even while page workers overlap.
    pub fn begin_capture_attempt(&self, attempt: CaptureAttemptStart<'_>) -> Result<i64, String> {
        let run_id = self.current_run_id()?;
        let db = self.db.lock().unwrap();
        let attempt_index: i64 = db
            .query_row(
                "SELECT COALESCE(MAX(attempt_index), 0) + 1
                 FROM capture_attempts WHERE run_id=?1 AND kind=?2 AND key=?3",
                rusqlite::params![run_id, attempt.kind.as_str(), attempt.key],
                |row| row.get(0),
            )
            .map_err(|error| format!("allocate attempt index: {error}"))?;
        db.execute(
            "INSERT INTO capture_attempts(
                run_id,kind,key,url,attempt_index,browser_session_id,capture_policy_hash,
                site_policy_hash,policy_contributors_json
             ) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            rusqlite::params![
                run_id,
                attempt.kind.as_str(),
                attempt.key,
                attempt.url,
                attempt_index,
                attempt.browser_session_id,
                bounded_evidence_text(attempt.capture_policy_hash, 256),
                bounded_evidence_text(attempt.site_policy_hash, 256),
                bounded_evidence_text(
                    attempt.policy_contributors_json,
                    MAX_ATTEMPT_DIAGNOSTIC_BYTES
                ),
            ],
        )
        .map_err(|error| format!("begin capture attempt: {error}"))?;
        Ok(db.last_insert_rowid())
    }

    /// Attach the browser generation observed by a render before the attempt
    /// is finalized. This is deliberately permitted only on an open row: the
    /// final immutable record always has the actual render generation rather
    /// than a potentially stale generation sampled before execution.
    pub fn set_capture_attempt_browser_session(
        &self,
        attempt_id: i64,
        browser_session_id: i64,
    ) -> Result<(), String> {
        let db = self.db.lock().unwrap();
        let changed = db
            .execute(
                "UPDATE capture_attempts SET browser_session_id=?2
                 WHERE id=?1 AND finished_at IS NULL",
                rusqlite::params![attempt_id, browser_session_id],
            )
            .map_err(|error| format!("attach attempt browser session: {error}"))?;
        if changed != 1 {
            return Err(format!(
                "capture attempt {attempt_id} was already finalized or is missing"
            ));
        }
        Ok(())
    }

    /// Update the policy identity while the row is open. Detailed render
    /// policies are resolved immediately before execution, so the finalized
    /// hash must come from the renderer rather than a guessed scheduler value.
    pub fn set_capture_attempt_policy_hash(
        &self,
        attempt_id: i64,
        capture_policy_hash: &str,
    ) -> Result<(), String> {
        let db = self.db.lock().unwrap();
        let changed = db
            .execute(
                "UPDATE capture_attempts SET capture_policy_hash=?2
                 WHERE id=?1 AND finished_at IS NULL",
                rusqlite::params![attempt_id, bounded_evidence_text(capture_policy_hash, 256)],
            )
            .map_err(|error| format!("attach attempt policy hash: {error}"))?;
        if changed != 1 {
            return Err(format!(
                "capture attempt {attempt_id} was already finalized or is missing"
            ));
        }
        Ok(())
    }

    /// Finalize an attempt exactly once. Any second finalization is rejected
    /// rather than rewriting historical evidence.
    pub fn finish_capture_attempt(
        &self,
        attempt_id: i64,
        finish: CaptureAttemptFinish<'_>,
    ) -> Result<(), String> {
        let db = self.db.lock().unwrap();
        let changed = db
            .execute(
                "UPDATE capture_attempts SET
                    finished_at=strftime('%Y-%m-%dT%H:%M:%fZ','now'), outcome=?2,
                    final_url=?3,http_status=?4,content_type=?5,content_length=?6,content_hash=?7,
                    failure_kind=?8,failure_reason=?9,readiness_termination=?10,readiness_json=?11,
                    stage_timings_json=?12,hook_results_json=?13,fingerprint_json=?14,
                    network_observations_truncated=?15,classifier_id=?16,
                    classification_decision=?17
                 WHERE id=?1 AND finished_at IS NULL",
                rusqlite::params![
                    attempt_id,
                    finish.outcome.as_str(),
                    bounded_evidence_text(finish.final_url, MAX_DISCOVERY_EVIDENCE_BYTES),
                    finish.http_status.map(i64::from),
                    bounded_evidence_text(finish.content_type, 256),
                    finish.content_length.map(|value| value as i64),
                    bounded_evidence_text(finish.content_hash, 256),
                    bounded_evidence_text(finish.failure_kind, 128),
                    bounded_evidence_text(finish.failure_reason, MAX_DISCOVERY_EVIDENCE_BYTES),
                    bounded_evidence_text(finish.readiness_termination, 128),
                    bounded_evidence_text(finish.readiness_json, MAX_ATTEMPT_DIAGNOSTIC_BYTES),
                    bounded_evidence_text(finish.stage_timings_json, MAX_ATTEMPT_DIAGNOSTIC_BYTES),
                    bounded_evidence_text(finish.hook_results_json, MAX_ATTEMPT_DIAGNOSTIC_BYTES),
                    bounded_evidence_text(finish.fingerprint_json, MAX_ATTEMPT_DIAGNOSTIC_BYTES),
                    if finish.network_observations_truncated {
                        1_i64
                    } else {
                        0_i64
                    },
                    bounded_evidence_text(finish.classifier_id, 128),
                    bounded_evidence_text(finish.classification_decision, 128),
                ],
            )
            .map_err(|error| format!("finish capture attempt: {error}"))?;
        if changed != 1 {
            return Err(format!(
                "capture attempt {attempt_id} was already finalized or is missing"
            ));
        }
        Ok(())
    }

    /// Make the latest-state manifest point at an immutable attempt after its
    /// normal terminal state has been materialized.
    pub fn set_manifest_latest_attempt(
        &self,
        kind: CaptureAttemptKind,
        key: &str,
        attempt_id: i64,
    ) -> Result<(), String> {
        let db = self.db.lock().unwrap();
        db.execute(
            "UPDATE capture_manifest SET latest_attempt_id=?3,
             updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE kind=?1 AND key=?2",
            rusqlite::params![kind.as_str(), key, attempt_id],
        )
        .map_err(|error| format!("link manifest attempt: {error}"))?;
        Ok(())
    }

    pub fn record_attempt_resource(
        &self,
        attempt_id: i64,
        resource: CaptureAttemptResource<'_>,
    ) -> Result<(), String> {
        let db = self.db.lock().unwrap();
        db.execute(
            "INSERT OR REPLACE INTO capture_attempt_resources(
                capture_attempt_id,resource_url,canonical_key,resource_kind,outcome,http_status,
                content_type,content_length,content_hash,local_path,failed,failure_reason,
                from_cache,body_collected
             ) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)",
            rusqlite::params![
                attempt_id,
                bounded_evidence_text(resource.resource_url, MAX_DISCOVERY_EVIDENCE_BYTES),
                bounded_evidence_text(resource.canonical_key, MAX_DISCOVERY_EVIDENCE_BYTES),
                bounded_evidence_text(resource.resource_kind, 128),
                bounded_evidence_text(resource.outcome, 128),
                resource.http_status.map(i64::from),
                bounded_evidence_text(resource.content_type, 256),
                resource.content_length.map(|value| value as i64),
                bounded_evidence_text(resource.content_hash, 256),
                bounded_evidence_text(resource.local_path, MAX_DISCOVERY_EVIDENCE_BYTES),
                if resource.failed { 1_i64 } else { 0_i64 },
                bounded_evidence_text(resource.failure_reason, MAX_DISCOVERY_EVIDENCE_BYTES),
                if resource.from_cache { 1_i64 } else { 0_i64 },
                if resource.body_collected {
                    1_i64
                } else {
                    0_i64
                },
            ],
        )
        .map_err(|error| format!("record attempt resource: {error}"))?;
        Ok(())
    }

    pub fn finish_run(&self, progress: &Progress) -> Result<(), String> {
        let Some(id) = *self.run_id.lock().unwrap() else {
            return Ok(());
        };
        let db = self.db.lock().unwrap();
        db.execute(
            "UPDATE crawl_runs SET finished_at=strftime('%Y-%m-%dT%H:%M:%fZ','now'),
             status='completed', pages=?2, assets=?3, page_errors=?4,
             asset_errors=?5, skipped=?6 WHERE id=?1",
            rusqlite::params![
                id,
                progress.pages,
                progress.assets,
                progress.page_errors,
                progress.asset_errors,
                progress.skipped,
            ],
        )
        .map_err(|e| format!("record crawl completion: {e}"))?;
        Ok(())
    }

    /// Close the current run deliberately without claiming its mirror is
    /// complete. Scheduler rows are left untouched so `open()` can resume
    /// unseen work on the next run.
    pub fn interrupt_run(&self, progress: &Progress, termination_reason: &str) -> Result<(), String> {
        let Some(id) = *self.run_id.lock().unwrap() else {
            return Ok(());
        };
        let db = self.db.lock().unwrap();
        db.execute(
            "UPDATE crawl_runs SET finished_at=strftime('%Y-%m-%dT%H:%M:%fZ','now'),
             status='interrupted', termination_reason=?2, pages=?3, assets=?4,
             page_errors=?5, asset_errors=?6, skipped=?7 WHERE id=?1",
            rusqlite::params![
                id,
                bounded_evidence_text(termination_reason, 128),
                progress.pages,
                progress.assets,
                progress.page_errors,
                progress.asset_errors,
                progress.skipped,
            ],
        )
        .map_err(|e| format!("record interrupted crawl: {e}"))?;
        Ok(())
    }

    /// A cooperative shutdown may drop an in-flight render or download while
    /// it owns an append-only attempt row. Finalize every such row together so
    /// evidence never presents an intentional bounded run as still active.
    pub fn interrupt_open_capture_attempts(&self, termination_reason: &str) -> Result<usize, String> {
        let Some(run_id) = *self.run_id.lock().unwrap() else {
            return Ok(0);
        };
        let db = self.db.lock().unwrap();
        db.execute(
            "UPDATE capture_attempts SET finished_at=strftime('%Y-%m-%dT%H:%M:%fZ','now'),
             outcome='retry', failure_kind=?2, failure_reason=?2
             WHERE run_id=?1 AND finished_at IS NULL",
            rusqlite::params![run_id, bounded_evidence_text(termination_reason, 128)],
        )
        .map_err(|error| format!("close interrupted capture attempts: {error}"))
    }

    /// Begin an append-only replay verification. Source capture rows remain
    /// immutable; this run only links to them through page keys and compact
    /// replay diagnostics.
    pub fn begin_verification_run(&self, verifier_version: &str) -> Result<i64, String> {
        let db = self.db.lock().unwrap();
        db.execute(
            "UPDATE verification_runs SET status='failed',
             finished_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE status='running'",
            [],
        )
        .map_err(|error| format!("close abandoned verification runs: {error}"))?;
        db.execute(
            "INSERT INTO verification_runs(verifier_version) VALUES(?1)",
            [bounded_evidence_text(verifier_version, 256)],
        )
        .map_err(|error| format!("begin verification run: {error}"))?;
        Ok(db.last_insert_rowid())
    }

    pub fn set_verification_browser_session(
        &self,
        verification_run_id: i64,
        browser_session_id: i64,
    ) -> Result<(), String> {
        let db = self.db.lock().unwrap();
        let changed = db
            .execute(
                "UPDATE verification_runs SET browser_session_id=?2
                 WHERE id=?1 AND status='running'",
                rusqlite::params![verification_run_id, browser_session_id],
            )
            .map_err(|error| format!("link verification browser session: {error}"))?;
        if changed != 1 {
            return Err(format!(
                "verification run {verification_run_id} is not running or is missing"
            ));
        }
        Ok(())
    }

    pub fn record_verification_page(
        &self,
        verification_run_id: i64,
        page_key: &str,
        url: &str,
        local_path: &str,
        status: VerificationPageStatus,
        failure_kind: Option<VerificationFailureKind>,
        failure_reason: &str,
        diagnostics_json: &str,
    ) -> Result<(), String> {
        let db = self.db.lock().unwrap();
        db.execute(
            "INSERT INTO verification_pages(
                verification_run_id,page_key,url,local_path,status,failure_kind,failure_reason,diagnostics_json
             ) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)
             ON CONFLICT(verification_run_id,page_key) DO UPDATE SET
                status=excluded.status,failure_kind=excluded.failure_kind,
                failure_reason=excluded.failure_reason,diagnostics_json=excluded.diagnostics_json,
                verified_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')",
            rusqlite::params![
                verification_run_id,
                bounded_evidence_text(page_key, MAX_DISCOVERY_EVIDENCE_BYTES),
                bounded_evidence_text(url, MAX_DISCOVERY_EVIDENCE_BYTES),
                bounded_evidence_text(local_path, MAX_DISCOVERY_EVIDENCE_BYTES),
                status.as_str(),
                failure_kind.map(VerificationFailureKind::as_str).unwrap_or(""),
                bounded_evidence_text(failure_reason, MAX_DISCOVERY_EVIDENCE_BYTES),
                bounded_evidence_text(diagnostics_json, MAX_ATTEMPT_DIAGNOSTIC_BYTES),
            ],
        )
        .map_err(|error| format!("record verification page: {error}"))?;
        Ok(())
    }

    pub fn finish_verification_run(
        &self,
        verification_run_id: i64,
        pages_checked: usize,
        pages_passed: usize,
        pages_failed: usize,
    ) -> Result<(), String> {
        let db = self.db.lock().unwrap();
        let status = if pages_failed == 0 {
            "completed"
        } else {
            "failed"
        };
        let changed = db
            .execute(
                "UPDATE verification_runs SET status=?2,
                 finished_at=strftime('%Y-%m-%dT%H:%M:%fZ','now'),
                 pages_checked=?3,pages_passed=?4,pages_failed=?5
                 WHERE id=?1 AND status='running'",
                rusqlite::params![
                    verification_run_id,
                    status,
                    pages_checked as i64,
                    pages_passed as i64,
                    pages_failed as i64,
                ],
            )
            .map_err(|error| format!("finish verification run: {error}"))?;
        if changed != 1 {
            return Err(format!(
                "verification run {verification_run_id} is not running or is missing"
            ));
        }
        Ok(())
    }

    fn current_run_id(&self) -> Result<i64, String> {
        (*self.run_id.lock().unwrap())
            .ok_or_else(|| "capture evidence requires an active crawl run".to_owned())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record_discovery(
        &self,
        kind: &str,
        key: &str,
        url: &str,
        depth: Option<usize>,
        source: &str,
        source_url: &str,
        accepted: bool,
        reason: &str,
    ) {
        let Some(run_id) = *self.run_id.lock().unwrap() else {
            return;
        };
        let db = self.db.lock().unwrap();
        let raw_url = bounded_evidence_text(url, MAX_DISCOVERY_EVIDENCE_BYTES);
        let canonical_key = bounded_evidence_text(key, MAX_DISCOVERY_EVIDENCE_BYTES);
        let source_url = bounded_evidence_text(source_url, MAX_DISCOVERY_EVIDENCE_BYTES);
        let discovery_source = bounded_evidence_text(source, 128);
        let reason = bounded_evidence_text(reason, 128);
        let _ = depth;
        let _ = db.execute(
            "INSERT INTO discovery_events(
                run_id,kind,raw_url,canonical_key,source_url,discovery_source,accepted,reason
             ) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)
             ON CONFLICT(
                run_id,kind,canonical_key,accepted,reason,policy_id
             ) DO UPDATE SET occurrences=occurrences+1,
                           last_seen_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')",
            rusqlite::params![
                run_id,
                kind,
                raw_url,
                canonical_key,
                source_url,
                discovery_source,
                if accepted { 1_i64 } else { 0_i64 },
                reason,
            ],
        );
    }

    /// Preserve the rendered marker that selected a compiled platform policy.
    /// This is evidence, not a hostname guess: a custom-domain page can show
    /// exactly why its later attempts used a platform contributor.
    pub fn record_platform_detection(
        &self,
        page_key: &str,
        host: &str,
        platform: &str,
        detector_id: &str,
        evidence: &str,
        seed_recaptured: bool,
    ) {
        let Some(run_id) = *self.run_id.lock().unwrap() else {
            return;
        };
        let db = self.db.lock().unwrap();
        let _ = db.execute(
            "INSERT INTO platform_detections(
                run_id,page_key,host,platform,detector_id,evidence,seed_recaptured
             ) VALUES(?1,?2,?3,?4,?5,?6,?7)
             ON CONFLICT(run_id,page_key,platform,detector_id) DO UPDATE SET
                evidence=excluded.evidence,seed_recaptured=excluded.seed_recaptured",
            rusqlite::params![
                run_id,
                bounded_evidence_text(page_key, MAX_DISCOVERY_EVIDENCE_BYTES),
                bounded_evidence_text(host, 256),
                bounded_evidence_text(platform, 128),
                bounded_evidence_text(detector_id, 256),
                bounded_evidence_text(evidence, MAX_DISCOVERY_EVIDENCE_BYTES),
                if seed_recaptured { 1_i64 } else { 0_i64 },
            ],
        );
    }

    pub fn offer_pages_bulk(&self, entries: &[PageOffer]) -> Result<Vec<usize>, String> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction().map_err(|e| e.to_string())?;
        let mut accepted = Vec::with_capacity(entries.len());
        for (index, entry) in entries.iter().enumerate() {
            let reactivated = tx
                .execute(
                    "UPDATE pages SET status='seen', url=?2, depth=?3, referer=?4, discovery_source=?5 \
                     WHERE key=?1 AND status='retry'",
                    rusqlite::params![
                        entry.key,
                        entry.url,
                        entry.depth as i64,
                        entry.referer,
                        entry.discovery_source,
                    ],
                )
                .map_err(|e| e.to_string())?;
            let inserted = if reactivated > 0 {
                true
            } else {
                tx.execute(
                    "INSERT OR IGNORE INTO pages(
                         key,url,status,attempts,depth,referer,discovery_source
                     ) VALUES(?1,?2,'seen',0,?3,?4,?5)",
                    rusqlite::params![
                        entry.key,
                        entry.url,
                        entry.depth as i64,
                        entry.referer,
                        entry.discovery_source,
                    ],
                )
                .map_err(|e| e.to_string())?
                    > 0
            };
            if inserted {
                accepted.push(index);
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(accepted)
    }

    pub fn offer(&self, key: &str) -> bool {
        self.offer_page(key, "", 0, "", "")
    }

    pub fn restore_pages(
        &self,
        entries: &[PageResumeEntry],
    ) -> Result<Vec<PageResumeEntry>, String> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction().map_err(|e| e.to_string())?;
        let mut restored = Vec::with_capacity(entries.len());
        for entry in entries {
            let key = &entry.url;
            let inserted = tx
                .execute(
                    "INSERT OR IGNORE INTO pages(key,url,status,attempts,depth,referer,discovery_source) \
                     VALUES(?1,?2,'seen',0,?3,?4,'resume')",
                    rusqlite::params![key, entry.url, entry.depth as i64, entry.referer],
                )
                .map_err(|e| e.to_string())?;
            if inserted == 0 {
                continue;
            }
            restored.push(entry.clone());
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(restored)
    }

    pub fn offer_page(
        &self,
        key: &str,
        url_str: &str,
        depth: usize,
        referer: &str,
        discovery_source: &str,
    ) -> bool {
        let db = self.db.lock().unwrap();
        // Re-activate rows that failed_entries() tagged for cross-resume retry.
        // Within-session 'failed' rows are NOT re-activated — the page was just
        // attempted and should not be retried in the same session.
        let reactivated = db
            .execute(
                "UPDATE pages SET status='seen', url=?2, depth=?3, referer=?4, discovery_source=?5 WHERE key=?1 AND status='retry'",
                rusqlite::params![key, url_str, depth as i64, referer, discovery_source],
            )
            .unwrap_or(0);
        if reactivated > 0 {
            return true;
        }
        let exists: bool = db
            .query_row("SELECT 1 FROM pages WHERE key=?1", [key], |_| Ok(()))
            .is_ok();
        if exists {
            return false;
        }
        db.execute(
            "INSERT INTO pages(key,url,status,attempts,depth,referer,discovery_source) VALUES(?1,?2,'seen',0,?3,?4,?5)",
            rusqlite::params![key, url_str, depth as i64, referer, discovery_source],
        )
        .ok();
        true
    }

    pub fn mark_visited(&self, key: &str) -> Result<(), String> {
        self.mark_visited_meta(
            key,
            "",
            ResourceMeta {
                local_path: "",
                content_type: "",
                content_length: None,
                content_hash: "",
                etag: None,
                last_modified: None,
            },
        )
    }

    pub fn mark_visited_meta(
        &self,
        key: &str,
        final_url: &str,
        meta: ResourceMeta,
    ) -> Result<(), String> {
        let mut db = self.db.lock().unwrap();
        let tx = db
            .transaction()
            .map_err(|error| format!("mark visited: {error}"))?;
        tx.execute(
            "INSERT INTO pages(key,url,status,local_path,final_url,content_type,content_length,etag,last_modified) \
             VALUES(?1,'','visited',?2,?3,?4,?5,?6,?7) \
             ON CONFLICT(key) DO UPDATE SET status='visited', local_path=excluded.local_path, \
             final_url=excluded.final_url, content_type=excluded.content_type, \
             content_length=excluded.content_length, etag=excluded.etag, last_modified=excluded.last_modified",
            rusqlite::params![
                key,
                meta.local_path,
                final_url,
                meta.content_type,
                meta.content_length.map(|n| n as i64),
                meta.etag.unwrap_or(""),
                meta.last_modified.unwrap_or("")
            ],
        )
        .map_err(|error| format!("mark visited: {error}"))?;
        let ctx = page_context(&tx, key);
        upsert_manifest(
            &tx,
            ManifestUpdate {
                kind: "page",
                key,
                url: &ctx.url,
                final_url,
                local_path: meta.local_path,
                status: "visited",
                referer: &ctx.referer,
                discovery_source: &ctx.discovery_source,
                depth: Some(ctx.depth),
                attempts: None,
                content_type: meta.content_type,
                content_length: meta.content_length,
                content_hash: meta.content_hash,
                etag: meta.etag.unwrap_or(""),
                last_modified: meta.last_modified.unwrap_or(""),
                http_status: Some(200),
                render_backend: "browser",
                failure_kind: "",
                failure_reason: "",
            },
        )
        .map_err(|error| format!("upsert manifest: {error}"))?;
        tx.commit().map_err(|error| format!("mark visited: {error}"))?;
        Ok(())
    }

    pub fn prepare_update(&self) -> Vec<PageResumeEntry> {
        let mut db = self.db.lock().unwrap();
        let mut stmt = db
            .prepare(
                "SELECT key, url, depth, referer FROM pages \
                 WHERE status='not_found' OR \
                       (status='visited' AND content_type LIKE 'text/html%')",
            )
            .unwrap();
        let entries: Vec<(String, PageResumeEntry)> = stmt
            .query_map([], |row| {
                let key: String = row.get(0)?;
                Ok((
                    key,
                    PageResumeEntry {
                        url: row.get(1)?,
                        depth: row.get::<_, i64>(2)?.max(0) as usize,
                        referer: row.get(3)?,
                    },
                ))
            })
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        drop(stmt);
        let tx = match db.transaction() {
            Ok(tx) => tx,
            Err(_) => return entries.into_iter().map(|(_, entry)| entry).collect(),
        };
        for (key, _) in &entries {
            tx.execute(
                "UPDATE pages SET status='seen' WHERE key=?1",
                [key],
            )
            .ok();
            tx.execute(
                "UPDATE capture_manifest SET status='seen', \
                 updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') \
                 WHERE kind='page' AND key=?1",
                [key],
            )
            .ok();
        }
        tx.commit().ok();
        entries.into_iter().map(|(_, entry)| entry).collect()
    }

    pub fn prepare_asset_update(&self) -> Vec<AssetResumeEntry> {
        let mut db = self.db.lock().unwrap();
        let mut stmt = db
            .prepare("SELECT key, url, referer FROM assets WHERE status='done'")
            .unwrap();
        let entries: Vec<(String, AssetResumeEntry)> = stmt
            .query_map([], |row| {
                let key: String = row.get(0)?;
                Ok((
                    key,
                    AssetResumeEntry {
                        url: row.get(1)?,
                        referer: row.get(2)?,
                    },
                ))
            })
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        drop(stmt);
        let tx = match db.transaction() {
            Ok(tx) => tx,
            Err(_) => return entries.into_iter().map(|(_, entry)| entry).collect(),
        };
        for (key, _) in &entries {
            tx.execute("UPDATE assets SET status='seen' WHERE key=?1", [key])
                .ok();
            tx.execute(
                "UPDATE capture_manifest SET status='seen', discovery_source='full-update', \
                 updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') \
                 WHERE kind='asset' AND key=?1",
                [key],
            )
            .ok();
        }
        tx.commit().ok();
        entries.into_iter().map(|(_, entry)| entry).collect()
    }

    pub fn prepare_asset_for_update(
        &self,
        key: &str,
        url_str: &str,
        referer: &str,
        discovery_source: &str,
    ) -> bool {
        let db = self.db.lock().unwrap();
        let updated = db
            .execute(
                "UPDATE assets SET status='seen', url=?2, referer=?3, discovery_source=?4 \
                 WHERE key=?1 AND status='done'",
                rusqlite::params![key, url_str, referer, discovery_source],
            )
            .unwrap_or(0);
        if updated == 0 {
            return false;
        }
        db.execute(
            "UPDATE capture_manifest SET status='seen', url=?2, referer=?3, \
             discovery_source=?4, updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') \
             WHERE kind='asset' AND key=?1",
            rusqlite::params![key, url_str, referer, discovery_source],
        )
        .ok();
        true
    }

    pub fn mark_asset_reused(&self, key: &str, url_str: &str, referer: &str, local_path: &str) {
        let db = self.db.lock().unwrap();
        db.execute(
            "INSERT INTO assets(key,url,referer,discovery_source,status,local_path) \
             VALUES(?1,?2,?3,'update-existing','done',?4) \
             ON CONFLICT(key) DO UPDATE SET status='done', url=excluded.url, \
             referer=excluded.referer, discovery_source=excluded.discovery_source, \
             local_path=excluded.local_path",
            rusqlite::params![key, url_str, referer, local_path],
        )
        .ok();
        upsert_manifest(
            &db,
            ManifestUpdate {
                kind: "asset",
                key,
                url: url_str,
                final_url: url_str,
                local_path,
                status: "done",
                referer,
                discovery_source: "update-existing",
                depth: None,
                attempts: None,
                content_type: "",
                content_length: None,
                content_hash: "",
                etag: "",
                last_modified: "",
                http_status: None,
                render_backend: "",
                failure_kind: "",
                failure_reason: "",
            },
        )
        .ok();
    }

    /// Returns the persisted terminal filename for a resource. This is the
    /// update/resume boundary: finalized WebPs are no longer necessarily at
    /// the source URL's ordinary `urlx::local_path`.
    pub fn asset_local_path(&self, key: &str) -> Option<String> {
        let db = self.db.lock().unwrap();
        db.query_row(
            "SELECT local_path FROM assets WHERE key=?1 AND status='done' AND local_path != ''",
            [key],
            |row| row.get(0),
        )
        .ok()
    }

    pub fn asset_attempt_evidence(&self, key: &str) -> Option<AssetAttemptEvidence> {
        let db = self.db.lock().unwrap();
        db.query_row(
            "SELECT status,final_url,content_type,content_length,content_hash,http_status,
                    failure_kind,failure_reason
             FROM capture_manifest WHERE kind='asset' AND key=?1",
            [key],
            |row| {
                Ok(AssetAttemptEvidence {
                    status: row.get(0)?,
                    final_url: row.get(1)?,
                    content_type: row.get(2)?,
                    content_length: row
                        .get::<_, Option<i64>>(3)?
                        .map(|value| value.max(0) as u64),
                    content_hash: row.get(4)?,
                    http_status: row
                        .get::<_, Option<i64>>(5)?
                        .and_then(|value| u16::try_from(value).ok()),
                    failure_kind: row.get(6)?,
                    failure_reason: row.get(7)?,
                })
            },
        )
        .ok()
    }

    /// Terminal resources described by the capture manifest. The returned
    /// paths are mirror-relative and are the sole candidate inventory used by
    /// finalization.
    pub fn completed_resources(&self) -> Vec<CapturedResource> {
        let db = self.db.lock().unwrap();
        let mut stmt = match db.prepare(
            "SELECT kind,key,local_path,content_type FROM capture_manifest \
             WHERE local_path != '' AND ((kind='page' AND status='visited') \
             OR (kind='asset' AND status='done')) ORDER BY kind,key",
        ) {
            Ok(stmt) => stmt,
            Err(_) => return Vec::new(),
        };
        stmt.query_map([], |row| {
            Ok(CapturedResource {
                kind: row.get(0)?,
                key: row.get(1)?,
                local_path: row.get(2)?,
                content_type: row.get(3)?,
            })
        })
        .map(|rows| rows.filter_map(Result::ok).collect())
        .unwrap_or_default()
    }

    /// Record the final on-disk representation of an asset while retaining its
    /// source URL, referer, and discovery provenance.
    pub fn mark_asset_finalized(&self, key: &str, meta: ResourceMeta<'_>) {
        self.mark_asset_done_meta(key, meta);
    }

    pub fn set_link_set_hash(&self, key: &str, hash: &str) {
        let db = self.db.lock().unwrap();
        db.execute(
            "UPDATE capture_manifest SET link_set_hash=?2, updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') \
             WHERE kind='page' AND key=?1",
            rusqlite::params![key, hash],
        )
        .ok();
    }

    pub fn record_readiness(&self, key: &str, readiness: &shadowdriver::ReadinessSnapshot) {
        let summary = format!(
            "{{\"termination\":\"{}\",\"termination_reason\":\"{}\",\"dom_mutations\":{},\"last_mutation_ms\":{},\"pending_timers\":{},\"pending_intervals\":{},\"pending_idle_callbacks\":{},\"pending_animation_frames\":{},\"pending_network\":{},\"pending_images\":{},\"pending_videos\":{},\"pending_xhr\":{},\"pending_web_sockets\":{},\"pending_event_sources\":{},\"pending_custom_elements\":{},\"pending_fonts\":{},\"pending_microtasks\":{},\"cdp_active_requests\":{},\"cdp_open_streams\":{},\"cdp_seen_requests\":{},\"cdp_request_types\":{},\"lazy_strategies\":{},\"outstanding_lazy_observers\":{},\"active_network\":{},\"policy_changes\":{},\"content_elements\":{},\"control_elements\":{},\"overlay_elements\":{},\"loading_elements\":{},\"decorative_elements\":{},\"network_completed_requests\":{},\"network_failed_requests\":{},\"network_canceled_requests\":{},\"network_redirects\":{},\"navigation_count\":{},\"target_count\":{},\"frame_target_count\":{},\"worker_target_count\":{},\"service_worker_target_count\":{},\"extension_target_count\":{},\"detached_target_count\":{},\"stylesheet_count\":{},\"unreadable_stylesheets\":{},\"hidden_content\":{},\"hidden_content_samples\":{},\"hidden_content_bounds\":{},\"component_finalizations\":{},\"activity_quiet_polls\":{},\"activity_deadline_ms\":{},\"stable_frames\":{},\"layout_shifts\":{},\"visual_capture_count\":{},\"visual_stable\":{},\"visual_width\":{},\"visual_height\":{},\"visual_hashes\":{},\"visual_layout_stable\":{},\"visual_layout_width\":{},\"visual_layout_height\":{},\"stylesheet_order\":{},\"stylesheet_details\":{}}}",
            readiness.termination,
            readiness.termination_reason.as_str(),
            readiness.dom_mutations,
            readiness.last_mutation_ms,
            readiness.pending_timers,
            readiness.pending_intervals,
            readiness.pending_idle_callbacks,
            readiness.pending_animation_frames,
            readiness.pending_network,
            readiness.pending_images,
            readiness.pending_videos,
            readiness.pending_xhr,
            readiness.pending_web_sockets,
            readiness.pending_event_sources,
            readiness.pending_custom_elements,
            readiness.pending_fonts,
            readiness.pending_microtasks,
            readiness.cdp_active_requests,
            readiness.cdp_open_streams,
            readiness.cdp_seen_requests,
            json_string_array(&readiness.cdp_request_types),
            json_string_array(&readiness.lazy_strategies),
            readiness.outstanding_lazy_observers,
            json_active_network_array(&readiness.active_network),
            json_string_array(&readiness.policy_changes),
            readiness.content_elements,
            readiness.control_elements,
            readiness.overlay_elements,
            readiness.loading_elements,
            readiness.decorative_elements,
            readiness.network_completed_requests,
            readiness.network_failed_requests,
            readiness.network_canceled_requests,
            readiness.network_redirects,
            readiness.navigation_count,
            readiness.target_count,
            readiness.frame_target_count,
            readiness.worker_target_count,
            readiness.service_worker_target_count,
            readiness.extension_target_count,
            readiness.detached_target_count,
            readiness.stylesheet_count,
            readiness.unreadable_stylesheets,
            readiness.hidden_content,
            json_string_array(&readiness.hidden_content_samples),
            json_bounds_array(&readiness.hidden_content_bounds),
            readiness.component_finalizations,
            readiness.activity_quiet_polls,
            readiness.activity_deadline_ms,
            readiness.stable_frames,
            readiness.layout_shifts,
            readiness.visual_capture_count,
            readiness.visual_stable,
            readiness.visual_width,
            readiness.visual_height,
            json_string_array(&readiness.visual_hashes),
            readiness.visual_layout_stable,
            readiness.visual_layout_width,
            readiness.visual_layout_height,
            json_string_array(&readiness.stylesheet_order),
            json_stylesheet_array(&readiness.stylesheet_details),
        );
        let db = self.db.lock().unwrap();
        db.execute(
            "UPDATE capture_manifest SET readiness_termination=?2, readiness_json=?3, updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE kind='page' AND key=?1",
            rusqlite::params![key, readiness.termination, summary],
        )
        .ok();
    }

    pub fn page_hashes(&self, key: &str) -> (String, String) {
        let db = self.db.lock().unwrap();
        db.query_row(
            "SELECT content_hash, link_set_hash FROM capture_manifest WHERE kind='page' AND key=?1",
            [key],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap_or_default()
    }

    pub fn mark_failed(&self, key: &str, url_str: &str) {
        self.mark_failed_reason(key, url_str, ErrorKind::PageRender, "");
    }

    pub fn mark_failed_reason(
        &self,
        key: &str,
        url_str: &str,
        failure_kind: ErrorKind,
        failure_reason: &str,
    ) {
        let db = self.db.lock().unwrap();
        db.execute(
            "INSERT INTO pages(key,url,status,attempts) VALUES(?1,?2,'failed',1) \
             ON CONFLICT(key) DO UPDATE SET url=excluded.url, status='failed', \
             attempts = attempts + 1",
            rusqlite::params![key, url_str],
        )
        .ok();
        let ctx = page_context(&db, key);
        upsert_manifest(
            &db,
            ManifestUpdate {
                kind: "page",
                key,
                url: url_str,
                final_url: "",
                local_path: "",
                status: "failed",
                referer: &ctx.referer,
                discovery_source: &ctx.discovery_source,
                depth: Some(ctx.depth),
                attempts: None,
                content_type: "",
                content_length: None,
                content_hash: "",
                etag: "",
                last_modified: "",
                http_status: None,
                render_backend: "browser",
                failure_kind: failure_kind.as_str(),
                failure_reason,
            },
        )
        .ok();
    }

    pub fn mark_not_found(&self, key: &str, url_str: &str) {
        self.mark_not_found_status(key, url_str, None);
    }

    pub fn mark_not_found_status(&self, key: &str, url_str: &str, http_status: Option<u16>) {
        let db = self.db.lock().unwrap();
        db.execute(
            "INSERT INTO pages(key,url,status) VALUES(?1,?2,'not_found') ON CONFLICT(key) DO UPDATE SET url=excluded.url, status='not_found'",
            rusqlite::params![key, url_str],
        )
        .ok();
        let ctx = page_context(&db, key);
        upsert_manifest(
            &db,
            ManifestUpdate {
                kind: "page",
                key,
                url: url_str,
                final_url: url_str,
                local_path: "",
                status: "not_found",
                referer: &ctx.referer,
                discovery_source: &ctx.discovery_source,
                depth: Some(ctx.depth),
                attempts: None,
                content_type: "",
                content_length: None,
                content_hash: "",
                etag: "",
                last_modified: "",
                http_status: http_status.map(i64::from),
                render_backend: "",
                failure_kind: ErrorKind::PageNotFound.as_str(),
                failure_reason: "",
            },
        )
        .ok();
    }

    pub fn mark_page_skipped(
        &self,
        key: &str,
        url_str: &str,
        failure_kind: ErrorKind,
        failure_reason: &str,
    ) {
        let db = self.db.lock().unwrap();
        db.execute(
            "INSERT INTO pages(key,url,status) VALUES(?1,?2,'skipped') \
             ON CONFLICT(key) DO UPDATE SET url=excluded.url, status='skipped'",
            rusqlite::params![key, url_str],
        )
        .ok();
        let ctx = page_context(&db, key);
        upsert_manifest(
            &db,
            ManifestUpdate {
                kind: "page",
                key,
                url: url_str,
                final_url: "",
                local_path: "",
                status: "skipped",
                referer: &ctx.referer,
                discovery_source: &ctx.discovery_source,
                depth: Some(ctx.depth),
                attempts: None,
                content_type: "",
                content_length: None,
                content_hash: "",
                etag: "",
                last_modified: "",
                http_status: None,
                render_backend: "",
                failure_kind: failure_kind.as_str(),
                failure_reason,
            },
        )
        .ok();
    }

    /// Returns failed page entries eligible for retry, incrementing their
    /// attempt counters. Entries that have reached max_attempts (when > 0)
    /// are deleted permanently and logged.
    ///
    /// Retriable entries are changed to status 'retry' (not deleted) so the
    /// attempts counter persists across resume cycles. `offer()` re-activates
    /// 'retry' rows when the caller re-enqueues.
    pub fn failed_entries(&self) -> Vec<(String, String)> {
        let db = self.db.lock().unwrap();

        // Permanently delete exhausted entries.
        if self.max_attempts > 0 {
            let exhausted: usize = db
                .query_row(
                    "SELECT COUNT(*) FROM pages WHERE status='failed' AND attempts >= ?1",
                    [self.max_attempts],
                    |row| row.get::<_, i64>(0).map(|count| count as usize),
                )
                .unwrap_or(0);
            if exhausted > 0 {
                tracing::info!(
                    "session safety net: {exhausted} page(s) exhausted after {} failure(s)",
                    self.max_attempts,
                );
            }
            db.execute(
                "DELETE FROM pages WHERE status='failed' AND attempts >= ?1",
                [self.max_attempts],
            )
            .ok();
        }

        // Collect retriable entries, increment attempts, and tag for retry.
        let mut stmt = db
            .prepare_cached("SELECT key, url FROM pages WHERE status='failed'")
            .unwrap();
        let result: Vec<(String, String)> = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .unwrap()
            .filter_map(|r| r.ok())
            .collect();

        // Change status to 'retry' so offer() knows these were explicitly
        // cleared for re-enqueue. This also bumps the attempt counter.
        db.execute(
            "UPDATE pages SET status='retry', attempts = attempts + 1 WHERE status='failed'",
            [],
        )
        .ok();

        result
    }

    pub fn is_visited(&self, key: &str) -> bool {
        let db = self.db.lock().unwrap();
        db.query_row(
            "SELECT 1 FROM pages WHERE key=?1 AND status IN ('visited','not_found','skipped')",
            [key],
            |_| Ok(()),
        )
        .is_ok()
    }

    pub fn asset_is_done(&self, key: &str) -> bool {
        let db = self.db.lock().unwrap();
        db.query_row(
            "SELECT 1 FROM assets WHERE key=?1 AND status='done'",
            [key],
            |_| Ok(()),
        )
        .is_ok()
    }

    pub fn visited_count(&self) -> usize {
        let db = self.db.lock().unwrap();
        db.query_row(
            "SELECT COUNT(*) FROM pages WHERE status='visited'",
            [],
            |row| row.get::<_, i64>(0).map(|count| count as usize),
        )
        .unwrap_or(0)
    }

    pub fn offer_asset(&self, key: &str, referer: &str) -> bool {
        self.offer_asset_url(key, key, referer, "")
    }

    pub fn offer_asset_url(
        &self,
        key: &str,
        url_str: &str,
        referer: &str,
        discovery_source: &str,
    ) -> bool {
        let db = self.db.lock().unwrap();
        // Re-activate a 'retry' row left behind by asset_failed_entries().
        let reactivated = db
            .execute(
                "UPDATE assets SET status='seen', url=?2, referer=?3, discovery_source=?4 WHERE key=?1 AND status='retry'",
                rusqlite::params![key, url_str, referer, discovery_source],
            )
            .unwrap_or(0);
        if reactivated > 0 {
            return true;
        }
        let exists: bool = db
            .query_row("SELECT 1 FROM assets WHERE key=?1", [key], |_| Ok(()))
            .is_ok();
        if exists {
            return false;
        }
        db.execute(
            "INSERT INTO assets(key,url,referer,discovery_source,status,attempts) VALUES(?1,?2,?3,?4,'seen',0)",
            rusqlite::params![key, url_str, referer, discovery_source],
        )
        .ok();
        true
    }

    pub fn mark_asset_done(&self, key: &str) -> Result<(), String> {
        self.mark_asset_done_meta(
            key,
            ResourceMeta {
                local_path: "",
                content_type: "",
                content_length: None,
                content_hash: "",
                etag: None,
                last_modified: None,
            },
        )
    }

    pub fn mark_asset_done_meta(&self, key: &str, meta: ResourceMeta) -> Result<(), String> {
        let mut db = self.db.lock().unwrap();
        let tx = db
            .transaction()
            .map_err(|error| format!("mark asset done: {error}"))?;
        tx.execute(
            "INSERT INTO assets(key,url,referer,status,local_path,content_type,content_length,etag,last_modified) \
             VALUES(?1,'','','done',?2,?3,?4,?5,?6) \
             ON CONFLICT(key) DO UPDATE SET status='done', local_path=excluded.local_path, \
             content_type=excluded.content_type, content_length=excluded.content_length, \
             etag=excluded.etag, last_modified=excluded.last_modified",
            rusqlite::params![
                key,
                meta.local_path,
                meta.content_type,
                meta.content_length.map(|n| n as i64),
                meta.etag.unwrap_or(""),
                meta.last_modified.unwrap_or("")
            ],
        )
        .map_err(|error| format!("mark asset done: {error}"))?;
        let ctx = asset_context(&tx, key);
        upsert_manifest(
            &tx,
            ManifestUpdate {
                kind: "asset",
                key,
                url: &ctx.url,
                final_url: &ctx.url,
                local_path: meta.local_path,
                status: "done",
                referer: &ctx.referer,
                discovery_source: &ctx.discovery_source,
                depth: None,
                attempts: None,
                content_type: meta.content_type,
                content_length: meta.content_length,
                content_hash: meta.content_hash,
                etag: meta.etag.unwrap_or(""),
                last_modified: meta.last_modified.unwrap_or(""),
                http_status: Some(200),
                render_backend: "",
                failure_kind: "",
                failure_reason: "",
            },
        )
        .map_err(|error| format!("upsert manifest: {error}"))?;
        tx.commit()
            .map_err(|error| format!("mark asset done: {error}"))?;
        Ok(())
    }

    pub fn mark_asset_skipped(&self, key: &str, failure_kind: ErrorKind, reason: &str) {
        let db = self.db.lock().unwrap();
        db.execute(
            "INSERT INTO assets(key,url,referer,status) VALUES(?1,'','','done') \
             ON CONFLICT(key) DO UPDATE SET status='done'",
            [key],
        )
        .ok();
        let ctx = asset_context(&db, key);
        upsert_manifest(
            &db,
            ManifestUpdate {
                kind: "asset",
                key,
                url: &ctx.url,
                final_url: "",
                local_path: "",
                status: "skipped",
                referer: &ctx.referer,
                discovery_source: &ctx.discovery_source,
                depth: None,
                attempts: None,
                content_type: "",
                content_length: None,
                content_hash: "",
                etag: "",
                last_modified: "",
                http_status: None,
                render_backend: "",
                failure_kind: failure_kind.as_str(),
                failure_reason: reason,
            },
        )
        .ok();
    }

    pub fn mark_asset_failed(&self, key: &str, referer: &str) {
        self.mark_asset_failed_reason(key, referer, ErrorKind::AssetNetwork, "", None);
    }

    pub fn mark_asset_failed_reason(
        &self,
        key: &str,
        referer: &str,
        failure_kind: ErrorKind,
        failure_reason: &str,
        http_status: Option<u16>,
    ) {
        let db = self.db.lock().unwrap();
        db.execute(
            "INSERT INTO assets(key,referer,status,attempts) VALUES(?1,?2,'failed',1) \
             ON CONFLICT(key) DO UPDATE SET referer=excluded.referer, status='failed', \
             attempts = attempts + 1",
            rusqlite::params![key, referer],
        )
        .ok();
        let ctx = asset_context(&db, key);
        upsert_manifest(
            &db,
            ManifestUpdate {
                kind: "asset",
                key,
                url: &ctx.url,
                final_url: "",
                local_path: "",
                status: "failed",
                referer,
                discovery_source: &ctx.discovery_source,
                depth: None,
                attempts: None,
                content_type: "",
                content_length: None,
                content_hash: "",
                etag: "",
                last_modified: "",
                http_status: http_status.map(i64::from),
                render_backend: "",
                failure_kind: failure_kind.as_str(),
                failure_reason,
            },
        )
        .ok();
    }

    /// Clear a failed asset row so it can be re-offered via `offer_asset`.
    /// Returns true if a failed row was cleared.
    pub fn retry_asset(&self, key: &str) -> bool {
        let db = self.db.lock().unwrap();
        db.execute("DELETE FROM assets WHERE key=?1 AND status='failed'", [key])
            .map(|n| n > 0)
            .unwrap_or(false)
    }

    /// Returns failed asset entries eligible for retry, incrementing their
    /// attempt counters. Follows the same pattern as failed_entries().
    pub fn asset_failed_entries(&self) -> Vec<(String, String)> {
        let db = self.db.lock().unwrap();

        // Permanently delete exhausted entries.
        if self.max_attempts > 0 {
            let exhausted: usize = db
                .query_row(
                    "SELECT COUNT(*) FROM assets WHERE status='failed' AND attempts >= ?1",
                    [self.max_attempts],
                    |row| row.get::<_, i64>(0).map(|count| count as usize),
                )
                .unwrap_or(0);
            if exhausted > 0 {
                tracing::info!(
                    "session safety net: {exhausted} asset(s) exhausted after {} failure(s)",
                    self.max_attempts,
                );
            }
            db.execute(
                "DELETE FROM assets WHERE status='failed' AND attempts >= ?1",
                [self.max_attempts],
            )
            .ok();
        }

        // Collect retriable entries, increment attempts, and tag for retry.
        let mut stmt = db
            .prepare_cached("SELECT key, referer FROM assets WHERE status='failed'")
            .unwrap();
        let result: Vec<(String, String)> = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .unwrap()
            .filter_map(|r| r.ok())
            .collect();

        // Change status to 'retry' so offer_asset() knows these were
        // explicitly cleared for re-enqueue.
        db.execute(
            "UPDATE assets SET status='retry', attempts = attempts + 1 WHERE status='failed'",
            [],
        )
        .ok();

        result
    }

    /// Opens a file-backed database, replacing the in-memory one.
    /// Returns prior state so the caller can re-enqueue pending work.
    pub fn open(&self, path: &Path) -> Result<LoadResult, String> {
        let state_found = path.exists();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("mkdir state dir: {e}"))?;
        }
        if !state_found {
            let _ = std::fs::remove_file(path.with_extension("db-wal"));
            let _ = std::fs::remove_file(path.with_extension("db-shm"));
        }

        let mut conn = Connection::open(path).map_err(|e| format!("open db: {e}"))?;
        if state_found {
            let version: i64 = conn
                .query_row("PRAGMA user_version;", [], |row| row.get(0))
                .unwrap_or(0);
            if version != SCHEMA_VERSION {
                drop(conn);
                std::fs::remove_file(path).map_err(|e| format!("remove old state db: {e}"))?;
                let _ = std::fs::remove_file(path.with_extension("db-wal"));
                let _ = std::fs::remove_file(path.with_extension("db-shm"));
                conn = Connection::open(path).map_err(|e| format!("recreate db: {e}"))?;
            }
        }
        init_schema(&conn).map_err(|e| format!("init schema: {e}"))?;
        conn.execute(
            "UPDATE pages SET status='seen' WHERE status='visited' AND NOT EXISTS \
             (SELECT 1 FROM capture_manifest m WHERE m.kind='page' AND m.key=pages.key)",
            [],
        )
        .map_err(|e| format!("requeue legacy visited pages: {e}"))?;

        let visited_count: usize = conn
            .query_row(
                "SELECT COUNT(*) FROM pages WHERE status='visited'",
                [],
                |row| row.get::<_, i64>(0).map(|count| count as usize),
            )
            .unwrap_or(0);

        let unseen = {
            let mut stmt = conn
                .prepare("SELECT key, depth, referer FROM pages WHERE status='seen'")
                .map_err(|e| format!("query unseen: {e}"))?;
            let keys: Vec<PageResumeEntry> = stmt
                .query_map([], |row| {
                    Ok(PageResumeEntry {
                        url: row.get::<_, String>(0)?,
                        depth: row.get::<_, i64>(1).unwrap_or(0).max(0) as usize,
                        referer: row.get::<_, String>(2).unwrap_or_default(),
                    })
                })
                .map_err(|e| format!("read unseen: {e}"))?
                .filter_map(|r| r.ok())
                .collect();
            keys
        };

        let assets_unseen = {
            let mut stmt = conn
                .prepare("SELECT key, referer FROM assets WHERE status='seen'")
                .map_err(|e| format!("query assets unseen: {e}"))?;
            let entries: Vec<AssetResumeEntry> = stmt
                .query_map([], |row| {
                    Ok(AssetResumeEntry {
                        url: row.get::<_, String>(0)?,
                        referer: row.get::<_, String>(1)?,
                    })
                })
                .map_err(|e| format!("read assets unseen: {e}"))?
                .filter_map(|r| r.ok())
                .collect();
            entries
        };

        let mut db = self.db.lock().unwrap();
        *db = conn;

        Ok(LoadResult {
            state_found,
            visited_count,
            unseen,
            assets_unseen,
        })
    }

    pub fn record_body_capture(
        &self,
        page_key: &str,
        omissions: &[BodyOmissionRecord],
        total: i64,
        truncated: bool,
    ) -> Result<(), String> {
        let mut db = self.db.lock().unwrap();
        let tx = db
            .transaction()
            .map_err(|error| format!("record body capture: {error}"))?;
        tx.execute(
            "DELETE FROM body_omissions WHERE page_key=?1",
            [page_key],
        )
        .map_err(|error| format!("record body capture: {error}"))?;
        tx.execute(
            "INSERT INTO body_capture_pages(page_key,omitted_total,truncated) VALUES(?1,?2,?3) \
             ON CONFLICT(page_key) DO UPDATE SET omitted_total=excluded.omitted_total, \
             truncated=excluded.truncated",
            rusqlite::params![page_key, total, i64::from(truncated)],
        )
        .map_err(|error| format!("record body capture: {error}"))?;
        for omission in omissions {
            tx.execute(
                "INSERT OR IGNORE INTO body_omissions(page_key,url,asset_key,resource_type,reason,detail) \
                 VALUES(?1,?2,?3,?4,?5,?6)",
                rusqlite::params![
                    page_key,
                    omission.url,
                    omission.asset_key,
                    omission.resource_type,
                    omission.reason,
                    omission.detail
                ],
            )
            .map_err(|error| format!("record body capture: {error}"))?;
        }
        tx.commit()
            .map_err(|error| format!("record body capture: {error}"))?;
        Ok(())
    }

    pub fn omitted_bodies(&self) -> Result<OmittedBodies, String> {
        let db = self.db.lock().unwrap();
        load_omitted_bodies(&db).map_err(|error| format!("read omitted bodies: {error}"))
    }

    pub fn reconcile_done_assets(&self, root: &Path) -> Result<(), String> {
        let rows: Vec<(String, String, String, String, String, String, String, String)> = {
            let db = self.db.lock().unwrap();
            let mut statement = db
                .prepare(
                    "SELECT a.key,a.url,a.referer,a.discovery_source,a.local_path,a.content_type,a.etag,a.last_modified \
                     FROM assets AS a LEFT JOIN capture_manifest AS m \
                     ON m.kind='asset' AND m.key=a.key \
                     WHERE a.status='done' AND a.local_path!='' AND m.key IS NULL",
                )
                .map_err(|error| format!("query done assets: {error}"))?;
            let rows = statement
                .query_map([], |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                        row.get(6)?,
                        row.get(7)?,
                    ))
                })
                .map_err(|error| format!("query done assets: {error}"))?;
            rows.filter_map(Result::ok).collect()
        };
        for (
            key,
            url,
            referer,
            discovery_source,
            local_path,
            content_type,
            etag,
            last_modified,
        ) in rows
        {
            let (content_length, content_hash) = match mirror_file_info(root, &local_path) {
                Ok(info) => info,
                Err(MirrorFileError::Missing) => continue,
                Err(MirrorFileError::Other(error)) => {
                    return Err(format!(
                        "validate completed asset path {local_path}: {error}"
                    ));
                }
            };
            let mut db = self.db.lock().unwrap();
            let tx = db
                .transaction()
                .map_err(|error| format!("recover asset manifest {key}: {error}"))?;
            let current: Option<i64> = tx
                .query_row(
                    "SELECT 1 FROM assets AS a LEFT JOIN capture_manifest AS m \
                     ON m.kind='asset' AND m.key=a.key \
                     WHERE a.key=?1 AND a.status='done' AND a.local_path=?2 AND m.key IS NULL",
                    rusqlite::params![key, local_path],
                    |row| row.get(0),
                )
                .ok();
            if current.is_none() {
                continue;
            }
            upsert_manifest(
                &tx,
                ManifestUpdate {
                    kind: "asset",
                    key: &key,
                    url: &url,
                    final_url: &url,
                    local_path: &local_path,
                    status: "done",
                    referer: &referer,
                    discovery_source: &discovery_source,
                    depth: None,
                    attempts: None,
                    content_type: &content_type,
                    content_length: Some(content_length),
                    content_hash: &content_hash,
                    etag: &etag,
                    last_modified: &last_modified,
                    http_status: Some(200),
                    render_backend: "",
                    failure_kind: "",
                    failure_reason: "",
                },
            )
            .map_err(|error| format!("recover asset manifest {key}: upsert manifest: {error}"))?;
            tx.commit()
                .map_err(|error| format!("recover asset manifest {key}: {error}"))?;
        }
        Ok(())
    }

    /// Open an existing state database for evidence-only operations such as
    /// offline verification. Unlike `open`, this never drains scheduler rows
    /// or reconstructs resume work, so it is safe to run against a completed
    /// or paused mirror without changing crawl state.
    pub fn open_for_audit(&self, path: &Path) -> Result<(), String> {
        if !path.is_file() {
            return Err(format!(
                "state database does not exist at {}",
                path.display()
            ));
        }
        let conn = Connection::open(path).map_err(|error| format!("open state db: {error}"))?;
        let version: i64 = conn
            .query_row("PRAGMA user_version;", [], |row| row.get(0))
            .map_err(|error| format!("read state schema version: {error}"))?;
        if version != SCHEMA_VERSION {
            return Err(format!("unsupported state schema version {version}"));
        }
        init_schema(&conn).map_err(|error| format!("init state schema: {error}"))?;
        *self.db.lock().unwrap() = conn;
        Ok(())
    }

    /// Runs a WAL checkpoint to bound the WAL file size.
    /// Data is already persisted by SQLite on every write.
    pub fn save(&self, _path: &Path) -> Result<(), String> {
        let db = self.db.lock().unwrap();
        db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
            .map_err(|e| format!("checkpoint: {e}"))
    }

    pub fn store_meta(&self, key: &str, value: &str) -> Result<(), String> {
        let db = self.db.lock().unwrap();
        db.execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES(?1, ?2)",
            rusqlite::params![key, value],
        )
        .map_err(|e| format!("store meta {key}: {e}"))?;
        Ok(())
    }

    pub fn load_meta(&self, key: &str) -> Result<Option<String>, String> {
        let db = self.db.lock().unwrap();
        let result = db
            .query_row(
                "SELECT value FROM meta WHERE key = ?1",
                rusqlite::params![key],
                |row| row.get::<_, String>(0),
            )
            .ok();
        Ok(result)
    }
}

pub(crate) fn load_omitted_bodies(conn: &Connection) -> Result<OmittedBodies, rusqlite::Error> {
    let mut statement = conn.prepare(
        "SELECT o.page_key,o.url,o.resource_type,o.reason,o.detail,m.status \
         FROM body_omissions o \
         LEFT JOIN capture_manifest m ON m.kind='asset' AND m.key=o.asset_key AND o.asset_key != '' \
         ORDER BY o.page_key,o.url,o.reason",
    )?;
    let rows = statement
        .query_map([], |row| {
            Ok(OmittedBodyRow {
                page_key: row.get(0)?,
                url: row.get(1)?,
                resource_type: row.get(2)?,
                reason: row.get(3)?,
                detail: row.get(4)?,
                asset_status: row.get(5)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let (assessed, truncated): (i64, i64) = conn.query_row(
        "SELECT COUNT(*),COALESCE(SUM(b.truncated),0) FROM body_capture_pages b WHERE EXISTS \
         (SELECT 1 FROM capture_manifest m WHERE m.kind='page' AND m.key=b.page_key AND m.status='visited')",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let visited: i64 = conn.query_row(
        "SELECT COUNT(*) FROM capture_manifest WHERE kind='page' AND status='visited' AND local_path != ''",
        [],
        |row| row.get(0),
    )?;
    Ok(OmittedBodies {
        rows,
        pages_assessed: assessed,
        pages_visited: visited,
        pages_truncated: truncated,
    })
}

enum MirrorFileError {
    Missing,
    Other(String),
}

fn mirror_file_info(root: &Path, local: &str) -> Result<(u64, String), MirrorFileError> {
    if local.is_empty() || local.starts_with('/') {
        return Err(MirrorFileError::Other(format!(
            "refusing to write outside mirror root: {local}"
        )));
    }
    let parts: Vec<&str> = local.split('/').collect();
    if parts
        .iter()
        .any(|part| part.is_empty() || matches!(*part, "." | ".."))
    {
        return Err(MirrorFileError::Other(format!(
            "refusing to write outside mirror root: {local}"
        )));
    }
    let mut current = root.to_path_buf();
    for part in &parts[..parts.len() - 1] {
        current.push(part);
        match std::fs::symlink_metadata(&current) {
            Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
                return Err(MirrorFileError::Other(format!(
                    "mirror parent is not a directory: {local}"
                )));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(MirrorFileError::Missing);
            }
            Err(error) => return Err(MirrorFileError::Other(error.to_string())),
        }
    }
    current.push(parts[parts.len() - 1]);
    let metadata = match std::fs::symlink_metadata(&current) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(MirrorFileError::Missing);
        }
        Err(error) => return Err(MirrorFileError::Other(error.to_string())),
    };
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(MirrorFileError::Other(
            "mirror artifact is not a regular file".into(),
        ));
    }
    let bytes = std::fs::read(&current).map_err(|error| MirrorFileError::Other(error.to_string()))?;
    use sha2::{Digest, Sha256};
    let mut digest = Sha256::new();
    digest.update(&bytes);
    Ok((
        bytes.len() as u64,
        format!("{:x}", digest.finalize()),
    ))
}

fn init_schema(conn: &Connection) -> Result<(), rusqlite::Error> {
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA busy_timeout = 5000;
         PRAGMA user_version = 1;
         CREATE TABLE IF NOT EXISTS pages (
             key      TEXT PRIMARY KEY,
             url      TEXT NOT NULL DEFAULT '',
             status   TEXT NOT NULL CHECK (status IN ('seen','visited','failed','not_found','skipped','retry')),
             attempts INTEGER NOT NULL DEFAULT 0,
             depth    INTEGER NOT NULL DEFAULT 0,
             referer  TEXT NOT NULL DEFAULT '',
             discovery_source TEXT NOT NULL DEFAULT '',
             local_path TEXT NOT NULL DEFAULT '',
             final_url TEXT NOT NULL DEFAULT '',
             content_type TEXT NOT NULL DEFAULT '',
             content_length INTEGER,
             etag TEXT NOT NULL DEFAULT '',
             last_modified TEXT NOT NULL DEFAULT ''
         );
         CREATE TABLE IF NOT EXISTS assets (
             key      TEXT PRIMARY KEY,
             url      TEXT NOT NULL DEFAULT '',
             referer  TEXT NOT NULL DEFAULT '',
             discovery_source TEXT NOT NULL DEFAULT '',
             status   TEXT NOT NULL CHECK (status IN ('seen','done','failed','retry')),
             attempts INTEGER NOT NULL DEFAULT 0,
             local_path TEXT NOT NULL DEFAULT '',
             content_type TEXT NOT NULL DEFAULT '',
             content_length INTEGER,
             etag TEXT NOT NULL DEFAULT '',
             last_modified TEXT NOT NULL DEFAULT ''
         );
         CREATE TABLE IF NOT EXISTS capture_manifest (
             kind TEXT NOT NULL CHECK (kind IN ('page','asset')),
             key TEXT NOT NULL,
             url TEXT NOT NULL DEFAULT '',
             final_url TEXT NOT NULL DEFAULT '',
             local_path TEXT NOT NULL DEFAULT '',
             status TEXT NOT NULL,
             referer TEXT NOT NULL DEFAULT '',
             discovery_source TEXT NOT NULL DEFAULT '',
             depth INTEGER,
             attempts INTEGER NOT NULL DEFAULT 0,
             content_type TEXT NOT NULL DEFAULT '',
             content_length INTEGER,
             content_hash TEXT NOT NULL DEFAULT '',
             etag TEXT NOT NULL DEFAULT '',
             last_modified TEXT NOT NULL DEFAULT '',
             http_status INTEGER,
             render_backend TEXT NOT NULL DEFAULT '',
             failure_kind TEXT NOT NULL DEFAULT '',
             failure_reason TEXT NOT NULL DEFAULT '',
             readiness_termination TEXT NOT NULL DEFAULT '',
             readiness_json TEXT NOT NULL DEFAULT '',
             latest_attempt_id INTEGER,
             fetched_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
             updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
             link_set_hash TEXT NOT NULL DEFAULT '',
             PRIMARY KEY(kind, key)
         );
         CREATE INDEX IF NOT EXISTS capture_manifest_status_idx
             ON capture_manifest(status, kind);
         CREATE INDEX IF NOT EXISTS capture_manifest_local_path_idx
             ON capture_manifest(local_path);
          CREATE INDEX IF NOT EXISTS capture_manifest_referer_idx
              ON capture_manifest(referer);
         CREATE TABLE IF NOT EXISTS meta (
              key TEXT PRIMARY KEY,
              value TEXT NOT NULL
          );
         CREATE TABLE IF NOT EXISTS crawl_runs (
              id INTEGER PRIMARY KEY AUTOINCREMENT,
              started_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
              finished_at TEXT,
              status TEXT NOT NULL DEFAULT 'running'
                  CHECK (status IN ('running','completed','interrupted')),
              mode TEXT NOT NULL DEFAULT 'crawl',
              max_attempts INTEGER NOT NULL DEFAULT 0,
              pages INTEGER NOT NULL DEFAULT 0,
              assets INTEGER NOT NULL DEFAULT 0,
             page_errors INTEGER NOT NULL DEFAULT 0,
             asset_errors INTEGER NOT NULL DEFAULT 0,
              skipped INTEGER NOT NULL DEFAULT 0,
              package_version TEXT NOT NULL DEFAULT '',
              config_hash TEXT NOT NULL DEFAULT '',
              config_snapshot TEXT NOT NULL DEFAULT '',
              seed_origin TEXT NOT NULL DEFAULT '',
              termination_reason TEXT NOT NULL DEFAULT ''
          );
          CREATE INDEX IF NOT EXISTS crawl_runs_started_idx ON crawl_runs(started_at);",
     )?;
    let _ = conn.execute(
        "ALTER TABLE capture_manifest ADD COLUMN readiness_termination TEXT NOT NULL DEFAULT ''",
        [],
    );
    let _ = conn.execute(
        "ALTER TABLE capture_manifest ADD COLUMN readiness_json TEXT NOT NULL DEFAULT ''",
        [],
    );
    create_v2_evidence_schema(conn)?;
    Ok(())
}

fn bounded_evidence_text(value: &str, limit: usize) -> String {
    if value.len() <= limit {
        return value.to_owned();
    }
    let mut end = limit;
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…[truncated]", &value[..end])
}

/// Creates the append-only evidence surfaces introduced with schema v2. The
/// config snapshot is deliberately a nonsecret canonical representation: this
/// schema has no credential, cookie-value, or request-header payload columns.
fn create_v2_evidence_schema(conn: &Connection) -> Result<(), rusqlite::Error> {
    conn.execute_batch(
         "CREATE TABLE IF NOT EXISTS browser_sessions (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             run_id INTEGER,
             verification_run_id INTEGER,
             generation INTEGER NOT NULL,
             product TEXT NOT NULL DEFAULT '',
             revision TEXT NOT NULL DEFAULT '',
             protocol_version TEXT NOT NULL DEFAULT '',
             user_agent TEXT NOT NULL DEFAULT '',
             js_version TEXT NOT NULL DEFAULT '',
             headless INTEGER NOT NULL DEFAULT 0,
             viewport_width INTEGER NOT NULL DEFAULT 0,
             viewport_height INTEGER NOT NULL DEFAULT 0,
             locale TEXT NOT NULL DEFAULT '',
             timezone TEXT NOT NULL DEFAULT '',
             launch_policy_hash TEXT NOT NULL DEFAULT '',
             capture_build_hash TEXT NOT NULL DEFAULT '',
             created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
             CHECK ((run_id IS NOT NULL AND verification_run_id IS NULL)
                    OR (run_id IS NULL AND verification_run_id IS NOT NULL)),
             UNIQUE(run_id, generation),
             UNIQUE(verification_run_id, generation)
         );
         CREATE TABLE IF NOT EXISTS browser_extensions (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             browser_session_id INTEGER NOT NULL,
             extension_key TEXT NOT NULL,
             manifest_version INTEGER NOT NULL DEFAULT 0,
             name TEXT NOT NULL DEFAULT '',
             version TEXT NOT NULL DEFAULT '',
             content_hash TEXT NOT NULL DEFAULT '',
             enabled INTEGER NOT NULL DEFAULT 1,
             UNIQUE(browser_session_id, extension_key)
         );
         CREATE TABLE IF NOT EXISTS browser_observed_extension_ids (
             browser_session_id INTEGER NOT NULL,
             extension_id TEXT NOT NULL,
             UNIQUE(browser_session_id, extension_id)
         );
         CREATE TABLE IF NOT EXISTS browser_capture_components (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             browser_session_id INTEGER NOT NULL,
             component_name TEXT NOT NULL,
             component_version TEXT NOT NULL DEFAULT '',
             component_hash TEXT NOT NULL DEFAULT '',
             UNIQUE(browser_session_id, component_name)
         );
         CREATE TABLE IF NOT EXISTS capture_attempts (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             run_id INTEGER NOT NULL,
             kind TEXT NOT NULL CHECK (kind IN ('page','asset')),
             key TEXT NOT NULL,
             url TEXT NOT NULL DEFAULT '',
             attempt_index INTEGER NOT NULL,
             started_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
             finished_at TEXT,
             browser_session_id INTEGER,
             capture_policy_hash TEXT NOT NULL DEFAULT '',
             site_policy_hash TEXT NOT NULL DEFAULT '',
             policy_contributors_json TEXT NOT NULL DEFAULT '',
             outcome TEXT NOT NULL DEFAULT '',
             final_url TEXT NOT NULL DEFAULT '',
             http_status INTEGER,
             content_type TEXT NOT NULL DEFAULT '',
             content_length INTEGER,
             content_hash TEXT NOT NULL DEFAULT '',
             failure_kind TEXT NOT NULL DEFAULT '',
             failure_reason TEXT NOT NULL DEFAULT '',
             readiness_termination TEXT NOT NULL DEFAULT '',
             readiness_json TEXT NOT NULL DEFAULT '',
             stage_timings_json TEXT NOT NULL DEFAULT '',
             hook_results_json TEXT NOT NULL DEFAULT '',
             fingerprint_json TEXT NOT NULL DEFAULT '',
             network_observations_truncated INTEGER NOT NULL DEFAULT 0,
             classifier_id TEXT NOT NULL DEFAULT '',
             classification_decision TEXT NOT NULL DEFAULT '',
             UNIQUE(run_id, kind, key, attempt_index)
         );
         CREATE INDEX IF NOT EXISTS capture_attempts_current_idx
             ON capture_attempts(run_id, kind, key, attempt_index);
         CREATE TABLE IF NOT EXISTS capture_attempt_resources (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             capture_attempt_id INTEGER NOT NULL,
             resource_url TEXT NOT NULL,
             canonical_key TEXT NOT NULL DEFAULT '',
             resource_kind TEXT NOT NULL DEFAULT '',
             outcome TEXT NOT NULL DEFAULT '',
             http_status INTEGER,
             content_type TEXT NOT NULL DEFAULT '',
             content_length INTEGER,
             content_hash TEXT NOT NULL DEFAULT '',
             local_path TEXT NOT NULL DEFAULT '',
             failed INTEGER NOT NULL DEFAULT 0,
             failure_reason TEXT NOT NULL DEFAULT '',
             from_cache INTEGER NOT NULL DEFAULT 0,
             body_collected INTEGER NOT NULL DEFAULT 0,
             UNIQUE(capture_attempt_id, resource_url, resource_kind)
         );
         CREATE TABLE IF NOT EXISTS discovery_events (
             run_id INTEGER NOT NULL,
             kind TEXT NOT NULL CHECK (kind IN ('page','asset')),
             raw_url TEXT NOT NULL,
             canonical_key TEXT NOT NULL DEFAULT '',
             source_url TEXT NOT NULL DEFAULT '',
             discovery_source TEXT NOT NULL DEFAULT '',
             accepted INTEGER NOT NULL,
             reason TEXT NOT NULL DEFAULT '',
             policy_id TEXT NOT NULL DEFAULT '',
             occurrences INTEGER NOT NULL DEFAULT 1,
             first_seen_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
             last_seen_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
             PRIMARY KEY(run_id, kind, canonical_key, accepted, reason, policy_id)
         );
         CREATE INDEX IF NOT EXISTS discovery_events_key_idx
             ON discovery_events(canonical_key);
         CREATE TABLE IF NOT EXISTS platform_detections (
             run_id INTEGER NOT NULL,
             page_key TEXT NOT NULL,
             host TEXT NOT NULL DEFAULT '',
             platform TEXT NOT NULL,
             detector_id TEXT NOT NULL,
             evidence TEXT NOT NULL DEFAULT '',
             seed_recaptured INTEGER NOT NULL DEFAULT 0,
             detected_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
             PRIMARY KEY(run_id,page_key,platform,detector_id)
         );
         CREATE INDEX IF NOT EXISTS platform_detections_run_idx
             ON platform_detections(run_id,host);
         CREATE TABLE IF NOT EXISTS verification_runs (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             started_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
             finished_at TEXT,
             status TEXT NOT NULL DEFAULT 'running' CHECK (status IN ('running','completed','failed')),
             browser_session_id INTEGER,
             verifier_version TEXT NOT NULL DEFAULT '',
             pages_checked INTEGER NOT NULL DEFAULT 0,
             pages_passed INTEGER NOT NULL DEFAULT 0,
             pages_failed INTEGER NOT NULL DEFAULT 0
         );
         CREATE TABLE IF NOT EXISTS verification_pages (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             verification_run_id INTEGER NOT NULL,
             page_key TEXT NOT NULL DEFAULT '',
             url TEXT NOT NULL DEFAULT '',
             local_path TEXT NOT NULL DEFAULT '',
             status TEXT NOT NULL DEFAULT '',
             failure_kind TEXT NOT NULL DEFAULT '',
             failure_reason TEXT NOT NULL DEFAULT '',
             diagnostics_json TEXT NOT NULL DEFAULT '',
             verified_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
             UNIQUE(verification_run_id, page_key)
         );
         CREATE INDEX IF NOT EXISTS verification_pages_status_idx
             ON verification_pages(verification_run_id, status);
         CREATE TABLE IF NOT EXISTS body_capture_pages (
             page_key TEXT PRIMARY KEY,
             omitted_total INTEGER NOT NULL DEFAULT 0,
             truncated INTEGER NOT NULL DEFAULT 0
         );
         CREATE TABLE IF NOT EXISTS body_omissions (
             page_key TEXT NOT NULL,
             url TEXT NOT NULL,
             asset_key TEXT NOT NULL DEFAULT '',
             resource_type TEXT NOT NULL DEFAULT '',
             reason TEXT NOT NULL,
             detail TEXT NOT NULL DEFAULT '',
             PRIMARY KEY(page_key, url, reason)
         );
         CREATE INDEX IF NOT EXISTS body_omissions_asset_idx
             ON body_omissions(asset_key);",
    )
}

fn migrate_v1_to_v3(conn: &Connection) -> Result<(), rusqlite::Error> {
    conn.execute_batch(
        "BEGIN IMMEDIATE;
         ALTER TABLE crawl_runs ADD COLUMN package_version TEXT NOT NULL DEFAULT '';
         ALTER TABLE crawl_runs ADD COLUMN config_hash TEXT NOT NULL DEFAULT '';
         ALTER TABLE crawl_runs ADD COLUMN config_snapshot TEXT NOT NULL DEFAULT '';
         ALTER TABLE crawl_runs ADD COLUMN seed_origin TEXT NOT NULL DEFAULT '';
         ALTER TABLE capture_manifest ADD COLUMN latest_attempt_id INTEGER;",
    )?;
    create_v2_evidence_schema(conn)?;
    conn.execute_batch("PRAGMA user_version = 3; COMMIT;")
}

/// Version 2 was introduced during the evidence work. Its browser-extension
/// table lacked a content identity and its resource rows did not yet explain
/// cache/body collection. This is intentionally a small additive migration.
fn migrate_v2_to_v3(conn: &Connection) -> Result<(), rusqlite::Error> {
    conn.execute_batch(
        "BEGIN IMMEDIATE;
         ALTER TABLE browser_extensions ADD COLUMN extension_key TEXT NOT NULL DEFAULT '';
         ALTER TABLE browser_extensions ADD COLUMN manifest_version INTEGER NOT NULL DEFAULT 0;
         ALTER TABLE browser_extensions ADD COLUMN content_hash TEXT NOT NULL DEFAULT '';
         ALTER TABLE capture_attempt_resources ADD COLUMN failed INTEGER NOT NULL DEFAULT 0;
         ALTER TABLE capture_attempt_resources ADD COLUMN failure_reason TEXT NOT NULL DEFAULT '';
         ALTER TABLE capture_attempt_resources ADD COLUMN from_cache INTEGER NOT NULL DEFAULT 0;
         ALTER TABLE capture_attempt_resources ADD COLUMN body_collected INTEGER NOT NULL DEFAULT 0;
         CREATE TABLE IF NOT EXISTS browser_observed_extension_ids (
             browser_session_id INTEGER NOT NULL,
             extension_id TEXT NOT NULL,
             UNIQUE(browser_session_id, extension_id)
         );
         UPDATE browser_extensions
             SET extension_key=CASE WHEN extension_id != '' THEN extension_id ELSE printf('legacy-%d', id) END
             WHERE extension_key='';
         CREATE UNIQUE INDEX IF NOT EXISTS browser_extensions_session_key_idx
             ON browser_extensions(browser_session_id, extension_key);
         PRAGMA user_version = 3;
         COMMIT;",
    )
}

/// Replay verification has its own Chromium process. Preserve historical
/// browser-session IDs while allowing that immutable snapshot to be owned by
/// a verification run instead of a crawl run.
fn migrate_v3_to_v4(conn: &Connection) -> Result<(), rusqlite::Error> {
    conn.execute_batch(
        "BEGIN IMMEDIATE;
         ALTER TABLE browser_sessions RENAME TO browser_sessions_v3;
         CREATE TABLE browser_sessions (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             run_id INTEGER,
             verification_run_id INTEGER,
             generation INTEGER NOT NULL,
             product TEXT NOT NULL DEFAULT '',
             revision TEXT NOT NULL DEFAULT '',
             protocol_version TEXT NOT NULL DEFAULT '',
             user_agent TEXT NOT NULL DEFAULT '',
             js_version TEXT NOT NULL DEFAULT '',
             headless INTEGER NOT NULL DEFAULT 0,
             viewport_width INTEGER NOT NULL DEFAULT 0,
             viewport_height INTEGER NOT NULL DEFAULT 0,
             locale TEXT NOT NULL DEFAULT '',
             timezone TEXT NOT NULL DEFAULT '',
             launch_policy_hash TEXT NOT NULL DEFAULT '',
             capture_build_hash TEXT NOT NULL DEFAULT '',
             created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
             CHECK ((run_id IS NOT NULL AND verification_run_id IS NULL)
                    OR (run_id IS NULL AND verification_run_id IS NOT NULL)),
             UNIQUE(run_id, generation),
             UNIQUE(verification_run_id, generation)
         );
         INSERT INTO browser_sessions(
             id,run_id,generation,product,revision,protocol_version,user_agent,js_version,
             headless,viewport_width,viewport_height,locale,timezone,launch_policy_hash,
             capture_build_hash,created_at
         ) SELECT
             id,run_id,generation,product,revision,protocol_version,user_agent,js_version,
             headless,viewport_width,viewport_height,locale,timezone,launch_policy_hash,
             capture_build_hash,created_at
           FROM browser_sessions_v3;
         DROP TABLE browser_sessions_v3;
         PRAGMA user_version = 4;
         COMMIT;",
    )
}

/// A rendered page is produced by both shadowdriver's execution policy and
/// grab's resolved policy plane. Persist their identities independently so an
/// explanation never has to infer the latter from historical CLI flags.
fn migrate_v4_to_v5(conn: &Connection) -> Result<(), rusqlite::Error> {
    conn.execute_batch("BEGIN IMMEDIATE;")?;
    // v1/v2 upgrades create the current evidence table before reaching this
    // step, whereas a true v4 database needs both additions. SQLite has no
    // ADD COLUMN IF NOT EXISTS, so intentionally ignore only its duplicate
    // column result while retaining the transaction boundary.
    let _ = conn.execute(
        "ALTER TABLE capture_attempts ADD COLUMN site_policy_hash TEXT NOT NULL DEFAULT ''",
        [],
    );
    let _ = conn.execute(
        "ALTER TABLE capture_attempts ADD COLUMN policy_contributors_json TEXT NOT NULL DEFAULT ''",
        [],
    );
    conn.execute_batch("PRAGMA user_version = 5; COMMIT;")
}

fn migrate_v5_to_v6(conn: &Connection) -> Result<(), rusqlite::Error> {
    conn.execute_batch(
        "BEGIN IMMEDIATE;
         CREATE TABLE IF NOT EXISTS platform_detections (
             run_id INTEGER NOT NULL,
             page_key TEXT NOT NULL,
             host TEXT NOT NULL DEFAULT '',
             platform TEXT NOT NULL,
             detector_id TEXT NOT NULL,
             evidence TEXT NOT NULL DEFAULT '',
             seed_recaptured INTEGER NOT NULL DEFAULT 0,
             detected_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
             PRIMARY KEY(run_id,page_key,platform,detector_id)
         );
         CREATE INDEX IF NOT EXISTS platform_detections_run_idx
             ON platform_detections(run_id,host);
         PRAGMA user_version = 6;
         COMMIT;",
    )
}

fn migrate_v6_to_v7(conn: &Connection) -> Result<(), rusqlite::Error> {
    conn.execute_batch("BEGIN IMMEDIATE;")?;
    // Same idempotence rationale as v4→v5: older multi-step upgrades may
    // already have created the current `capture_attempts` definition.
    let _ = conn.execute(
        "ALTER TABLE capture_attempts ADD COLUMN classifier_id TEXT NOT NULL DEFAULT ''",
        [],
    );
    let _ = conn.execute(
        "ALTER TABLE capture_attempts ADD COLUMN classification_decision TEXT NOT NULL DEFAULT ''",
        [],
    );
    conn.execute_batch("PRAGMA user_version = 7; COMMIT;")
}

fn migrate_v7_to_v8(conn: &Connection) -> Result<(), rusqlite::Error> {
    conn.execute_batch("BEGIN IMMEDIATE;")?;
    // Fresh-schema initialization can run while stepping through legacy
    // upgrades, so this additive column may already exist by the time the
    // version reaches seven. SQLite lacks ADD COLUMN IF NOT EXISTS.
    let _ = conn.execute(
        "ALTER TABLE crawl_runs ADD COLUMN termination_reason TEXT NOT NULL DEFAULT ''",
        [],
    );
    conn.execute_batch("PRAGMA user_version = 8; COMMIT;")
}

struct PageContext {
    url: String,
    depth: i64,
    referer: String,
    discovery_source: String,
}

struct AssetContext {
    url: String,
    referer: String,
    discovery_source: String,
}

struct ManifestUpdate<'a> {
    kind: &'a str,
    key: &'a str,
    url: &'a str,
    final_url: &'a str,
    local_path: &'a str,
    status: &'a str,
    referer: &'a str,
    discovery_source: &'a str,
    depth: Option<i64>,
    attempts: Option<i64>,
    content_type: &'a str,
    content_length: Option<u64>,
    content_hash: &'a str,
    etag: &'a str,
    last_modified: &'a str,
    http_status: Option<i64>,
    render_backend: &'a str,
    failure_kind: &'a str,
    failure_reason: &'a str,
}

fn page_context(db: &Connection, key: &str) -> PageContext {
    db.query_row(
        "SELECT url, depth, referer, discovery_source FROM pages WHERE key=?1",
        [key],
        |row| {
            Ok(PageContext {
                url: row.get(0)?,
                depth: row.get(1)?,
                referer: row.get(2)?,
                discovery_source: row.get(3)?,
            })
        },
    )
    .unwrap_or_else(|_| PageContext {
        url: key.to_string(),
        depth: 0,
        referer: String::new(),
        discovery_source: String::new(),
    })
}

fn asset_context(db: &Connection, key: &str) -> AssetContext {
    db.query_row(
        "SELECT url, referer, discovery_source FROM assets WHERE key=?1",
        [key],
        |row| {
            Ok(AssetContext {
                url: row.get(0)?,
                referer: row.get(1)?,
                discovery_source: row.get(2)?,
            })
        },
    )
    .unwrap_or_else(|_| AssetContext {
        url: key.to_string(),
        referer: String::new(),
        discovery_source: String::new(),
    })
}

fn upsert_manifest(db: &Connection, update: ManifestUpdate<'_>) -> Result<(), rusqlite::Error> {
    db.execute(
        "INSERT INTO capture_manifest(
             kind,key,url,final_url,local_path,status,referer,discovery_source,depth,attempts,
             content_type,content_length,content_hash,etag,last_modified,http_status,
             render_backend,failure_kind,failure_reason
         ) VALUES(
             ?1,?2,?3,?4,?5,?6,?7,?8,?9,COALESCE(?10,0),?11,?12,?13,?14,?15,?16,?17,?18,?19
         )
         ON CONFLICT(kind,key) DO UPDATE SET
             url=CASE WHEN excluded.url != '' THEN excluded.url ELSE capture_manifest.url END,
             final_url=CASE WHEN excluded.final_url != '' THEN excluded.final_url ELSE capture_manifest.final_url END,
             local_path=CASE WHEN excluded.local_path != '' THEN excluded.local_path ELSE capture_manifest.local_path END,
             status=excluded.status,
             referer=CASE WHEN excluded.referer != '' THEN excluded.referer ELSE capture_manifest.referer END,
             discovery_source=CASE WHEN excluded.discovery_source != '' THEN excluded.discovery_source ELSE capture_manifest.discovery_source END,
             depth=COALESCE(excluded.depth, capture_manifest.depth),
             attempts=COALESCE(?10, capture_manifest.attempts),
             content_type=CASE WHEN excluded.content_type != '' THEN excluded.content_type ELSE capture_manifest.content_type END,
             content_length=COALESCE(excluded.content_length, capture_manifest.content_length),
             content_hash=CASE WHEN excluded.content_hash != '' THEN excluded.content_hash ELSE capture_manifest.content_hash END,
             etag=CASE WHEN excluded.etag != '' THEN excluded.etag ELSE capture_manifest.etag END,
             last_modified=CASE WHEN excluded.last_modified != '' THEN excluded.last_modified ELSE capture_manifest.last_modified END,
             http_status=COALESCE(excluded.http_status, capture_manifest.http_status),
             render_backend=CASE WHEN excluded.render_backend != '' THEN excluded.render_backend ELSE capture_manifest.render_backend END,
             failure_kind=excluded.failure_kind,
             failure_reason=excluded.failure_reason,
             fetched_at=CASE WHEN excluded.content_hash != '' THEN strftime('%Y-%m-%dT%H:%M:%fZ','now') ELSE capture_manifest.fetched_at END,
             updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')",
        rusqlite::params![
            update.kind,
            update.key,
            update.url,
            update.final_url,
            update.local_path,
            update.status,
            update.referer,
            update.discovery_source,
            update.depth,
            update.attempts,
            update.content_type,
            update.content_length.map(|n| n as i64),
            update.content_hash,
            update.etag,
            update.last_modified,
            update.http_status,
            update.render_backend,
            update.failure_kind,
            update.failure_reason,
        ],
    )?;
    Ok(())
}

fn json_string_array(values: &[String]) -> String {
    let mut output = String::from("[");
    for (index, value) in values.iter().enumerate() {
        if index != 0 {
            output.push(',');
        }
        output.push('"');
        for character in value.chars() {
            match character {
                '"' => output.push_str("\\\""),
                '\\' => output.push_str("\\\\"),
                '\n' => output.push_str("\\n"),
                '\r' => output.push_str("\\r"),
                '\t' => output.push_str("\\t"),
                _ => output.push(character),
            }
        }
        output.push('"');
    }
    output.push(']');
    output
}

fn json_stylesheet_array(values: &[shadowdriver::StylesheetSnapshot]) -> String {
    let mut output = String::from("[");
    for (index, sheet) in values.iter().enumerate() {
        if index != 0 {
            output.push(',');
        }
        output.push_str("{\"url\":");
        output.push_str(&json_string_value(&sheet.url));
        output.push_str(",\"media\":");
        output.push_str(&json_string_value(&sheet.media));
        output.push_str(&format!(
            ",\"disabled\":{},\"readable\":{},\"rule_count\":{},\"order\":{}}}",
            sheet.disabled, sheet.readable, sheet.rule_count, sheet.order
        ));
    }
    output.push(']');
    output
}

fn json_bounds_array(values: &[shadowdriver::HiddenContentBounds]) -> String {
    let mut output = String::from("[");
    for (index, bounds) in values.iter().enumerate() {
        if index != 0 {
            output.push(',');
        }
        output.push_str(&format!(
            "{{\"selector\":{},\"x\":{},\"y\":{},\"width\":{},\"height\":{}}}",
            json_string_value(&bounds.selector),
            bounds.x,
            bounds.y,
            bounds.width,
            bounds.height
        ));
    }
    output.push(']');
    output
}

fn json_active_network_array(values: &[shadowdriver::ActiveNetworkSnapshot]) -> String {
    let mut output = String::from("[");
    for (index, request) in values.iter().enumerate() {
        if index != 0 {
            output.push(',');
        }
        output.push_str(&format!(
            "{{\"session_id\":{},\"target_type\":{},\"frame_id\":{},\"resource_type\":{},\"url\":{}}}",
            json_string_value(&request.session_id),
            json_string_value(&request.target_type),
            json_string_value(&request.frame_id),
            json_string_value(&request.resource_type),
            json_string_value(&request.url),
        ));
    }
    output.push(']');
    output
}

fn json_string_value(value: &str) -> String {
    let encoded = json_string_array(&[value.to_string()]);
    encoded[1..encoded.len() - 1].to_string()
}

/// Compact readiness evidence shared by immutable attempt rows. The manifest
/// retains the complete legacy readiness snapshot; attempts need the terminal
/// decision and the counters that explain a timeout/retry without duplicating
/// every diagnostic inventory.
pub fn readiness_evidence_json(readiness: &shadowdriver::ReadinessSnapshot) -> String {
    format!(
        "{{\"termination\":{},\"reason\":{},\"dom_mutations\":{},\"pending_network\":{},\"pending_images\":{},\"pending_xhr\":{},\"pending_fonts\":{},\"pending_custom_elements\":{},\"cdp_active_requests\":{},\"cdp_seen_requests\":{},\"stable_frames\":{},\"layout_shifts\":{}}}",
        json_string_value(&readiness.termination),
        json_string_value(readiness.termination_reason.as_str()),
        readiness.dom_mutations,
        readiness.pending_network,
        readiness.pending_images,
        readiness.pending_xhr,
        readiness.pending_fonts,
        readiness.pending_custom_elements,
        readiness.cdp_active_requests,
        readiness.cdp_seen_requests,
        readiness.stable_frames,
        readiness.layout_shifts,
    )
}

#[derive(Debug, Default)]
pub struct LoadResult {
    pub state_found: bool,
    pub visited_count: usize,
    pub unseen: Vec<PageResumeEntry>,
    pub assets_unseen: Vec<AssetResumeEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageResumeEntry {
    pub url: String,
    pub depth: usize,
    pub referer: String,
}

pub struct PageOffer {
    pub key: String,
    pub url: String,
    pub depth: usize,
    pub referer: String,
    pub discovery_source: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetResumeEntry {
    pub url: String,
    pub referer: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    fn tmp_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("grab-seen-test-{name}.db"))
    }

    #[test]
    fn test_offer_dedups() {
        let f = Seen::new(0);
        assert!(f.offer("a"));
        assert!(!f.offer("a"));
        assert!(f.offer("b"));
    }

    #[test]
    fn test_mark_visited() {
        let f = Seen::new(0);
        f.offer("a");
        f.mark_visited("a");
        assert!(f.is_visited("a"));
        assert_eq!(f.visited_count(), 1);
    }

    #[test]
    fn test_not_found_is_visited() {
        let f = Seen::new(0);
        f.mark_not_found("a", "https://ex.com/a");
        assert!(f.is_visited("a"));
        assert!(!f.offer("a"));
    }

    #[test]
    fn test_mark_failed_clears_on_visited() {
        let f = Seen::new(0);
        f.offer("a");
        f.mark_failed("a", "https://ex.com/a");
        assert_eq!(f.failed_entries().len(), 1);
        f.offer("a");
        f.mark_visited("a");
        assert_eq!(f.failed_entries().len(), 0);
    }

    #[test]
    fn test_failed_not_reoffered_same_run() {
        let f = Seen::new(0);
        f.offer("a");
        f.mark_failed("a", "https://ex.com/a");
        assert!(!f.offer("a"));
    }

    #[test]
    fn test_failed_reoffered_after_entries_cleared() {
        let f = Seen::new(0);
        f.offer("a");
        f.mark_failed("a", "https://ex.com/a");
        assert_eq!(
            f.failed_entries(),
            vec![("a".to_string(), "https://ex.com/a".to_string())]
        );
        assert!(f.offer("a"));
    }

    #[test]
    fn test_done_asset_is_not_offered_again() {
        let f = Seen::new(0);
        assert!(f.offer_asset("https://ex.com/a.png", "https://ex.com/"));
        f.mark_asset_done("https://ex.com/a.png");
        assert!(!f.offer_asset("https://ex.com/a.png", "https://ex.com/again"));
    }

    #[test]
    fn test_save_load_round_trip() {
        let p = tmp_path("roundtrip");
        let _ = std::fs::remove_file(&p);

        let f = Seen::new(0);
        f.open(&p).unwrap();
        f.offer("k1");
        f.mark_visited("k1");
        f.offer("k2");
        f.mark_failed("k2", "https://ex.com/fail");
        f.offer("k3");
        f.mark_not_found("k4", "https://ex.com/nf");
        f.offer_asset("https://ex.com/a.png", "https://ex.com/");
        f.offer_asset("https://ex.com/b.png", "https://ex.com/");
        f.mark_asset_done("https://ex.com/b.png");
        f.offer_asset("https://ex.com/c.png", "https://ex.com/");
        f.mark_asset_failed("https://ex.com/c.png", "https://ex.com/");

        f.save(&p).unwrap();

        let f2 = Seen::new(0);
        let lr = f2.open(&p).unwrap();
        assert!(lr.state_found);
        assert!(f2.is_visited("k1"));
        assert_eq!(lr.visited_count, 1);
        assert_eq!(
            lr.unseen,
            vec![PageResumeEntry {
                url: "k3".into(),
                depth: 0,
                referer: String::new(),
            }]
        );
        assert!(f2.is_visited("k4"));
        // k2 is failed — caller must drain failed_entries before re-offering.
        let failed = f2.failed_entries();
        assert_eq!(
            failed
                .iter()
                .find(|(k, _)| k == "k2")
                .map(|(_, v)| v.as_str()),
            Some("https://ex.com/fail")
        );
        assert!(f2.offer("k2"));
        assert!(!f2.offer("k3"));

        assert_eq!(
            lr.assets_unseen,
            vec![AssetResumeEntry {
                url: "https://ex.com/a.png".into(),
                referer: "https://ex.com/".into(),
            }]
        );
        assert!(!f2.offer_asset("https://ex.com/a.png", "https://ex.com/"));
        assert!(!f2.offer_asset("https://ex.com/b.png", "https://ex.com/"));
        let af = f2.asset_failed_entries();
        assert_eq!(
            af.iter()
                .find(|(k, _)| k == "https://ex.com/c.png")
                .map(|(_, v)| v.as_str()),
            Some("https://ex.com/")
        );
        assert!(f2.offer_asset("https://ex.com/c.png", "https://ex.com/"));
        assert!(f2.failed_entries().is_empty());
        assert!(f2.asset_failed_entries().is_empty());

        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn test_visited_count_only_counts_visited() {
        let f = Seen::new(0);
        f.offer("a");
        f.mark_visited("a");
        f.mark_failed("b", "https://ex.com/b");
        f.mark_not_found("c", "https://ex.com/c");
        f.offer("d"); // offered but not yet visited
        assert_eq!(f.visited_count(), 1);
    }

    #[test]
    fn test_visited_blocks_reoffer() {
        let f = Seen::new(0);
        f.offer("a");
        f.mark_visited("a");
        assert!(f.is_visited("a"));
        assert!(!f.offer("a"));
    }

    #[test]
    fn test_asset_round_trip_through_file() {
        let p = tmp_path("asset-roundtrip");
        let _ = std::fs::remove_file(&p);

        let f = Seen::new(0);
        f.open(&p).unwrap();
        f.offer_asset("https://ex.com/a.css", "https://ex.com/");
        f.mark_asset_done("https://ex.com/a.css");
        f.offer_asset("https://ex.com/b.js", "https://ex.com/");
        f.mark_asset_failed("https://ex.com/b.js", "https://ex.com/");
        f.save(&p).unwrap();

        let f2 = Seen::new(0);
        let lr = f2.open(&p).unwrap();
        assert!(lr.state_found);
        // a.css was done — should not be re-offerable
        assert!(!f2.offer_asset("https://ex.com/a.css", "https://ex.com/again"));
        // b.js was failed — offerable after draining
        let af = f2.asset_failed_entries();
        assert_eq!(af.len(), 1);
        assert_eq!(af[0].0, "https://ex.com/b.js");
        assert!(f2.offer_asset("https://ex.com/b.js", "https://ex.com/"));

        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn finalized_asset_path_persists_for_update_and_resume_reuse() {
        let p = tmp_path("finalized-asset");
        let _ = std::fs::remove_file(&p);
        let f = Seen::new(0);
        f.open(&p).unwrap();
        let key = "https://ex.com/photo.jpg";
        f.offer_asset_url(key, key, "https://ex.com/", "html");
        f.mark_asset_done_meta(
            key,
            ResourceMeta {
                local_path: "_grab/ex.com/photo.jpg",
                content_type: "image/jpeg",
                content_length: Some(100),
                content_hash: "source",
                etag: None,
                last_modified: None,
            },
        );
        f.mark_asset_finalized(
            key,
            ResourceMeta {
                local_path: "_grab/ex.com/photo.webp",
                content_type: "image/webp",
                content_length: Some(50),
                content_hash: "webp",
                etag: None,
                last_modified: None,
            },
        );
        assert_eq!(
            f.asset_local_path(key).as_deref(),
            Some("_grab/ex.com/photo.webp")
        );
        f.save(&p).unwrap();

        let resumed = Seen::new(0);
        resumed.open(&p).unwrap();
        assert_eq!(
            resumed.asset_local_path(key).as_deref(),
            Some("_grab/ex.com/photo.webp")
        );
        let resources = resumed.completed_resources();
        assert!(resources.iter().any(|resource| {
            resource.key == key
                && resource.local_path == "_grab/ex.com/photo.webp"
                && resource.content_type == "image/webp"
        }));
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn test_metadata_persisted() {
        let p = tmp_path("metadata");
        let _ = std::fs::remove_file(&p);

        let f = Seen::new(0);
        f.open(&p).unwrap();
        f.offer_page(
            "https://ex.com/page",
            "https://ex.com/page",
            2,
            "https://ex.com/",
            "html",
        );
        f.mark_visited_meta(
            "https://ex.com/page",
            "https://ex.com/page",
            ResourceMeta {
                local_path: "page/index.html",
                content_type: "text/html",
                content_length: Some(123),
                content_hash: "pagehash",
                etag: Some("\"abc\""),
                last_modified: Some("Sun, 21 Jun 2026 00:00:00 GMT"),
            },
        );
        f.record_readiness(
            "https://ex.com/page",
            &shadowdriver::ReadinessSnapshot {
                termination: "stable".into(),
                termination_reason: shadowdriver::ReadinessReason::Stable,
                stylesheet_count: 2,
                stylesheet_order: vec!["/base.css".into(), "/page.css".into()],
                stylesheet_details: vec![shadowdriver::StylesheetSnapshot {
                    url: "/base.css".into(),
                    media: "all".into(),
                    disabled: false,
                    readable: true,
                    rule_count: 3,
                    order: 0,
                }],
                ..Default::default()
            },
        );
        f.offer_asset("https://ex.com/img", "https://ex.com/page");
        f.mark_asset_done_meta(
            "https://ex.com/img",
            ResourceMeta {
                local_path: "_grab/ex.com/img",
                content_type: "image/png",
                content_length: Some(456),
                content_hash: "assethash",
                etag: None,
                last_modified: None,
            },
        );
        f.save(&p).unwrap();

        let conn = Connection::open(&p).unwrap();
        let page: (String, String, i64, String) = conn
            .query_row(
                "SELECT local_path, content_type, content_length, etag FROM pages WHERE key=?1",
                ["https://ex.com/page"],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap();
        assert_eq!(
            page,
            (
                "page/index.html".into(),
                "text/html".into(),
                123,
                "\"abc\"".into()
            )
        );

        let asset: (String, String, i64) = conn
            .query_row(
                "SELECT local_path, content_type, content_length FROM assets WHERE key=?1",
                ["https://ex.com/img"],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(asset, ("_grab/ex.com/img".into(), "image/png".into(), 456));

        let page_manifest: (String, String, String, i64, String, String, String, String, String) = conn
            .query_row(
                "SELECT status, local_path, content_hash, depth, referer, discovery_source, fetched_at, readiness_termination, readiness_json \
                 FROM capture_manifest WHERE kind='page' AND key=?1",
                ["https://ex.com/page"],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                        row.get(6)?,
                        row.get(7)?,
                        row.get(8)?,
                    ))
                },
            )
            .unwrap();
        assert!(!page_manifest.6.is_empty());
        assert_eq!(page_manifest.7, "stable");
        assert!(
            page_manifest
                .8
                .contains("\"termination_reason\":\"stable\"")
        );
        assert!(page_manifest.8.contains("/base.css"));
        assert!(page_manifest.8.contains("stylesheet_details"));
        assert!(page_manifest.8.contains("\"rule_count\":3"));
        assert_eq!(
            page_manifest.clone(),
            (
                "visited".into(),
                "page/index.html".into(),
                "pagehash".into(),
                2,
                "https://ex.com/".into(),
                "html".into(),
                page_manifest.6,
                page_manifest.7,
                page_manifest.8,
            )
        );

        let asset_manifest: (String, String, String, String) = conn
            .query_row(
                "SELECT status, local_path, content_hash, referer \
                 FROM capture_manifest WHERE kind='asset' AND key=?1",
                ["https://ex.com/img"],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap();
        assert_eq!(
            asset_manifest,
            (
                "done".into(),
                "_grab/ex.com/img".into(),
                "assethash".into(),
                "https://ex.com/page".into(),
            )
        );

        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn test_prepare_update_requeues_html_only() {
        let f = Seen::new(0);
        f.offer_page("https://ex.com/", "https://ex.com/", 0, "", "seed");
        f.mark_visited_meta(
            "https://ex.com/",
            "https://ex.com/",
            ResourceMeta {
                local_path: "index.html",
                content_type: "text/html",
                content_length: Some(10),
                content_hash: "hash",
                etag: None,
                last_modified: None,
            },
        );
        f.set_link_set_hash("https://ex.com/", "links");
        f.offer_page(
            "https://ex.com/file.pdf",
            "https://ex.com/file.pdf",
            1,
            "https://ex.com/",
            "html",
        );
        f.mark_visited_meta(
            "https://ex.com/file.pdf",
            "https://ex.com/file.pdf",
            ResourceMeta {
                local_path: "_grab/file.pdf",
                content_type: "application/pdf",
                content_length: Some(10),
                content_hash: "pdf",
                etag: None,
                last_modified: None,
            },
        );

        let entries = f.prepare_update();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].url, "https://ex.com/");
        assert!(!f.is_visited("https://ex.com/"));
        assert!(f.is_visited("https://ex.com/file.pdf"));
    }

    #[test]
    fn test_concurrent_offer_exactly_once() {
        // N threads each try to offer the same M keys.
        // Each key must be accepted exactly once.
        const THREADS: usize = 8;
        const KEYS: usize = 100;

        let seen = std::sync::Arc::new(Seen::new(0));
        let accepted = std::sync::Arc::new(Mutex::new(vec![0usize; KEYS]));

        let mut handles = Vec::with_capacity(THREADS);
        for _ in 0..THREADS {
            let seen = Arc::clone(&seen);
            let accepted = Arc::clone(&accepted);
            handles.push(std::thread::spawn(move || {
                for i in 0..KEYS {
                    let key = format!("https://example.com/page{i}");
                    if seen.offer(&key) {
                        accepted.lock().unwrap()[i] += 1;
                    }
                }
            }));
        }
        for h in handles {
            h.join().unwrap();
        }

        let accepted = accepted.lock().unwrap();
        for i in 0..KEYS {
            assert_eq!(
                accepted[i], 1,
                "key page{i} accepted {} times (want 1)",
                accepted[i],
            );
        }
    }

    #[test]
    fn test_concurrent_visited_not_reoffered() {
        // Some threads visit keys, others try to re-offer them.
        // Visited keys must not be re-accepted.
        const KEYS: usize = 50;

        let seen = Arc::new(Seen::new(0));

        // First, offer then visit half the keys.
        for i in 0..KEYS / 2 {
            let key = format!("https://example.com/page{i}");
            assert!(seen.offer(&key));
            seen.mark_visited(&key);
        }

        // Concurrently: one thread tries to re-offer the visited keys,
        // another thread offers+visits the remaining keys.
        let seen_a = Arc::clone(&seen);
        let reoffers = Arc::new(Mutex::new(0usize));
        let reoffers_a = Arc::clone(&reoffers);

        let h1 = std::thread::spawn(move || {
            for i in 0..KEYS / 2 {
                let key = format!("https://example.com/page{i}");
                if seen_a.offer(&key) {
                    *reoffers_a.lock().unwrap() += 1;
                }
            }
        });

        let seen_b = Arc::clone(&seen);
        let h2 = std::thread::spawn(move || {
            for i in KEYS / 2..KEYS {
                let key = format!("https://example.com/page{i}");
                seen_b.offer(&key);
                seen_b.mark_visited(&key);
            }
        });

        h1.join().unwrap();
        h2.join().unwrap();

        assert_eq!(
            *reoffers.lock().unwrap(),
            0,
            "visited keys must not be re-offered"
        );
        assert_eq!(seen.visited_count(), KEYS);
    }

    #[test]
    fn test_open_missing_is_ok() {
        let p = tmp_path("nonexistent");
        let _ = std::fs::remove_file(&p);
        let f = Seen::new(0);
        let lr = f.open(&p).unwrap();
        assert!(!lr.state_found);
        assert_eq!(lr.visited_count, 0);
        assert!(lr.unseen.is_empty());
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn test_crawl_run_history() {
        let p = tmp_path("crawl-runs");
        let _ = std::fs::remove_file(&p);
        let f = Seen::new(5);
        f.open(&p).unwrap();
        f.begin_run("crawl").unwrap();
        f.finish_run(&Progress {
            pages: 3,
            assets: 4,
            page_errors: 1,
            asset_errors: 2,
            skipped: 1,
            ..Progress::default()
        })
        .unwrap();

        let conn = Connection::open(&p).unwrap();
        let row: (String, i64, i64, i64, i64, i64) = conn
            .query_row(
                "SELECT status, pages, assets, page_errors, asset_errors, skipped
                 FROM crawl_runs",
                [],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                    ))
                },
            )
            .unwrap();
        assert_eq!(row, ("completed".into(), 3, 4, 1, 2, 1));
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn test_fresh_schema_has_provenance_policy_and_verification_surfaces() {
        let p = tmp_path("schema-current-fresh");
        let _ = std::fs::remove_file(&p);
        let _ = std::fs::remove_file(p.with_extension("db-wal"));
        let _ = std::fs::remove_file(p.with_extension("db-shm"));

        let f = Seen::new(0);
        f.open(&p).unwrap();
        let conn = Connection::open(&p).unwrap();
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);

        for table in [
            "crawl_runs",
            "browser_sessions",
            "browser_extensions",
            "browser_observed_extension_ids",
            "browser_capture_components",
            "capture_attempts",
            "capture_attempt_resources",
            "discovery_events",
            "platform_detections",
            "verification_runs",
            "verification_pages",
            "body_capture_pages",
            "body_omissions",
        ] {
            let exists: bool = conn
                .query_row(
                    "SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1",
                    [table],
                    |_| Ok(()),
                )
                .is_ok();
            assert!(exists, "missing {table}");
        }

        for (table, column) in [
            ("crawl_runs", "package_version"),
            ("crawl_runs", "config_hash"),
            ("crawl_runs", "config_snapshot"),
            ("crawl_runs", "seed_origin"),
            ("capture_manifest", "latest_attempt_id"),
            ("capture_attempts", "network_observations_truncated"),
            ("capture_attempts", "site_policy_hash"),
            ("capture_attempts", "policy_contributors_json"),
            ("capture_attempts", "classifier_id"),
            ("capture_attempts", "classification_decision"),
            ("browser_extensions", "content_hash"),
            ("capture_attempt_resources", "body_collected"),
            ("discovery_events", "occurrences"),
            ("platform_detections", "seed_recaptured"),
            ("verification_pages", "failure_reason"),
        ] {
            let mut stmt = conn
                .prepare(&format!("PRAGMA table_info({table})"))
                .unwrap();
            let found = stmt
                .query_map([], |row| row.get::<_, String>(1))
                .unwrap()
                .filter_map(Result::ok)
                .any(|name| name == column);
            assert!(found, "missing {table}.{column}");
        }

        let _ = std::fs::remove_file(&p);
        let _ = std::fs::remove_file(p.with_extension("db-wal"));
        let _ = std::fs::remove_file(p.with_extension("db-shm"));
    }

    #[test]
    fn test_old_state_db_v8_is_discarded() {
        let p = tmp_path("old-schema-v8");
        let _ = std::fs::remove_file(&p);
        let _ = std::fs::remove_file(p.with_extension("db-wal"));
        let _ = std::fs::remove_file(p.with_extension("db-shm"));
        {
            let conn = Connection::open(&p).unwrap();
            conn.execute_batch(
                "PRAGMA user_version = 8;
                 CREATE TABLE pages (
                     key TEXT PRIMARY KEY,
                     url TEXT NOT NULL DEFAULT '',
                     status TEXT NOT NULL,
                     attempts INTEGER NOT NULL DEFAULT 0
                 );",
            )
            .unwrap();
        }

        let f = Seen::new(0);
        let loaded = f.open(&p).unwrap();
        assert!(loaded.state_found);
        assert_eq!(loaded.visited_count, 0);
        assert!(loaded.unseen.is_empty());
        assert!(f.offer_page("https://ex.com/new", "https://ex.com/new", 0, "", ""));
        let conn = Connection::open(&p).unwrap();
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);

        let _ = std::fs::remove_file(&p);
        let _ = std::fs::remove_file(p.with_extension("db-wal"));
        let _ = std::fs::remove_file(p.with_extension("db-shm"));
    }

    #[test]
    fn test_a_state_db_that_is_not_a_database_is_recreated() {
        let p = tmp_path("damaged-state");
        let _ = std::fs::remove_file(&p);
        let _ = std::fs::remove_file(p.with_extension("db-wal"));
        let _ = std::fs::remove_file(p.with_extension("db-shm"));
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, b"not a database at all".repeat(40)).unwrap();

        let f = Seen::new(0);
        let loaded = f.open(&p).unwrap();
        assert!(loaded.state_found);
        let conn = Connection::open(&p).unwrap();
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);
        let tables: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(tables > 0);
        assert!(!f.is_visited("k1"));
        assert!(f.open(&p).is_ok());
        let resumed = Seen::new(0);
        resumed.open(&p).unwrap();
        assert!(!resumed.is_visited("k1"));

        let _ = std::fs::remove_file(&p);
        let _ = std::fs::remove_file(p.with_extension("db-wal"));
        let _ = std::fs::remove_file(p.with_extension("db-shm"));
    }

    #[test]
    fn browser_sessions_deduplicate_one_generation_per_run() {
        let seen = Seen::new(0);
        seen.begin_run("crawl").unwrap();
        let browser = shadowdriver::BrowserSessionProvenance {
            native_compatibility: shadowdriver::NativeCompatibilityMode::Disabled,
            instrumentation: shadowdriver::BrowserInstrumentation::InstrumentedCapture,
            launch_policy_verified: true,
            generation: 1,
            product: "Chrome/152.0.0.0".to_owned(),
            revision: "r123".to_owned(),
            protocol_version: "1.3".to_owned(),
            user_agent: "test-agent".to_owned(),
            js_version: "12.3".to_owned(),
            headless: true,
            identity_mode: shadowdriver::BrowserIdentityMode::Emulated,
            viewport_width: 1280,
            viewport_height: 720,
            locale: Some("en-US".to_owned()),
            timezone: Some("America/Los_Angeles".to_owned()),
            launch_policy_hash: "launch".to_owned(),
            capture_build_hash: "capture".to_owned(),
            extensions: vec![shadowdriver::ExtensionProvenance {
                manifest_version: 3,
                name: "Fixture extension".to_owned(),
                version: "1.0.0".to_owned(),
                content_hash: "extension-content".to_owned(),
            }],
            capture_components: vec![shadowdriver::CaptureComponentProvenance {
                name: "fixture-component".to_owned(),
                content_hash: "component-content".to_owned(),
            }],
            observed_extension_ids: vec!["abcdef".to_owned()],
        };

        let first = seen.record_browser_session(&browser).unwrap();
        assert_eq!(seen.record_browser_session(&browser).unwrap(), first);
        let mut replacement = browser.clone();
        replacement.generation = 2;
        let second = seen.record_browser_session(&replacement).unwrap();
        assert_ne!(first, second);

        let db = seen.db.lock().unwrap();
        let sessions: i64 = db
            .query_row("SELECT COUNT(*) FROM browser_sessions", [], |row| {
                row.get(0)
            })
            .unwrap();
        let extension: (i64, String) = db
            .query_row(
                "SELECT manifest_version,content_hash FROM browser_extensions WHERE browser_session_id=?1",
                [first],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        let observed: String = db
            .query_row(
                "SELECT extension_id FROM browser_observed_extension_ids WHERE browser_session_id=?1",
                [first],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(sessions, 2);
        assert_eq!(extension, (3, "extension-content".to_owned()));
        assert_eq!(observed, "abcdef");
    }

    #[test]
    fn capture_attempts_append_and_manifest_points_to_latest_attempt() {
        let seen = Seen::new(0);
        seen.begin_run("crawl").unwrap();
        let key = "https://example.test/";
        seen.offer_page(key, key, 0, "", "seed");

        let first = seen
            .begin_capture_attempt(CaptureAttemptStart {
                kind: CaptureAttemptKind::Page,
                key,
                url: key,
                browser_session_id: None,
                capture_policy_hash: "policy-a",
                site_policy_hash: "site-a",
                policy_contributors_json: "[]",
            })
            .unwrap();
        seen.finish_capture_attempt(
            first,
            CaptureAttemptFinish {
                outcome: CaptureAttemptOutcome::Retry,
                final_url: "",
                http_status: Some(429),
                content_type: "text/html",
                content_length: Some(12),
                content_hash: "",
                failure_kind: "rate_limited",
                failure_reason: "fixture retry",
                readiness_termination: "",
                readiness_json: "{}",
                stage_timings_json: "[]",
                hook_results_json: "[]",
                fingerprint_json: "{}",
                network_observations_truncated: false,
                classifier_id: "fixture",
                classification_decision: "failed",
            },
        )
        .unwrap();

        let second = seen
            .begin_capture_attempt(CaptureAttemptStart {
                kind: CaptureAttemptKind::Page,
                key,
                url: key,
                browser_session_id: None,
                capture_policy_hash: "policy-a",
                site_policy_hash: "site-a",
                policy_contributors_json: "[]",
            })
            .unwrap();
        seen.record_attempt_resource(
            second,
            CaptureAttemptResource {
                resource_url: "https://example.test/app.css",
                canonical_key: "https://example.test/app.css",
                resource_kind: "stylesheet",
                outcome: "success",
                http_status: Some(200),
                content_type: "text/css",
                content_length: Some(4),
                content_hash: "csshash",
                local_path: "app.css",
                failed: false,
                failure_reason: "",
                from_cache: false,
                body_collected: true,
            },
        )
        .unwrap();
        seen.finish_capture_attempt(
            second,
            CaptureAttemptFinish::success(key, "text/html", Some(99), "pagehash"),
        )
        .unwrap();
        assert!(
            seen.finish_capture_attempt(
                second,
                CaptureAttemptFinish::success(key, "text/html", None, "")
            )
            .is_err()
        );
        seen.mark_visited_meta(
            key,
            key,
            ResourceMeta {
                local_path: "index.html",
                content_type: "text/html",
                content_length: Some(99),
                content_hash: "pagehash",
                etag: None,
                last_modified: None,
            },
        );
        seen.set_manifest_latest_attempt(CaptureAttemptKind::Page, key, second)
            .unwrap();

        let db = seen.db.lock().unwrap();
        let attempts: Vec<(i64, String, String)> = db
            .prepare("SELECT attempt_index,outcome,failure_kind FROM capture_attempts ORDER BY attempt_index")
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        let latest: i64 = db
            .query_row(
                "SELECT latest_attempt_id FROM capture_manifest WHERE kind='page' AND key=?1",
                [key],
                |row| row.get(0),
            )
            .unwrap();
        let resource: (i64, i64) = db
            .query_row(
                "SELECT body_collected,failed FROM capture_attempt_resources WHERE capture_attempt_id=?1",
                [second],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(
            attempts,
            vec![
                (1, "retry".to_owned(), "rate_limited".to_owned()),
                (2, "success".to_owned(), String::new()),
            ]
        );
        assert_eq!(latest, second);
        assert_eq!(resource, (1, 0));
    }

    #[test]
    fn runtime_budget_closes_open_attempts_and_run_without_consuming_resume_work() {
        let seen = Seen::new(0);
        seen.begin_run("crawl").unwrap();
        let key = "https://example.test/queued";
        assert!(seen.offer_page(key, key, 0, "", "seed"));
        let attempt = seen
            .begin_capture_attempt(CaptureAttemptStart {
                kind: CaptureAttemptKind::Page,
                key,
                url: key,
                browser_session_id: None,
                capture_policy_hash: "fixture-policy",
                site_policy_hash: "fixture-site-policy",
                policy_contributors_json: "[]",
            })
            .unwrap();

        assert_eq!(
            seen.interrupt_open_capture_attempts("runtime-budget").unwrap(),
            1
        );
        seen.interrupt_run(&Progress::default(), "runtime-budget")
            .unwrap();

        let db = seen.db.lock().unwrap();
        let run: (String, String, Option<String>) = db
            .query_row(
                "SELECT status,termination_reason,finished_at FROM crawl_runs",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(run.0, "interrupted");
        assert_eq!(run.1, "runtime-budget");
        assert!(run.2.is_some());
        let evidence: (String, String, Option<String>) = db
            .query_row(
                "SELECT outcome,failure_kind,finished_at FROM capture_attempts WHERE id=?1",
                [attempt],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(evidence.0, "retry");
        assert_eq!(evidence.1, "runtime-budget");
        assert!(evidence.2.is_some());
        let scheduler_status: String = db
            .query_row("SELECT status FROM pages WHERE key=?1", [key], |row| row.get(0))
            .unwrap();
        assert_eq!(scheduler_status, "seen");
    }

    #[test]
    fn discovery_events_roll_up_identical_decisions_per_run() {
        let seen = Seen::new(0);
        seen.begin_run("crawl").unwrap();
        for _ in 0..3 {
            seen.record_discovery(
                "page",
                "https://example.test/about",
                "https://example.test/about",
                Some(1),
                "link",
                "https://example.test/",
                false,
                "outside_scope",
            );
        }
        let db = seen.db.lock().unwrap();
        let row: (i64, String, i64) = db
            .query_row(
                "SELECT occurrences,reason,accepted FROM discovery_events",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(row, (3, "outside_scope".to_owned(), 0));
    }

    #[test]
    fn test_old_state_db_is_discarded() {
        let p = tmp_path("old-schema");
        let _ = std::fs::remove_file(&p);
        {
            let conn = Connection::open(&p).unwrap();
            conn.execute_batch(
                "PRAGMA user_version = 0;
                 CREATE TABLE pages (
                     key TEXT PRIMARY KEY,
                     url TEXT NOT NULL DEFAULT '',
                     status TEXT NOT NULL,
                     attempts INTEGER NOT NULL DEFAULT 0
                 );",
            )
            .unwrap();
        }

        let f = Seen::new(0);
        let lr = f.open(&p).unwrap();
        assert!(lr.state_found);
        assert_eq!(lr.visited_count, 0);
        assert!(lr.unseen.is_empty());
        assert!(f.offer_page("https://ex.com/new", "https://ex.com/new", 0, "", ""));

        let _ = std::fs::remove_file(&p);
    }

    /// Regression: sitemap URLs often carry a trailing slash (/page/) while
    /// crawled links may not (/page). The two must dedup to the same key so
    /// that a resume doesn't re-render every sitemap URL.
    #[test]
    fn test_sitemap_trailing_slash_dedup() {
        // Simulate a crawled link (no trailing slash).
        let crawled = url::Url::parse("https://example.com/about").unwrap();
        let crawled_key = crate::urlx::key(&crawled);

        // Simulate a sitemap URL (with trailing slash).
        let sitemap = url::Url::parse("https://example.com/about/").unwrap();
        let sitemap_key = crate::urlx::key(&sitemap);

        assert_eq!(
            crawled_key, sitemap_key,
            "trailing-slash sitemap URL must share the same key as the crawled URL"
        );

        let f = Seen::new(0);
        f.offer(&crawled_key);
        f.mark_visited(&crawled_key);

        // The sitemap URL (normalized) must be recognised as already visited.
        assert!(
            f.is_visited(&sitemap_key),
            "sitemap URL with trailing slash must match already-visited crawled URL"
        );
    }

    #[test]
    fn recording_a_page_again_replaces_its_earlier_omissions() {
        let p = tmp_path("body-capture-replace");
        let seen = Seen::new(0);
        seen.open(&p).unwrap();
        seen.begin_run_with_provenance("crawl", &CrawlRunProvenance::empty())
            .unwrap();
        let page = "https://example.com/";
        assert!(seen.offer_page(page, page, 0, "", "seed"));
        seen.mark_visited_meta(
            page,
            page,
            ResourceMeta {
                local_path: "index.html",
                content_type: "text/html",
                content_length: None,
                content_hash: "",
                etag: None,
                last_modified: None,
            },
        )
        .unwrap();
        let css = crate::seen::BodyOmissionRecord {
            url: "https://example.com/a.css".into(),
            asset_key: "https://example.com/a.css".into(),
            resource_type: "Stylesheet".into(),
            reason: "read_failed".into(),
            detail: "boom".into(),
        };
        seen.record_body_capture(page, std::slice::from_ref(&css), 1, false)
            .unwrap();
        seen.mark_asset_done_meta(
            &css.asset_key,
            ResourceMeta {
                local_path: "a.css",
                content_type: "text/css",
                content_length: None,
                content_hash: "",
                etag: None,
                last_modified: None,
            },
        )
        .unwrap();
        let first = seen.omitted_bodies().unwrap();
        assert_eq!(first.rows.len(), 1);
        assert_eq!(first.rows[0].asset_status.as_deref(), Some("done"));
        assert_eq!((first.pages_assessed, first.pages_visited), (1, 1));
        seen.record_body_capture(page, &[], 0, false).unwrap();
        let second = seen.omitted_bodies().unwrap();
        assert!(second.rows.is_empty());
        assert_eq!(second.pages_assessed, 1);
        seen.save(&p).unwrap();
        let conn = Connection::open(&p).unwrap();
        let loaded = load_omitted_bodies(&conn).unwrap();
        assert_eq!(loaded.pages_assessed, 1);
        let _ = std::fs::remove_file(&p);
        let _ = std::fs::remove_file(p.with_extension("db-wal"));
        let _ = std::fs::remove_file(p.with_extension("db-shm"));
    }

    fn browser_provenance(generation: u64) -> shadowdriver::BrowserSessionProvenance {
        shadowdriver::BrowserSessionProvenance {
            native_compatibility: shadowdriver::NativeCompatibilityMode::Disabled,
            instrumentation: shadowdriver::BrowserInstrumentation::InstrumentedCapture,
            launch_policy_verified: true,
            generation,
            product: "Chrome/152.0.0.0".to_owned(),
            revision: "r123".to_owned(),
            protocol_version: "1.3".to_owned(),
            user_agent: "test-agent".to_owned(),
            js_version: "12.3".to_owned(),
            headless: true,
            identity_mode: shadowdriver::BrowserIdentityMode::Emulated,
            viewport_width: 1280,
            viewport_height: 720,
            locale: Some("en-US".to_owned()),
            timezone: Some("America/Los_Angeles".to_owned()),
            launch_policy_hash: "launch".to_owned(),
            capture_build_hash: "capture".to_owned(),
            extensions: vec![shadowdriver::ExtensionProvenance {
                manifest_version: 3,
                name: "Fixture extension".to_owned(),
                version: "1.0.0".to_owned(),
                content_hash: "extension-content".to_owned(),
            }],
            capture_components: vec![shadowdriver::CaptureComponentProvenance {
                name: "fixture-component".to_owned(),
                content_hash: "component-content".to_owned(),
            }],
            observed_extension_ids: vec!["abcdef".to_owned()],
        }
    }

    fn attempt_start<'a>(
        kind: CaptureAttemptKind,
        key: &'a str,
        url: &'a str,
    ) -> CaptureAttemptStart<'a> {
        CaptureAttemptStart {
            kind,
            key,
            url,
            browser_session_id: None,
            capture_policy_hash: "policy-a",
            site_policy_hash: "site-a",
            policy_contributors_json: "[]",
        }
    }

    fn fresh_db_path(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "grab-seen-{name}-{}-{}",
            std::process::id(),
            fastrand::u64(..)
        ));
        std::fs::create_dir_all(&path).unwrap();
        path.join("state.db")
    }

    fn remove_db(path: &Path) {
        let _ = std::fs::remove_file(path);
        let _ = std::fs::remove_file(path.with_file_name("state.db-wal"));
        let _ = std::fs::remove_file(path.with_file_name("state.db-shm"));
        if let Some(parent) = path.parent() {
            let _ = std::fs::remove_dir_all(parent);
        }
    }

    fn scalar_i64(seen: &Seen, sql: &str) -> i64 {
        let db = seen.db.lock().unwrap();
        db.query_row(sql, [], |row| row.get(0)).unwrap()
    }

    #[test]
    fn test_schema_matches_the_ddl() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        let mut created = std::collections::BTreeMap::new();
        let mut stmt = conn
            .prepare("SELECT name, sql FROM sqlite_master")
            .unwrap();
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<String>>(1)?,
                ))
            })
            .unwrap()
            .filter_map(Result::ok)
            .collect::<Vec<_>>();
        for (name, sql) in rows {
            created.insert(
                name,
                sql.unwrap_or_default()
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" "),
            );
        }
        assert!(created["pages"].contains("CREATE TABLE pages"));
        assert!(created["pages"].contains(
            "CHECK (status IN ('seen','visited','failed','not_found','skipped','retry'))"
        ));
        assert!(created["assets"].contains("CHECK (status IN ('seen','done','failed','retry'))"));
        assert!(created["capture_manifest"].contains("PRIMARY KEY(kind, key)"));
        assert!(
            created["browser_sessions"]
                .contains("CHECK ((run_id IS NOT NULL AND verification_run_id IS NULL)")
        );
        assert!(created["browser_sessions"].contains("UNIQUE(run_id, generation)"));
        assert!(
            created["browser_sessions"]
                .contains("UNIQUE(verification_run_id, generation)")
        );
        assert!(created["capture_attempts"].contains("CHECK (kind IN ('page','asset'))"));
        assert!(
            created["capture_attempts"]
                .contains("UNIQUE(run_id, kind, key, attempt_index)")
        );
        assert!(created["discovery_events"].contains(
            "PRIMARY KEY(run_id, kind, canonical_key, accepted, reason, policy_id)"
        ));
        assert!(created.contains_key("discovery_events_key_idx"));
        assert!(
            created["platform_detections"]
                .contains("PRIMARY KEY(run_id,page_key,platform,detector_id)")
        );
        assert!(
            created["verification_pages"]
                .contains("UNIQUE(verification_run_id, page_key)")
        );
        assert_eq!(
            created["capture_manifest_status_idx"],
            "CREATE INDEX capture_manifest_status_idx ON capture_manifest(status, kind)"
        );
        init_schema(&conn).unwrap();
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);
    }

    #[test]
    fn test_pragmas_are_durable() {
        let path = fresh_db_path("pragmas");
        let seen = Seen::new(0);
        seen.open(&path).unwrap();
        let db = seen.db.lock().unwrap();
        let journal_mode: String = db
            .query_row("PRAGMA journal_mode", [], |row| row.get(0))
            .unwrap();
        let synchronous: i64 = db
            .query_row("PRAGMA synchronous", [], |row| row.get(0))
            .unwrap();
        let busy_timeout: i64 = db
            .query_row("PRAGMA busy_timeout", [], |row| row.get(0))
            .unwrap();
        let foreign_keys: i64 = db
            .query_row("PRAGMA foreign_keys", [], |row| row.get(0))
            .unwrap();
        assert_eq!(journal_mode, "wal");
        assert_eq!(synchronous, 1);
        assert_eq!(busy_timeout, 5000);
        assert_eq!(foreign_keys, 0);
        drop(db);
        remove_db(&path);
    }

    #[test]
    fn test_bounded_evidence_text_truncates_on_a_character_boundary() {
        assert_eq!(bounded_evidence_text("short", 32), "short");
        assert_eq!(bounded_evidence_text("exactly-ten", 11), "exactly-ten");
        assert_eq!(
            bounded_evidence_text("abcdefghij", 4),
            "abcd…[truncated]"
        );
        assert_eq!(bounded_evidence_text("✓✓", 2), "…[truncated]");
        assert_eq!(bounded_evidence_text("a✓", 2), "a…[truncated]");
    }

    #[test]
    fn test_attempt_evidence_is_bounded() {
        let seen = Seen::new(0);
        seen.begin_run("crawl").unwrap();
        let policy = "p".repeat(400);
        let attempt = seen
            .begin_capture_attempt(CaptureAttemptStart {
                kind: CaptureAttemptKind::Asset,
                key: "asset-key",
                url: "https://example.com/a.png",
                browser_session_id: None,
                capture_policy_hash: &policy,
                site_policy_hash: "s",
                policy_contributors_json: "j",
            })
            .unwrap();
        let stored: String = seen
            .db
            .lock()
            .unwrap()
            .query_row("SELECT capture_policy_hash FROM capture_attempts", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(stored, format!("{}…[truncated]", "p".repeat(256)));
        seen.finish_capture_attempt(
            attempt,
            CaptureAttemptFinish {
                outcome: CaptureAttemptOutcome::Failed,
                final_url: "https://example.com/a.png",
                http_status: Some(500),
                content_type: "image/png",
                content_length: None,
                content_hash: "",
                failure_kind: crate::errors::ErrorKind::AssetHttp.as_str(),
                failure_reason: "boom",
                readiness_termination: "",
                readiness_json: "",
                stage_timings_json: "",
                hook_results_json: "",
                fingerprint_json: "",
                network_observations_truncated: true,
                classifier_id: "",
                classification_decision: "",
            },
        )
        .unwrap();
        let row: (String, Option<i64>, Option<i64>, String, i64) = seen
            .db
            .lock()
            .unwrap()
            .query_row(
                "SELECT outcome, http_status, content_length, failure_kind, network_observations_truncated FROM capture_attempts WHERE id=?1",
                [attempt],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
            )
            .unwrap();
        assert_eq!(
            row,
            (
                "failed".to_string(),
                Some(500),
                None,
                "asset-http".to_string(),
                1
            )
        );
    }

    #[test]
    fn test_attempt_state_updates_require_an_open_row() {
        let seen = Seen::new(0);
        seen.begin_run("crawl").unwrap();
        let attempt = seen
            .begin_capture_attempt(attempt_start(
                CaptureAttemptKind::Page,
                "p",
                "https://example.com/",
            ))
            .unwrap();
        seen.set_capture_attempt_browser_session(attempt, 7).unwrap();
        seen.set_capture_attempt_policy_hash(attempt, "resolved")
            .unwrap();
        let row: (Option<i64>, String) = seen
            .db
            .lock()
            .unwrap()
            .query_row(
                "SELECT browser_session_id, capture_policy_hash FROM capture_attempts",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(row, (Some(7), "resolved".to_string()));
        seen.finish_capture_attempt(
            attempt,
            CaptureAttemptFinish::success("", "text/html", None, ""),
        )
        .unwrap();
        assert!(
            seen.set_capture_attempt_browser_session(attempt, 8)
                .is_err()
        );
        assert!(
            seen.set_capture_attempt_policy_hash(attempt, "late")
                .is_err()
        );
    }

    #[test]
    fn test_evidence_requires_an_active_run() {
        let seen = Seen::new(0);
        assert!(seen.record_browser_session(&browser_provenance(1)).is_err());
        assert!(
            seen.begin_capture_attempt(attempt_start(
                CaptureAttemptKind::Page,
                "p",
                "https://example.com/",
            ))
            .is_err()
        );
        seen.record_discovery("page", "k", "u", None, "link", "", true, "accepted");
        seen.record_platform_detection("k", "host", "platform", "detector", "evidence", false);
        assert_eq!(scalar_i64(&seen, "SELECT COUNT(*) FROM discovery_events"), 0);
        assert_eq!(
            scalar_i64(&seen, "SELECT COUNT(*) FROM platform_detections"),
            0
        );
    }

    #[test]
    fn test_begin_run_closes_an_abandoned_run() {
        let seen = Seen::new(0);
        seen.begin_run("crawl").unwrap();
        seen.begin_run_with_provenance(
            "update",
            &CrawlRunProvenance {
                package_version: "2.0.0".to_string(),
                ..CrawlRunProvenance::empty()
            },
        )
        .unwrap();
        let rows: Vec<(String, String, String)> = seen
            .db
            .lock()
            .unwrap()
            .prepare("SELECT status, termination_reason, mode FROM crawl_runs ORDER BY id")
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        assert_eq!(
            rows,
            vec![
                (
                    "interrupted".to_string(),
                    "abandoned".to_string(),
                    "crawl".to_string()
                ),
                (
                    "running".to_string(),
                    String::new(),
                    "update".to_string()
                ),
            ]
        );
        assert_eq!(
            scalar_i64(
                &seen,
                "SELECT COUNT(*) FROM crawl_runs WHERE status='running'"
            ),
            1
        );
    }

    #[test]
    fn test_finish_and_interrupt_are_noops_without_a_run() {
        let seen = Seen::new(0);
        seen.finish_run(&Progress {
            pages: 1,
            ..Progress::default()
        })
        .unwrap();
        seen.interrupt_run(
            &Progress {
                pages: 1,
                ..Progress::default()
            },
            "signal",
        )
        .unwrap();
        assert_eq!(seen.interrupt_open_capture_attempts("signal").unwrap(), 0);
        assert_eq!(scalar_i64(&seen, "SELECT COUNT(*) FROM crawl_runs"), 0);
    }

    #[test]
    fn test_max_attempts_exhaustion_deletes_failed_rows() {
        let seen = Seen::new(3);
        seen.offer("a");
        seen.mark_failed("a", "https://example.com/a");
        assert_eq!(
            seen.failed_entries(),
            vec![(
                "a".to_string(),
                "https://example.com/a".to_string()
            )]
        );
        assert!(seen.offer_page("a", "https://example.com/a", 0, "", ""));
        seen.mark_failed("a", "https://example.com/a");
        assert!(seen.failed_entries().is_empty());
        assert_eq!(scalar_i64(&seen, "SELECT COUNT(*) FROM pages"), 0);
        assert!(seen.offer_page("a", "https://example.com/a", 0, "", ""));
        let attempts: i64 = seen
            .db
            .lock()
            .unwrap()
            .query_row("SELECT attempts FROM pages WHERE key='a'", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(attempts, 0);

        seen.offer_asset("asset", "");
        seen.mark_asset_failed("asset", "");
        assert_eq!(
            seen.asset_failed_entries(),
            vec![("asset".to_string(), String::new())]
        );
        assert!(seen.offer_asset("asset", ""));
        seen.mark_asset_failed("asset", "");
        assert!(seen.asset_failed_entries().is_empty());
        assert_eq!(scalar_i64(&seen, "SELECT COUNT(*) FROM assets"), 0);
    }

    #[test]
    fn test_mark_asset_failed_keeps_url_and_referer() {
        let seen = Seen::new(0);
        seen.offer_asset_url("k", "https://example.com/a.png", "https://example.com/", "img");
        seen.mark_asset_failed_reason(
            "k",
            "https://example.com/page",
            crate::errors::ErrorKind::Timeout,
            "slow",
            None,
        );
        let asset: (String, String, String, i64) = seen
            .db
            .lock()
            .unwrap()
            .query_row(
                "SELECT url, referer, status, attempts FROM assets WHERE key='k'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap();
        assert_eq!(
            asset,
            (
                "https://example.com/a.png".to_string(),
                "https://example.com/page".to_string(),
                "failed".to_string(),
                1
            )
        );
        let manifest: (String, String, String, Option<i64>, String) = seen
            .db
            .lock()
            .unwrap()
            .query_row(
                "SELECT status, failure_kind, failure_reason, http_status, local_path FROM capture_manifest WHERE kind='asset' AND key='k'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
            )
            .unwrap();
        assert_eq!(
            manifest,
            (
                "failed".to_string(),
                "timeout".to_string(),
                "slow".to_string(),
                None,
                String::new()
            )
        );
    }

    #[test]
    fn test_retry_asset_clears_only_failed_rows() {
        let seen = Seen::new(0);
        seen.offer_asset_url("k", "https://example.com/a.png", "https://example.com/", "img");
        seen.mark_asset_failed_reason(
            "k",
            "https://example.com/",
            crate::errors::ErrorKind::AssetHttp,
            "500",
            Some(500),
        );
        assert_eq!(
            seen.asset_failed_entries(),
            vec![(
                "k".to_string(),
                "https://example.com/".to_string()
            )]
        );
        assert!(seen.offer_asset("k", "https://example.com/"));
        assert!(seen.asset_failed_entries().is_empty());
        seen.mark_asset_failed("k", "");
        assert!(seen.retry_asset("k"));
        assert!(!seen.retry_asset("k"));
    }

    #[test]
    fn test_mark_asset_skipped_records_a_done_scheduler_row() {
        let seen = Seen::new(0);
        seen.offer_asset("k", "");
        seen.mark_asset_skipped("k", crate::errors::ErrorKind::RobotsDenied, "robots.txt");
        assert!(seen.asset_is_done("k"));
        assert!(!seen.offer_asset("k", ""));
        let manifest: Vec<(String, String, String)> = seen
            .db
            .lock()
            .unwrap()
            .prepare("SELECT status, failure_kind, failure_reason FROM capture_manifest")
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        assert_eq!(
            manifest,
            vec![(
                "skipped".to_string(),
                "robots-denied".to_string(),
                "robots.txt".to_string()
            )]
        );
    }

    #[test]
    fn test_page_skipped_and_not_found_manifest_rows() {
        let seen = Seen::new(0);
        seen.offer_page(
            "p",
            "https://example.com/p",
            2,
            "https://example.com/",
            "link",
        );
        seen.mark_page_skipped(
            "p",
            "https://example.com/p",
            crate::errors::ErrorKind::RobotsDenied,
            "disallowed",
        );
        assert!(seen.is_visited("p"));
        let skipped: Vec<(String, String, String, String, i64, String, String)> = seen
            .db
            .lock()
            .unwrap()
            .prepare(
                "SELECT kind, status, failure_kind, failure_reason, depth, referer, discovery_source FROM capture_manifest",
            )
            .unwrap()
            .query_map([], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                ))
            })
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        assert_eq!(
            skipped,
            vec![(
                "page".to_string(),
                "skipped".to_string(),
                "robots-denied".to_string(),
                "disallowed".to_string(),
                2,
                "https://example.com/".to_string(),
                "link".to_string()
            )]
        );

        seen.offer_page(
            "missing",
            "https://example.com/missing",
            1,
            "",
            "sitemap",
        );
        seen.mark_not_found_status("missing", "https://example.com/missing", Some(404));
        let missing: Vec<(String, Option<i64>, String, String)> = seen
            .db
            .lock()
            .unwrap()
            .prepare(
                "SELECT status, http_status, failure_kind, final_url FROM capture_manifest WHERE key='missing'",
            )
            .unwrap()
            .query_map([], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        assert_eq!(
            missing,
            vec![(
                "not_found".to_string(),
                Some(404),
                "page-not-found".to_string(),
                "https://example.com/missing".to_string()
            )]
        );
    }

    #[test]
    fn test_manifest_upsert_preserves_previously_known_fields() {
        let seen = Seen::new(0);
        seen.offer_page(
            "p",
            "https://example.com/p",
            2,
            "https://example.com/",
            "link",
        );
        seen.mark_visited_meta(
            "p",
            "https://example.com/p",
            ResourceMeta {
                local_path: "p.html",
                content_type: "text/html",
                content_length: Some(10),
                content_hash: "hash",
                etag: Some("\"e\""),
                last_modified: Some("Mon, 01 Jan 2024 00:00:00 GMT"),
            },
        )
        .unwrap();
        seen.mark_failed_reason(
            "p",
            "",
            crate::errors::ErrorKind::PageRender,
            "boom",
        );
        let row: (
            String,
            String,
            i64,
            String,
            String,
            i64,
            String,
            String,
            String,
            String,
        ) = seen
            .db
            .lock()
            .unwrap()
            .query_row(
                "SELECT status, url, depth, referer, content_type, content_length, content_hash, failure_kind, failure_reason, render_backend FROM capture_manifest WHERE key='p'",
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
                        row.get(7)?,
                        row.get(8)?,
                        row.get(9)?,
                    ))
                },
            )
            .unwrap();
        assert_eq!(
            row,
            (
                "failed".to_string(),
                "https://example.com/p".to_string(),
                2,
                "https://example.com/".to_string(),
                "text/html".to_string(),
                10,
                "hash".to_string(),
                "page-render".to_string(),
                "boom".to_string(),
                "browser".to_string()
            )
        );
    }

    #[test]
    fn test_completed_resources_lists_only_terminal_rows() {
        let seen = Seen::new(0);
        seen.offer("p");
        seen.mark_visited_meta(
            "p",
            "",
            ResourceMeta {
                local_path: "index.html",
                content_type: "text/html",
                content_length: None,
                content_hash: "",
                etag: None,
                last_modified: None,
            },
        )
        .unwrap();
        seen.offer_asset("a", "");
        seen.mark_asset_done_meta(
            "a",
            ResourceMeta {
                local_path: "a.css",
                content_type: "text/css",
                content_length: None,
                content_hash: "",
                etag: None,
                last_modified: None,
            },
        )
        .unwrap();
        seen.offer_asset("skipped", "");
        seen.mark_asset_skipped(
            "skipped",
            crate::errors::ErrorKind::AssetTooSmall,
            "tiny",
        );
        seen.offer("pending");
        let resources: Vec<(String, String, String)> = seen
            .completed_resources()
            .into_iter()
            .map(|resource| (resource.kind, resource.key, resource.local_path))
            .collect();
        assert_eq!(
            resources,
            vec![
                (
                    "asset".to_string(),
                    "a".to_string(),
                    "a.css".to_string()
                ),
                (
                    "page".to_string(),
                    "p".to_string(),
                    "index.html".to_string()
                ),
            ]
        );
    }

    #[test]
    fn test_link_set_hash_and_page_hashes() {
        let seen = Seen::new(0);
        assert_eq!(
            seen.page_hashes("p"),
            (String::new(), String::new())
        );
        seen.offer("p");
        seen.mark_visited_meta(
            "p",
            "",
            ResourceMeta {
                local_path: "",
                content_type: "",
                content_length: None,
                content_hash: "content-hash",
                etag: None,
                last_modified: None,
            },
        )
        .unwrap();
        seen.set_link_set_hash("p", "links-hash");
        assert_eq!(
            seen.page_hashes("p"),
            ("content-hash".to_string(), "links-hash".to_string())
        );
    }

    #[test]
    fn test_asset_attempt_evidence() {
        let seen = Seen::new(0);
        assert!(seen.asset_attempt_evidence("missing").is_none());
        seen.offer_asset_url("a", "https://example.com/a.png", "https://example.com/", "img");
        seen.mark_asset_done_meta(
            "a",
            ResourceMeta {
                local_path: "a.png",
                content_type: "image/png",
                content_length: Some(4),
                content_hash: "h",
                etag: None,
                last_modified: None,
            },
        )
        .unwrap();
        let evidence = seen.asset_attempt_evidence("a").unwrap();
        assert_eq!(
            (
                evidence.status.as_str(),
                evidence.final_url.as_str(),
                evidence.http_status,
                evidence.content_length
            ),
            ("done", "https://example.com/a.png", Some(200), Some(4))
        );
    }

    fn scalar_string(seen: &Seen, sql: &str) -> String {
        let db = seen.db.lock().unwrap();
        db.query_row(sql, [], |row| row.get(0)).unwrap()
    }

    #[test]
    fn test_prepare_asset_update_requeues_done_assets() {
        let seen = Seen::new(0);
        seen.offer_asset_url("a", "https://example.com/a.png", "https://example.com/", "img");
        seen.mark_asset_done("a").unwrap();
        seen.offer_asset_url("b", "https://example.com/b.png", "https://example.com/", "img");
        seen.mark_asset_done("b").unwrap();
        seen.offer_asset("c", "");

        let mut urls: Vec<String> = seen
            .prepare_asset_update()
            .into_iter()
            .map(|entry| entry.url)
            .collect();
        urls.sort();
        assert_eq!(
            urls,
            vec![
                "https://example.com/a.png".to_string(),
                "https://example.com/b.png".to_string()
            ]
        );
        assert!(!seen.prepare_asset_for_update(
            "a",
            "https://example.com/a.png",
            "",
            "full-update"
        ));
        assert!(!seen.asset_is_done("a"));
        assert_eq!(
            scalar_string(
                &seen,
                "SELECT discovery_source FROM capture_manifest WHERE key='a'"
            ),
            "full-update"
        );
    }

    #[test]
    fn test_mark_asset_reused_publishes_manifest() {
        let seen = Seen::new(0);
        seen.mark_asset_reused(
            "a",
            "https://example.com/a.png",
            "https://example.com/",
            "images/a.png",
        );
        assert!(seen.asset_is_done("a"));
        let rows: Vec<(String, String, String)> = seen
            .db
            .lock()
            .unwrap()
            .prepare(
                "SELECT status, discovery_source, local_path FROM capture_manifest WHERE kind='asset' AND key='a'",
            )
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        assert_eq!(
            rows,
            vec![(
                "done".to_string(),
                "update-existing".to_string(),
                "images/a.png".to_string()
            )]
        );
    }

    #[test]
    fn test_mark_asset_done_rolls_back_when_manifest_publication_fails() {
        let key = "https://example.com/a.png";
        let seen = Seen::new(0);
        seen.offer_asset_url(key, key, "https://example.com/", "img");
        seen.db
            .lock()
            .unwrap()
            .execute_batch(
                "CREATE TRIGGER reject_asset_manifest BEFORE INSERT ON capture_manifest \
                 WHEN NEW.kind='asset' BEGIN SELECT RAISE(ABORT, 'manifest unavailable'); END",
            )
            .unwrap();
        let error = seen
            .mark_asset_done_meta(
                key,
                ResourceMeta {
                    local_path: "_grab/example.com/a.png",
                    content_type: "",
                    content_length: None,
                    content_hash: "",
                    etag: None,
                    last_modified: None,
                },
            )
            .unwrap_err();
        assert!(error.contains("manifest"), "{error}");
        assert!(!seen.asset_is_done(key));
        assert_eq!(
            scalar_i64(
                &seen,
                &format!(
                    "SELECT COUNT(*) FROM capture_manifest WHERE kind='asset' AND key='{key}'"
                )
            ),
            0
        );
    }

    #[test]
    fn test_resume_recovers_a_done_asset_with_a_file_but_no_manifest() {
        let root = std::env::temp_dir().join(format!(
            "grab-seen-resume-{}-{}",
            std::process::id(),
            fastrand::u64(..)
        ));
        let state_path = root.join("_grab").join("state.db");
        let asset_path = "_grab/cdn.example.com/image.bin";
        let url = "https://cdn.example.com/image.bin";
        let payload = b"saved before the crash";
        let file = root.join(asset_path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, payload).unwrap();

        let first = Seen::new(0);
        first.open(&state_path).unwrap();
        first.offer_asset_url(url, url, "https://example.com/", "img");
        first
            .db
            .lock()
            .unwrap()
            .execute(
                "UPDATE assets SET status='done', local_path=?2, content_type='application/octet-stream', \
                 content_length=?3 WHERE key=?1",
                rusqlite::params![url, asset_path, payload.len() as i64],
            )
            .unwrap();
        first.save(&state_path).unwrap();

        let resumed = Seen::new(0);
        resumed.open(&state_path).unwrap();
        resumed.reconcile_done_assets(&root).unwrap();

        use sha2::{Digest, Sha256};
        let mut digest = Sha256::new();
        digest.update(payload);
        let expected_hash = format!("{:x}", digest.finalize());
        let row: (String, String, i64, String) = resumed
            .db
            .lock()
            .unwrap()
            .query_row(
                "SELECT status, local_path, content_length, content_hash FROM capture_manifest \
                 WHERE kind='asset' AND key=?1",
                [url],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap();
        assert_eq!(
            row,
            (
                "done".to_string(),
                asset_path.to_string(),
                payload.len() as i64,
                expected_hash
            )
        );
        let paths: Vec<String> = resumed
            .completed_resources()
            .into_iter()
            .map(|resource| resource.local_path)
            .collect();
        assert_eq!(paths, vec![asset_path.to_string()]);
        let _ = std::fs::remove_dir_all(&root);
    }

    fn page_offer(
        key: &str,
        url: &str,
        depth: usize,
        referer: &str,
        discovery_source: &str,
    ) -> PageOffer {
        PageOffer {
            key: key.to_string(),
            url: url.to_string(),
            depth,
            referer: referer.to_string(),
            discovery_source: discovery_source.to_string(),
        }
    }

    #[test]
    fn test_offer_pages_bulk_returns_accepted_indexes() {
        let seen = Seen::new(0);
        let offers = vec![
            page_offer("a", "https://example.com/a", 1, "", "link"),
            page_offer("b", "https://example.com/b", 1, "", "link"),
            page_offer("a", "https://example.com/a", 1, "", "link"),
        ];
        assert_eq!(seen.offer_pages_bulk(&offers).unwrap(), vec![0, 1]);
        seen.mark_failed("a", "https://example.com/a");
        assert!(seen.offer_pages_bulk(&offers[..1]).unwrap().is_empty());
        seen.failed_entries();
        assert_eq!(seen.offer_pages_bulk(&offers[..1]).unwrap(), vec![0]);
    }

    #[test]
    fn test_open_preserves_unfinished_rows_across_restarts() {
        let path = fresh_db_path("drain");
        let seen = Seen::new(0);
        seen.open(&path).unwrap();
        seen.offer("parent");
        seen.mark_visited("parent").unwrap();
        seen.offer_page("p", "https://example.com/p", 1, "", "link");
        seen.offer_asset("a", "");
        seen.save(&path).unwrap();

        let first = Seen::new(0);
        let loaded = first.open(&path).unwrap();
        assert_eq!(
            loaded
                .unseen
                .iter()
                .map(|entry| entry.url.as_str())
                .collect::<Vec<_>>(),
            vec!["p"]
        );
        assert_eq!(
            loaded
                .assets_unseen
                .iter()
                .map(|entry| entry.url.as_str())
                .collect::<Vec<_>>(),
            vec!["a"]
        );
        assert_eq!(
            scalar_i64(
                &first,
                "SELECT COUNT(*) FROM pages WHERE status='seen'"
            ),
            1
        );

        let second = Seen::new(0);
        let again = second.open(&path).unwrap();
        assert!(again.state_found);
        assert_eq!(again.visited_count, 1);
        assert!(second.is_visited("parent"));
        assert_eq!(again.unseen, loaded.unseen);
        assert_eq!(again.assets_unseen, loaded.assets_unseen);
        remove_db(&path);
    }

    #[test]
    fn test_open_for_audit_does_not_drain_or_destroy() {
        let path = fresh_db_path("audit");
        let seen = Seen::new(0);
        seen.open(&path).unwrap();
        seen.offer("p");
        seen.mark_visited("p").unwrap();
        seen.save(&path).unwrap();

        let auditor = Seen::new(0);
        auditor.open_for_audit(&path).unwrap();
        assert_eq!(auditor.visited_count(), 1);
        assert!(seen.is_visited("p"));

        let absent = path.with_file_name("absent.db");
        assert!(Seen::new(0).open_for_audit(&absent).is_err());

        seen.db
            .lock()
            .unwrap()
            .execute_batch("PRAGMA user_version = 99;")
            .unwrap();
        assert!(Seen::new(0).open_for_audit(&path).is_err());
        assert!(path.exists());
        remove_db(&path);
    }

    #[test]
    fn test_stale_wal_sidecars_do_not_survive_a_missing_db() {
        let path = fresh_db_path("stale-wal");
        let wal = path.with_file_name("state.db-wal");
        let shm = path.with_file_name("state.db-shm");
        std::fs::write(&wal, vec![0u8; 512]).unwrap();
        std::fs::write(&shm, vec![0u8; 512]).unwrap();
        let handle = Seen::new(0);
        let loaded = handle.open(&path).unwrap();
        assert!(!loaded.state_found);
        assert_eq!(loaded.visited_count, 0);
        assert!(handle.offer_page(
            "https://example.com/",
            "https://example.com/",
            0,
            "",
            "seed"
        ));
        assert_ne!(std::fs::read(&wal).unwrap(), vec![0u8; 512]);
        remove_db(&path);
    }

    #[test]
    fn test_readiness_evidence_json_matches_the_documented_shape() {
        assert_eq!(
            readiness_evidence_json(&shadowdriver::ReadinessSnapshot::default()),
            "{\"termination\":\"\",\"reason\":\"unknown\",\"dom_mutations\":0,\"pending_network\":0,\"pending_images\":0,\"pending_xhr\":0,\"pending_fonts\":0,\"pending_custom_elements\":0,\"cdp_active_requests\":0,\"cdp_seen_requests\":0,\"stable_frames\":0,\"layout_shifts\":0}"
        );
        let encoded = readiness_evidence_json(&shadowdriver::ReadinessSnapshot {
            termination: "quote \" and slash \\ and newline\n".to_string(),
            termination_reason: shadowdriver::ReadinessReason::Deadline,
            dom_mutations: 3,
            pending_network: 1,
            stable_frames: 2,
            ..Default::default()
        });
        assert!(
            encoded.starts_with(
                "{\"termination\":\"quote \\\" and slash \\\\ and newline\\n\",\"reason\":\"deadline\""
            ),
            "{encoded}"
        );
        assert!(encoded.contains("\"dom_mutations\":3,"));
        assert!(encoded.contains("\"stable_frames\":2,"));
    }

    #[test]
    fn test_record_readiness_renders_every_field() {
        let seen = Seen::new(0);
        seen.offer("p");
        seen.mark_visited("p").unwrap();
        seen.record_readiness(
            "p",
            &shadowdriver::ReadinessSnapshot {
                termination: "stable".to_string(),
                termination_reason: shadowdriver::ReadinessReason::Stable,
                dom_mutations: 7,
                last_mutation_ms: 12.5,
                cdp_request_types: vec!["Document".to_string(), "Script".to_string()],
                active_network: vec![shadowdriver::ActiveNetworkSnapshot {
                    session_id: "s".to_string(),
                    target_type: "page".to_string(),
                    frame_id: "f".to_string(),
                    resource_type: "XHR".to_string(),
                    url: "https://example.com/x".to_string(),
                }],
                visual_stable: true,
                stylesheet_count: 1,
                hidden_content_samples: vec!["#modal".to_string()],
                hidden_content_bounds: vec![shadowdriver::HiddenContentBounds {
                    selector: "#modal".to_string(),
                    x: 1.0,
                    y: 2.0,
                    width: 3.0,
                    height: 4.0,
                }],
                stylesheet_order: vec!["a.css".to_string()],
                stylesheet_details: vec![shadowdriver::StylesheetSnapshot {
                    url: "https://example.com/a.css".to_string(),
                    media: "all".to_string(),
                    disabled: false,
                    readable: true,
                    rule_count: 5,
                    order: 0,
                }],
                ..Default::default()
            },
        );
        let (termination, summary): (String, String) = seen
            .db
            .lock()
            .unwrap()
            .query_row(
                "SELECT readiness_termination, readiness_json FROM capture_manifest WHERE key='p'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(termination, "stable");
        assert!(
            summary.starts_with(
                "{\"termination\":\"stable\",\"termination_reason\":\"stable\",\"dom_mutations\":7"
            ),
            "{summary}"
        );
        assert!(summary.contains("\"last_mutation_ms\":12.5"), "{summary}");
        assert!(
            summary.contains("\"cdp_request_types\":[\"Document\",\"Script\"]"),
            "{summary}"
        );
        assert!(
            summary.contains(
                "\"active_network\":[{\"session_id\":\"s\",\"target_type\":\"page\",\"frame_id\":\"f\",\"resource_type\":\"XHR\","
            ),
            "{summary}"
        );
        assert!(summary.contains("\"visual_stable\":true"), "{summary}");
        assert!(
            summary.contains(
                "\"hidden_content_bounds\":[{\"selector\":\"#modal\",\"x\":1,\"y\":2,\"width\":3,\"height\":4}]"
            ),
            "{summary}"
        );
        assert!(summary.contains("\"stylesheet_order\":[\"a.css\"]"), "{summary}");
        assert!(
            summary.contains("\"rule_count\":5,\"order\":0}]"),
            "{summary}"
        );
        assert!(summary.contains("\"visual_layout_height\":0"), "{summary}");
        assert!(summary.contains("\"termination\":"), "{summary}");
        assert!(summary.ends_with('}'));
    }

    #[test]
    fn test_record_readiness_defaults() {
        let seen = Seen::new(0);
        seen.offer("p");
        seen.mark_visited("p").unwrap();
        seen.record_readiness(
            "p",
            &shadowdriver::ReadinessSnapshot {
                termination: "timeout".to_string(),
                ..Default::default()
            },
        );
        let summary = scalar_string(
            &seen,
            "SELECT readiness_json FROM capture_manifest WHERE key='p'",
        );
        assert!(
            summary.starts_with(
                "{\"termination\":\"timeout\",\"termination_reason\":\"unknown\""
            ),
            "{summary}"
        );
        assert!(summary.contains("\"last_mutation_ms\":0"), "{summary}");
        assert!(summary.contains("\"stylesheet_details\":[]"), "{summary}");
        assert!(summary.contains("\"visual_stable\":false"), "{summary}");
    }

    #[test]
    fn test_verification_run_lifecycle() {
        let seen = Seen::new(0);
        let verification = seen.begin_verification_run("0.1.0").unwrap();
        let browser = browser_provenance(1);
        let session = seen
            .record_verification_browser_session(verification, &browser)
            .unwrap();
        seen.set_verification_browser_session(verification, session)
            .unwrap();
        seen.record_verification_page(
            verification,
            "page-key",
            "https://example.com/",
            "index.html",
            VerificationPageStatus::Failed,
            Some(VerificationFailureKind::ExternalRequest),
            "external request to cdn.example.com",
            "{}",
        )
        .unwrap();
        seen.record_verification_page(
            verification,
            "page-key",
            "https://example.com/",
            "index.html",
            VerificationPageStatus::Passed,
            None,
            "",
            "{}",
        )
        .unwrap();
        seen.finish_verification_run(verification, 1, 1, 0)
            .unwrap();

        let pages: Vec<(String, String, String)> = seen
            .db
            .lock()
            .unwrap()
            .prepare("SELECT page_key, status, failure_kind FROM verification_pages")
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        assert_eq!(
            pages,
            vec![(
                "page-key".to_string(),
                "passed".to_string(),
                String::new()
            )]
        );
        let runs: Vec<(String, Option<i64>, i64, i64, i64)> = seen
            .db
            .lock()
            .unwrap()
            .prepare(
                "SELECT status, browser_session_id, pages_checked, pages_passed, pages_failed FROM verification_runs",
            )
            .unwrap()
            .query_map([], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            })
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        assert_eq!(
            runs,
            vec![(
                "completed".to_string(),
                Some(session),
                1,
                1,
                0
            )]
        );
        let sessions: Vec<(Option<i64>, Option<i64>, i64)> = seen
            .db
            .lock()
            .unwrap()
            .prepare("SELECT run_id, verification_run_id, generation FROM browser_sessions")
            .unwrap()
            .query_map([], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        assert_eq!(sessions, vec![(None, Some(verification), 1)]);
        assert!(
            seen.finish_verification_run(verification, 1, 1, 0)
                .is_err()
        );
    }

    #[test]
    fn test_a_new_verification_run_fails_the_abandoned_one() {
        let seen = Seen::new(0);
        seen.begin_verification_run("0.1.0").unwrap();
        let second = seen.begin_verification_run("0.1.0").unwrap();
        let rows: Vec<(String, Option<String>)> = seen
            .db
            .lock()
            .unwrap()
            .prepare("SELECT status, finished_at FROM verification_runs ORDER BY id")
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        assert_eq!(
            rows,
            vec![
                ("failed".to_string(), rows[0].1.clone()),
                ("running".to_string(), None)
            ]
        );
        assert!(
            seen.db
                .lock()
                .unwrap()
                .query_row(
                    "SELECT COUNT(*) FROM verification_runs WHERE id=?1",
                    [second],
                    |row| row.get::<_, i64>(0),
                )
                .unwrap()
                == 1
        );
    }

    #[test]
    fn test_page_completion_rolls_back_and_reopens_pending() {
        let path = fresh_db_path("page-rollback");
        let state = Seen::new(0);
        state.open(&path).unwrap();
        let key = "https://example.com/child";
        state.offer_page(key, key, 1, "https://example.com/", "link");
        state
            .db
            .lock()
            .unwrap()
            .execute_batch(
                "CREATE TRIGGER reject_page BEFORE INSERT ON capture_manifest \
                 WHEN NEW.kind='page' BEGIN SELECT RAISE(ABORT, 'manifest unavailable'); END",
            )
            .unwrap();
        let error = state
            .mark_visited_meta(
                key,
                key,
                ResourceMeta {
                    local_path: "child.html",
                    content_type: "",
                    content_length: None,
                    content_hash: "",
                    etag: None,
                    last_modified: None,
                },
            )
            .unwrap_err();
        assert!(error.contains("manifest"), "{error}");
        assert!(!state.is_visited(key));
        let loaded = Seen::new(0).open(&path).unwrap();
        assert_eq!(loaded.unseen[0].url, key);
        remove_db(&path);
    }

    #[test]
    fn test_legacy_visited_page_without_manifest_is_requeued() {
        let path = fresh_db_path("legacy-visited");
        let state = Seen::new(0);
        state.open(&path).unwrap();
        let key = "https://example.com/";
        state.offer_page(key, key, 0, "", "seed");
        state
            .db
            .lock()
            .unwrap()
            .execute_batch("UPDATE pages SET status='visited'")
            .unwrap();
        let loaded = Seen::new(0).open(&path).unwrap();
        assert_eq!(loaded.visited_count, 0);
        assert_eq!(loaded.unseen[0].url, key);
        remove_db(&path);
    }

    fn schema_snapshot(path: &Path) -> (i64, Vec<(String, String)>) {
        let conn = Connection::open(path).unwrap();
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        let mut stmt = conn
            .prepare("SELECT name, COALESCE(sql, '') FROM sqlite_master ORDER BY name")
            .unwrap();
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        (version, rows)
    }

    #[test]
    fn test_python_state_fixture_resumes_in_rust() {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/python-state/state.db");
        assert!(fixture.is_file(), "missing fixture at {}", fixture.display());
        let path = fresh_db_path("python-state");
        std::fs::copy(&fixture, &path).unwrap();
        let before = schema_snapshot(&path);

        let seen = Seen::new(0);
        let loaded = seen.open(&path).unwrap();
        assert!(loaded.state_found);
        assert_eq!(loaded.visited_count, 1);
        assert_eq!(
            loaded.unseen,
            vec![
                PageResumeEntry {
                    url: "https://example.com/queued".to_string(),
                    depth: 2,
                    referer: "https://example.com/".to_string(),
                },
                PageResumeEntry {
                    url: "https://example.com/queued-two".to_string(),
                    depth: 1,
                    referer: String::new(),
                },
            ]
        );
        assert_eq!(
            loaded.assets_unseen,
            vec![AssetResumeEntry {
                url: "https://example.com/pending.png".to_string(),
                referer: "https://example.com/".to_string(),
            }]
        );

        assert!(seen.is_visited("https://example.com/"));
        assert!(seen.is_visited("https://example.com/private"));
        assert!(seen.is_visited("https://example.com/missing"));
        assert!(seen.asset_is_done("https://example.com/app.css"));
        assert!(seen.asset_is_done("https://example.com/skip.png"));
        assert_eq!(
            seen.asset_local_path("https://example.com/app.css")
                .as_deref(),
            Some("_grab/example.com/app.css")
        );

        let db = seen.db.lock().unwrap();
        let failed_page: (String, String) = db
            .query_row(
                "SELECT p.status, m.status FROM pages p JOIN capture_manifest m \
                 ON m.kind='page' AND m.key=p.key WHERE p.key='https://example.com/broken'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(
            failed_page,
            ("failed".to_string(), "failed".to_string())
        );
        let failed_asset: (String, String) = db
            .query_row(
                "SELECT a.status, m.status FROM assets a JOIN capture_manifest m \
                 ON m.kind='asset' AND m.key=a.key WHERE a.key='https://example.com/fail.png'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(
            failed_asset,
            ("failed".to_string(), "failed".to_string())
        );
        let statuses: Vec<(String, String)> = db
            .prepare("SELECT kind, key FROM capture_manifest ORDER BY kind, key")
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        drop(db);
        assert_eq!(statuses.len(), 7);

        let after = schema_snapshot(&path);
        assert_eq!(after.0, before.0);
        assert_eq!(after.1, before.1);
        drop(seen);
        remove_db(&path);
    }
}
