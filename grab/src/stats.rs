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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::MAX_RECORDED_FAILURES;

    #[test]
    fn test_record_page_counts_paths_once_per_key_and_links_separately() {
        let stats = Stats::new();

        stats.record_page("a.html", false);
        stats.record_page("b.html", false);
        stats.record_page("a.html", false);

        let snapshot = stats.snapshot();
        assert_eq!(snapshot.pages, 3);
        assert_eq!(snapshot.page_paths, 2);
        assert_eq!(snapshot.pages_linked, 0);

        stats.record_page("a.html", true);
        let snapshot = stats.snapshot();
        assert_eq!(snapshot.pages, 4);
        assert_eq!(snapshot.page_paths, 2);
        assert_eq!(snapshot.pages_linked, 1);
    }

    #[test]
    fn test_counter_families_are_independent() {
        let stats = Stats::new();

        stats.record_asset();
        stats.record_asset();
        stats.record_asset_skipped();
        stats.record_page_error();
        stats.record_asset_error();
        stats.record_asset_error();
        stats.record_asset_error();
        stats.record_skipped();

        let snapshot = stats.snapshot();
        assert_eq!(snapshot.assets, 2);
        assert_eq!(snapshot.asset_skipped, 1);
        assert_eq!(snapshot.page_errors, 1);
        assert_eq!(snapshot.asset_errors, 3);
        assert_eq!(snapshot.skipped, 1);
        assert_eq!(snapshot.pages, 0);
    }

    #[test]
    fn test_snapshot_is_a_copy() {
        let stats = Stats::new();
        stats.record_page("a.html", false);

        let snapshot = stats.snapshot();
        stats.record_page("b.html", false);

        assert_eq!(snapshot.pages, 1);
        assert_eq!(stats.snapshot().pages, 2);
    }

    #[test]
    fn test_recorded_failures_are_bounded_and_ordered() {
        let stats = Stats::new();
        for index in 0..(MAX_RECORDED_FAILURES + 25) {
            stats.record_failure(Failure {
                kind: ErrorKind::PageRender,
                url: format!("https://example.com/{index}"),
                referer: "https://example.com/".into(),
                reason: "boom".into(),
            });
        }

        let failures = stats.recorded_failures();
        assert_eq!(failures.len(), MAX_RECORDED_FAILURES);
        assert_eq!(failures[0].url, "https://example.com/0");
    }

    #[test]
    fn test_recorded_failures_returns_a_copy() {
        let stats = Stats::new();
        stats.record_failure(Failure {
            kind: ErrorKind::Timeout,
            url: "u".into(),
            referer: "r".into(),
            reason: "x".into(),
        });

        let mut failures = stats.recorded_failures();
        failures.clear();

        assert_eq!(stats.recorded_failures().len(), 1);
    }

    #[test]
    fn test_stats_count_browser_failures_and_rate_limit_waits_for_progress() {
        let stats = Stats::new();
        for _ in 0..3 {
            stats.record_browser_failure();
        }
        stats.record_rate_limit_wait();
        let snapshot = stats.snapshot();
        assert_eq!((snapshot.browser_failures, snapshot.rate_limit_waits), (3, 1));
    }
}
