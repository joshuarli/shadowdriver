use rustc_hash::FxHashSet;
use std::sync::Mutex;
use std::sync::atomic::{AtomicI64, Ordering};

use crate::config::MAX_RECORDED_FAILURES;
use crate::errors::ErrorKind;

/// Live counters of a run, read by the CLI's progress ticker.
pub struct Stats {
    pages: AtomicI64,
    page_paths: AtomicI64,
    pages_linked: AtomicI64,
    assets: AtomicI64,
    asset_skipped: AtomicI64,
    page_errors: AtomicI64,
    asset_errors: AtomicI64,
    skipped: AtomicI64,
    browser_failures: AtomicI64,
    rate_limit_waits: AtomicI64,

    seen_path: Mutex<FxHashSet<String>>,
    failures: Mutex<Vec<Failure>>,
}

/// One thing that went wrong, kept for the end-of-run report.
#[derive(Debug, Clone)]
pub struct Failure {
    pub kind: ErrorKind,
    pub url: String,
    pub referer: String,
    pub reason: String,
}

/// Snapshot of a run for display.
#[derive(Debug, Clone, Default)]
pub struct Progress {
    pub pages: i64,
    pub page_paths: i64,
    pub pages_linked: i64,
    pub assets: i64,
    pub asset_skipped: i64,
    pub page_errors: i64,
    pub asset_errors: i64,
    pub skipped: i64,
    pub browser_failures: i64,
    pub rate_limit_waits: i64,
}

/// Final outcome returned by Run.
#[derive(Debug, Clone)]
pub struct RunResult {
    pub progress: Progress,
    pub out_dir: String,
    pub failures: Vec<Failure>,
    pub finalization: crate::finalize::FinalizationSummary,
    pub required_resources: Option<crate::required::RequiredResourcesSummary>,
}

impl Stats {
    pub fn new() -> Self {
        Stats {
            pages: AtomicI64::new(0),
            page_paths: AtomicI64::new(0),
            pages_linked: AtomicI64::new(0),
            assets: AtomicI64::new(0),
            asset_skipped: AtomicI64::new(0),
            page_errors: AtomicI64::new(0),
            asset_errors: AtomicI64::new(0),
            skipped: AtomicI64::new(0),
            browser_failures: AtomicI64::new(0),
            rate_limit_waits: AtomicI64::new(0),
            seen_path: Mutex::new(FxHashSet::default()),
            failures: Mutex::new(vec![]),
        }
    }

    /// record_page counts a freshly written page. Every write bumps pages;
    /// the first write for a given query-stripped path also bumps page_paths.
    pub fn record_page(&self, path_key: &str, deduped: bool) {
        self.pages.fetch_add(1, Ordering::Relaxed);
        if deduped {
            self.pages_linked.fetch_add(1, Ordering::Relaxed);
        }
        let mut seen = self.seen_path.lock().unwrap();
        if seen.insert(path_key.to_string()) {
            self.page_paths.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub fn record_asset(&self) {
        self.assets.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_asset_skipped(&self) {
        self.asset_skipped.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_page_error(&self) {
        self.page_errors.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_asset_error(&self) {
        self.asset_errors.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_skipped(&self) {
        self.skipped.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_browser_failure(&self) {
        self.browser_failures.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_rate_limit_wait(&self) {
        self.rate_limit_waits.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_failure(&self, f: Failure) {
        let mut fails = self.failures.lock().unwrap();
        if fails.len() < MAX_RECORDED_FAILURES {
            fails.push(f);
        }
    }

    pub fn snapshot(&self) -> Progress {
        Progress {
            pages: self.pages.load(Ordering::Relaxed),
            page_paths: self.page_paths.load(Ordering::Relaxed),
            pages_linked: self.pages_linked.load(Ordering::Relaxed),
            assets: self.assets.load(Ordering::Relaxed),
            asset_skipped: self.asset_skipped.load(Ordering::Relaxed),
            page_errors: self.page_errors.load(Ordering::Relaxed),
            asset_errors: self.asset_errors.load(Ordering::Relaxed),
            skipped: self.skipped.load(Ordering::Relaxed),
            browser_failures: self.browser_failures.load(Ordering::Relaxed),
            rate_limit_waits: self.rate_limit_waits.load(Ordering::Relaxed),
        }
    }

    pub fn recorded_failures(&self) -> Vec<Failure> {
        self.failures.lock().unwrap().clone()
    }
}
