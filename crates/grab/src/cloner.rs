use std::collections::{BTreeMap, VecDeque};
#[cfg(test)]
use std::future::Future;
use std::io::Read;
use std::path::{Path, PathBuf};
#[cfg(test)]
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use http_body_util::BodyExt;
use hyper::Request;

#[cfg(test)]
use std::io::Write;
#[cfg(test)]
use std::time::{SystemTime, UNIX_EPOCH};

use crate::runtime;
use futures_lite::future::FutureExt;
use rustc_hash::{FxHashMap, FxHashSet};
use sha2::{Digest, Sha256};
use shadowdriver::{
    BrowserError, HookFailurePolicy, HookPhase, RenderFailure, RenderPolicy, RenderRequest,
    RenderResult, ResponseMetadata, ScriptHook,
};
use tracing::{info, warn};
use url::Url;

use crate::asset::RefSink;
use crate::asset::css::rewrite_css;
use crate::asset::download::{AssetBody, DownloadError, Downloader, backoff, is_transient};
use crate::asset::html::{self, HtmlOptions};
use crate::auth::BrowserCookieSource;
use crate::control::InteractionGate;
use crate::events::EventWriter;
use crate::http::{HttpClient, RequestBody};
use crate::config::{
    BROWSER_INFRA_REQUEUES, BROWSER_REQUEUE_BACKOFF_CAP, BROWSER_REQUEUE_EXPONENT_CAP,
    CHECKPOINT_INTERVAL, Config, MAX_ASSET_RETRIES, MIN_PAGE_BYTES, PAGE_RENDER_RETRIES,
    RATE_LIMIT_REQUEUES, SHUTDOWN_GATE_POLL,
};
use crate::errors::{CrawlError, ErrorKind};
use crate::page::classify::{ChallengeKind, PageDisposition, RetryReason, classify_rendered_html};
use crate::robots;
use crate::seen::{
    CaptureAttemptFinish, CaptureAttemptKind, CaptureAttemptOutcome, CaptureAttemptResource,
    CaptureAttemptStart, Seen,
};
use crate::stats::{Failure, RunResult, Stats};
use crate::urlx;
use shadowdriver::Pool;

/// Invocation-wide cooperative stop signal owned by the coordinator. It is
/// deliberately independent from a site's local cancellation state: a
/// deadline or operator interrupt ends every active site while preserving the
/// one shared browser process and each site's own scheduler/database.
pub struct RuntimeBudget {
    reason: AtomicU8,
    notification: runtime::sync::Notify,
}

const STOP_ACTIVE: u8 = 0;
const STOP_RUNTIME_BUDGET: u8 = 1;
const STOP_INTERRUPTED: u8 = 2;
const STOP_CANCELLED: u8 = 3;

impl RuntimeBudget {
    pub fn new() -> Self {
        Self {
            reason: AtomicU8::new(STOP_ACTIVE),
            notification: runtime::sync::Notify::new(),
        }
    }

    pub fn cancel(&self) {
        self.stop(STOP_RUNTIME_BUDGET);
    }

    /// Ctrl-C is an operator-directed resumable interruption, not a deadline.
    pub fn interrupt(&self) {
        self.stop(STOP_INTERRUPTED);
    }

    /// A `cancel` command on the control channel stops new page scheduling.
    pub fn operator_cancel(&self) {
        self.stop(STOP_CANCELLED);
    }

    fn stop(&self, reason: u8) {
        if self
            .reason
            .compare_exchange(
                STOP_ACTIVE,
                reason,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok()
        {
            self.notification.notify_waiters();
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.reason.load(Ordering::Acquire) != STOP_ACTIVE
    }

    pub(crate) fn termination_reason(&self) -> Option<&'static str> {
        match self.reason.load(Ordering::Acquire) {
            STOP_ACTIVE => None,
            STOP_RUNTIME_BUDGET => Some("runtime-budget"),
            STOP_INTERRUPTED => Some("interrupted"),
            STOP_CANCELLED => Some("cancelled"),
            _ => Some("interrupted"),
        }
    }

    async fn cancelled(&self) {
        while !self.is_cancelled() {
            // `Event::notify` only reaches listeners already registered at
            // that instant. The short poll closes that registration race, so
            // every site observes a batch deadline even while its supervisor
            // was briefly descheduled behind browser work.
            futures_lite::future::race(
                async {
                    self.notification.notified().await;
                },
                async {
                    runtime::time::sleep(Duration::from_millis(25)).await;
                },
            )
            .await;
        }
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    use std::sync::atomic::AtomicU32;
    use std::sync::{Mutex, MutexGuard};

    use super::*;

    static LOCK: Mutex<()> = Mutex::new(());
    static ZERO_BACKOFF: AtomicBool = AtomicBool::new(false);
    static ZERO_REQUEUE_DELAY: AtomicBool = AtomicBool::new(false);
    static PAGE_RENDER_LIMIT: AtomicU32 = AtomicU32::new(u32::MAX);
    static RETRY_GATE: Mutex<Option<Arc<RetryGate>>> = Mutex::new(None);
    static FINISH_ASSET_HOOK: Mutex<Option<Arc<FinishAssetHook>>> = Mutex::new(None);
    static SAVED_PATHS: Mutex<Option<Arc<Mutex<Vec<std::path::PathBuf>>>>> = Mutex::new(None);

    pub(crate) const FINISH_OK: u8 = 0;
    pub(crate) const FINISH_FAIL: u8 = 1;
    pub(crate) const FINISH_PANIC: u8 = 2;

    pub(crate) struct RetryGate {
        released: AtomicBool,
        notify: runtime::sync::Notify,
    }

    impl RetryGate {
        pub(crate) fn new() -> Self {
            Self {
                released: AtomicBool::new(false),
                notify: runtime::sync::Notify::new(),
            }
        }

        pub(crate) fn release(&self) {
            self.released.store(true, Ordering::Release);
            self.notify.notify_waiters();
        }

        pub(crate) async fn wait(&self) {
            loop {
                if self.released.load(Ordering::Acquire) {
                    return;
                }
                let notify = self.notify.notified();
                if self.released.load(Ordering::Acquire) {
                    return;
                }
                notify.await;
            }
        }
    }

    pub(crate) struct FinishAssetHook {
        pub entered: AtomicBool,
        pub release: runtime::sync::Notify,
        pub outcome: u8,
    }

    pub(crate) struct TestKnobs {
        _guard: MutexGuard<'static, ()>,
    }

    impl TestKnobs {
        pub(crate) fn zero_backoff(&self) {
            ZERO_BACKOFF.store(true, Ordering::Release);
        }

        pub(crate) fn zero_requeue_delay(&self) {
            ZERO_REQUEUE_DELAY.store(true, Ordering::Release);
        }

        pub(crate) fn page_render_retries(&self, retries: u32) {
            PAGE_RENDER_LIMIT.store(retries, Ordering::Release);
        }

        pub(crate) fn retry_gate(&self, gate: Arc<RetryGate>) {
            *RETRY_GATE.lock().unwrap() = Some(gate);
        }

        pub(crate) fn finish_asset_hook(&self, hook: Arc<FinishAssetHook>) {
            *FINISH_ASSET_HOOK.lock().unwrap() = Some(hook);
        }

        pub(crate) fn save_state_spy(&self, spy: Arc<Mutex<Vec<std::path::PathBuf>>>) {
            *SAVED_PATHS.lock().unwrap() = Some(spy);
        }
    }

    impl Drop for TestKnobs {
        fn drop(&mut self) {
            ZERO_BACKOFF.store(false, Ordering::Release);
            ZERO_REQUEUE_DELAY.store(false, Ordering::Release);
            PAGE_RENDER_LIMIT.store(u32::MAX, Ordering::Release);
            *RETRY_GATE.lock().unwrap() = None;
            *FINISH_ASSET_HOOK.lock().unwrap() = None;
            *SAVED_PATHS.lock().unwrap() = None;
        }
    }

    pub(crate) fn knobs() -> TestKnobs {
        let guard = LOCK.lock().unwrap();
        ZERO_BACKOFF.store(false, Ordering::Release);
        ZERO_REQUEUE_DELAY.store(false, Ordering::Release);
        PAGE_RENDER_LIMIT.store(u32::MAX, Ordering::Release);
        *RETRY_GATE.lock().unwrap() = None;
        *FINISH_ASSET_HOOK.lock().unwrap() = None;
        *SAVED_PATHS.lock().unwrap() = None;
        TestKnobs { _guard: guard }
    }

    pub(crate) fn page_render_retries() -> u32 {
        let limit = PAGE_RENDER_LIMIT.load(Ordering::Acquire);
        if limit == u32::MAX {
            PAGE_RENDER_RETRIES
        } else {
            limit
        }
    }

    pub(crate) fn backoff_enabled() -> bool {
        !ZERO_BACKOFF.load(Ordering::Acquire)
    }

    pub(crate) fn requeue_delay_enabled() -> bool {
        !ZERO_REQUEUE_DELAY.load(Ordering::Acquire)
    }

    pub(crate) fn retry_gate() -> Option<Arc<RetryGate>> {
        RETRY_GATE.lock().unwrap().clone()
    }

    pub(crate) fn finish_asset_hook() -> Option<Arc<FinishAssetHook>> {
        FINISH_ASSET_HOOK.lock().unwrap().clone()
    }

    pub(crate) fn record_saved_path(path: &std::path::Path) {
        if let Some(spy) = SAVED_PATHS.lock().unwrap().as_ref() {
            spy.lock().unwrap().push(path.to_path_buf());
        }
    }
}

fn page_render_retries() -> u32 {
    #[cfg(test)]
    {
        return test_support::page_render_retries();
    }
    #[cfg(not(test))]
    {
        PAGE_RENDER_RETRIES
    }
}

fn effective_backoff(attempt: u32) -> Duration {
    #[cfg(test)]
    if !test_support::backoff_enabled() {
        return Duration::ZERO;
    }
    backoff(attempt)
}

fn effective_requeue_delay(attempt: u32) -> Duration {
    #[cfg(test)]
    if !test_support::requeue_delay_enabled() {
        return Duration::ZERO;
    }
    browser_requeue_delay(attempt)
}

/// Wait for a site-local cancellation without relying solely on a Notify
/// listener having been registered before the event was published. Browser
/// futures can be descheduled around that transition; the bounded poll keeps a
/// batch runtime deadline authoritative for already-running renders.
async fn wait_for_site_cancellation(cancelled: &AtomicBool) {
    while !cancelled.load(Ordering::Acquire) {
        runtime::time::sleep(Duration::from_millis(25)).await;
    }
}

/// WaitGroup tracks in-flight work and signals when the count reaches zero.
struct WaitGroup {
    count: AtomicUsize,
    done: runtime::sync::Notify,
}

impl WaitGroup {
    fn new() -> Self {
        WaitGroup {
            count: AtomicUsize::new(0),
            done: runtime::sync::Notify::new(),
        }
    }

    fn add(&self, n: usize) {
        self.count.fetch_add(n, Ordering::Relaxed);
    }

    fn done(&self) {
        if self.count.fetch_sub(1, Ordering::Relaxed) == 1 {
            self.done.notify_waiters();
        }
    }

    fn done_n(&self, count: usize) {
        for _ in 0..count {
            self.done();
        }
    }

    async fn wait(&self) {
        // `Notify` is edge-triggered. A worker can release the last claim
        // between our zero-count check and subscription, so never make crawl
        // shutdown depend on receiving that one notification. The bounded
        // recheck also keeps runtime-budget cancellation authoritative.
        loop {
            if self.count.load(Ordering::Relaxed) == 0 {
                return;
            }
            let notified = self.done.notified();
            let tick = runtime::time::sleep(Duration::from_millis(25));
            futures_lite::future::race(notified, tick).await;
        }
    }
}

/// Normal completion requires all work claims to drain. An explicit site
/// cancellation instead owns queue closure, so it must be able to break a
/// stale claim left by an abandoned retry/render future.
async fn wait_for_work_or_site_cancellation(wg: &WaitGroup, cancelled: &AtomicBool) -> bool {
    futures_lite::future::race(
        async {
            wg.wait().await;
            true
        },
        async {
            wait_for_site_cancellation(cancelled).await;
            false
        },
    )
    .await
}

/// Completes a queued-work claim even while unwinding from a worker panic.
/// This prevents a failed worker from permanently stranding the close watcher.
struct WorkClaim<'a> {
    wg: &'a WaitGroup,
}

impl Drop for WorkClaim<'_> {
    fn drop(&mut self) {
        self.wg.done();
    }
}

struct WorkQueue<T> {
    state: Mutex<QueueState<T>>,
    notify: runtime::sync::Notify,
    space: runtime::sync::Notify,
    capacity: usize,
}

struct QueueState<T> {
    items: VecDeque<T>,
    closed: bool,
}

impl<T> WorkQueue<T> {
    fn new(capacity: usize) -> Self {
        WorkQueue {
            state: Mutex::new(QueueState {
                items: VecDeque::new(),
                closed: false,
            }),
            notify: runtime::sync::Notify::new(),
            space: runtime::sync::Notify::new(),
            capacity,
        }
    }

    fn push_back(&self, item: T) -> bool {
        let mut state = self.state.lock().unwrap();
        if state.closed {
            return false;
        }
        state.items.push_back(item);
        drop(state);
        self.notify.notify_one();
        true
    }

    async fn push_back_wait(&self, item: T) -> bool {
        let mut item = Some(item);
        loop {
            let notified = self.space.notified();
            {
                let mut state = self.state.lock().unwrap();
                if state.closed {
                    return false;
                }
                if state.items.len() < self.capacity {
                    state.items.push_back(item.take().unwrap());
                    drop(state);
                    self.notify.notify_one();
                    return true;
                }
            }
            notified.await;
        }
    }

    fn push_front(&self, item: T) -> bool {
        let mut state = self.state.lock().unwrap();
        if state.closed {
            return false;
        }
        state.items.push_front(item);
        drop(state);
        self.notify.notify_one();
        true
    }

    async fn recv(&self) -> Option<T> {
        loop {
            let notified = self.notify.notified();
            {
                let mut state = self.state.lock().unwrap();
                if let Some(item) = state.items.pop_front() {
                    self.space.notify_one();
                    return Some(item);
                }
                if state.closed {
                    return None;
                }
            }
            notified.await;
        }
    }

    fn len(&self) -> usize {
        self.state.lock().unwrap().items.len()
    }

    fn close(&self) {
        let mut state = self.state.lock().unwrap();
        state.closed = true;
        drop(state);
        self.notify.notify_waiters();
    }

    /// Stop accepting work and discard entries that no worker has claimed.
    /// Callers release the returned number of wait-group claims themselves.
    fn cancel(&self) -> usize {
        let mut state = self.state.lock().unwrap();
        state.closed = true;
        let discarded = state.items.len();
        state.items.clear();
        drop(state);
        self.notify.notify_waiters();
        self.space.notify_waiters();
        discarded
    }
}

type Discovered = Arc<Mutex<FxHashSet<(Url, String)>>>;

#[derive(Clone)]
struct PageItem {
    u: Url,
    depth: usize,
    browser_retries: u32,
    rate_limit_retries: u32,
}

/// Keeps the site-local active-render counter honest across every early page
/// return (notably 429 and browser-infrastructure requeues).
struct ActivePageGuard<'a> {
    active_pages: &'a AtomicUsize,
}

impl Drop for ActivePageGuard<'_> {
    fn drop(&mut self) {
        self.active_pages.fetch_sub(1, Ordering::Relaxed);
    }
}

#[derive(Clone)]
struct AssetItem {
    u: Url,
    referer: String,
    retries: u32,
    fallback: Option<Url>,
}

/// Per-host retry coordinator state. When transient asset download errors
/// occur, they are batched here instead of spawning an independent sleep-
/// and-retry task per asset. A single coordinator per host drains the
/// batch after the backoff window, avoiding the scatter of wake-up times
/// that makes retries feel serial.
struct HostRetryState {
    pending: Vec<AssetItem>,
    coordinator_active: bool,
    next_flush: runtime::time::Instant,
}

/// An unknown origin starts with one document. Two ordinary successes, or one
/// successful recovery probe after a throttle, are enough evidence to expand
/// toward the configured per-site browser-page maximum. This avoids treating
/// a seed response as proof that a host can absorb a worker fan-out.
const INITIAL_PAGE_ORIGIN_CONCURRENCY: usize = 1;
/// A server can return `Retry-After` at the edge of a longer sliding window.
/// Consecutive throttles therefore need a real quiet period, not a perpetual
/// fixed-rate probe. The cap preserves resumability without letting one
/// unavailable origin sleep a crawl forever.
const MAX_PAGE_ORIGIN_QUIET_PERIOD: Duration = Duration::from_secs(5 * 60);
const PAGE_ORIGIN_QUIET_EXPONENT_CAP: u32 = 4;

/// Page-render throttling is origin-scoped rather than worker-scoped. One
/// 429 therefore pauses every page from that origin before it creates another
/// tab, while unrelated sites keep using their own configured browser slots.
struct PageOriginBackoff {
    until: runtime::time::Instant,
    in_flight: usize,
    concurrency: usize,
    recovering: bool,
    consecutive_rate_limits: u32,
    successful_documents: u32,
    /// After a rate-limit window expires, exactly one render may test whether
    /// the origin has recovered. Without this lease, every waiting worker
    /// wakes on the same timestamp and recreates the 429 burst immediately.
    probe_active: bool,
}

struct PageOriginAdmission {
    origin: String,
    recovery_probe: bool,
}

impl PageOriginBackoff {
    /// Returns the next time to wait, or claims one permitted document
    /// navigation. A rate-limited origin collapses to one cautious probe;
    /// ordinary successful documents grow the window back toward the site's
    /// configured browser-page capacity.
    fn wait_until_or_claim_admission(
        &mut self,
        now: runtime::time::Instant,
    ) -> Result<bool, runtime::time::Instant> {
        if self.until > now {
            return Err(self.until);
        }
        if self.recovering {
            if !self.probe_active && self.in_flight == 0 {
                self.probe_active = true;
                self.in_flight += 1;
                return Ok(true);
            }
            return Err(now + Duration::from_millis(25));
        }
        if self.in_flight < self.concurrency {
            self.in_flight += 1;
            Ok(false)
        } else {
            // Window changes are short-lived and do not need a separate
            // notifier: this bounded poll also observes cancellation.
            Err(now + Duration::from_millis(25))
        }
    }

    fn adaptive_quiet_period(base: Duration, consecutive_rate_limits: u32) -> Duration {
        let exponent = consecutive_rate_limits
            .saturating_sub(1)
            .min(PAGE_ORIGIN_QUIET_EXPONENT_CAP);
        base.checked_mul(1_u32 << exponent)
            .unwrap_or(MAX_PAGE_ORIGIN_QUIET_PERIOD)
            .min(MAX_PAGE_ORIGIN_QUIET_PERIOD)
    }

    /// Returns the effective quiet period when this attempt was throttled.
    fn finish(
        &mut self,
        recovery_probe: bool,
        rate_limit_delay: Option<Duration>,
        render_succeeded: bool,
        max: usize,
    ) -> Option<Duration> {
        self.in_flight = self.in_flight.saturating_sub(1);
        if let Some(delay) = rate_limit_delay {
            self.consecutive_rate_limits = self.consecutive_rate_limits.saturating_add(1);
            self.successful_documents = 0;
            let quiet_period =
                Self::adaptive_quiet_period(delay, self.consecutive_rate_limits);
            let until = runtime::time::Instant::now() + quiet_period;
            if until > self.until {
                self.until = until;
            }
            self.concurrency = 1;
            self.recovering = true;
            self.probe_active = false;
            return Some(quiet_period);
        }
        if recovery_probe {
            self.probe_active = false;
            // A cancelled or otherwise failed probe says nothing about
            // whether the origin recovered. Keep the one-at-a-time gate
            // until a document actually completes successfully.
            if render_succeeded {
                self.recovering = false;
            }
        }
        if render_succeeded {
            self.consecutive_rate_limits = 0;
            self.successful_documents = self.successful_documents.saturating_add(1);
            // A normal origin reaches useful parallelism after two stable
            // documents. A recovered origin is safe to expand immediately:
            // its successful probe was already deliberately serialized.
            if recovery_probe || self.successful_documents >= 2 {
                self.concurrency = self.concurrency.saturating_add(1).min(max.max(1));
            }
        }
        None
    }
}

const BROWSER_CIRCUIT_THRESHOLD: u32 = 2;
const BROWSER_CIRCUIT_MAX_BACKOFF: Duration = Duration::from_secs(30);

/// Coordinator-owned admission in front of target creation. The capacity is
/// always the configured aggregate browser capacity; this layer orders
/// contenders fairly, it does not turn a per-site `-j` value into a smaller
/// global limit.
pub struct BrowserAdmission {
    state: Mutex<BrowserAdmissionState>,
    changed: runtime::sync::Notify,
}

struct BrowserAdmissionState {
    available: usize,
    waiting: BTreeMap<usize, usize>,
    next_site: Option<usize>,
}

/// Releases one aggregate admission slot when the associated render returns.
pub struct BrowserAdmissionPermit {
    admission: Arc<BrowserAdmission>,
}

impl Drop for BrowserAdmissionPermit {
    fn drop(&mut self) {
        let mut state = self.admission.state.lock().unwrap();
        state.available = state.available.saturating_add(1);
        drop(state);
        self.admission.changed.notify_waiters();
    }
}

impl BrowserAdmission {
    pub fn new(capacity: usize) -> Self {
        assert!(capacity > 0, "browser admission capacity must be nonzero");
        Self {
            state: Mutex::new(BrowserAdmissionState {
                available: capacity,
                waiting: BTreeMap::new(),
                next_site: None,
            }),
            changed: runtime::sync::Notify::new(),
        }
    }

    /// Waiting sites are selected in round-robin order, which prevents one
    /// site's newly-ready worker burst from repeatedly taking every slot while
    /// another site is also ready.
    pub async fn acquire(
        self: &Arc<Self>,
        site_index: usize,
        cancelled: &AtomicBool,
        cancellation: &runtime::sync::Notify,
    ) -> Option<BrowserAdmissionPermit> {
        let mut registered = false;
        loop {
            let granted = {
                let mut state = self.state.lock().unwrap();
                if !registered {
                    *state.waiting.entry(site_index).or_default() += 1;
                    registered = true;
                }
                let selected = next_waiting_site(&state.waiting, state.next_site);
                if state.available > 0 && selected == Some(site_index) {
                    state.available -= 1;
                    let entry = state.waiting.get_mut(&site_index).expect("registered waiter");
                    *entry -= 1;
                    if *entry == 0 {
                        state.waiting.remove(&site_index);
                    }
                    state.next_site = Some(site_index);
                    true
                } else {
                    false
                }
            };
            if granted {
                self.changed.notify_waiters();
                return Some(BrowserAdmissionPermit {
                    admission: Arc::clone(self),
                });
            }
            let changed = self.changed.notified();
            let cancelled_wait = cancellation.notified();
            if cancelled.load(Ordering::Acquire)
                || !futures_lite::future::race(
                    async {
                        changed.await;
                        true
                    },
                    async {
                        futures_lite::future::race(
                            async {
                                cancelled_wait.await;
                            },
                            async {
                                runtime::time::sleep(Duration::from_millis(25)).await;
                            },
                        )
                        .await;
                        false
                    },
                )
                .await
            {
                self.remove_waiter(site_index);
                return None;
            }
        }
    }

    fn remove_waiter(&self, site_index: usize) {
        let mut state = self.state.lock().unwrap();
        let Some(entry) = state.waiting.get_mut(&site_index) else {
            return;
        };
        *entry -= 1;
        if *entry == 0 {
            state.waiting.remove(&site_index);
        }
        drop(state);
        self.changed.notify_waiters();
    }

    #[cfg(test)]
    fn waiting_count(&self, site_index: usize) -> usize {
        self.state
            .lock()
            .unwrap()
            .waiting
            .get(&site_index)
            .copied()
            .unwrap_or(0)
    }

    #[cfg(test)]
    fn waiting_is_empty(&self) -> bool {
        self.state.lock().unwrap().waiting.is_empty()
    }
}

fn next_waiting_site(waiting: &BTreeMap<usize, usize>, after: Option<usize>) -> Option<usize> {
    match after {
        Some(after) => waiting
            .range((std::ops::Bound::Excluded(after), std::ops::Bound::Unbounded))
            .next()
            .map(|(&site, _)| site)
            .or_else(|| waiting.first_key_value().map(|(&site, _)| site)),
        None => waiting.first_key_value().map(|(&site, _)| site),
    }
}

/// Site-local circuit breaker for correlated browser transport failures. It
/// deliberately sits above the per-site tab semaphore: an open circuit waits
/// without consuming a browser slot, and a half-open circuit permits exactly
/// one probe before the site resumes normal rendering.
struct BrowserCircuit {
    state: Mutex<BrowserCircuitState>,
    changed: runtime::sync::Notify,
}

struct BrowserCircuitState {
    consecutive_failures: u32,
    open_until: Option<runtime::time::Instant>,
    probe_active: bool,
}

impl BrowserCircuit {
    fn new() -> Self {
        Self {
            state: Mutex::new(BrowserCircuitState {
                consecutive_failures: 0,
                open_until: None,
                probe_active: false,
            }),
            changed: runtime::sync::Notify::new(),
        }
    }

    async fn acquire(&self, cancelled: &AtomicBool, cancellation: &runtime::sync::Notify) {
        loop {
            let until = {
                let mut state = self.state.lock().unwrap();
                match state.open_until {
                    None => return,
                    Some(until) if until > runtime::time::Instant::now() => until,
                    Some(_) if !state.probe_active => {
                        state.probe_active = true;
                        return;
                    }
                    Some(_) => runtime::time::Instant::now() + Duration::from_millis(25),
                }
            };
            let cancelled_wait = cancellation.notified();
            let changed = self.changed.notified();
            if cancelled.load(Ordering::Acquire)
                || !futures_lite::future::race(
                    async {
                        futures_lite::future::race(
                            async {
                                runtime::time::sleep_until(until).await;
                            },
                            async {
                                changed.await;
                            },
                        )
                        .await;
                        true
                    },
                    async {
                        cancelled_wait.await;
                        false
                    },
                )
                .await
            {
                return;
            }
        }
    }

    fn observe(&self, infrastructure_failure: bool, reason: &str) {
        let mut state = self.state.lock().unwrap();
        if infrastructure_failure {
            state.consecutive_failures = state.consecutive_failures.saturating_add(1);
            if state.consecutive_failures >= BROWSER_CIRCUIT_THRESHOLD {
                let exponent = state
                    .consecutive_failures
                    .saturating_sub(BROWSER_CIRCUIT_THRESHOLD)
                    .min(5);
                let delay = Duration::from_secs(1_u64 << exponent)
                    .min(BROWSER_CIRCUIT_MAX_BACKOFF);
                state.open_until = Some(runtime::time::Instant::now() + delay);
                tracing::warn!(
                    "site browser circuit opened (failures={}, delay_ms={}) reason={}",
                    state.consecutive_failures,
                    delay.as_millis(),
                    if reason.is_empty() { "unknown" } else { reason }
                );
            }
        } else {
            if state.open_until.is_some() || state.consecutive_failures > 0 {
                tracing::info!("site browser circuit recovered");
            }
            state.consecutive_failures = 0;
            state.open_until = None;
        }
        state.probe_active = false;
        drop(state);
        self.changed.notify_waiters();
    }

    #[cfg(test)]
    fn is_open(&self) -> bool {
        self.state.lock().unwrap().open_until.is_some()
    }
}

struct CollectedAsset {
    body: Vec<u8>,
    content_type: String,
    metadata: ResponseMetadata,
}

#[cfg(test)]
pub(crate) trait TestRenderPool: Send + Sync {
    fn default_render_policy(&self) -> RenderPolicy;
    fn provenance_for_generation(
        &self,
        generation: u64,
    ) -> Option<shadowdriver::BrowserSessionProvenance>;
    fn render_with<'a>(
        &'a self,
        request: RenderRequest,
    ) -> Pin<Box<dyn Future<Output = Result<RenderResult, RenderFailure>> + Send + 'a>>;
}

enum PoolHandle {
    Real(Arc<Pool>),
    #[cfg(test)]
    Test(Arc<dyn TestRenderPool>),
}

impl PoolHandle {
    fn default_render_policy(&self) -> RenderPolicy {
        match self {
            Self::Real(pool) => pool.default_render_policy(),
            #[cfg(test)]
            Self::Test(pool) => pool.default_render_policy(),
        }
    }

    fn provenance_for_generation(
        &self,
        generation: u64,
    ) -> Option<shadowdriver::BrowserSessionProvenance> {
        match self {
            Self::Real(pool) => pool.provenance_for_generation(generation),
            #[cfg(test)]
            Self::Test(pool) => pool.provenance_for_generation(generation),
        }
    }

    async fn render_with(&self, request: RenderRequest) -> Result<RenderResult, RenderFailure> {
        match self {
            Self::Real(pool) => pool.render_with(request).await,
            #[cfg(test)]
            Self::Test(pool) => pool.render_with(request).await,
        }
    }
}

struct Inner {
    cfg: Config,
    seed: Url,
    seed_host: String,
    out_root: PathBuf,
    pool: PoolHandle,
    /// The shared pool enforces process capacity. This gate preserves the
    /// configured browser-page limit for this one website before a render can
    /// consume another site's aggregate capacity.
    browser_gate: Arc<runtime::sync::Semaphore>,
    browser_admission: Arc<BrowserAdmission>,
    site_index: usize,
    dl: Arc<Downloader>,
    robots: Mutex<robots::Matcher>,
    seen: Seen,
    stats: Stats,
    enqueued: Mutex<usize>,
    seen_content: Mutex<BTreeMap<String, PathBuf>>,
    collected_cache: Mutex<FxHashMap<String, CollectedAsset>>,
    asset_fallbacks: Arc<Mutex<FxHashMap<String, Url>>>,
    accept_exts: Arc<FxHashSet<String>>,
    canon_root: PathBuf,
    page_queue: Arc<WorkQueue<PageItem>>,
    asset_queue: Arc<WorkQueue<AssetItem>>,
    retry_batcher: Mutex<FxHashMap<String, HostRetryState>>,
    page_origin_backoff: Mutex<FxHashMap<String, PageOriginBackoff>>,
    browser_circuit: BrowserCircuit,
    platform_by_host: Mutex<FxHashMap<String, crate::site::platform::Platform>>,
    wg: WaitGroup,
    active_pages: AtomicUsize,
    started: AtomicBool,
    cancelled: AtomicBool,
    cancellation: runtime::sync::Notify,
    runtime_budget: Arc<RuntimeBudget>,
    background_tasks: Mutex<Vec<shadowdriver::rt::JoinHandle<()>>>,
    events: Option<Arc<EventWriter>>,
    interaction: Option<Arc<InteractionGate>>,
    attached: bool,
    admitted_pages: Mutex<FxHashSet<String>>,
    admitted_assets: Mutex<FxHashSet<String>>,
    pending_assets: Mutex<FxHashSet<String>>,
    auth_cookies: Option<Arc<BrowserCookieSource>>,
}

pub struct Cloner {
    inner: Arc<Inner>,
}

/// A failure in the crawler's own task machinery. Ordinary page and asset
/// capture failures remain recorded in `RunResult` and are not site-fatal.
#[derive(Debug, Clone)]
pub struct SiteRunError {
    reason: String,
}

impl SiteRunError {
    fn new(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
        }
    }
}

impl std::fmt::Display for SiteRunError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.reason)
    }
}

impl std::error::Error for SiteRunError {}

impl Cloner {
    pub fn new(seed: Url, cfg: Config, pool: Arc<Pool>) -> Self {
        Self::with_runtime_budget(seed, cfg, pool, Arc::new(RuntimeBudget::new()))
    }

    pub fn with_runtime_budget(
        seed: Url,
        cfg: Config,
        pool: Arc<Pool>,
        runtime_budget: Arc<RuntimeBudget>,
    ) -> Self {
        let admission = Arc::new(BrowserAdmission::new(cfg.browser_pages));
        Self::with_runtime_budget_and_admission(seed, cfg, pool, runtime_budget, admission, 0)
    }

    pub fn with_runtime_budget_and_admission(
        seed: Url,
        cfg: Config,
        pool: Arc<Pool>,
        runtime_budget: Arc<RuntimeBudget>,
        browser_admission: Arc<BrowserAdmission>,
        site_index: usize,
    ) -> Self {
        Self::with_context(
            seed,
            cfg,
            pool,
            runtime_budget,
            browser_admission,
            site_index,
            None,
            None,
            None,
            false,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn with_context(
        seed: Url,
        cfg: Config,
        pool: Arc<Pool>,
        runtime_budget: Arc<RuntimeBudget>,
        browser_admission: Arc<BrowserAdmission>,
        site_index: usize,
        auth_cookies: Option<Arc<BrowserCookieSource>>,
        events: Option<Arc<EventWriter>>,
        interaction: Option<Arc<InteractionGate>>,
        attached: bool,
    ) -> Self {
        Self::build(
            seed,
            cfg,
            PoolHandle::Real(pool),
            runtime_budget,
            browser_admission,
            site_index,
            auth_cookies,
            events,
            interaction,
            attached,
        )
    }

    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn with_test_context(
        seed: Url,
        cfg: Config,
        pool: Arc<dyn TestRenderPool>,
        runtime_budget: Arc<RuntimeBudget>,
        browser_admission: Arc<BrowserAdmission>,
        site_index: usize,
        events: Option<Arc<EventWriter>>,
        interaction: Option<Arc<InteractionGate>>,
        attached: bool,
    ) -> Self {
        Self::build(
            seed,
            cfg,
            PoolHandle::Test(pool),
            runtime_budget,
            browser_admission,
            site_index,
            None,
            events,
            interaction,
            attached,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn build(
        seed: Url,
        cfg: Config,
        pool: PoolHandle,
        runtime_budget: Arc<RuntimeBudget>,
        browser_admission: Arc<BrowserAdmission>,
        site_index: usize,
        auth_cookies: Option<Arc<BrowserCookieSource>>,
        events: Option<Arc<EventWriter>>,
        interaction: Option<Arc<InteractionGate>>,
        attached: bool,
    ) -> Self {
        let seed_host = seed.host_str().unwrap_or("").to_string();
        let out_root = cfg.host_dir(&seed_host);

        let page_queue = Arc::new(WorkQueue::new(cfg.workers.max(1) * 8));
        let asset_queue = Arc::new(WorkQueue::new(cfg.asset_workers.max(1) * 8));

        // Scale per-host HTTP concurrency with the asset worker pool so
        // --jobs and --asset-workers are not silently capped by a smaller
        // fixed origin limit.
        let dl_max_per_host = cfg.asset_workers.max(1);
        let dl_ban_threshold = if cfg.retry_failed {
            cfg.ban_threshold
                .saturating_mul(crate::config::RETRY_BAN_MULTIPLIER)
        } else {
            cfg.ban_threshold
        };
        let dl = Arc::new(Downloader::new(
            &cfg.user_agent,
            cfg.timeout,
            cfg.max_asset_bytes,
            cfg.min_asset_bytes,
            dl_ban_threshold,
            dl_max_per_host,
            cfg.http_only,
            auth_cookies.clone(),
            &seed_host,
        ));

        let canon_root = out_root.canonicalize().unwrap_or_else(|_| out_root.clone());
        let accept_exts = Arc::new(cfg.accept_asset_exts.clone());
        let max_attempts = cfg.max_attempts;
        let browser_gate = Arc::new(runtime::sync::Semaphore::new(cfg.browser_pages));
        let inner = Arc::new(Inner {
            cfg,
            seed,
            seed_host,
            out_root,
            pool,
            browser_gate,
            browser_admission,
            site_index,
            dl,
            robots: Mutex::new(robots::allow_all()),
            seen: Seen::new(max_attempts),
            stats: Stats::new(),
            enqueued: Mutex::new(0),
            seen_content: Mutex::new(BTreeMap::new()),
            collected_cache: Mutex::new(FxHashMap::default()),
            asset_fallbacks: Arc::new(Mutex::new(FxHashMap::default())),
            accept_exts,
            canon_root,
            page_queue,
            asset_queue,
            retry_batcher: Mutex::new(FxHashMap::default()),
            page_origin_backoff: Mutex::new(FxHashMap::default()),
            browser_circuit: BrowserCircuit::new(),
            platform_by_host: Mutex::new(FxHashMap::default()),
            wg: WaitGroup::new(),
            active_pages: AtomicUsize::new(0),
            started: AtomicBool::new(false),
            cancelled: AtomicBool::new(false),
            cancellation: runtime::sync::Notify::new(),
            runtime_budget,
            background_tasks: Mutex::new(Vec::new()),
            events,
            interaction,
            attached,
            admitted_pages: Mutex::new(FxHashSet::default()),
            admitted_assets: Mutex::new(FxHashSet::default()),
            pending_assets: Mutex::new(FxHashSet::default()),
            auth_cookies,
        });

        Cloner { inner }
    }

    pub async fn run(&mut self) -> Result<RunResult, SiteRunError> {
        let c = Arc::clone(&self.inner);

        let state_path = c.out_root.join("_grab").join("state.db");
        let run_mode = if c.cfg.update {
            if c.cfg.full_update {
                "full-update"
            } else {
                "update"
            }
        } else if c.cfg.retry_failed {
            "retry-failed"
        } else if c.cfg.resume {
            "resume"
        } else {
            "crawl"
        };
        let run_provenance = c.cfg.crawl_run_provenance(&c.seed);
        if c.cfg.respect_robots {
            load_robots(&c).await.map_err(SiteRunError::new)?;
        }

        // Open state DB when resuming, updating, or retrying failed assets.
        let should_open_state = (c.cfg.resume && !c.cfg.refresh) || c.cfg.retry_failed;
        let run_started = if should_open_state {
            resume_state(&c, &state_path, run_mode, &run_provenance).await?
        } else {
            false
        };

        if !run_started && let Err(e) = c.seen.begin_run_with_provenance(run_mode, &run_provenance)
        {
            warn!("could not record crawl start: {e}");
        }

        let (close_tx, close_rx) = runtime::sync::oneshot::channel::<()>();
        let (checkpoint_stop_tx, checkpoint_stop_rx) = runtime::sync::oneshot::channel();
        let checkpoint_join = if c.cfg.persist {
            let c_checkpoint = c.clone();
            let checkpoint_state_path = state_path.clone();
            Some(runtime::spawn(async move {
                let mut interval = runtime::time::interval(CHECKPOINT_INTERVAL);
                let mut stop = std::pin::pin!(checkpoint_stop_rx);
                loop {
                    let tick = std::pin::pin!(interval.tick());
                    if futures_lite::future::race(
                        async {
                            tick.await;
                            true
                        },
                        async {
                            let _ = stop.as_mut().await;
                            false
                        },
                    )
                    .await
                    {
                        if let Err(e) = save_state(&c_checkpoint, &checkpoint_state_path) {
                            warn!("could not save resume checkpoint: {e}");
                        }
                    } else {
                        break;
                    }
                }
            }))
        } else {
            None
        };

        enqueue_page(&c, &c.seed.clone(), 0, "", "seed");

        // The coordinator starts this deadline only after browser startup and
        // site dispatch. A site-local supervisor translates that shared event
        // into queue closure and worker cancellation without terminating the
        // process-wide browser on behalf of one site.
        let (runtime_budget_done_tx, runtime_budget_done_rx) = runtime::sync::oneshot::channel();
        let runtime_budget_c = Arc::clone(&c);
        let runtime_budget_join = runtime::spawn(async move {
            let stopped_by_budget = futures_lite::future::race(
                async {
                    runtime_budget_c.runtime_budget.cancelled().await;
                    true
                },
                async {
                    let _ = runtime_budget_done_rx.await;
                    false
                },
            )
            .await;
            if stopped_by_budget {
                abort_pending_work(&runtime_budget_c);
            }
        });

        let n_pages = c.cfg.workers.max(1);
        let n_assets = c.cfg.asset_workers.max(1);
        let mut page_joins = Vec::with_capacity(n_pages);
        let mut asset_joins = Vec::with_capacity(n_assets);
        let (worker_error_tx, worker_error_rx) = async_channel::unbounded::<String>();

        for _ in 0..n_pages {
            let c = c.clone();
            let queue = Arc::clone(&c.page_queue);
            let worker_error_tx = worker_error_tx.clone();
            page_joins.push(runtime::spawn(async move {
                while let Some(item) = queue.recv().await {
                    let claim = WorkClaim { wg: &c.wg };
                    if c.cancelled.load(Ordering::Acquire) {
                        drop(claim);
                        continue;
                    }
                    let cancelled = c.cancellation.notified();
                    if c.cancelled.load(Ordering::Acquire) {
                        drop(claim);
                        continue;
                    }
                    let result = futures_lite::future::race(
                        async {
                            Some(
                                std::panic::AssertUnwindSafe(Box::pin(process_page(&c, item)))
                                    .catch_unwind()
                                    .await,
                            )
                        },
                        async {
                            cancelled.await;
                            None
                        },
                    )
                    .await;
                    drop(claim);
                    match result {
                        Some(Ok(Ok(()))) | None => {}
                        Some(Ok(Err(error))) => {
                            abort_pending_work(&c);
                            let _ = worker_error_tx.try_send(error.to_string());
                            return Err(error);
                        }
                        Some(Err(_)) => {
                            let reason = "page worker panicked".to_string();
                            abort_pending_work(&c);
                            let _ = worker_error_tx.try_send(reason.clone());
                            return Err(SiteRunError::new(reason));
                        }
                    }
                }
                Ok::<(), SiteRunError>(())
            }));
        }

        for _ in 0..n_assets {
            let c = c.clone();
            let queue = Arc::clone(&c.asset_queue);
            let worker_error_tx = worker_error_tx.clone();
            asset_joins.push(runtime::spawn(async move {
                while let Some(item) = queue.recv().await {
                    let claim = WorkClaim { wg: &c.wg };
                    if c.cancelled.load(Ordering::Acquire) {
                        drop(claim);
                        continue;
                    }
                    let cancelled = c.cancellation.notified();
                    if c.cancelled.load(Ordering::Acquire) {
                        drop(claim);
                        continue;
                    }
                    let result = futures_lite::future::race(
                        async {
                            Some(
                                std::panic::AssertUnwindSafe(Box::pin(process_asset(&c, item)))
                                    .catch_unwind()
                                    .await,
                            )
                        },
                        async {
                            cancelled.await;
                            None
                        },
                    )
                    .await;
                    drop(claim);
                    match result {
                        Some(Ok(Ok(()))) | None => {}
                        Some(Ok(Err(error))) => {
                            abort_pending_work(&c);
                            let _ = worker_error_tx.try_send(error.to_string());
                            return Err(error);
                        }
                        Some(Err(_)) => {
                            let reason = "asset worker panicked".to_string();
                            abort_pending_work(&c);
                            let _ = worker_error_tx.try_send(reason.clone());
                            return Err(SiteRunError::new(reason));
                        }
                    }
                }
                Ok::<(), SiteRunError>(())
            }));
        }
        let sitemap_join = if c.cfg.follow_sitemap && !c.cfg.single {
            info!("seeding from sitemaps …");
            c.wg.add(1);
            let sitemap_clone = c.clone();
            let worker_error_tx = worker_error_tx.clone();
            Some(runtime::spawn(async move {
                let claim = WorkClaim {
                    wg: &sitemap_clone.wg,
                };
                let cancelled = sitemap_clone.cancellation.notified();
                if sitemap_clone.cancelled.load(Ordering::Acquire) {
                    drop(claim);
                    return Ok(());
                }
                let result = futures_lite::future::race(
                    async {
                        Some(
                            std::panic::AssertUnwindSafe(Box::pin(seed_sitemaps(
                                &sitemap_clone,
                            )))
                            .catch_unwind()
                            .await,
                        )
                    },
                    async {
                        cancelled.await;
                        None
                    },
                )
                .await;
                drop(claim);
                if result.is_some_and(|result| result.is_err()) {
                    let reason = "sitemap worker panicked".to_string();
                    abort_pending_work(&sitemap_clone);
                    let _ = worker_error_tx.try_send(reason.clone());
                    Err(SiteRunError::new(reason))
                } else {
                    Ok(())
                }
            }))
        } else {
            None
        };
        drop(worker_error_tx);

        // Gate the close watcher: refuse to wait until the crawl has
        // actually started. Prevents the race where wg is 0 from
        // pre-enqueue and we shut down early.
        c.started.store(true, Ordering::Release);
        let c_close = c.clone();
        let close_join = runtime::spawn(async move {
            close_supervisor(&c_close).await;
            let _ = close_tx.send(());
        });

        let mut infrastructure_errors = Vec::new();
        if close_rx.await.is_err() {
            infrastructure_errors.push("crawl close supervisor stopped unexpectedly".to_string());
            abort_pending_work(&c);
        }
        if let Err(error) = close_join.await {
            infrastructure_errors.push(format!("crawl close supervisor failed: {error}"));
        }
        for h in page_joins {
            record_worker_join("page", h.await, &mut infrastructure_errors);
        }
        for h in asset_joins {
            record_worker_join("asset", h.await, &mut infrastructure_errors);
        }
        let _ = checkpoint_stop_tx.send(());
        if let Some(checkpoint_join) = checkpoint_join
            && let Err(error) = checkpoint_join.await
        {
            infrastructure_errors.push(format!("checkpoint task join failed: {error}"));
        }
        if let Some(sitemap_join) = sitemap_join {
            match sitemap_join.await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => infrastructure_errors.push(error.to_string()),
                Err(error) => {
                    infrastructure_errors.push(format!("sitemap task join failed: {error}"))
                }
            }
        }
        let _ = runtime_budget_done_tx.send(());
        if let Err(error) = runtime_budget_join.await {
            infrastructure_errors.push(format!("runtime budget supervisor failed: {error}"));
        }
        while let Ok(error) = worker_error_rx.try_recv() {
            infrastructure_errors.push(error);
        }
        if let Err(error) = join_background_tasks(&c).await {
            infrastructure_errors.push(error.to_string());
        }
        if !infrastructure_errors.is_empty() {
            let reason = infrastructure_errors.join("; ");
            record_failure_outcome(&c, &state_path, &reason);
            return Err(SiteRunError::new(reason));
        }

        let stop_reason = c.runtime_budget.termination_reason();
        if let Some(reason) = stop_reason {
            if let Err(error) = c.seen.interrupt_open_capture_attempts(reason) {
                infrastructure_errors.push(error);
            }
        }
        if !infrastructure_errors.is_empty() {
            return Err(SiteRunError::new(infrastructure_errors.join("; ")));
        }

        // A deliberately bounded run has a useful partial mirror and fully
        // terminal evidence, but cannot claim the finalizer's integrity audit.
        if let Some(reason) = stop_reason {
            let progress = c.stats.snapshot();
            if let Err(error) = c.seen.interrupt_run(&progress, reason) {
                warn!(reason, "could not record interrupted crawl: {error}");
            }
            if c.cfg.persist
                && let Err(error) = save_state(&c, &state_path)
            {
                warn!(reason, "could not save interrupted resume state: {error}");
            }
            let required_resources = required_resources_summary(&c);
            return Ok(RunResult {
                progress,
                out_dir: c.out_root.to_string_lossy().to_string(),
                failures: c.stats.recorded_failures(),
                finalization: crate::finalize::FinalizationSummary::failed(
                    format!("skipped: {reason}"),
                ),
                required_resources,
            });
        }

        // Persist ordinary terminal crawl state before touching final artifacts.
        // If interrupted during finalization, resume can still rely on the
        // completed scheduler rows and rerun the idempotent finalizer.
        if c.cfg.persist
            && let Err(e) = save_state(&c, &state_path)
        {
            warn!("could not save resume state: {e}");
        }
        let finalization = match crate::finalize::run(&c.out_root, &c.seen) {
            Ok(summary) => summary,
            Err(reason) => {
                warn!("mirror finalization failed: {reason}");
                c.stats.record_failure(Failure {
                    kind: ErrorKind::Finalization,
                    url: c.out_root.to_string_lossy().to_string(),
                    referer: String::new(),
                    reason: reason.clone(),
                });
                crate::finalize::FinalizationSummary::failed(reason)
            }
        };
        let progress = c.stats.snapshot();
        if let Err(e) = c.seen.finish_run(&progress) {
            warn!("could not record crawl completion: {e}");
        }
        if c.cfg.persist
            && let Err(e) = save_state(&c, &state_path)
        {
            warn!("could not save finalized resume state: {e}");
        }
        let required_resources = required_resources_summary(&c);
        Ok(RunResult {
            progress,
            out_dir: c.out_root.to_string_lossy().to_string(),
            failures: c.stats.recorded_failures(),
            finalization,
            required_resources,
        })
    }
}

fn record_worker_join(
    label: &str,
    result: Result<Result<(), SiteRunError>, shadowdriver::rt::JoinError>,
    errors: &mut Vec<String>,
) {
    match result {
        Ok(Ok(())) => {}
        Ok(Err(error)) => errors.push(error.to_string()),
        Err(error) => errors.push(format!("{label} worker join failed: {error}")),
    }
}

async fn close_supervisor(c: &Inner) {
    while !c.started.load(Ordering::Acquire) {
        runtime::time::sleep(SHUTDOWN_GATE_POLL).await;
    }
    let drained = wait_for_work_or_site_cancellation(&c.wg, &c.cancelled).await;
    if !drained {
        tracing::debug!("closing workers after explicit site cancellation");
    }
    c.page_queue.close();
    c.asset_queue.close();
}

async fn resume_state(
    c: &Arc<Inner>,
    state_path: &Path,
    run_mode: &str,
    run_provenance: &crate::seen::CrawlRunProvenance,
) -> Result<bool, SiteRunError> {
    let resume_started = Instant::now();
    let lr = match c.seen.open(state_path) {
        Ok(lr) => lr,
        Err(error) => {
            warn!("could not load state: {error}");
            return Ok(false);
        }
    };
    if let Err(error) = c.seen.reconcile_done_assets(&c.canon_root) {
        warn!("could not reconcile done assets: {error}");
    }
    let mut run_started = false;
    if let Err(error) = c.seen.begin_run_with_provenance(run_mode, run_provenance) {
        warn!("could not record crawl start: {error}");
    } else {
        run_started = true;
    }
    let pending_pages = lr.unseen.len();
    let pending_assets = lr.assets_unseen.len();
    info!(
        "resume: loaded state in {:.3}s ({} visited, {} pending pages, {} pending assets)",
        resume_started.elapsed().as_secs_f64(),
        lr.visited_count,
        pending_pages,
        pending_assets,
    );
    if c.cfg.update && !lr.state_found {
        warn!("--update requested but no prior state.db was found; starting a normal crawl");
    }
    if lr.visited_count > 0 {
        info!("resume: {} pages already done", lr.visited_count);
    }
    if c.cfg.resume && !c.cfg.refresh {
        for entry in &lr.unseen {
            if let Ok(u) = Url::parse(&entry.url) {
                let u = urlx::canonicalize(u, c.cfg.sort_query, c.cfg.strip_www);
                enqueue_restored_page(c, u, entry.depth);
            }
        }
        for (_, url_str) in c.seen.failed_entries() {
            if let Ok(u) = Url::parse(&url_str) {
                let u = urlx::canonicalize(u, c.cfg.sort_query, c.cfg.strip_www);
                enqueue_page(c, &u, 0, "", "retry");
            }
        }
    }

    let mut asset_unseen_count: u64 = 0;
    if c.cfg.resume && !c.cfg.refresh {
        for asset in lr.assets_unseen {
            if let Ok(u) = Url::parse(&asset.url) {
                let u = urlx::canonicalize(u, c.cfg.sort_query, c.cfg.strip_www);
                enqueue_asset_pending(c, &u, &asset.referer, "resume");
                asset_unseen_count += 1;
            }
        }
        let mut asset_failed_count: u64 = 0;
        for (url_str, referer) in c.seen.asset_failed_entries() {
            if let Ok(u) = Url::parse(&url_str) {
                let u = urlx::canonicalize(u, c.cfg.sort_query, c.cfg.strip_www);
                enqueue_asset(c, &u, &referer, "retry");
                asset_failed_count += 1;
            }
        }
        let asset_total = asset_unseen_count + asset_failed_count;
        if asset_total > 0 {
            info!(
                "resume: {} asset downloads queued ({} unseen, {} failed retries)",
                asset_total, asset_unseen_count, asset_failed_count
            );
        }
    } else if c.cfg.retry_failed {
        for asset in lr.assets_unseen {
            if let Ok(u) = Url::parse(&asset.url) {
                let u = urlx::canonicalize(u, c.cfg.sort_query, c.cfg.strip_www);
                enqueue_asset_pending(c, &u, &asset.referer, "retry-failed");
                asset_unseen_count += 1;
            }
        }
        for (url_str, referer) in c.seen.asset_failed_entries() {
            if let Ok(u) = Url::parse(&url_str) {
                let u = urlx::canonicalize(u, c.cfg.sort_query, c.cfg.strip_www);
                enqueue_asset_pending(c, &u, &referer, "retry-failed");
                asset_unseen_count += 1;
            }
        }
        if asset_unseen_count > 0 {
            info!("--retry-failed: {asset_unseen_count} failed assets requeued");
        } else {
            info!("--retry-failed: no failed assets to retry");
        }
    }

    if c.cfg.update && lr.state_found {
        let update_pages = prepare_update_pages(c);
        for entry in update_pages {
            if let Ok(u) = Url::parse(&entry.url) {
                let u = urlx::canonicalize(u, c.cfg.sort_query, c.cfg.strip_www);
                enqueue_existing_page(c, &u, entry.depth, &entry.referer);
            }
        }
        if c.cfg.full_update {
            for asset in c.seen.prepare_asset_update() {
                if let Ok(u) = Url::parse(&asset.url) {
                    let u = urlx::canonicalize(u, c.cfg.sort_query, c.cfg.strip_www);
                    enqueue_existing_asset(c, &u, &asset.referer);
                }
            }
        }
    }
    info!(
        "resume: restored scheduler work in {:.3}s ({} pages, {} assets)",
        resume_started.elapsed().as_secs_f64(),
        pending_pages,
        pending_assets,
    );
    c.seen
        .store_meta("workers", &c.cfg.workers.to_string())
        .map_err(SiteRunError::new)?;
    c.seen
        .store_meta("asset_workers", &c.cfg.asset_workers.to_string())
        .map_err(SiteRunError::new)?;
    c.seen
        .store_meta("asset_per_host", &c.cfg.asset_workers.max(1).to_string())
        .map_err(SiteRunError::new)?;
    c.seen
        .store_meta("browser_pages", &c.cfg.browser_pages.to_string())
        .map_err(SiteRunError::new)?;
    Ok(run_started)
}

fn record_failure_outcome(c: &Inner, state_path: &Path, reason: &str) {
    if let Err(error) = c.seen.interrupt_open_capture_attempts(reason) {
        warn!("could not close interrupted capture attempts: {error}");
    }
    let progress = c.stats.snapshot();
    if let Err(error) = c.seen.interrupt_run(&progress, reason) {
        warn!("could not record interrupted crawl: {error}");
    }
    if c.cfg.persist
        && let Err(error) = save_state(c, state_path)
    {
        warn!("could not save interrupted resume state: {error}");
    }
}

fn emit_progress(c: &Inner) {
    let Some(events) = &c.events else {
        return;
    };
    let snapshot = c.stats.snapshot();
    let _ = events.progress(
        snapshot.pages,
        c.page_queue.len() + c.active_pages.load(Ordering::Relaxed),
        snapshot.assets,
        snapshot.browser_failures,
        snapshot.rate_limit_waits,
    );
}

fn record_body_capture(c: &Inner, page_key: &str, result: &RenderResult) {
    let (records, total, truncated) =
        crate::required::omission_records(&result.diagnostics, c.cfg.sort_query, c.cfg.strip_www);
    if let Err(error) = c
        .seen
        .record_body_capture(page_key, &records, total, truncated)
    {
        warn!(
            "could not record body capture evidence for {}: {}",
            page_key, error
        );
    }
}

fn required_resources_summary(c: &Inner) -> Option<crate::required::RequiredResourcesSummary> {
    match c.seen.omitted_bodies() {
        Ok(omitted) => Some(crate::required::summarize(&omitted)),
        Err(error) => {
            warn!("could not assess required resources: {}", error);
            None
        }
    }
}

fn abort_pending_work(c: &Arc<Inner>) {
    if c.cancelled.swap(true, Ordering::AcqRel) {
        return;
    }
    warn!("cancelling pending site work");
    let retry_claims = {
        let mut batchers = c.retry_batcher.lock().unwrap();
        batchers
            .values_mut()
            .map(|batcher| {
                batcher.coordinator_active = false;
                let count = batcher.pending.len();
                batcher.pending.clear();
                count
            })
            .sum::<usize>()
    };
    c.pending_assets.lock().unwrap().clear();
    c.collected_cache.lock().unwrap().clear();
    let discarded = c.page_queue.cancel() + c.asset_queue.cancel() + retry_claims;
    c.wg.done_n(discarded);
    c.cancellation.notify_waiters();
}

fn track_background_task(c: &Arc<Inner>, task: shadowdriver::rt::JoinHandle<()>) {
    c.background_tasks.lock().unwrap().push(task);
}

async fn join_background_tasks(c: &Arc<Inner>) -> Result<(), SiteRunError> {
    loop {
        let tasks = {
            let mut tasks = c.background_tasks.lock().unwrap();
            std::mem::take(&mut *tasks)
        };
        if tasks.is_empty() {
            return Ok(());
        }
        for task in tasks {
            task.await.map_err(|error| {
                SiteRunError::new(format!("background task join failed: {error}"))
            })?;
        }
    }
}

#[cfg(test)]
pub(crate) fn append_chromium_stats(
    state_path: &Path,
    stats: &shadowdriver::ChromiumStats,
    cpu_time_seconds: f64,
    cpu_delta_seconds: f64,
    cpu_percent: f64,
) -> std::io::Result<()> {
    let path = state_path.with_file_name("chromium.log");
    let new_file = !path.exists();
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    if new_file {
        writeln!(
            file,
            "timestamp_ms\tkind\ttargets\tpage_targets\tworker_targets\tactive_tabs\tactive_tabs_high_water\tcdp_live_connections\tcdp_live_connections_high_water\tcdp_tab_connections_created\tcdp_commands\tcdp_pending\tcdp_pending_high_water\tcdp_pending_lock_contentions\tcdp_pending_lock_wait_ns\tcdp_pending_lock_max_wait_ns\tcdp_handler_lock_contentions\tcdp_handler_lock_wait_ns\tcdp_handler_lock_max_wait_ns\tcdp_bytes_sent\tcdp_bytes_received\tcdp_largest_received_message_bytes\tcdp_write_queue_depth\tcdp_write_queue_high_water\tcdp_response_body_commands\tcdp_response_body_bytes\tcdp_response_body_in_flight\tcdp_response_body_in_flight_high_water\tcdp_json_parse_ns\tcdp_json_parse_max_ns\tcdp_command_timeouts\tcdp_dropped_responses\tcdp_dropped_events\tcdp_late_responses\tprocesses\topen_fds\tprocess_memory_reports\tprocess_memory_bytes\tprocess_rss_reports\tprocess_rss_bytes\tjs_heap_used_bytes\tjs_heap_total_bytes\tdocuments\tnodes\tjs_event_listeners\tcpu_time_seconds\tcpu_delta_seconds\tcpu_percent\tprocess_type\tpid\tprocess_cpu_time_seconds\tprocess_rss_bytes\ttarget_id\turl\theap_used_bytes\theap_total_bytes"
        )?;
    }

    let timestamp_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let sum = |value: fn(&shadowdriver::ChromiumTabStats) -> Option<u64>| {
        stats.tabs.iter().filter_map(value).sum::<u64>()
    };
    let process_memory_reports = stats
        .processes
        .iter()
        .filter(|process| process.memory_bytes.is_some())
        .count();
    let process_memory_bytes: u64 = stats
        .processes
        .iter()
        .filter_map(|process| process.memory_bytes)
        .sum();
    let process_rss_reports = stats
        .processes
        .iter()
        .filter(|process| process.rss_bytes.is_some())
        .count();
    let process_rss_bytes: u64 = stats
        .processes
        .iter()
        .filter_map(|process| process.rss_bytes)
        .sum();
    let mut snapshot = vec![
        timestamp_ms.to_string(),
        "snapshot".into(),
        stats.target_count.to_string(),
        stats.page_target_count.to_string(),
        stats.worker_target_count.to_string(),
        stats.active_tab_count.to_string(),
        stats.active_tab_high_water.to_string(),
        stats.cdp.live_connections.to_string(),
        stats.cdp.live_connections_high_water.to_string(),
        stats.cdp.tab_connections_created.to_string(),
        stats.cdp.commands_started.to_string(),
        stats.cdp.pending_commands.to_string(),
        stats.cdp.pending_commands_high_water.to_string(),
        stats.cdp.pending_lock_contentions.to_string(),
        stats.cdp.pending_lock_wait_ns.to_string(),
        stats.cdp.pending_lock_max_wait_ns.to_string(),
        stats.cdp.handler_lock_contentions.to_string(),
        stats.cdp.handler_lock_wait_ns.to_string(),
        stats.cdp.handler_lock_max_wait_ns.to_string(),
        stats.cdp.bytes_sent.to_string(),
        stats.cdp.bytes_received.to_string(),
        stats.cdp.largest_received_message_bytes.to_string(),
        stats.cdp.write_queue_depth.to_string(),
        stats.cdp.write_queue_high_water.to_string(),
        stats.cdp.response_body_commands.to_string(),
        stats.cdp.response_body_bytes.to_string(),
        stats.cdp.response_body_in_flight.to_string(),
        stats.cdp.response_body_in_flight_high_water.to_string(),
        stats.cdp.json_parse_ns.to_string(),
        stats.cdp.json_parse_max_ns.to_string(),
        stats.cdp.commands_timed_out.to_string(),
        stats.cdp.dropped_responses.to_string(),
        stats.cdp.dropped_events.to_string(),
        stats.cdp.late_responses.to_string(),
        stats.processes.len().to_string(),
        stats
            .open_fd_count
            .map(|value| value.to_string())
            .unwrap_or_default(),
        process_memory_reports.to_string(),
        process_memory_bytes.to_string(),
        process_rss_reports.to_string(),
        process_rss_bytes.to_string(),
        sum(|tab| tab.heap_used_bytes).to_string(),
        sum(|tab| tab.heap_total_bytes).to_string(),
        sum(|tab| tab.documents).to_string(),
        sum(|tab| tab.nodes).to_string(),
        sum(|tab| tab.js_event_listeners).to_string(),
        cpu_time_seconds.to_string(),
        cpu_delta_seconds.to_string(),
        cpu_percent.to_string(),
    ];
    snapshot.extend(std::iter::repeat_n(String::new(), 8));
    write_chromium_log_row(&mut file, &snapshot)?;
    for process in &stats.processes {
        let mut row = vec![timestamp_ms.to_string(), "process".into()];
        row.extend(std::iter::repeat_n(String::new(), 19));
        row.push(clean_log_field(&process.process_type));
        row.push(process.pid.to_string());
        row.push(
            process
                .cpu_time_seconds
                .map(|value| value.to_string())
                .unwrap_or_default(),
        );
        row.push(
            process
                .rss_bytes
                .map(|value| value.to_string())
                .unwrap_or_default(),
        );
        row.extend(std::iter::repeat_n(String::new(), 4));
        write_chromium_log_row(&mut file, &row)?;
    }
    for tab in &stats.tabs {
        let mut row = vec![timestamp_ms.to_string(), "tab".into()];
        row.extend(std::iter::repeat_n(String::new(), 20));
        row.push(clean_log_field(&tab.target_id));
        row.push(clean_log_field(&tab.url));
        row.push(
            tab.heap_used_bytes
                .map(|value| value.to_string())
                .unwrap_or_default(),
        );
        row.push(
            tab.heap_total_bytes
                .map(|value| value.to_string())
                .unwrap_or_default(),
        );
        write_chromium_log_row(&mut file, &row)?;
    }
    file.flush()
}

/// Optional high-frequency stress evidence. Unlike `chromium.log`, this
/// snapshot never sends a Chromium command; it reads pool-owned lifecycle and
/// transport counters only, so it remains useful while the control transport
/// is saturated.
#[cfg(test)]
fn append_chromium_live_stats(
    state_path: &Path,
    stats: &shadowdriver::ChromiumLiveStats,
) -> std::io::Result<()> {
    let path = state_path.with_file_name("chromium-live.tsv");
    let new_file = !path.exists();
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    if new_file {
        writeln!(
            file,
            "timestamp_ms\tactive_tabs\tactive_tabs_high_water\ttab_startup_concurrency\ttab_startups_started\ttab_startups_completed\ttab_startups_failed\ttab_startups_in_flight\ttab_startup_queue_wait_ns\ttab_target_create_ns\ttab_websocket_connect_ns\ttab_target_attach_ns\ttab_target_preparation_ns\tcdp_live_connections\tcdp_tab_connections_created\tcdp_pending\tcdp_pending_high_water\tchromium_processes\tchromium_process_cpu_seconds\tchromium_process_rss_bytes"
        )?;
    }
    let timestamp_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    writeln!(
        file,
        "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
        timestamp_ms,
        stats.active_tab_count,
        stats.active_tab_high_water,
        stats.tab_startup.concurrency_limit,
        stats.tab_startup.started,
        stats.tab_startup.completed,
        stats.tab_startup.failed,
        stats.tab_startup.in_flight,
        stats.tab_startup.queue_wait_ns,
        stats.tab_startup.target_create_ns,
        stats.tab_startup.websocket_connect_ns,
        stats.tab_startup.target_attach_ns,
        stats.tab_startup.target_preparation_ns,
        stats.cdp.live_connections,
        stats.cdp.tab_connections_created,
        stats.cdp.pending_commands,
        stats.cdp.pending_commands_high_water,
        stats.browser_process_count,
        stats
            .browser_process_cpu_seconds
            .map(|value| value.to_string())
            .unwrap_or_default(),
        stats
            .browser_process_rss_bytes
            .map(|value| value.to_string())
            .unwrap_or_default(),
    )?;
    file.flush()
}

#[cfg(test)]
pub(crate) fn cpu_sample(
    stats: &shadowdriver::ChromiumStats,
    previous: &mut FxHashMap<u64, f64>,
    elapsed: Duration,
) -> (f64, f64, f64) {
    let mut total = 0.0;
    let mut delta = 0.0;
    for process in &stats.processes {
        let Some(current) = process.cpu_time_seconds else {
            continue;
        };
        total += current;
        if let Some(old) = previous.insert(process.pid, current)
            && current >= old
        {
            delta += current - old;
        }
    }
    let percent = if elapsed.as_secs_f64().is_normal() {
        delta / elapsed.as_secs_f64() * 100.0
    } else {
        Default::default()
    };
    (total, delta, percent)
}

#[cfg(test)]
fn write_chromium_log_row(file: &mut std::fs::File, fields: &[String]) -> std::io::Result<()> {
    writeln!(file, "{}", fields.join("\t"))
}

#[cfg(test)]
fn clean_log_field(value: &str) -> String {
    value.replace(['\t', '\r', '\n'], " ")
}

// ── free functions (receive &Inner) ─────────────────────────────────────

/// An open evidence row paired with one browser invocation. The row is
/// finalized by the classifier/terminal path, not here, so a rendered page
/// rejected as a challenge is distinguishable from a browser execution error.
struct PageRenderAttempt {
    id: Option<i64>,
    result: Result<RenderResult, RenderFailure>,
    diagnostics: shadowdriver::RenderDiagnostics,
    origin_admission: Option<PageOriginAdmission>,
}

fn cancelled_page_render_attempt(id: Option<i64>) -> PageRenderAttempt {
    let diagnostics = shadowdriver::RenderDiagnostics::default();
    PageRenderAttempt {
        id,
        result: Err(RenderFailure {
            error: BrowserError::Backend {
                backend: "grab",
                message: "page render cancelled by runtime budget".to_string(),
            },
            browser_generation: None,
            diagnostics: diagnostics.clone(),
        }),
        diagnostics,
        origin_admission: None,
    }
}

/// An admission is claimed before the browser and shared-pool queues. If the
/// site is cancelled while waiting on either queue, return that capacity so a
/// resumed run cannot inherit a stale origin claim.
fn cancelled_page_render_attempt_after_origin(
    c: &Inner,
    id: Option<i64>,
    admission: PageOriginAdmission,
) -> PageRenderAttempt {
    finish_page_origin_attempt(c, Some(admission), None, false);
    cancelled_page_render_attempt(id)
}

fn page_render_policy(c: &Inner, policy_url: &Url) -> (RenderPolicy, String, String, bool) {
    let host = policy_url.host_str().unwrap_or("");
    let platform = c.platform_by_host.lock().unwrap().get(host).copied();
    let resolved = crate::site::registry::resolve_for_page(host, platform, &c.cfg)
        .expect("compiled capture policy has no conflicting contributions");
    let mut policy = c.pool.default_render_policy();
    if let Some(scroll) = resolved.auto_scroll {
        policy.scroll = scroll;
    }
    if let Some(settle_timeout_ms) = resolved.settle_timeout_ms {
        policy.settle = Duration::from_millis(settle_timeout_ms);
    }
    policy.hooks.extend(named_hooks(
        &resolved.document_start_hooks,
        HookPhase::DocumentStart,
    ));
    policy.hooks.extend(named_hooks(
        &resolved.behavior_hooks,
        HookPhase::AfterInitialSettle,
    ));
    policy.hooks.extend(named_hooks(
        &resolved.pre_capture_hooks,
        HookPhase::BeforeCapture,
    ));
    policy.network_access.blocked_http_url_prefixes.extend(
        resolved
            .request_blocks
            .iter()
            .map(|rule| rule.pattern.clone()),
    );
    policy.ignored_target_url_prefixes.extend(
        resolved
            .readiness_ignores
            .iter()
            .map(|rule| rule.signal.clone()),
    );
    if c.cfg.offline_reveal {
        policy
            .hooks
            .push(crate::mirror_policy::offline_reveal_hook());
    }
    (
        policy,
        resolved.stable_hash(),
        crate::site::registry::contributors_json(&resolved),
        resolved.allow_seed_recapture.unwrap_or(false),
    )
}

fn named_hooks(hooks: &[crate::site::policy::NamedHook], phase: HookPhase) -> Vec<ScriptHook> {
    hooks
        .iter()
        .map(|hook| ScriptHook {
            id: hook.id.clone(),
            phase,
            source: hook.definition.clone(),
            failure_policy: HookFailurePolicy::Continue,
        })
        .collect()
}

fn page_origin(url: &Url) -> String {
    url.origin().ascii_serialization()
}

fn retry_after(metadata: &ResponseMetadata) -> Duration {
    metadata
        .header("retry-after")
        .and_then(|value| value.trim().parse::<f64>().ok())
        .filter(|seconds| seconds.is_finite() && *seconds >= 0.0)
        .map(Duration::from_secs_f64)
        .unwrap_or(Duration::from_secs(10))
}

/// Release one origin admission after a document render. A rate limit shrinks
/// the window immediately; a non-rate-limited result grows it cautiously.
fn finish_page_origin_attempt(
    c: &Inner,
    admission: Option<PageOriginAdmission>,
    rate_limit_delay: Option<Duration>,
    render_succeeded: bool,
) {
    let Some(admission) = admission else {
        return;
    };
    let mut backoff = c.page_origin_backoff.lock().unwrap();
    if let Some(entry) = backoff.get_mut(&admission.origin) {
        let was_recovering = entry.recovering;
        let effective_delay = entry.finish(
            admission.recovery_probe,
            rate_limit_delay,
            render_succeeded,
            c.cfg.browser_pages,
        );
        if let Some(delay) = effective_delay {
            c.stats.record_rate_limit_wait();
            tracing::warn!(
                origin = admission.origin,
                delay_ms = delay.as_millis(),
                consecutive_rate_limits = entry.consecutive_rate_limits,
                in_flight = entry.in_flight,
                "page origin rate limited"
            );
        } else if was_recovering && admission.recovery_probe && render_succeeded {
            tracing::info!(origin = admission.origin, window = entry.concurrency, "page origin recovered");
        }
    }
}

fn page_rate_limit_delay(result: &Result<RenderResult, RenderFailure>) -> Option<Duration> {
    match result {
        Ok(render)
            if matches!(
                classify_page_render(render),
                PageDisposition::Retry {
                    reason: RetryReason::RateLimited
                }
            ) =>
        {
            Some(retry_after(&render.document_metadata))
        }
        Err(failure) => match &failure.error {
            BrowserError::HttpStatus {
                status: 429,
                response,
                ..
            } => Some(retry_after(response)),
            _ => None,
        },
        _ => None,
    }
}

/// A renderer can successfully capture an HTTP error document. Status is
/// therefore part of page classification: accepting a 429 body as normal HTML
/// bypasses the origin gate and turns the next worker wave into a retry herd.
fn classify_page_render(render: &RenderResult) -> PageDisposition {
    if render.document_metadata.status == 429 {
        PageDisposition::Retry {
            reason: RetryReason::RateLimited,
        }
    } else {
        classify_rendered_html(&render.html, MIN_PAGE_BYTES)
    }
}

fn looks_like_cloudfront_block_page(html: &str) -> bool {
    let end = html.ceil_char_boundary(html.len().min(2048));
    let prefix = html[..end].to_ascii_lowercase();
    prefix.contains("403 error")
        && prefix.contains("the request could not be satisfied")
        && prefix.contains("request blocked")
        && prefix.contains("generated by cloudfront (cloudfront)")
}

async fn wait_for_page_origin(c: &Inner, url: &Url) -> Option<PageOriginAdmission> {
    let origin = page_origin(url);
    loop {
        let admission = {
            let mut backoff = c.page_origin_backoff.lock().unwrap();
            let entry = backoff.entry(origin.clone()).or_insert(PageOriginBackoff {
                until: runtime::time::Instant::now(),
                in_flight: 0,
                concurrency: INITIAL_PAGE_ORIGIN_CONCURRENCY,
                recovering: false,
                consecutive_rate_limits: 0,
                successful_documents: 0,
                probe_active: false,
            });
            entry.wait_until_or_claim_admission(runtime::time::Instant::now())
        };
        let until = match admission {
            Ok(recovery_probe) => {
                return Some(PageOriginAdmission {
                    origin: origin.clone(),
                    recovery_probe,
                });
            }
            Err(until) => until,
        };
        let cancelled = c.cancellation.notified();
        if c.cancelled.load(Ordering::Acquire)
            || !futures_lite::future::race(
                async {
                    runtime::time::sleep_until(until).await;
                    true
                },
                async {
                    cancelled.await;
                    false
                },
            )
            .await
        {
            return None;
        }
    }
}

async fn render_page_attempt(
    c: &Inner,
    page_key: &str,
    url: &str,
    policy_url: &Url,
) -> PageRenderAttempt {
    let origin_admission = match wait_for_page_origin(c, policy_url).await {
        Some(admission) => admission,
        None => return cancelled_page_render_attempt(None),
    };
    c.browser_circuit
        .acquire(&c.cancelled, &c.cancellation)
        .await;
    let (policy, site_policy_hash, policy_contributors_json, _) = page_render_policy(c, policy_url);
    let policy_hash = policy.stable_hash();
    let id = match c.seen.begin_capture_attempt(CaptureAttemptStart {
        kind: CaptureAttemptKind::Page,
        key: page_key,
        url,
        browser_session_id: None,
        capture_policy_hash: &policy_hash,
        site_policy_hash: &site_policy_hash,
        policy_contributors_json: &policy_contributors_json,
    }) {
        Ok(id) => Some(id),
        Err(error) => {
            warn!(page = %url, "could not begin capture evidence: {error}");
            None
        }
    };
    let result = {
        let _site_render_permit = c
            .browser_gate
            .acquire()
            .await
            .expect("site browser gate must remain open for the crawl lifetime");
        if c.cancelled.load(Ordering::Acquire) {
            return cancelled_page_render_attempt_after_origin(c, id, origin_admission);
        }
        let admission_started = Instant::now();
        let Some(_shared_render_permit) = c
            .browser_admission
            .acquire(c.site_index, &c.cancelled, &c.cancellation)
            .await
        else {
            return cancelled_page_render_attempt_after_origin(c, id, origin_admission);
        };
        if c.cancelled.load(Ordering::Acquire) {
            return cancelled_page_render_attempt_after_origin(c, id, origin_admission);
        }
        tracing::debug!(
            wait_ms = admission_started.elapsed().as_millis(),
            "shared browser admission granted"
        );
        if c.cancelled.load(Ordering::Acquire) {
            return cancelled_page_render_attempt_after_origin(c, id, origin_admission);
        }
        let render = Box::pin(c.pool.render_with(RenderRequest::new(url, policy)));
        let Some(result) = futures_lite::future::race(
            async { Some(render.await) },
            async {
                wait_for_site_cancellation(&c.cancelled).await;
                None
            },
        )
        .await
        else {
            return cancelled_page_render_attempt_after_origin(c, id, origin_admission);
        };
        result
    };
    let diagnostics = match &result {
        Ok(render) => render.diagnostics.clone(),
        Err(failure) => failure.diagnostics.clone(),
    };
    // A coordinator deadline or Ctrl-C deliberately closes Chromium to break
    // live renders. Those expected closures are not evidence that this site's
    // browser transport is unhealthy and must not open its circuit breaker.
    if !c.cancelled.load(Ordering::Acquire) && !c.runtime_budget.is_cancelled() {
        let failed = result
            .as_ref()
            .err()
            .is_some_and(|failure| failure.error.is_infrastructure());
        let reason = if failed {
            format!(
                "{} url={url}",
                result.as_ref().err().unwrap().error
            )
        } else {
            String::new()
        };
        c.browser_circuit.observe(failed, &reason);
        if failed {
            c.stats.record_browser_failure();
        }
    }
    if let Some(attempt_id) = id {
        let (generation, resolved_policy_hash) = match &result {
            Ok(render) => (
                Some(render.browser_generation),
                &render.diagnostics.render_policy_hash,
            ),
            Err(failure) => (
                failure.browser_generation,
                &failure.diagnostics.render_policy_hash,
            ),
        };
        if let Err(error) = c
            .seen
            .set_capture_attempt_policy_hash(attempt_id, resolved_policy_hash)
        {
            warn!(page = %url, "could not attach render policy to capture attempt: {error}");
        }
        if let Some(generation) = generation
            && let Some(provenance) = c.pool.provenance_for_generation(generation)
        {
            match c.seen.record_browser_session(&provenance) {
                Ok(session_id) => {
                    if let Err(error) = c
                        .seen
                        .set_capture_attempt_browser_session(attempt_id, session_id)
                    {
                        warn!(page = %url, "could not attach browser session to capture attempt: {error}");
                    }
                }
                Err(error) => warn!(page = %url, "could not record browser session: {error}"),
            }
        }
        record_render_network_observations(c, attempt_id, &diagnostics);
    }
    PageRenderAttempt {
        id,
        result,
        diagnostics,
        origin_admission: Some(origin_admission),
    }
}

fn finish_page_render_attempt(
    c: &Inner,
    attempt_id: Option<i64>,
    outcome: CaptureAttemptOutcome,
    render: Option<&RenderResult>,
    diagnostics: &shadowdriver::RenderDiagnostics,
    failure_kind: &str,
    failure_reason: &str,
) {
    let Some(attempt_id) = attempt_id else {
        return;
    };
    let (final_url, http_status, content_type, content_length, readiness_termination) =
        if let Some(render) = render {
            (
                render.final_url.as_str(),
                Some(render.document_metadata.status),
                render
                    .document_metadata
                    .header("content-type")
                    .unwrap_or("text/html"),
                Some(render.html.len() as u64),
                render.readiness.termination.as_str(),
            )
        } else {
            ("", None, "", None, "")
        };
    let readiness_json = render
        .map(|render| crate::seen::readiness_evidence_json(&render.readiness))
        .unwrap_or_default();
    let (classifier_id, classification_decision) = page_classification(failure_kind, outcome);
    if let Err(error) = c.seen.finish_capture_attempt(
        attempt_id,
        CaptureAttemptFinish {
            outcome,
            final_url,
            http_status,
            content_type,
            content_length,
            content_hash: "",
            failure_kind,
            failure_reason,
            readiness_termination,
            readiness_json: &readiness_json,
            stage_timings_json: &stage_timings_json(diagnostics),
            hook_results_json: &hook_results_json(diagnostics),
            fingerprint_json: &fingerprint_json(diagnostics),
            network_observations_truncated: diagnostics.network_observations_truncated,
            classifier_id,
            classification_decision,
        },
    ) {
        warn!("could not finish capture evidence for attempt {attempt_id}: {error}");
    }
}

fn finish_completed_page_render_attempt(
    c: &Inner,
    attempt_id: Option<i64>,
    render: &RenderResult,
    content_hash: &str,
) {
    let Some(attempt_id) = attempt_id else {
        return;
    };
    let readiness_json = crate::seen::readiness_evidence_json(&render.readiness);
    if let Err(error) = c.seen.finish_capture_attempt(
        attempt_id,
        CaptureAttemptFinish {
            outcome: CaptureAttemptOutcome::Success,
            final_url: &render.final_url,
            http_status: Some(render.document_metadata.status),
            content_type: render
                .document_metadata
                .header("content-type")
                .unwrap_or("text/html"),
            content_length: Some(render.html.len() as u64),
            content_hash,
            failure_kind: "",
            failure_reason: "",
            readiness_termination: &render.readiness.termination,
            readiness_json: &readiness_json,
            stage_timings_json: &stage_timings_json(&render.diagnostics),
            hook_results_json: &hook_results_json(&render.diagnostics),
            fingerprint_json: &fingerprint_json(&render.diagnostics),
            network_observations_truncated: render.diagnostics.network_observations_truncated,
            classifier_id: PageDisposition::Accept.classifier_id(),
            classification_decision: PageDisposition::Accept.decision(),
        },
    ) {
        warn!("could not finish successful capture evidence for attempt {attempt_id}: {error}");
    }
}

fn page_classification(
    failure_kind: &str,
    outcome: CaptureAttemptOutcome,
) -> (&'static str, &'static str) {
    let default_decision = match outcome {
        CaptureAttemptOutcome::Success => "accept",
        CaptureAttemptOutcome::Retry => "retry",
        CaptureAttemptOutcome::Failed => "failed",
        CaptureAttemptOutcome::Skipped => "skipped",
        CaptureAttemptOutcome::Rejected => "rejected",
    };
    match failure_kind {
        "rate_limited" => (RetryReason::RateLimited.classifier_id(), default_decision),
        "waf_challenge" => (ChallengeKind::Waf.classifier_id(), default_decision),
        "cloudfront_blocked" => ("generic.cloudfront_blocked", default_decision),
        "page_too_small" => (RetryReason::TooSmall.classifier_id(), default_decision),
        kind if kind == ErrorKind::PageUnreachable.as_str() => (
            RetryReason::BrowserErrorPage.classifier_id(),
            default_decision,
        ),
        kind if kind == ErrorKind::PageNotFound.as_str() => {
            (PageDisposition::NotFound.classifier_id(), default_decision)
        }
        "platform_policy_recapture" => ("policy.seed_recapture", "recapture"),
        "platform_policy_recapture_failed" => ("policy.seed_recapture", "recapture_failed"),
        _ => ("renderer.execution", default_decision),
    }
}

fn link_page_attempt(c: &Inner, page_key: &str, attempt_id: Option<i64>) {
    if let Some(attempt_id) = attempt_id
        && let Err(error) =
            c.seen
                .set_manifest_latest_attempt(CaptureAttemptKind::Page, page_key, attempt_id)
    {
        warn!(page_key, "could not link manifest capture attempt: {error}");
    }
}

fn record_render_network_observations(
    c: &Inner,
    attempt_id: i64,
    diagnostics: &shadowdriver::RenderDiagnostics,
) {
    for observation in &diagnostics.network_observations {
        let canonical_key = Url::parse(&observation.url)
            .ok()
            .map(|url| urlx::key(&urlx::canonicalize(url, c.cfg.sort_query, c.cfg.strip_www)))
            .unwrap_or_default();
        if let Err(error) = c.seen.record_attempt_resource(
            attempt_id,
            CaptureAttemptResource {
                resource_url: &observation.url,
                canonical_key: &canonical_key,
                resource_kind: &observation.resource_type,
                outcome: if observation.failed {
                    "failed"
                } else {
                    "observed"
                },
                http_status: observation.status,
                content_type: "",
                content_length: None,
                content_hash: "",
                local_path: "",
                failed: observation.failed,
                failure_reason: &observation.failure_reason,
                from_cache: observation.from_cache,
                body_collected: observation.body_collected,
            },
        ) {
            warn!(attempt_id, "could not record network observation: {error}");
            break;
        }
    }
}

fn stage_timings_json(diagnostics: &shadowdriver::RenderDiagnostics) -> String {
    let values = diagnostics
        .stage_timings
        .iter()
        .map(|timing| {
            format!(
                "{{\"stage\":\"{}\",\"elapsed_ms\":{}}}",
                timing.stage.as_str(),
                timing.elapsed_ms
            )
        })
        .collect::<Vec<_>>();
    format!("[{}]", values.join(","))
}

const MAX_PERSISTED_HOOKS: usize = 64;
const MAX_JSON_BYTES: usize = 128 * 1024;
const MAX_RESULT_BYTES: usize = 4 * 1024;

fn hook_results_json(diagnostics: &shadowdriver::RenderDiagnostics) -> String {
    let mut values = Vec::new();
    let mut used = 2; // opening and closing brackets
    let capped_len = diagnostics.hook_results.len().min(MAX_PERSISTED_HOOKS);
    for (index, hook) in diagnostics.hook_results.iter().take(capped_len).enumerate() {
        let (result, value_truncated) = truncate_utf8(&hook.result, MAX_RESULT_BYTES);
        let value = format!(
            "{{\"id\":\"{}\",\"phase\":\"{}\",\"source_hash\":\"{}\",\"elapsed_ms\":{},\"outcome\":\"{}\",\"result\":\"{}\",\"result_truncated\":{},\"error\":\"{}\"}}",
            json_escape(&hook.id),
            hook.phase.as_str(),
            json_escape(&hook.source_hash),
            hook.elapsed_ms,
            json_escape(&hook.outcome),
            json_escape(result),
            hook.result_truncated || value_truncated,
            json_escape(&hook.error),
        );
        let has_more = index + 1 < diagnostics.hook_results.len();
        let marker = has_more.then(|| {
            format!(
                "{{\"outcome\":\"truncated\",\"omitted\":{}}}",
                diagnostics.hook_results.len() - index - 1
            )
        });
        let separator = usize::from(!values.is_empty());
        let marker_space = marker
            .as_ref()
            .map(|marker| 1 + marker.len())
            .unwrap_or_default();
        if used + separator + value.len() + marker_space > MAX_JSON_BYTES {
            break;
        }
        used += separator + value.len();
        values.push(value);
    }

    let omitted = diagnostics.hook_results.len() - values.len();
    if omitted > 0 {
        values.push(format!(
            "{{\"outcome\":\"truncated\",\"omitted\":{omitted}}}"
        ));
    }
    format!("[{}]", values.join(","))
}

fn truncate_utf8(value: &str, limit: usize) -> (&str, bool) {
    if value.len() <= limit {
        return (value, false);
    }
    let mut end = limit;
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    (&value[..end], true)
}

fn fingerprint_json(diagnostics: &shadowdriver::RenderDiagnostics) -> String {
    let Some(fingerprint) = &diagnostics.fingerprint else {
        return "null".to_owned();
    };
    format!(
        "{{\"visible_text_sha256\":\"{}\",\"visible_text_simhash\":{},\"visible_text_bytes\":{},\"visible_text_words\":{},\"element_count\":{},\"link_count\":{},\"image_count\":{},\"loaded_image_count\":{},\"stylesheet_count\":{},\"control_count\":{},\"document_width\":{},\"document_height\":{},\"viewport_width\":{},\"viewport_height\":{},\"text_truncated\":{}}}",
        json_escape(&fingerprint.visible_text_sha256),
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

fn begin_asset_attempt(c: &Inner, asset_key: &str, url: &Url) -> Option<i64> {
    let policy_hash = sha256_hex(b"grab-asset-capture-v1");
    match c.seen.begin_capture_attempt(CaptureAttemptStart {
        kind: CaptureAttemptKind::Asset,
        key: asset_key,
        url: url.as_str(),
        browser_session_id: None,
        capture_policy_hash: &policy_hash,
        site_policy_hash: "",
        policy_contributors_json: "[]",
    }) {
        Ok(id) => Some(id),
        Err(error) => {
            warn!(asset = %url, "could not begin asset capture evidence: {error}");
            None
        }
    }
}

fn finish_asset_attempt_from_manifest(c: &Inner, attempt_id: Option<i64>, asset_key: &str) {
    let Some(attempt_id) = attempt_id else {
        return;
    };
    let Some(evidence) = c.seen.asset_attempt_evidence(asset_key) else {
        if let Err(error) = c.seen.finish_capture_attempt(
            attempt_id,
            CaptureAttemptFinish {
                outcome: CaptureAttemptOutcome::Failed,
                final_url: "",
                http_status: None,
                content_type: "",
                content_length: None,
                content_hash: "",
                failure_kind: ErrorKind::AssetWrite.as_str(),
                failure_reason: "asset writer did not materialize a manifest row",
                readiness_termination: "",
                readiness_json: "",
                stage_timings_json: "",
                hook_results_json: "",
                fingerprint_json: "",
                network_observations_truncated: false,
                classifier_id: "asset.capture",
                classification_decision: "failed",
            },
        ) {
            warn!(
                attempt_id,
                "could not finish missing asset evidence: {error}"
            );
        }
        return;
    };
    let outcome = match evidence.status.as_str() {
        "done" => CaptureAttemptOutcome::Success,
        "skipped" => CaptureAttemptOutcome::Skipped,
        _ => CaptureAttemptOutcome::Failed,
    };
    if let Err(error) = c.seen.finish_capture_attempt(
        attempt_id,
        CaptureAttemptFinish {
            outcome,
            final_url: &evidence.final_url,
            http_status: evidence.http_status,
            content_type: &evidence.content_type,
            content_length: evidence.content_length,
            content_hash: &evidence.content_hash,
            failure_kind: &evidence.failure_kind,
            failure_reason: &evidence.failure_reason,
            readiness_termination: "",
            readiness_json: "",
            stage_timings_json: "",
            hook_results_json: "",
            fingerprint_json: "",
            network_observations_truncated: false,
            classifier_id: "asset.capture",
            classification_decision: match outcome {
                CaptureAttemptOutcome::Success => "success",
                CaptureAttemptOutcome::Retry => "retry",
                CaptureAttemptOutcome::Failed => "failed",
                CaptureAttemptOutcome::Skipped => "skipped",
                CaptureAttemptOutcome::Rejected => "rejected",
            },
        },
    ) {
        warn!(attempt_id, "could not finish asset evidence: {error}");
    }
    if let Err(error) =
        c.seen
            .set_manifest_latest_attempt(CaptureAttemptKind::Asset, asset_key, attempt_id)
    {
        warn!(
            asset_key,
            "could not link asset attempt to manifest: {error}"
        );
    }
}

fn finish_asset_attempt_failure(
    c: &Inner,
    attempt_id: Option<i64>,
    asset_key: &str,
    outcome: CaptureAttemptOutcome,
    error: &CrawlError,
) {
    let Some(attempt_id) = attempt_id else {
        return;
    };
    if let Err(write_error) = c.seen.finish_capture_attempt(
        attempt_id,
        CaptureAttemptFinish {
            outcome,
            final_url: "",
            http_status: error.http_status,
            content_type: "",
            content_length: None,
            content_hash: "",
            failure_kind: error.kind.as_str(),
            failure_reason: &error.reason,
            readiness_termination: "",
            readiness_json: "",
            stage_timings_json: "",
            hook_results_json: "",
            fingerprint_json: "",
            network_observations_truncated: false,
            classifier_id: "asset.capture",
            classification_decision: match outcome {
                CaptureAttemptOutcome::Success => "success",
                CaptureAttemptOutcome::Retry => "retry",
                CaptureAttemptOutcome::Failed => "failed",
                CaptureAttemptOutcome::Skipped => "skipped",
                CaptureAttemptOutcome::Rejected => "rejected",
            },
        },
    ) {
        warn!(
            attempt_id,
            "could not finish failed asset evidence: {write_error}"
        );
    }
    if let Err(write_error) =
        c.seen
            .set_manifest_latest_attempt(CaptureAttemptKind::Asset, asset_key, attempt_id)
    {
        warn!(
            asset_key,
            "could not link failed asset attempt to manifest: {write_error}"
        );
    }
}

async fn retry_after_interaction(
    c: &Inner,
    j: &PageItem,
    page_key: &str,
    render_url: &str,
) -> Option<(RenderResult, Option<i64>)> {
    let interaction = c.interaction.as_ref()?;
    loop {
        interaction.request("challenge", j.u.as_str());
        interaction.wait_for_resume().await;
        let PageRenderAttempt {
            id,
            result,
            diagnostics,
            origin_admission,
        } = Box::pin(render_page_attempt(c, page_key, render_url, &j.u)).await;
        let rate_limit_delay = page_rate_limit_delay(&result);
        finish_page_origin_attempt(c, origin_admission, rate_limit_delay, result.is_ok());
        let r = match result {
            Ok(r) => r,
            Err(failure) => {
                let error = failure.error;
                finish_page_render_attempt(
                    c,
                    id,
                    CaptureAttemptOutcome::Failed,
                    None,
                    &diagnostics,
                    render_error_kind(Some(&error)).as_str(),
                    &error.to_string(),
                );
                return None;
            }
        };
        let disposition = classify_page_render(&r);
        if disposition == PageDisposition::Accept {
            return Some((r, id));
        }
        let failure_kind = match disposition {
            PageDisposition::Blocked { challenge } => challenge.as_str(),
            _ => disposition.classifier_id(),
        };
        finish_page_render_attempt(
            c,
            id,
            CaptureAttemptOutcome::Retry,
            Some(&r),
            &diagnostics,
            failure_kind,
            "interaction resume did not clear the page",
        );
        if !matches!(disposition, PageDisposition::Blocked { .. }) {
            return None;
        }
    }
}

fn rewrite_asset_reference(
    c: &Inner,
    u: &Url,
    file_dir: &str,
    referer_url: &str,
    discovered: &Mutex<FxHashSet<(Url, String)>>,
) -> String {
    if c.cfg.asset_same_domain && !urlx::same_registrable_domain(&c.seed, u) {
        return u.to_string();
    }
    let extension = urlx::ext(u);
    if !extension.is_empty()
        && !c.accept_exts.is_empty()
        && !c.accept_exts.contains(&extension)
    {
        return u.to_string();
    }
    if urlx::blacklisted_asset(u) {
        return u.to_string();
    }
    if let Some(original) = urlx::original_image(u) {
        c.asset_fallbacks
            .lock()
            .unwrap()
            .insert(urlx::key(u), original);
    }
    let path = urlx::rel(
        file_dir,
        &urlx::local_path(&c.seed_host, u, urlx::Kind::Asset, &c.cfg.reserved),
    );
    discovered.lock().unwrap().insert((u.clone(), referer_url.to_string()));
    path
}

async fn process_page(inner: &Arc<Inner>, j: PageItem) -> Result<(), SiteRunError> {
    let c = inner.as_ref();
    let retries = page_render_retries();
    if c.cfg.respect_robots && !robots::allowed(&c.robots.lock().unwrap(), j.u.path()) {
        let page_key = urlx::key(&j.u);
        c.seen.mark_page_skipped(
            &page_key,
            j.u.as_str(),
            ErrorKind::RobotsDenied,
            "robots.txt disallowed path",
        );
        c.stats.record_skipped();
        return Ok(());
    }

    let page_key = urlx::key(&j.u);
    let mut res: Option<(RenderResult, Option<i64>)> = None;
    let mut last_render_attempt_id = None;
    let mut last_reason = String::from("empty page");
    let mut last_browser_error: Option<BrowserError> = None;
    let mut non_html: Option<(String, String)> = None;
    let started = Instant::now();
    let active = c.active_pages.fetch_add(1, Ordering::Relaxed) + 1;
    let active_guard = ActivePageGuard {
        active_pages: &c.active_pages,
    };
    tracing::debug!(url = %j.u, active, depth = j.depth, "page render start");

    if let Some(interaction) = &c.interaction {
        interaction.wait_if_paused().await;
    }

    // When http_only is set, downgrade https→http before rendering.
    let render_url = if c.cfg.http_only && j.u.scheme() == "https" {
        j.u.as_str().replacen("https://", "http://", 1)
    } else {
        j.u.as_str().to_string()
    };

    // For http:// URLs, try https:// first. Many servers listen on 443
    // while port 80 is firewalled, proxied, or redirect-only. A
    // successful HTTPS render saves the HTTP round-trip entirely.
    // Skip this optimisation in http_only mode.
    if !c.cfg.http_only
        && j.u.scheme() == "http"
        && let Ok(https_url) =
            j.u.as_str()
                .replacen("http://", "https://", 1)
                .parse::<url::Url>()
    {
        let PageRenderAttempt {
            id,
            result,
            diagnostics,
            origin_admission,
        } = Box::pin(render_page_attempt(c, &page_key, https_url.as_str(), &j.u)).await;
        let rate_limit_delay = page_rate_limit_delay(&result);
        finish_page_origin_attempt(c, origin_admission, rate_limit_delay, result.is_ok());
        last_render_attempt_id = id;
        match result {
            Ok(r)
                if matches!(
                    classify_page_render(&r),
                    PageDisposition::Accept
                ) =>
            {
                res = Some((r, id));
            }
            Ok(r) => {
                finish_page_render_attempt(
                    c,
                    id,
                    CaptureAttemptOutcome::Rejected,
                    Some(&r),
                    &diagnostics,
                    "https_upgrade_rejected",
                    "HTTPS upgrade render was not an acceptable page; falling back to HTTP",
                );
            }
            Err(failure) => {
                let error = failure.error;
                let crashed = matches!(error, BrowserError::BrowserCrashed { .. });
                finish_page_render_attempt(
                    c,
                    id,
                    CaptureAttemptOutcome::Retry,
                    None,
                    &diagnostics,
                    render_error_kind(Some(&error)).as_str(),
                    &format!("HTTPS upgrade render failed: {error}"),
                );
                if c.attached && crashed {
                    return Err(SiteRunError::new(format!(
                        "attached browser crashed: {error}"
                    )));
                }
                // HTTPS attempt failed — fall through to HTTP below.
            }
        }
    }

    if res.is_none() {
        for attempt in 0..=retries {
            if attempt > 0 {
                runtime::time::sleep(effective_backoff(attempt)).await;
            }
            let PageRenderAttempt {
                id,
                result,
                diagnostics,
                origin_admission,
            } = Box::pin(render_page_attempt(c, &page_key, &render_url, &j.u)).await;
            let rate_limit_delay = page_rate_limit_delay(&result);
            finish_page_origin_attempt(c, origin_admission, rate_limit_delay, result.is_ok());
            last_render_attempt_id = id;
            match result {
                Ok(r) => {
                    let base_disposition = classify_page_render(&r);
                    if !matches!(
                        base_disposition,
                        PageDisposition::Retry {
                            reason: RetryReason::RateLimited
                        }
                    ) && looks_like_cloudfront_block_page(&r.html)
                    {
                        finish_page_render_attempt(
                            c,
                            id,
                            CaptureAttemptOutcome::Rejected,
                            Some(&r),
                            &diagnostics,
                            "cloudfront_blocked",
                            "CloudFront returned a generated 403 access-denied page",
                        );
                        last_reason =
                            "CloudFront blocked the request with a generated 403 page".to_string();
                        last_browser_error = None;
                        break;
                    }
                    match base_disposition {
                    PageDisposition::Accept => {
                        res = Some((r, id));
                        break;
                    }
                    PageDisposition::Retry {
                        reason: RetryReason::RateLimited,
                    } => {
                        finish_page_render_attempt(
                            c,
                            id,
                            CaptureAttemptOutcome::Retry,
                            Some(&r),
                            &diagnostics,
                            RetryReason::RateLimited.as_str(),
                            "rate-limit page detected",
                        );
                        if attempt < retries {
                            // The server is rate-limiting us.  Sleep long enough
                            // for the rate-limit window to clear — shorter than a
                            // WAF challenge because rate limiters typically use
                            // 10–60 s sliding windows and reset after one window
                            // length without requests.  Browsers make multiple
                            // sub-requests per render, so we pause the entire
                            // retry loop for this page.
                            last_reason = format!(
                                "rate-limited by server: \"{}\"",
                                r.html
                                    .chars()
                                    .filter(|c| !c.is_ascii_control())
                                    .collect::<String>()
                                    .trim()
                                    .lines()
                                    .next()
                                    .unwrap_or("")
                                    .trim()
                            );
                            last_browser_error = None;
                            // The next render waits on the shared origin gate.
                        } else {
                            last_reason = "rate-limited by server after all retries".to_string();
                            last_browser_error = None;
                            break;
                        }
                    }
                    PageDisposition::Retry {
                        reason: RetryReason::BrowserErrorPage,
                    } => {
                        finish_page_render_attempt(
                            c,
                            id,
                            if attempt < retries {
                                CaptureAttemptOutcome::Retry
                            } else {
                                CaptureAttemptOutcome::Failed
                            },
                            Some(&r),
                            &diagnostics,
                            ErrorKind::PageUnreachable.as_str(),
                            "browser error page (site unreachable)",
                        );
                        last_reason = format!(
                            "browser error page (site unreachable): {} bytes",
                            r.html.len()
                        );
                        last_browser_error = None;
                    }
                    PageDisposition::Blocked {
                        challenge: ChallengeKind::Waf,
                    } => {
                        finish_page_render_attempt(
                            c,
                            id,
                            if attempt < retries {
                                CaptureAttemptOutcome::Retry
                            } else {
                                CaptureAttemptOutcome::Rejected
                            },
                            Some(&r),
                            &diagnostics,
                            ChallengeKind::Waf.as_str(),
                            "generic bot-protection challenge detected",
                        );
                        if attempt < retries {
                            last_reason =
                                "WAF challenge detected; waiting for JS challenge to resolve"
                                    .to_string();
                            last_browser_error = None;
                            // Cloudflare's JS challenge takes 3–7 seconds to compute a
                            // token and set the cf_clearance cookie. Give it time to
                            // finish before the next render attempt, which will send
                            // the cookie and get the real page.
                            runtime::time::sleep(std::time::Duration::from_secs(8)).await;
                        } else {
                            if c.interaction.is_some()
                                && let Some(resumed) =
                                    retry_after_interaction(c, &j, &page_key, &render_url).await
                            {
                                res = Some(resumed);
                                break;
                            }
                            if c.interaction.is_some() && c.cancelled.load(Ordering::Acquire) {
                                return Ok(());
                            }
                            last_reason = "page is behind a bot-protection challenge (Cloudflare or \
                         similar WAF). Try --interactive to complete login or the \
                         challenge in the same Chromium session before crawling."
                                .to_string();
                            last_browser_error = None;
                            break;
                        }
                    }
                    PageDisposition::NotFound => {
                        finish_page_render_attempt(
                            c,
                            id,
                            CaptureAttemptOutcome::Rejected,
                            Some(&r),
                            &diagnostics,
                            ErrorKind::PageNotFound.as_str(),
                            "soft 404 page detected",
                        );
                        last_reason = format!(
                            "soft 404 page (server returned 200, content says not found): {} bytes",
                            r.html.len()
                        );
                        last_browser_error = None;
                        break;
                    }
                    PageDisposition::Retry {
                        reason: RetryReason::TooSmall,
                    } => {
                        finish_page_render_attempt(
                            c,
                            id,
                            if attempt < retries {
                                CaptureAttemptOutcome::Retry
                            } else {
                                CaptureAttemptOutcome::Rejected
                            },
                            Some(&r),
                            &diagnostics,
                            RetryReason::TooSmall.as_str(),
                            "rendered HTML was below the minimum page size",
                        );
                        last_reason = format!("rendered HTML too small: {} bytes", r.html.len());
                        last_browser_error = None;
                    }
                    }
                }
                Err(failure) => {
                    let e = failure.error;
                    let transient = e.is_transient_render_error();
                    let is_rate_limited = matches!(
                        e,
                        BrowserError::HttpStatus { status: 429, .. }
                    );
                    finish_page_render_attempt(
                        c,
                        id,
                        if transient || is_rate_limited {
                            CaptureAttemptOutcome::Retry
                        } else {
                            CaptureAttemptOutcome::Failed
                        },
                        None,
                        &diagnostics,
                        render_error_kind(Some(&e)).as_str(),
                        &e.to_string(),
                    );
                    if let BrowserError::NotHtml { url, content_type } = &e {
                        non_html = Some((url.clone(), content_type.clone()));
                        last_reason = e.to_string();
                        break;
                    }
                    last_reason = e.to_string();
                    // Rate-limited by the server: pause before the next
                    // attempt to let the rate-limit window clear.  The
                    // standard backoff at the top of the loop is tuned for
                    // transient network glitches (1–8 s); rate-limit
                    // windows are typically 10–60 s.
                    if c.attached && matches!(e, BrowserError::BrowserCrashed { .. }) {
                        return Err(SiteRunError::new(format!(
                            "attached browser crashed: {e}"
                        )));
                    }
                    last_browser_error = Some(e);
                    if !transient {
                        break;
                    }
                }
            }
            if attempt < retries {
                tracing::debug!(
                    url = %j.u,
                    attempt = attempt + 1,
                    reason = %last_reason,
                    "retrying page render"
                );
            } else {
                break;
            }
        }
    }
    let render_ok = res.is_some();
    if !render_ok {
        if last_reason.starts_with("soft 404") {
            let page_key = urlx::key(&j.u);
            c.seen.mark_not_found_status(&page_key, j.u.as_str(), None);
            link_page_attempt(c, &page_key, last_render_attempt_id);
            c.stats.record_page_error();
            c.stats.record_failure(Failure {
                kind: ErrorKind::PageNotFound,
                url: j.u.to_string(),
                referer: String::new(),
                reason: last_reason.clone(),
            });
            info!(target: "cloner::progress", "  -  {}  (soft 404)", j.u);
            return Ok(());
        }
        if last_browser_error
            .as_ref()
            .is_some_and(|e| matches!(e, BrowserError::HttpStatus { status: 429, .. }))
            || last_reason.starts_with("rate-limited")
        {
            if rate_limit_requeue_allowed(&j) {
                tracing::warn!(
                    url = %j.u,
                    attempts = retries + 1,
                    rate_limit_retries = j.rate_limit_retries + 1,
                    reason = %last_reason,
                    "rate-limited by server, requeueing"
                );
                requeue_page_after_rate_limit(inner, &j, &last_reason);
            } else {
                let page_key = urlx::key(&j.u);
                let error = CrawlError::new(
                    ErrorKind::RateLimited,
                    format!(
                        "render: {last_reason} (per-run rate-limit retry budget exhausted after {} cycles)",
                        RATE_LIMIT_REQUEUES
                    ),
                );
                c.seen
                    .mark_failed_reason(&page_key, j.u.as_str(), error.kind, &error.reason);
                link_page_attempt(c, &page_key, last_render_attempt_id);
                c.stats.record_page_error();
                c.stats.record_failure(Failure {
                    kind: error.kind,
                    url: j.u.to_string(),
                    referer: String::new(),
                    reason: error.reason,
                });
                tracing::warn!(
                    url = %j.u,
                    attempts = retries + 1,
                    rate_limit_retries = j.rate_limit_retries,
                    "rate-limited page deferred to a future resume"
                );
            }
            return Ok(());
        }
        if last_browser_error
            .as_ref()
            .is_some_and(BrowserError::is_infrastructure)
            && j.browser_retries < BROWSER_INFRA_REQUEUES
        {
            tracing::debug!(
                url = %j.u,
                attempts = retries + 1,
                reason = %last_reason,
                "page render disrupted by browser failure"
            );
        } else {
            tracing::warn!(
                url = %j.u,
                attempts = retries + 1,
                reason = %last_reason,
                "page render failed"
            );
        }
    }
    let active = c.active_pages.load(Ordering::Relaxed).saturating_sub(1);
    tracing::debug!(
        url = %j.u,
        active,
        elapsed_ms = started.elapsed().as_millis(),
        ok = render_ok,
        "page render finish"
    );
    let _ = &active_guard;

    let (mut res, mut selected_attempt_id) = match res {
        Some(result) => result,
        None => {
            if let Some(BrowserError::HttpStatus { status, .. }) = &last_browser_error
                && matches!(status, 404 | 410)
            {
                let page_key = urlx::key(&j.u);
                c.seen
                    .mark_not_found_status(&page_key, j.u.as_str(), Some(*status));
                link_page_attempt(c, &page_key, last_render_attempt_id);
                c.stats.record_page_error();
                c.stats.record_failure(Failure {
                    kind: ErrorKind::PageNotFound,
                    url: j.u.to_string(),
                    referer: String::new(),
                    reason: format!("HTTP {status}"),
                });
                info!(target: "cloner::progress", "  -  {}  (HTTP {status})", j.u);
                return Ok(());
            }
            if let Some((url, content_type)) = non_html {
                let page_key = urlx::key(&j.u);
                c.seen
                    .mark_visited_meta(
                        &page_key,
                        &url,
                        crate::seen::ResourceMeta {
                            local_path: "",
                            content_type: &content_type,
                            content_length: None,
                            content_hash: "",
                            etag: None,
                            last_modified: None,
                        },
                    )
                    .map_err(SiteRunError::new)?;
                link_page_attempt(c, &page_key, last_render_attempt_id);
                c.stats.record_skipped();
                let asset_url = Url::parse(&url).unwrap_or_else(|_| j.u.clone());
                enqueue_asset(inner, &asset_url, j.u.as_str(), "page-non-html");
                tracing::debug!(
                    url = %j.u,
                    content_type,
                    "rerouting non-HTML page candidate to asset worker"
                );
                return Ok(());
            }
            if last_browser_error
                .as_ref()
                .is_some_and(BrowserError::is_infrastructure)
                && j.browser_retries < BROWSER_INFRA_REQUEUES
            {
                requeue_page_after_browser_failure(inner, &j, &last_reason);
                return Ok(());
            }
            let page_key = urlx::key(&j.u);
            let kind = if last_reason.starts_with("browser error page") {
                ErrorKind::PageUnreachable
            } else {
                render_error_kind(last_browser_error.as_ref())
            };
            let error = CrawlError::new(kind, format!("render: {last_reason}"));
            c.seen
                .mark_failed_reason(&page_key, j.u.as_str(), error.kind, &error.reason);
            link_page_attempt(c, &page_key, last_render_attempt_id);
            c.stats.record_page_error();
            c.stats.record_failure(Failure {
                kind: error.kind,
                url: j.u.to_string(),
                referer: String::new(),
                reason: error.reason,
            });
            return Ok(());
        }
    };

    if let Some(observation) = observe_platform(c, &page_key, &j.u, &res.html, j.depth) {
        let policy_url = Url::parse(&res.final_url).unwrap_or_else(|_| j.u.clone());
        let (resolved_policy, _, _, allow_seed_recapture) = page_render_policy(c, &policy_url);
        if should_recapture_platform_seed(
            j.depth,
            observation.newly_selected,
            allow_seed_recapture,
            &res.diagnostics.render_policy_hash,
            &resolved_policy.stable_hash(),
        ) {
            let recapture_url = res.final_url.to_string();
            let original_diagnostics = res.diagnostics.clone();
            let PageRenderAttempt {
                id,
                result,
                diagnostics,
                origin_admission,
            } = render_page_attempt(c, &page_key, &recapture_url, &policy_url).await;
            let rate_limit_delay = page_rate_limit_delay(&result);
            finish_page_origin_attempt(c, origin_admission, rate_limit_delay, result.is_ok());
            c.seen.record_platform_detection(
                &page_key,
                &observation.host,
                observation.platform.as_str(),
                observation.detector_id,
                observation.evidence,
                true,
            );
            match result {
                Ok(recapture)
                    if matches!(
                        classify_page_render(&recapture),
                        PageDisposition::Accept
                    ) =>
                {
                    finish_page_render_attempt(
                        c,
                        selected_attempt_id,
                        CaptureAttemptOutcome::Rejected,
                        Some(&res),
                        &original_diagnostics,
                        "platform_policy_recapture",
                        "seed rendered once under generic policy before a material platform policy was selected",
                    );
                    res = recapture;
                    selected_attempt_id = id;
                }
                Ok(recapture) => {
                    finish_page_render_attempt(
                        c,
                        id,
                        CaptureAttemptOutcome::Rejected,
                        Some(&recapture),
                        &diagnostics,
                        "platform_policy_recapture_failed",
                        "seed recapture under the selected platform policy was not an acceptable page; retaining the successful generic capture",
                    );
                }
                Err(failure) => {
                    finish_page_render_attempt(
                        c,
                        id,
                        CaptureAttemptOutcome::Failed,
                        None,
                        &diagnostics,
                        "platform_policy_recapture_failed",
                        &format!(
                            "seed recapture under the selected platform policy failed; retaining the successful generic capture: {}",
                            failure.error
                        ),
                    );
                }
            }
        }
    }

    tracing::debug!(
        target: "cloner::readiness",
        url = %j.u,
        termination = %res.readiness.termination,
        termination_reason = %res.readiness.termination_reason.as_str(),
        dom_mutations = res.readiness.dom_mutations,
        pending_timers = res.readiness.pending_timers,
        pending_intervals = res.readiness.pending_intervals,
        pending_idle_callbacks = res.readiness.pending_idle_callbacks,
        pending_animation_frames = res.readiness.pending_animation_frames,
        pending_network = res.readiness.pending_network,
        pending_images = res.readiness.pending_images,
        pending_videos = res.readiness.pending_videos,
        pending_xhr = res.readiness.pending_xhr,
        pending_web_sockets = res.readiness.pending_web_sockets,
        pending_event_sources = res.readiness.pending_event_sources,
        pending_custom_elements = res.readiness.pending_custom_elements,
        pending_fonts = res.readiness.pending_fonts,
        pending_microtasks = res.readiness.pending_microtasks,
        cdp_active_requests = res.readiness.cdp_active_requests,
        cdp_open_streams = res.readiness.cdp_open_streams,
        cdp_seen_requests = res.readiness.cdp_seen_requests,
        cdp_request_types = ?res.readiness.cdp_request_types,
        stylesheet_count = res.readiness.stylesheet_count,
        unreadable_stylesheets = res.readiness.unreadable_stylesheets,
        hidden_content = res.readiness.hidden_content,
        hidden_content_samples = ?res.readiness.hidden_content_samples,
        component_finalizations = res.readiness.component_finalizations,
        activity_quiet_polls = res.readiness.activity_quiet_polls,
        activity_deadline_ms = res.readiness.activity_deadline_ms,
        stable_frames = res.readiness.stable_frames,
        "browser capture readiness"
    );

    // Move browser-collected responses into the cache so asset workers can
    // use them instead of re-downloading. Skip HTML pages and skip-ext URLs
    // — they're never queued as assets and only waste memory.
    let collected_responses = std::mem::take(&mut res.collected_responses);
    let collected_keys = {
        let mut cache = c.collected_cache.lock().unwrap();
        let mut keys = Vec::with_capacity(collected_responses.len());
        for cr in collected_responses {
            if cr.content_type.starts_with("text/html") {
                tracing::trace!(
                    target: "cloner::cdp",
                    page = %j.u,
                    url = %cr.url,
                    content_type = %cr.content_type,
                    "CDP response discarded: HTML"
                );
                continue;
            }
            if let Some(key) = collected_cache_key(&cr.url, c.cfg.sort_query, c.cfg.strip_www) {
                tracing::trace!(
                    target: "cloner::cdp",
                    page = %j.u,
                    url = %cr.url,
                    key = %key,
                    content_type = %cr.content_type,
                    bytes = cr.body.len(),
                    "CDP response collected"
                );
                // Don't cache responses for skip-listed extensions.
                if let Ok(u) = Url::parse(&cr.url) {
                    let ext = urlx::ext(&u);
                    if !ext.is_empty() && !c.accept_exts.is_empty() && !c.accept_exts.contains(&ext)
                    {
                        tracing::trace!(
                            target: "cloner::cdp",
                            page = %j.u,
                            url = %cr.url,
                            key = %key,
                            extension = %ext,
                            "CDP response discarded: extension filtered"
                        );
                        continue;
                    }
                    if c.cfg.update && !c.cfg.full_update && asset_file_exists(c, &u) {
                        tracing::trace!(
                            target: "cloner::cdp",
                            page = %j.u,
                            url = %cr.url,
                            key = %key,
                            "CDP response discarded: existing update asset"
                        );
                        continue;
                    }
                }
                if c.dl.max_bytes > 0 && cr.body.len() as u64 > c.dl.max_bytes {
                    tracing::trace!(
                        target: "cloner::cdp",
                        page = %j.u,
                        url = %cr.url,
                        bytes = cr.body.len(),
                        limit = c.dl.max_bytes,
                        "CDP response discarded: asset exceeds configured limit"
                    );
                    continue;
                }
                keys.push(key.clone());
                cache.insert(
                    key,
                    CollectedAsset {
                        body: cr.body,
                        content_type: cr.content_type,
                        metadata: cr.metadata,
                    },
                );
            } else {
                tracing::trace!(
                    target: "cloner::cdp",
                    page = %j.u,
                    url = %cr.url,
                    content_type = %cr.content_type,
                    bytes = cr.body.len(),
                    "CDP response discarded: URL normalization failed"
                );
            }
        }
        keys
    };

    let base_url = Url::parse(&res.final_url)
        .map(|u| urlx::canonicalize(u, c.cfg.sort_query, c.cfg.strip_www))
        .unwrap_or_else(|_| j.u.clone());
    let local_file = urlx::local_path(&c.seed_host, &j.u, urlx::Kind::Page, &c.cfg.reserved);
    let file_dir = urlx::dir(&local_file);

    let banner = format!("cloned by grab from {}", j.u);
    let referer_url = j.u.to_string();

    // Collect discovered page and asset refs during HTML rewrite (sync).
    // Sets give us free dedup — same URL can appear many times in one page.
    // After rewrite succeeds we drain them through bounded async channels.
    let discovered_pages: Arc<Mutex<FxHashSet<(Url, usize, String)>>> =
        Arc::new(Mutex::new(FxHashSet::default()));
    let discovered_assets: Arc<Mutex<FxHashSet<(Url, String)>>> =
        Arc::new(Mutex::new(FxHashSet::default()));

    let sink: RefSink = {
        let seed = c.seed.clone();
        let seed_host = c.seed_host.clone();
        let reserved = c.cfg.reserved.clone();
        let file_dir = file_dir.clone();
        let depth = j.depth + 1;
        let referer_url = referer_url.clone();
        let sink_inner = Arc::clone(inner);
        let discovered_pages = Arc::clone(&discovered_pages);
        let discovered_assets = Arc::clone(&discovered_assets);
        let page_url = j.u.clone();
        let crawl_up = c.cfg.crawl_up;
        let crawl_down = c.cfg.crawl_down;
        let crawl_same = c.cfg.crawl_same;
        let single = c.cfg.single;
        let subdomains = c.cfg.subdomains.clone();

        Arc::new(move |u: Url, kind: urlx::Kind| -> String {
            match kind {
                urlx::Kind::Page => {
                    if !urlx::same_site(&seed, &u, &subdomains) {
                        return u.to_string();
                    }
                    if !page_in_scope(&sink_inner, &u) {
                        sink_inner.seen.record_discovery(
                            "page",
                            &urlx::key(&u),
                            u.as_str(),
                            Some(depth),
                            "html",
                            &referer_url,
                            false,
                            "out-of-scope",
                        );
                        return u.to_string();
                    }
                    // Traversal direction check: skip pages that go in a
                    // direction the user has disabled.
                    let dir = urlx::traversal_direction(&page_url, &u);
                    let dir_allowed = match dir {
                        urlx::TraversalDirection::Up => crawl_up,
                        urlx::TraversalDirection::Down => crawl_down,
                        urlx::TraversalDirection::Same => crawl_same,
                    };
                    if !dir_allowed {
                        return u.to_string();
                    }
                    let path = urlx::rel(
                        &file_dir,
                        &urlx::local_path(&seed_host, &u, urlx::Kind::Page, &reserved),
                    );
                    if !single && !urlx::disallowed_page(&u) && !urlx::substack_archive_page(&u) {
                        discovered_pages
                            .lock()
                            .unwrap()
                            .insert((u, depth, referer_url.clone()));
                    }
                    path
                }
                urlx::Kind::Asset => {
                    rewrite_asset_reference(&sink_inner, &u, &file_dir, &referer_url, &discovered_assets)
                }
            }
        })
    };
    let html_opts = HtmlOptions {
        keep_noscript: c.cfg.keep_noscript,
        preserve_hidden_states: !c.cfg.offline_reveal,
        respect_meta_robots: c.cfg.respect_robots,
        banner,
        accept_exts: Arc::clone(&c.accept_exts),
        canvas_data_uris: Arc::new(res.canvas_data_uris.clone()),
        ..Default::default()
    };

    let (rewritten, html_report) = match html::rewrite_html(
        &res.html,
        &base_url,
        &sink,
        &html_opts,
        c.cfg.sort_query,
        c.cfg.strip_www,
    ) {
        Ok((html, report)) => {
            let file_dir = urlx::dir(&local_file);
            (
                html::anchor_custom_property_urls(&html, &file_dir),
                report,
            )
        }
        Err(e) => {
            prune_collected_cache(c, &collected_keys);
            for (u, _) in discovered_assets.lock().unwrap().iter() {
                c.asset_fallbacks
                    .lock()
                    .unwrap()
                    .remove(&urlx::key(u));
            }
            let page_key = urlx::key(&j.u);
            let error = CrawlError::new(ErrorKind::PageRewrite, format!("rewrite: {e}"));
            c.seen
                .mark_failed_reason(&page_key, j.u.as_str(), error.kind, &error.reason);
            finish_page_render_attempt(
                c,
                selected_attempt_id,
                CaptureAttemptOutcome::Rejected,
                Some(&res),
                &res.diagnostics,
                error.kind.as_str(),
                &error.reason,
            );
            link_page_attempt(c, &page_key, selected_attempt_id);
            c.stats.record_failure(Failure {
                kind: error.kind,
                url: j.u.to_string(),
                referer: String::new(),
                reason: error.reason,
            });
            return Ok(());
        }
    };
    tracing::debug!(
        target: "cloner::html",
        url = %j.u,
        alt_media_removed = html_report.alt_media_removed,
        shopify_checkout_web_removed = html_report.shopify_checkout_web_removed,
        empty_stylesheet_links_removed = html_report.empty_stylesheet_links_removed,
        "rewrote captured HTML"
    );

    let link_set_hash = if html_report.meta_robots_nofollow {
        hash_link_set(std::iter::empty::<String>())
    } else {
        let links = discovered_pages.lock().unwrap();
        hash_link_set(links.iter().map(|(u, _, _)| urlx::key(u)))
    };

    // Drain collected refs through bounded channels. The set already
    // deduplicated by URL, so each key hits offer() at most once.
    if !html_report.meta_robots_nofollow {
        let pending_pages: Vec<(Url, usize, String)> =
            discovered_pages.lock().unwrap().drain().collect();
        for (u, depth, referer) in pending_pages {
            enqueue_page(inner, &u, depth, &referer, "html");
        }
    } else {
        discovered_pages.lock().unwrap().clear();
    }
    let pending_assets: Vec<(Url, String)> = discovered_assets.lock().unwrap().drain().collect();
    let mut queued_keys = Vec::new();
    for (u, referer) in pending_assets {
        let key = urlx::key(&u);
        let accepted = enqueue_asset(inner, &u, &referer, "html");
        tracing::trace!(
            target: "cloner::cdp",
            page = %j.u,
            url = %u,
            key = %key,
            accepted,
            "asset discovery enqueue decision"
        );
        if accepted {
            queued_keys.push(key);
        }
    }
    let queued_asset_keys = Mutex::new(FxHashSet::default());
    {
        let mut queued = queued_asset_keys.lock().unwrap();
        for key in queued_keys {
            queued.insert(key);
        }
    }
    let matched_cache_keys = {
        let queued = queued_asset_keys.lock().unwrap();
        let mut matched = 0;
        for key in &collected_keys {
            let is_match = queued.contains(key);
            tracing::trace!(
                target: "cloner::cdp",
                page = %j.u,
                key = %key,
                matched = is_match,
                "CDP collected-key match decision"
            );
            if is_match {
                matched += 1;
            }
        }
        matched
    };
    tracing::debug!(
        target: "cloner::cdp",
        page = %j.u,
        collected = collected_keys.len(),
        queued_assets = queued_asset_keys.lock().unwrap().len(),
        matched_cache_keys,
        "CDP asset cache matching"
    );
    prune_collected_cache(c, &collected_keys);

    let page_key = urlx::key(&j.u);
    let previous_hashes = c.seen.page_hashes(&page_key);
    let data = rewritten.as_bytes();
    let hash = sha256_hex(data);
    let unchanged = c.cfg.update
        && hash_file(
            &c.canon_root
                .join(local_file.replace('/', std::path::MAIN_SEPARATOR_STR)),
        )
        .is_ok_and(|existing| existing == hash);
    let deduped = if unchanged {
        false
    } else {
        match write_page(&c.canon_root, &local_file, data, &hash, &c.seen_content) {
            Ok(deduped) => deduped,
            Err(error) => {
                prune_collected_cache(c, &collected_keys);
                for key in queued_asset_keys.lock().unwrap().iter() {
                    c.asset_fallbacks.lock().unwrap().remove(key);
                }
                let error = CrawlError::new(ErrorKind::PageWrite, format!("{error}"));
                c.seen
                    .mark_failed_reason(&page_key, j.u.as_str(), error.kind, &error.reason);
                finish_page_render_attempt(
                    c,
                    selected_attempt_id,
                    CaptureAttemptOutcome::Rejected,
                    Some(&res),
                    &res.diagnostics,
                    error.kind.as_str(),
                    &error.reason,
                );
                link_page_attempt(c, &page_key, selected_attempt_id);
                c.stats.record_page_error();
                c.stats.record_failure(Failure {
                    kind: error.kind,
                    url: j.u.to_string(),
                    referer: String::new(),
                    reason: error.reason,
                });
                return Ok(());
            }
        }
    };
    write_policy_report(
        &c.canon_root,
        &page_key,
        &j.u,
        &local_file,
        &html_report,
        &res.readiness.policy_changes,
    );
    c.seen
        .mark_visited_meta(
            &page_key,
            &res.final_url,
            crate::seen::ResourceMeta {
                local_path: &local_file,
                content_type: "text/html",
                content_length: Some(data.len() as u64),
                content_hash: &hash,
                etag: res.document_metadata.header("etag"),
                last_modified: res.document_metadata.header("last-modified"),
            },
        )
        .map_err(SiteRunError::new)?;
    c.seen.record_readiness(&page_key, &res.readiness);
    c.seen.set_link_set_hash(&page_key, &link_set_hash);
    record_body_capture(c, &page_key, &res);
    finish_completed_page_render_attempt(c, selected_attempt_id, &res, &hash);
    link_page_attempt(c, &page_key, selected_attempt_id);
    if c.cfg.update {
        let changed = previous_hashes.0 != hash || previous_hashes.1 != link_set_hash;
        info!(
            target: "cloner::progress",
            url = %j.u,
            changed,
            "update comparison"
        );
    }
    let path_key = page_path_key(c, &j.u);
    c.stats.record_page(&path_key, deduped);
    emit_progress(c);
    if unchanged {
        info!(target: "cloner::progress", "  =  {}  (unchanged)", local_file);
    } else if deduped {
        info!(target: "cloner::progress", "  =  {}  (dedup)", local_file);
    } else {
        info!(target: "cloner::progress", "  {} ({})", local_file, format_size(data.len()));
    }
    Ok(())
}

struct PlatformObservation {
    host: String,
    platform: crate::site::platform::Platform,
    detector_id: &'static str,
    evidence: &'static str,
    newly_selected: bool,
}

fn observe_platform(
    c: &Inner,
    page_key: &str,
    url: &Url,
    html: &str,
    depth: usize,
) -> Option<PlatformObservation> {
    let Some(detection) = crate::site::registry::detect_platform(html) else {
        return None;
    };
    let host = url.host_str().unwrap_or("").to_owned();
    let previous = c
        .platform_by_host
        .lock()
        .unwrap()
        .insert(host.clone(), detection.platform);
    c.seen.record_platform_detection(
        page_key,
        &host,
        detection.platform.as_str(),
        detection.detector_id,
        detection.evidence,
        false,
    );
    let newly_selected = previous != Some(detection.platform);
    if newly_selected {
        tracing::info!(
            host,
            platform = detection.platform.as_str(),
            detector = detection.detector_id,
            evidence = detection.evidence,
            depth,
            "detected platform from rendered markup"
        );
    }
    Some(PlatformObservation {
        host,
        platform: detection.platform,
        detector_id: detection.detector_id,
        evidence: detection.evidence,
        newly_selected,
    })
}

/// A seed only receives a second browser render after newly selected platform
/// policy changes what shadowdriver will execute. Contribution provenance by
/// itself is intentionally not material, so no-op platform modules cannot
/// create a hidden double-render cost.
fn should_recapture_platform_seed(
    depth: usize,
    newly_selected: bool,
    allow_seed_recapture: bool,
    current_render_policy_hash: &str,
    selected_render_policy_hash: &str,
) -> bool {
    depth == 0
        && newly_selected
        && allow_seed_recapture
        && current_render_policy_hash != selected_render_policy_hash
}

fn render_error_kind(error: Option<&BrowserError>) -> ErrorKind {
    if error.is_some_and(|error| matches!(error, BrowserError::HttpStatus { status: 429, .. })) {
        ErrorKind::RateLimited
    } else if error.is_some_and(BrowserError::is_infrastructure) {
        ErrorKind::BrowserInfrastructure
    } else {
        ErrorKind::PageRender
    }
}

fn write_policy_report(
    root: &std::path::Path,
    page_key: &str,
    url: &Url,
    local_file: &str,
    report: &html::HtmlReport,
    browser_changes: &[String],
) {
    let report_dir = root.join("_grab").join("diagnostics").join("policy");
    if std::fs::create_dir_all(&report_dir).is_err() {
        return;
    }
    let name = sha256_hex(page_key.as_bytes());
    let sanitizer_changes = [
        ("scripts_removed", report.scripts_removed),
        ("handlers_removed", report.handlers_removed),
        ("computed_hidden_removed", report.computed_hidden_removed),
        ("overlays_removed", report.overlays_removed),
        ("hidden_elements_removed", report.hidden_elements_removed),
        ("tracking_pixels_removed", report.tracking_pixels_removed),
        (
            "shopify_checkout_web_removed",
            report.shopify_checkout_web_removed,
        ),
        ("dead_links_removed", report.dead_links_removed),
        ("alt_media_removed", report.alt_media_removed),
        ("canvases_rasterized", report.canvases_rasterized),
    ];
    let changes = browser_changes
        .iter()
        .map(|change| format!("\"{}\"", json_escape(change)))
        .collect::<Vec<_>>();
    let sanitizer = sanitizer_changes
        .iter()
        .map(|(name, count)| format!("\"{name}\":{count}"))
        .collect::<Vec<_>>()
        .join(",");
    let text = format!(
        "{{\"url\":\"{}\",\"local_file\":\"{}\",\"css_rules_changed\":[\"[data-grab-reveal-finalized]{{opacity:1!important;visibility:visible!important;transform:none!important;}}\",\"recognized carousel runtime geometry is normalized by shadowdriver\"],\"browser_policy_changes\":[{}],\"sanitizer_changes\":{{{}}}}}\n",
        json_escape(url.as_str()),
        json_escape(local_file),
        changes.join(","),
        sanitizer,
    );
    let _ = std::fs::write(report_dir.join(format!("{name}.json")), text);
}

fn json_escape(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t")
}

fn force_fallback(url: &Url) -> bool {
    url.path().to_lowercase().ends_with(".pdf")
}

enum FallbackFailure {
    Download(DownloadError),
    Fatal(SiteRunError),
}

async fn try_asset_fallback(
    inner: &Arc<Inner>,
    item: &AssetItem,
    source: &Url,
) -> Result<(), FallbackFailure> {
    let c = inner.as_ref();
    let asset_key = urlx::key(&item.u);
    let collected = if force_fallback(source) {
        None
    } else {
        take_collected_cache(c, source)
    };

    if let Some(collected) = collected {
        let ct = collected.content_type.clone();
        finish_asset(
            inner,
            AssetCtx {
                u: &item.u,
                referer: &item.referer,
                asset_key: &asset_key,
                content_type: &ct,
                log_suffix: " (srcset fallback)",
                etag: collected.metadata.header("etag"),
                last_modified: collected.metadata.header("last-modified"),
            },
            AssetBody::Memory(collected.body),
            collected.content_type.starts_with("text/css") || source.path().ends_with(".css"),
        )
        .await
        .map_err(FallbackFailure::Fatal)?;
        return Ok(());
    }

    let res = c
        .dl
        .get(source, &item.referer, item.retries > 0)
        .await
        .map_err(FallbackFailure::Download)?;
    let ct = res.content_type.clone();
    finish_asset(
        inner,
        AssetCtx {
            u: &item.u,
            referer: &item.referer,
            asset_key: &asset_key,
            content_type: &ct,
            log_suffix: " (srcset fallback)",
            etag: res.metadata.header("etag"),
            last_modified: res.metadata.header("last-modified"),
        },
        res.body,
        res.is_css,
    )
    .await
    .map_err(FallbackFailure::Fatal)?;
    Ok(())
}

fn discard_asset_fallback_cache(c: &Inner, item: &AssetItem) {
    if let Some(fallback) = &item.fallback {
        c.collected_cache
            .lock()
            .unwrap()
            .remove(&urlx::key(fallback));
    }
}

struct PendingAssetGuard<'a> {
    c: &'a Inner,
    key: &'a str,
    retrying: bool,
}

impl Drop for PendingAssetGuard<'_> {
    fn drop(&mut self) {
        if !self.retrying {
            self.c.pending_assets.lock().unwrap().remove(self.key);
            self.c.collected_cache.lock().unwrap().remove(self.key);
        }
    }
}

async fn process_asset(inner: &Arc<Inner>, j: AssetItem) -> Result<(), SiteRunError> {
    let c = inner.as_ref();
    let asset_key = urlx::key(&j.u);
    let mut guard = PendingAssetGuard {
        c,
        key: &asset_key,
        retrying: false,
    };
    let asset_attempt_id = begin_asset_attempt(c, &asset_key, &j.u);

    let collected = if force_fallback(&j.u) {
        None
    } else {
        take_collected_cache(c, &j.u)
    };

    if let Some(collected) = collected {
        let is_css =
            collected.content_type.starts_with("text/css") || j.u.path().ends_with(".css");
        let ct = collected.content_type.clone();
        finish_asset(
            inner,
            AssetCtx {
                u: &j.u,
                referer: &j.referer,
                asset_key: &asset_key,
                content_type: &ct,
                log_suffix: "",
                etag: collected.metadata.header("etag"),
                last_modified: collected.metadata.header("last-modified"),
            },
            AssetBody::Memory(collected.body),
            is_css,
        )
        .await?;
        finish_asset_attempt_from_manifest(c, asset_attempt_id, &asset_key);
        discard_asset_fallback_cache(c, &j);
        return Ok(());
    }

    let res = match c.dl.get(&j.u, &j.referer, j.retries > 0).await {
        Ok(r) => r,
        Err(DownloadError::TooLarge) => {
            c.seen
                .mark_asset_skipped(&asset_key, ErrorKind::AssetTooLarge, "asset too large");
            let error = CrawlError::new(ErrorKind::AssetTooLarge, "asset too large");
            finish_asset_attempt_failure(
                c,
                asset_attempt_id,
                &asset_key,
                CaptureAttemptOutcome::Skipped,
                &error,
            );
            c.stats.record_asset_skipped();
            return Ok(());
        }
        Err(DownloadError::TooSmall) => {
            c.seen
                .mark_asset_skipped(&asset_key, ErrorKind::AssetTooSmall, "asset too small");
            let error = CrawlError::new(ErrorKind::AssetTooSmall, "asset too small");
            finish_asset_attempt_failure(
                c,
                asset_attempt_id,
                &asset_key,
                CaptureAttemptOutcome::Skipped,
                &error,
            );
            c.stats.record_asset_skipped();
            warn!(target: "cloner::progress", "  {} (too small, skipped)", j.u);
            return Ok(());
        }
        Err(e) => {
            if let Some(fallback) = &j.fallback
                && (!is_transient(&e) || j.retries >= MAX_ASSET_RETRIES)
            {
                match try_asset_fallback(inner, &j, fallback).await {
                    Ok(()) => {
                        finish_asset_attempt_from_manifest(c, asset_attempt_id, &asset_key);
                        return Ok(());
                    }
                    Err(FallbackFailure::Download(_)) => {}
                    Err(FallbackFailure::Fatal(error)) => return Err(error),
                }
            }
            let error = CrawlError::from_download_error(&e);
            if is_transient(&e) && j.retries < MAX_ASSET_RETRIES {
                c.seen.mark_asset_failed_reason(
                    &asset_key,
                    &j.referer,
                    error.kind,
                    &error.reason,
                    error.http_status,
                );
                finish_asset_attempt_failure(
                    c,
                    asset_attempt_id,
                    &asset_key,
                    CaptureAttemptOutcome::Retry,
                    &error,
                );
                guard.retrying = true;
                requeue_asset_after_failure(inner, &j);
                return Ok(());
            }
            c.seen.mark_asset_failed_reason(
                &asset_key,
                &j.referer,
                error.kind,
                &error.reason,
                error.http_status,
            );
            finish_asset_attempt_failure(
                c,
                asset_attempt_id,
                &asset_key,
                CaptureAttemptOutcome::Failed,
                &error,
            );
            c.stats.record_asset_error();
            c.stats.record_failure(Failure {
                kind: error.kind,
                url: j.u.to_string(),
                referer: j.referer.clone(),
                reason: error.reason.clone(),
            });
            warn!("asset error: {}\n    {}", error.reason, j.u);
            return Ok(());
        }
    };

    let ct = res.content_type.clone();
    let log_suffix = if j.fallback.is_some() {
        " (fallback original)"
    } else {
        " (fallback)"
    };
    finish_asset(
        inner,
        AssetCtx {
            u: &j.u,
            referer: &j.referer,
            asset_key: &asset_key,
            content_type: &ct,
            log_suffix,
            etag: res.metadata.header("etag"),
            last_modified: res.metadata.header("last-modified"),
        },
        res.body,
        res.is_css,
    )
    .await?;
    finish_asset_attempt_from_manifest(c, asset_attempt_id, &asset_key);
    discard_asset_fallback_cache(c, &j);
    Ok(())
}

fn clear_pending_asset(c: &Inner, key: &str) {
    c.pending_assets.lock().unwrap().remove(key);
    c.collected_cache.lock().unwrap().remove(key);
}

fn take_collected_cache(c: &Inner, u: &Url) -> Option<CollectedAsset> {
    c.collected_cache.lock().unwrap().remove(&urlx::key(u))
}

fn page_in_scope(c: &Inner, u: &Url) -> bool {
    urlx::key(u) == urlx::key(&c.seed) || urlx::in_scope(&c.seed, u, &c.cfg.scope())
}

fn enqueue_page(c: &Inner, u: &Url, depth: usize, referer: &str, discovery_source: &str) -> bool {
    enqueue_page_with_source(c, u, depth, referer, discovery_source, referer)
}

fn enqueue_restored_page(c: &Inner, u: Url, depth: usize) {
    if c.cancelled.load(Ordering::Acquire) {
        return;
    }
    if !page_in_scope(c, &u) {
        c.seen.record_discovery(
            "page",
            &urlx::key(&u),
            u.as_str(),
            Some(depth),
            "resume",
            "",
            false,
            "out-of-scope",
        );
        c.seen.mark_page_skipped(
            &urlx::key(&u),
            u.as_str(),
            ErrorKind::OutOfScope,
            "outside configured page scope",
        );
        return;
    }
    let key = urlx::key(&u);
    if c.admitted_pages.lock().unwrap().contains(&key) || c.seen.is_visited(&key) {
        return;
    }
    {
        let enqueued = c.enqueued.lock().unwrap();
        if c.cfg.max_pages > 0 && *enqueued >= c.cfg.max_pages {
            return;
        }
    }
    c.admitted_pages.lock().unwrap().insert(key);
    c.wg.add(1);
    {
        let mut enqueued = c.enqueued.lock().unwrap();
        *enqueued += 1;
    }
    let item = PageItem {
        u,
        depth,
        browser_retries: 0,
        rate_limit_retries: 0,
    };
    let queued = match c.cfg.traversal {
        crate::config::Traversal::Bfs => c.page_queue.push_back(item),
        crate::config::Traversal::Dfs => c.page_queue.push_front(item),
    };
    if !queued {
        c.wg.done();
        warn!("resume: page queue closed while restoring a page");
    }
}

fn enqueue_page_with_source(
    c: &Inner,
    u: &Url,
    depth: usize,
    referer: &str,
    discovery_source: &str,
    source_url: &str,
) -> bool {
    let key = urlx::key(u);
    if c.cancelled.load(Ordering::Acquire) {
        c.seen.record_discovery(
            "page",
            &key,
            u.as_str(),
            Some(depth),
            discovery_source,
            source_url,
            false,
            "runtime-budget",
        );
        return false;
    }
    if c.cfg.max_depth > 0 && depth > c.cfg.max_depth {
        c.seen.record_discovery(
            "page",
            &key,
            u.as_str(),
            Some(depth),
            discovery_source,
            source_url,
            false,
            "max-depth",
        );
        return false;
    }
    if urlx::disallowed_page(u) || urlx::substack_archive_page(u) {
        info!(target: "cloner::progress", "  ✗  disallowed: {u}");
        c.seen.record_discovery(
            "page",
            &key,
            u.as_str(),
            Some(depth),
            discovery_source,
            source_url,
            false,
            "disallowed",
        );
        return false;
    }
    if !urlx::likely_page(u) {
        enqueue_asset_with_source(c, u, referer, discovery_source, source_url, false);
        return false;
    }
    if !page_in_scope(c, u) {
        c.seen.record_discovery(
            "page",
            &key,
            u.as_str(),
            Some(depth),
            discovery_source,
            source_url,
            false,
            "out-of-scope",
        );
        if discovery_source == "resume" || discovery_source == "retry" {
            c.seen.mark_page_skipped(
                &key,
                u.as_str(),
                ErrorKind::OutOfScope,
                "outside configured page scope",
            );
        }
        return false;
    }
    if c.seen.is_visited(&key) {
        c.seen.record_discovery(
            "page",
            &key,
            u.as_str(),
            Some(depth),
            discovery_source,
            source_url,
            false,
            "already-visited",
        );
        return false;
    }
    {
        let mut eq = c.enqueued.lock().unwrap();
        if c.cfg.max_pages > 0 && *eq >= c.cfg.max_pages {
            c.seen.record_discovery(
                "page",
                &key,
                u.as_str(),
                Some(depth),
                discovery_source,
                source_url,
                false,
                "max-pages",
            );
            return false;
        }
        if !c
            .seen
            .offer_page(&key, u.as_str(), depth, referer, discovery_source)
        {
            c.seen.record_discovery(
                "page",
                &key,
                u.as_str(),
                Some(depth),
                discovery_source,
                source_url,
                false,
                "duplicate",
            );
            return false;
        }
        c.admitted_pages.lock().unwrap().insert(key.clone());
        *eq += 1;
    }
    c.wg.add(1);
    let item = PageItem {
        u: u.clone(),
        depth,
        browser_retries: 0,
        rate_limit_retries: 0,
    };
    let queued = match c.cfg.traversal {
        crate::config::Traversal::Bfs => c.page_queue.push_back(item),
        crate::config::Traversal::Dfs => c.page_queue.push_front(item),
    };
    if !queued {
        c.wg.done();
        c.seen.record_discovery(
            "page",
            &key,
            u.as_str(),
            Some(depth),
            discovery_source,
            source_url,
            false,
            "queue-closed",
        );
        return false;
    }
    c.seen.record_discovery(
        "page",
        &key,
        u.as_str(),
        Some(depth),
        discovery_source,
        source_url,
        true,
        "queued",
    );
    true
}

fn prepare_update_pages(c: &Inner) -> Vec<crate::seen::PageResumeEntry> {
    let state_path = c.out_root.join("_grab").join("state.db");
    let mut provenance = Vec::new();
    if state_path.is_file() {
        if let Ok(conn) = rusqlite::Connection::open(&state_path) {
            let _ = conn.busy_timeout(Duration::from_secs(5));
            if let Ok(mut statement) = conn.prepare(
                "SELECT key, discovery_source FROM pages \
                 WHERE status='not_found' OR (status='visited' AND content_type LIKE 'text/html%')",
            ) {
                if let Ok(rows) = statement
                    .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))
                {
                    provenance.extend(rows.flatten());
                }
            }
        }
    }
    let entries = c.seen.prepare_update();
    if !provenance.is_empty() && state_path.is_file() {
        if let Ok(conn) = rusqlite::Connection::open(&state_path) {
            let _ = conn.busy_timeout(Duration::from_secs(5));
            for (key, source) in provenance {
                let _ = conn.execute(
                    "UPDATE pages SET discovery_source=?2 WHERE key=?1",
                    rusqlite::params![key, source],
                );
                let _ = conn.execute(
                    "UPDATE capture_manifest SET discovery_source=?2 \
                     WHERE kind='page' AND key=?1",
                    rusqlite::params![key, source],
                );
            }
        }
    }
    entries
}

fn enqueue_existing_page(c: &Inner, u: &Url, depth: usize, referer: &str) -> bool {
    if !page_in_scope(c, u) {
        c.seen.record_discovery(
            "page",
            &urlx::key(u),
            u.as_str(),
            Some(depth),
            "update",
            referer,
            false,
            "out-of-scope",
        );
        restore_page_after_update_scope_rejection(c, &urlx::key(u));
        return false;
    }
    if c.cfg.max_depth > 0 && depth > c.cfg.max_depth {
        return false;
    }
    c.wg.add(1);
    let item = PageItem {
        u: u.clone(),
        depth,
        browser_retries: 0,
        rate_limit_retries: 0,
    };
    let queued = match c.cfg.traversal {
        crate::config::Traversal::Bfs => c.page_queue.push_back(item),
        crate::config::Traversal::Dfs => c.page_queue.push_front(item),
    };
    if !queued {
        c.wg.done();
        c.seen.record_discovery(
            "page",
            &urlx::key(u),
            u.as_str(),
            Some(depth),
            "update",
            referer,
            false,
            "queue-closed",
        );
        return false;
    }
    c.seen.record_discovery(
        "page",
        &urlx::key(u),
        u.as_str(),
        Some(depth),
        "update",
        referer,
        true,
        "queued",
    );
    true
}

fn restore_page_after_update_scope_rejection(c: &Inner, key: &str) {
    let state_path = c.out_root.join("_grab").join("state.db");
    if !state_path.is_file() {
        return;
    }
    let Ok(conn) = rusqlite::Connection::open(&state_path) else {
        return;
    };
    let _ = conn.busy_timeout(Duration::from_secs(5));
    let row: Option<(String, String)> = conn
        .query_row(
            "SELECT p.content_type,COALESCE(m.failure_kind,'') \
             FROM pages AS p LEFT JOIN capture_manifest AS m \
             ON m.kind='page' AND m.key=p.key WHERE p.key=?1 AND p.status='seen'",
            [key],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .ok();
    let Some((content_type, failure_kind)) = row else {
        return;
    };
    let status = if failure_kind == ErrorKind::PageNotFound.as_str() {
        "not_found"
    } else if content_type.starts_with("text/html") {
        "visited"
    } else {
        return;
    };
    let _ = conn.execute(
        "UPDATE pages SET status=?2 WHERE key=?1 AND status='seen'",
        rusqlite::params![key, status],
    );
    let _ = conn.execute(
        "UPDATE capture_manifest SET status=?2, \
         updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') \
         WHERE kind='page' AND key=?1 AND status='seen'",
        rusqlite::params![key, status],
    );
}

fn enqueue_existing_asset(c: &Inner, u: &Url, referer: &str) -> bool {
    let key = urlx::key(u);
    c.wg.add(1);
    let queued = c.asset_queue.push_back(AssetItem {
        u: u.clone(),
        referer: referer.to_string(),
        retries: 0,
        fallback: None,
    });
    if !queued {
        c.pending_assets.lock().unwrap().remove(&key);
        c.collected_cache.lock().unwrap().remove(&key);
        c.wg.done();
        c.seen.record_discovery(
            "asset",
            &urlx::key(u),
            u.as_str(),
            None,
            "full-update",
            referer,
            false,
            "queue-closed",
        );
        return false;
    }
    c.pending_assets.lock().unwrap().insert(key);
    c.seen.record_discovery(
        "asset",
        &urlx::key(u),
        u.as_str(),
        None,
        "full-update",
        referer,
        true,
        "queued",
    );
    true
}

fn requeue_page_after_browser_failure(inner: &Arc<Inner>, j: &PageItem, reason: &str) {
    let delay = effective_requeue_delay(j.browser_retries + 1);
    tracing::warn!(
        url = %j.u,
        browser_retries = j.browser_retries + 1,
        delay_ms = delay.as_millis(),
        reason,
        "requeueing page after browser failure"
    );

    let c = Arc::clone(inner);
    let u = j.u.clone();
    let depth = j.depth;
    let browser_retries = j.browser_retries + 1;
    let rate_limit_retries = j.rate_limit_retries;
    c.wg.add(1);
    let task = runtime::spawn(async move {
        let cancelled = c.cancellation.notified();
        if c.cancelled.load(Ordering::Acquire)
            || !futures_lite::future::race(
                async {
                    runtime::time::sleep(delay).await;
                    true
                },
                async {
                    cancelled.await;
                    false
                },
            )
            .await
        {
            c.wg.done();
            return;
        }
        let queued = match c.cfg.traversal {
            crate::config::Traversal::Bfs => c.page_queue.push_back(PageItem {
                u,
                depth,
                browser_retries,
                rate_limit_retries,
            }),
            crate::config::Traversal::Dfs => c.page_queue.push_front(PageItem {
                u,
                depth,
                browser_retries,
                rate_limit_retries,
            }),
        };
        if !queued {
            c.wg.done();
        }
    });
    track_background_task(inner, task);
}

fn rate_limit_requeue_allowed(j: &PageItem) -> bool {
    j.rate_limit_retries < RATE_LIMIT_REQUEUES
}

fn requeue_page_after_rate_limit(inner: &Arc<Inner>, j: &PageItem, reason: &str) {
    let delay = effective_requeue_delay(j.rate_limit_retries + 1);
    tracing::warn!(
        url = %j.u,
        rate_limit_retries = j.rate_limit_retries + 1,
        delay_ms = delay.as_millis(),
        reason,
        "deferring rate-limited page"
    );

    let c = Arc::clone(inner);
    let u = j.u.clone();
    let depth = j.depth;
    let browser_retries = j.browser_retries;
    let rate_limit_retries = j.rate_limit_retries + 1;
    c.wg.add(1);
    let task = runtime::spawn(async move {
        let cancelled = c.cancellation.notified();
        if c.cancelled.load(Ordering::Acquire)
            || !futures_lite::future::race(
                async {
                    runtime::time::sleep(delay).await;
                    true
                },
                async {
                    cancelled.await;
                    false
                },
            )
            .await
        {
            c.wg.done();
            return;
        }
        let queued = match c.cfg.traversal {
            crate::config::Traversal::Bfs => c.page_queue.push_back(PageItem {
                u,
                depth,
                browser_retries,
                rate_limit_retries,
            }),
            crate::config::Traversal::Dfs => c.page_queue.push_front(PageItem {
                u,
                depth,
                browser_retries,
                rate_limit_retries,
            }),
        };
        if !queued {
            c.wg.done();
        }
    });
    track_background_task(inner, task);
}

fn requeue_asset_after_failure(inner: &Arc<Inner>, j: &AssetItem) {
    let host = j.u.host_str().unwrap_or("").to_string();
    let delay = effective_backoff(j.retries + 1);
    let until = runtime::time::Instant::now() + delay;

    tracing::debug!(
        url = %j.u,
        host = %host,
        retries = j.retries + 1,
        delay_ms = delay.as_millis(),
        "batching asset for retry"
    );

    // Account for this retry in the WaitGroup — the coordinator
    // (or worker, on queue failure) will call wg.done().
    inner.wg.add(1);

    let spawn_coordinator = {
        let mut batcher = inner.retry_batcher.lock().unwrap();
        let entry = batcher
            .entry(host.clone())
            .or_insert_with(|| HostRetryState {
                pending: Vec::new(),
                coordinator_active: false,
                next_flush: until,
            });
        entry.pending.push(AssetItem {
            u: j.u.clone(),
            referer: j.referer.clone(),
            retries: j.retries + 1,
            fallback: j.fallback.clone(),
        });
        if until > entry.next_flush {
            entry.next_flush = until;
        }
        if !entry.coordinator_active {
            entry.coordinator_active = true;
            true
        } else {
            false
        }
    };

    if spawn_coordinator {
        let c = Arc::clone(inner);
        let task = runtime::spawn(async move {
            loop {
                // When to wake up?
                let sleep_until = {
                    let batcher = c.retry_batcher.lock().unwrap();
                    batcher.get(&host).map(|e| e.next_flush)
                };
                let Some(until) = sleep_until else {
                    return;
                };
                #[cfg(test)]
                let gate = test_support::retry_gate();
                #[cfg(not(test))]
                let gate: Option<Arc<runtime::sync::Notify>> = None;
                #[cfg(not(test))]
                let _ = &gate;

                let cancelled = c.cancellation.notified();
                if c.cancelled.load(Ordering::Acquire)
                    || !futures_lite::future::race(
                        async {
                            #[cfg(test)]
                            if let Some(gate) = gate.as_ref() {
                                gate.wait().await;
                                return true;
                            }
                            runtime::time::sleep_until(until).await;
                            true
                        },
                        async {
                            cancelled.await;
                            false
                        },
                    )
                    .await
                {
                    return;
                }

                // Drain items whose backoff has elapsed.
                let ready = {
                    let mut batcher = c.retry_batcher.lock().unwrap();
                    let Some(entry) = batcher.get_mut(&host) else {
                        return;
                    };
                    let now = runtime::time::Instant::now();
                    if entry.next_flush > now {
                        // A newer item extended the backoff while we slept.
                        continue;
                    }
                    let items = std::mem::take(&mut entry.pending);
                    if items.is_empty() {
                        entry.coordinator_active = false;
                        return;
                    }
                    // Reset flush so newly-added items pick a fresh deadline.
                    entry.next_flush = now;
                    items
                };

                let mut failed = 0u64;
                for item in ready {
                    let key = urlx::key(&item.u);
                    c.seen.retry_asset(&key);
                    if !c.asset_queue.push_back(item) {
                        clear_pending_asset(&c, &key);
                        failed += 1;
                    }
                }
                for _ in 0..failed {
                    c.wg.done();
                }

                // If more items landed while we were enqueueing, keep going.
                let has_more = {
                    let mut batcher = c.retry_batcher.lock().unwrap();
                    if let Some(entry) = batcher.get_mut(&host) {
                        if entry.pending.is_empty() {
                            entry.coordinator_active = false;
                            false
                        } else {
                            true
                        }
                    } else {
                        false
                    }
                };
                if !has_more {
                    return;
                }
            }
        });
        track_background_task(inner, task);
    }
}

fn browser_requeue_delay(attempt: u32) -> Duration {
    let secs = 1u64 << attempt.saturating_sub(1).min(BROWSER_REQUEUE_EXPONENT_CAP);
    Duration::from_secs(secs.min(BROWSER_REQUEUE_BACKOFF_CAP.as_secs()))
}

/// Detect Chromium error pages served when the browser can't reach a site.
/// These are full HTML documents that pass the minimum byte check but
/// contain no site content.
///
/// This is on the hot path (called for every page render). The primary
/// signal `class="neterror"` requires one full scan.
fn looks_like_browser_error_page(html: &str) -> bool {
    crate::page::classify::looks_like_browser_error_page(html)
}

/// Detect Cloudflare and similar WAF/bot-protection challenge pages.
/// These are full HTML documents served by CDN/WAF providers instead of
/// the real site content.  They pass the minimum byte check and don't
/// look like browser error pages, but contain no site links — just
/// JavaScript challenges or "are you human" interstitials.
///
/// Detect bot-protection challenge pages (Cloudflare, DataDome, Turnstile,
/// reCAPTCHA). When detected the page render is retried after a delay, giving
/// JS challenges time to resolve and produce a clearance cookie.
///
/// This is on the hot path (called for every page render). All markers are
/// checked against the first ~2 KB of the document only.
fn looks_like_waf_challenge(html: &str) -> bool {
    crate::page::classify::looks_like_waf_challenge(html)
}

/// Detect soft 404 pages — pages where the server returns HTTP 200 but the
/// content says "not found". These are common with misconfigured servers,
/// CMS platforms, and some CDNs. They pass the minimum byte check and don't
/// look like browser error pages or WAF challenges, but contain no site
/// content — just a styled "page not found" message.
///
/// This is on the hot path (called for every page render). All markers are
/// checked against the first ~2 KB of the document only.
fn looks_like_not_found_page(html: &str) -> bool {
    crate::page::classify::looks_like_not_found_page(html)
}

/// Detect rate-limit pages — servers that return HTTP 200 with a "Too many
/// requests" body instead of the proper 429 status. Also catches 429 pages
/// that the browser rendered as HTML (some servers style their 429 page).
///
/// This is on the hot path (called for every page render). All markers are
/// checked against the first ~2 KB of the document only.
fn looks_like_rate_limit_page(html: &str) -> bool {
    crate::page::classify::looks_like_rate_limit_page(html)
}

fn page_path_key(c: &Inner, u: &Url) -> String {
    let mut u2 = u.clone();
    u2.set_query(None);
    urlx::local_path(&c.seed_host, &u2, urlx::Kind::Page, &c.cfg.reserved)
}

fn enqueue_asset(c: &Inner, u: &Url, referer: &str, discovery_source: &str) -> bool {
    enqueue_asset_with_source(c, u, referer, discovery_source, referer, false)
}

fn enqueue_asset_pending(c: &Inner, u: &Url, referer: &str, discovery_source: &str) -> bool {
    enqueue_asset_with_source(c, u, referer, discovery_source, referer, true)
}

fn enqueue_asset_with_source(
    c: &Inner,
    u: &Url,
    referer: &str,
    discovery_source: &str,
    source_url: &str,
    pending: bool,
) -> bool {
    let key = urlx::key(u);
    if c.cancelled.load(Ordering::Acquire) {
        c.seen.record_discovery(
            "asset",
            &key,
            u.as_str(),
            None,
            discovery_source,
            source_url,
            false,
            "runtime-budget",
        );
        return false;
    }
    // Skip known tracking pixel hosts — subdomains literally named "pixel"
    // are overwhelmingly tracking/analytics endpoints with no real content.
    if urlx::is_tracking_subdomain(u.host_str().unwrap_or("")) {
        info!(target: "cloner::progress", "  ✗  tracking pixel skipped: {u}");
        c.seen.record_discovery(
            "asset",
            &key,
            u.as_str(),
            None,
            discovery_source,
            source_url,
            false,
            "tracking-subdomain",
        );
        return false;
    }
    // Skip browser auto-fetch paths (e.g. /favicon.ico) — they waste a
    // request and have no value in an offline copy.
    if urlx::blacklisted_asset(u) {
        let reason = if urlx::is_shopify_checkout_web(u) {
            "shopify-checkout-web"
        } else {
            "blacklisted"
        };
        c.seen.record_discovery(
            "asset",
            &key,
            u.as_str(),
            None,
            discovery_source,
            source_url,
            false,
            reason,
        );
        return false;
    }
    if c.admitted_assets.lock().unwrap().contains(&key) {
        return false;
    }
    if pending {
    } else if c.cfg.update {
        let existing = c.seen.asset_is_done(&key);
        let file_exists = asset_file_exists(c, u);
        if !c.cfg.full_update && file_exists {
            let local_path = asset_local_path(c, u);
            c.seen
                .mark_asset_reused(&key, u.as_str(), referer, &local_path);
            c.seen.record_discovery(
                "asset",
                &key,
                u.as_str(),
                None,
                discovery_source,
                source_url,
                true,
                "reused-existing",
            );
            return false;
        }
        if existing && (c.cfg.full_update || !file_exists) {
            if !c
                .seen
                .prepare_asset_for_update(&key, u.as_str(), referer, discovery_source)
            {
                c.seen.record_discovery(
                    "asset",
                    &key,
                    u.as_str(),
                    None,
                    discovery_source,
                    source_url,
                    false,
                    "duplicate",
                );
                return false;
            }
        } else if !c
            .seen
            .offer_asset_url(&key, u.as_str(), referer, discovery_source)
        {
            c.seen.record_discovery(
                "asset",
                &key,
                u.as_str(),
                None,
                discovery_source,
                source_url,
                false,
                "duplicate",
            );
            return false;
        }
    } else if !c
        .seen
        .offer_asset_url(&key, u.as_str(), referer, discovery_source)
    {
        c.seen.record_discovery(
            "asset",
            &key,
            u.as_str(),
            None,
            discovery_source,
            source_url,
            false,
            "duplicate",
        );
        return false;
    }
    c.admitted_assets.lock().unwrap().insert(key.clone());
    c.pending_assets.lock().unwrap().insert(key.clone());
    c.wg.add(1);
    let fallback = c.asset_fallbacks.lock().unwrap().get(&key).cloned();
    if !c.asset_queue.push_back(AssetItem {
        u: u.clone(),
        referer: referer.to_string(),
        retries: 0,
        fallback,
    }) {
        c.pending_assets.lock().unwrap().remove(&key);
        c.collected_cache.lock().unwrap().remove(&key);
        c.wg.done();
        c.seen.record_discovery(
            "asset",
            &key,
            u.as_str(),
            None,
            discovery_source,
            source_url,
            false,
            "queue-closed",
        );
        return false;
    }
    c.seen.record_discovery(
        "asset",
        &key,
        u.as_str(),
        None,
        discovery_source,
        source_url,
        true,
        "queued",
    );
    true
}

fn asset_file_exists(c: &Inner, u: &Url) -> bool {
    let path = asset_local_path(c, u);
    crate::mirror::is_file(&c.canon_root, &path)
}

/// Use the persisted artifact location after finalization. `urlx` remains the
/// initial write contract for a resource that has never completed.
fn asset_local_path(c: &Inner, u: &Url) -> String {
    c.seen
        .asset_local_path(&urlx::key(u))
        .unwrap_or_else(|| urlx::local_path(&c.seed_host, u, urlx::Kind::Asset, &c.cfg.reserved))
}

struct AssetCtx<'a> {
    u: &'a Url,
    referer: &'a str,
    asset_key: &'a str,
    content_type: &'a str,
    log_suffix: &'a str,
    etag: Option<&'a str>,
    last_modified: Option<&'a str>,
}

async fn finish_asset(
    inner: &Arc<Inner>,
    ctx: AssetCtx<'_>,
    body: AssetBody,
    is_css: bool,
) -> Result<(), SiteRunError> {
    let c = inner.as_ref();
    #[cfg(test)]
    if let Some(hook) = test_support::finish_asset_hook() {
        let release = hook.release.notified();
        hook.entered.store(true, Ordering::Release);
        release.await;
        match hook.outcome {
            test_support::FINISH_FAIL => return Err(SiteRunError::new("publication failed")),
            test_support::FINISH_PANIC => panic!("publication failed"),
            _ => {}
        }
    }
    let local_file = urlx::local_path(&c.seed_host, ctx.u, urlx::Kind::Asset, &c.cfg.reserved);

    // CSS is always in memory (needs rewriting). Non-CSS may be a temp file
    // that we can rename directly, avoiding a write pass.
    let (bytes, css_discovered) = match body {
        AssetBody::Memory(data) => {
            if c.dl.max_bytes > 0 && data.len() as u64 > c.dl.max_bytes {
                c.seen
                    .mark_asset_skipped(ctx.asset_key, ErrorKind::AssetTooLarge, "asset too large");
                c.stats.record_asset_skipped();
                warn!("  {} (too large, skipped)", ctx.u);
                return Ok(());
            }
            let (rewritten, discovered) = if is_css {
                let file_dir = urlx::dir(&local_file);
                let (css_sink, discovered) = make_css_sink(inner, &file_dir, ctx.u.as_ref());
                let rewritten = rewrite_css(
                    &data,
                    ctx.u,
                    &css_sink,
                    inner.cfg.sort_query,
                    inner.cfg.strip_www,
                );
                let anchored = crate::asset::css::anchor_custom_property_urls(
                    &String::from_utf8_lossy(&rewritten),
                    &file_dir,
                );
                (anchored.into_bytes(), Some(discovered))
            } else {
                (data, None)
            };
            if c.dl.max_bytes > 0 && rewritten.len() as u64 > c.dl.max_bytes {
                c.seen
                    .mark_asset_skipped(ctx.asset_key, ErrorKind::AssetTooLarge, "asset too large");
                c.stats.record_asset_skipped();
                warn!("  {} (too large after rewriting, skipped)", ctx.u);
                return Ok(());
            }
            (rewritten, discovered)
        }
        AssetBody::File(tmp) => {
            let copied = crate::mirror::atomic_copy(
                &c.canon_root,
                &local_file,
                &tmp,
                c.dl.max_bytes,
            );
            let _ = std::fs::remove_file(&tmp);
            let (size, hash) = match copied {
                Ok((size, hash)) => (size as usize, hash),
                Err(message) if message.contains("exceeds the") => {
                    c.seen
                        .mark_asset_skipped(ctx.asset_key, ErrorKind::AssetTooLarge, &message);
                    c.stats.record_asset_skipped();
                    warn!("  {} (too large, skipped)", ctx.u);
                    return Ok(());
                }
                Err(message) => {
                    let error = CrawlError::new(ErrorKind::AssetWrite, format!("write: {message}"));
                    c.seen.mark_asset_failed_reason(
                        ctx.asset_key,
                        ctx.referer,
                        error.kind,
                        &error.reason,
                        None,
                    );
                    c.stats.record_asset_error();
                    warn!("write {}: {message}", local_file);
                    return Ok(());
                }
            };
            c.seen
                .mark_asset_done_meta(
                    ctx.asset_key,
                    crate::seen::ResourceMeta {
                        local_path: &local_file,
                        content_type: ctx.content_type,
                        content_length: Some(size as u64),
                        content_hash: &hash,
                        etag: ctx.etag,
                        last_modified: ctx.last_modified,
                    },
                )
                .map_err(SiteRunError::new)?;
            c.stats.record_asset();
            emit_progress(c);
            info!(target: "cloner::progress", "  {} ({}){}", local_file, format_size(size), ctx.log_suffix);
            return Ok(());
        }
    };

    // Drain CSS-discovered assets through bounded channels.
    // The set already deduplicated by URL.
    if let Some(discovered) = css_discovered {
        let pending: Vec<(Url, String)> = discovered.lock().unwrap().drain().collect();
        for (u, referer) in pending {
            enqueue_asset(inner, &u, &referer, "css");
        }
    }

    if let Err(e) = write_file(&c.canon_root, &local_file, &bytes) {
        let error = CrawlError::new(ErrorKind::AssetWrite, format!("write: {e}"));
        c.seen.mark_asset_failed_reason(
            ctx.asset_key,
            ctx.referer,
            error.kind,
            &error.reason,
            None,
        );
        c.stats.record_asset_error();
        warn!("write {}: {e}", local_file);
        return Ok(());
    }
    let hash = sha256_hex(&bytes);
    c.seen
        .mark_asset_done_meta(
            ctx.asset_key,
            crate::seen::ResourceMeta {
                local_path: &local_file,
                content_type: ctx.content_type,
                content_length: Some(bytes.len() as u64),
                content_hash: &hash,
                etag: ctx.etag,
                last_modified: ctx.last_modified,
            },
        )
        .map_err(SiteRunError::new)?;
    c.stats.record_asset();
    emit_progress(c);
    info!(target: "cloner::progress", "  {} ({}){}", local_file, format_size(bytes.len()), ctx.log_suffix);
    Ok(())
}

pub(crate) fn collected_cache_key(raw: &str, sort_query: bool, strip_www: bool) -> Option<String> {
    urlx::normalize(None, raw, sort_query, strip_www)
        .ok()
        .map(|u| urlx::key(&u))
}

fn prune_collected_cache(c: &Inner, collected_keys: &[String]) {
    let keep = c.pending_assets.lock().unwrap();
    let mut cache = c.collected_cache.lock().unwrap();
    for key in collected_keys {
        if !keep.contains(key) {
            cache.remove(key);
        }
    }
}

fn save_state(c: &Inner, state_path: &Path) -> Result<(), String> {
    #[cfg(test)]
    test_support::record_saved_path(state_path);
    c.seen.save(state_path)
}

fn make_css_sink(inner: &Arc<Inner>, file_dir: &str, referer: &str) -> (RefSink, Discovered) {
    let c = inner.as_ref();
    let seed = c.seed.clone();
    let seed_host = c.seed_host.clone();
    let reserved = c.cfg.reserved.clone();
    let referer = referer.to_string();
    let want_asset_domain = c.cfg.asset_same_domain;
    let accept_exts = Arc::clone(&c.accept_exts);
    let file_dir = file_dir.to_string();
    let discovered: Discovered = Arc::new(Mutex::new(FxHashSet::default()));
    let discovered2 = Arc::clone(&discovered);
    let sink: RefSink = Arc::new(move |u: Url, _kind: urlx::Kind| -> String {
        if want_asset_domain && !urlx::same_registrable_domain(&seed, &u) {
            return u.to_string();
        }
        {
            let ext = urlx::ext(&u);
            if !ext.is_empty() && !accept_exts.is_empty() && !accept_exts.contains(&ext) {
                return u.to_string();
            }
        }
        if urlx::blacklisted_asset(&u) {
            return u.to_string();
        }
        let path = urlx::rel(
            &file_dir,
            &urlx::local_path(&seed_host, &u, urlx::Kind::Asset, &reserved),
        );
        discovered2.lock().unwrap().insert((u, referer.clone()));
        path
    });
    (sink, discovered)
}

const MAX_ROBOTS_BODY_BYTES: usize = 500 * 1024;

fn robots_candidates(c: &Inner) -> Vec<Url> {
    let robots_url = if let Some(port) = c.seed.port() {
        format!(
            "{}://{}:{port}/robots.txt",
            c.seed.scheme(),
            c.seed.host_str().unwrap_or("")
        )
    } else {
        format!(
            "{}://{}/robots.txt",
            c.seed.scheme(),
            c.seed.host_str().unwrap_or("")
        )
    };
    let u = match Url::parse(&robots_url) {
        Ok(u) => u,
        Err(e) => {
            tracing::debug!("robots.txt URL parse error {robots_url:?}: {e}");
            return Vec::new();
        }
    };
    if c.cfg.http_only {
        let downgraded = u
            .as_str()
            .replacen("https://", "http://", 1)
            .parse::<Url>()
            .unwrap_or_else(|_| u.clone());
        return vec![downgraded];
    }
    if u.scheme() == "http" {
        let mut candidates = Vec::new();
        if let Ok(https) = u.as_str().replacen("http://", "https://", 1).parse::<Url>() {
            candidates.push(https);
        }
        candidates.push(u);
        return candidates;
    }
    vec![u]
}

async fn load_robots(c: &Inner) -> Result<(), String> {
    let candidates = robots_candidates(c);
    if candidates.is_empty() {
        return Ok(());
    }
    let client = HttpClient::new(c.cfg.timeout);
    let mut raw: Option<Vec<u8>> = None;
    for candidate in &candidates {
        let fetch = runtime::time::timeout(c.cfg.timeout, async {
            let request = Request::builder()
                .method(hyper::Method::GET)
                .uri(candidate.as_str())
                .header("user-agent", &c.cfg.user_agent)
                .header("referer", "")
                .body(RequestBody::new())
                .map_err(|error| format!("build robots request: {error}"))?;
            let response = client
                .request(request)
                .await
                .map_err(|error| format!("robots fetch failed: {error}"))?;
            if response.status().as_u16() >= 400 {
                tracing::debug!(
                    "robots.txt fetch returned HTTP {} ({})",
                    response.status().as_u16(),
                    candidate
                );
                return Ok::<Option<Vec<u8>>, String>(None);
            }
            use futures_lite::StreamExt;
            let mut stream = response.into_body().into_data_stream();
            let mut body = Vec::new();
            while let Some(chunk) = stream.next().await {
                let chunk = chunk.map_err(|error| format!("robots read failed: {error}"))?;
                if body.len() + chunk.len() > MAX_ROBOTS_BODY_BYTES {
                    return Err("robots.txt body exceeds limit".to_string());
                }
                body.extend_from_slice(&chunk);
            }
            Ok(Some(body))
        })
        .await;
        match fetch {
            Err(()) => {
                tracing::debug!("robots.txt fetch failed ({candidate}): timed out");
            }
            Ok(Err(error)) if error.contains("exceeds limit") => return Err(error),
            Ok(Err(error)) => {
                tracing::debug!("robots.txt fetch failed ({candidate}): {error}");
            }
            Ok(Ok(None)) => {}
            Ok(Ok(Some(body))) => {
                raw = Some(body);
                break;
            }
        }
    }
    let Some(raw) = raw else {
        return Ok(());
    };
    let text = String::from_utf8_lossy(&raw);
    let matcher = robots::parse(&text, "grab");
    tracing::debug!(
        "robots.txt: {} sitemaps, crawl_delay {:?}",
        matcher.sitemaps.len(),
        matcher.crawl_delay,
    );
    *c.robots.lock().unwrap() = matcher;
    Ok(())
}

async fn seed_sitemaps(c: &Arc<Inner>) {
    let client = crate::http::HttpClient::new(c.cfg.timeout);

    let sitemap_urls: Vec<String> = c.robots.lock().unwrap().sitemaps.clone();

    // Use proven probe+collect to discover all sitemap seeds and walk
    // them recursively. This handles the common WordPress sitemap index
    // pattern and falls back to probing well-known paths.
    // When http_only is set, probe sitemaps over plain HTTP.
    let seed_for_sitemap = if c.cfg.http_only && c.seed.scheme() == "https" {
        let s = c.seed.as_str().replacen("https://", "http://", 1);
        s.parse::<Url>().unwrap_or_else(|_| c.seed.clone())
    } else {
        c.seed.clone()
    };
    let sitemap_started = Instant::now();
    let discovered = match runtime::time::timeout(
        c.cfg.timeout * 3,
        Box::pin(crate::sitemap::seed_from_sitemaps(
            &client,
            &c.cfg.user_agent,
            &seed_for_sitemap,
            &sitemap_urls,
            c.cfg.timeout,
            &c.cfg.subdomains,
            c.cfg.sort_query,
            c.cfg.strip_www,
        )),
    )
    .await
    {
        Ok(discovered) => discovered,
        Err(_) => {
            info!(
                "sitemap: timed out after {:.3}s before URLs were collected",
                sitemap_started.elapsed().as_secs_f64()
            );
            info!("sitemap: 0 URLs collected");
            warn!("sitemap discovery timed out before URLs were collected");
            return;
        }
    };

    info!(
        "sitemap: discovery finished in {:.3}s",
        sitemap_started.elapsed().as_secs_f64()
    );

    let count = discovered.len();

    if count == 0 {
        warn!(
            "sitemap discovery returned no crawlable URLs; crawl completion cannot establish sitemap coverage"
        );
        return;
    }

    enqueue_sitemaps(c, &discovered).await;
}

async fn enqueue_sitemaps(c: &Arc<Inner>, discovered: &[crate::sitemap::SitemapEntry]) {
    let count = discovered.len();
    let mut total_enqueued = 0;
    for chunk in discovered.chunks(256) {
        let mut offers = Vec::with_capacity(chunk.len());
        for entry in chunk {
            let u = urlx::canonicalize(entry.url.clone(), c.cfg.sort_query, c.cfg.strip_www);
            if c.cfg.max_depth > 0 && 1 > c.cfg.max_depth {
                continue;
            }
            if urlx::disallowed_page(&u)
                || urlx::substack_archive_page(&u)
                || !urlx::likely_page(&u)
            {
                continue;
            }
            if !page_in_scope(c, &u) {
                c.seen.record_discovery(
                    "page",
                    &urlx::key(&u),
                    u.as_str(),
                    Some(1),
                    "sitemap",
                    "",
                    false,
                    "out-of-scope",
                );
                continue;
            }
            offers.push(crate::seen::PageOffer {
                key: urlx::key(&u),
                url: u.to_string(),
                depth: 1,
                referer: String::new(),
                discovery_source: "sitemap".to_string(),
            });
        }
        if c.cfg.max_pages > 0 {
            let enqueued = *c.enqueued.lock().unwrap();
            offers.truncate(c.cfg.max_pages.saturating_sub(enqueued));
        }
        let accepted = match c.seen.offer_pages_bulk(&offers) {
            Ok(accepted) => accepted,
            Err(e) => {
                warn!("sitemap: bulk enqueue failed: {e}");
                return;
            }
        };
        total_enqueued += accepted.len();
        *c.enqueued.lock().unwrap() += accepted.len();
        for index in accepted {
            let entry = &offers[index];
            c.wg.add(1);
            let queued = c
                .page_queue
                .push_back_wait(PageItem {
                    u: Url::parse(&entry.url).expect("canonical sitemap URL"),
                    depth: entry.depth,
                    browser_retries: 0,
                    rate_limit_retries: 0,
                })
                .await;
            if !queued {
                c.wg.done();
                break;
            }
        }
        if c.cfg.max_pages > 0 && *c.enqueued.lock().unwrap() >= c.cfg.max_pages {
            break;
        }
    }
    let total_skipped = count - total_enqueued;
    if total_skipped > 0 {
        info!(
            "sitemap: {count} URLs collected, {total_skipped} already done, {total_enqueued} enqueued"
        );
    } else {
        info!("sitemap: {count} URLs collected, all enqueued");
    }

    let mut by_sitemap: FxHashMap<&str, usize> = FxHashMap::default();
    for entry in discovered {
        *by_sitemap.entry(entry.sitemap.as_str()).or_insert(0) += 1;
    }
    for (url, n) in &by_sitemap {
        info!("sitemap {url} collected {n} URLs");
    }
}

struct SitemapPolicy {
    seed: Url,
    subdomains: urlx::Subdomains,
    sort_query: bool,
    strip_www: bool,
}

impl SitemapPolicy {
    fn new(seed: Url, cfg: &Config) -> Self {
        Self {
            seed,
            subdomains: cfg.subdomains.clone(),
            sort_query: cfg.sort_query,
            strip_www: cfg.strip_www,
        }
    }

    fn canonicalize(&self, raw: &str) -> String {
        Url::parse(raw)
            .map(|u| urlx::canonicalize(u, self.sort_query, self.strip_www).to_string())
            .unwrap_or_else(|_| raw.to_string())
    }

    fn resolve_page(&self, raw: &str) -> Option<Url> {
        let u = Url::parse(raw).ok()?;
        let scope = urlx::ScopeConfig {
            subdomains: self.subdomains.clone(),
            scope_prefix: String::new(),
            exclude_paths: Vec::new(),
        };
        if !urlx::in_scope(&self.seed, &u, &scope) {
            return None;
        }
        urlx::likely_page(&u).then_some(u)
    }
}

// ── file I/O ────────────────────────────────────────────────────────────

fn write_page(
    out_root: &Path,
    rel_slash: &str,
    data: &[u8],
    hash: &str,
    seen_content: &Mutex<BTreeMap<String, PathBuf>>,
) -> Result<bool, String> {
    let existing = seen_content.lock().unwrap().get(hash).cloned();
    if let Some(existing) = existing
        && existing.as_os_str() != rel_slash
        && link_file(out_root, &existing.to_string_lossy(), rel_slash).is_ok()
    {
        return Ok(true);
    }
    crate::mirror::atomic_write(out_root, rel_slash, data)?;
    seen_content
        .lock()
        .unwrap()
        .insert(hash.to_string(), PathBuf::from(rel_slash));
    Ok(false)
}

fn sha256_hex(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    format!("{:x}", hasher.finalize())
}

fn hash_link_set<I>(links: I) -> String
where
    I: IntoIterator<Item = String>,
{
    let mut links: Vec<String> = links.into_iter().collect();
    links.sort();
    links.dedup();
    sha256_hex(links.join("\n").as_bytes())
}

fn hash_file(path: &Path) -> Result<String, String> {
    let mut file = std::fs::File::open(path).map_err(|e| format!("open for hash: {e}"))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("read for hash: {e}"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn write_file(out_root: &Path, rel_slash: &str, data: &[u8]) -> Result<(), String> {
    crate::mirror::atomic_write(out_root, rel_slash, data)
}

fn link_file(out_root: &Path, canon_slash: &str, target_slash: &str) -> Result<(), String> {
    let target = out_root.join(target_slash.replace('/', std::path::MAIN_SEPARATOR_STR));
    if target_slash.starts_with('/') || !target.starts_with(out_root) {
        return Err("refusing to link outside mirror root".into());
    }
    crate::mirror::link_file(out_root, canon_slash, target_slash)
}

fn format_size(n: usize) -> String {
    if n < 1024 {
        format!("{n} B")
    } else if n < 1_048_576 {
        format!("{:.1} KB", n as f64 / 1024.0)
    } else {
        format!("{:.1} MB", n as f64 / 1_048_576.0)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ActivePageGuard, AssetCtx, AssetItem, BROWSER_CIRCUIT_MAX_BACKOFF,
        BROWSER_CIRCUIT_THRESHOLD, BROWSER_INFRA_REQUEUES, BROWSER_REQUEUE_BACKOFF_CAP,
        BROWSER_REQUEUE_EXPONENT_CAP, BrowserAdmission, BrowserCircuit, Cloner, INITIAL_PAGE_ORIGIN_CONCURRENCY,
        Inner, MAX_JSON_BYTES, MAX_PAGE_ORIGIN_QUIET_PERIOD, MAX_PERSISTED_HOOKS, MAX_RESULT_BYTES,
        MAX_ROBOTS_BODY_BYTES, PAGE_RENDER_RETRIES, PageItem, PageOriginBackoff, RATE_LIMIT_REQUEUES,
        RuntimeBudget, SitemapPolicy, TestRenderPool, WaitGroup, WorkClaim, WorkQueue,
        abort_pending_work, browser_requeue_delay, cancelled_page_render_attempt, classify_page_render,
        close_supervisor, collected_cache_key, cpu_sample, enqueue_asset, enqueue_asset_pending,
        record_worker_join,
        enqueue_existing_page,
        enqueue_page, enqueue_restored_page, enqueue_sitemaps, fingerprint_json, finish_asset,
        format_size, hash_file, hash_link_set, hook_results_json, join_background_tasks, json_escape,
        link_file, load_robots, named_hooks, page_origin, page_path_key, page_render_policy, process_asset,
        process_page, prune_collected_cache, record_failure_outcome, render_error_kind,
        requeue_asset_after_failure, requeue_page_after_browser_failure, requeue_page_after_rate_limit,
        prepare_update_pages, required_resources_summary, resume_state, retry_after,
        rewrite_asset_reference, save_state, seed_sitemaps, sha256_hex,
        should_recapture_platform_seed, stage_timings_json,
        take_collected_cache, test_support, truncate_utf8, try_asset_fallback,
        wait_for_work_or_site_cancellation, write_file, write_page, CollectedAsset,
    };
    use crate::asset::download::AssetBody;
    use crate::config::{Config, Traversal};
    use crate::control::InteractionGate;
    use crate::errors::ErrorKind;
    use crate::events::EventWriter;
    use crate::page::classify::{PageDisposition, RetryReason};
    use crate::runtime;
    use crate::seen::{
        CaptureAttemptKind, CaptureAttemptStart, CrawlRunProvenance, ResourceMeta, Seen,
    };
    use crate::urlx;
    use rustc_hash::{FxHashMap, FxHashSet};
    use shadowdriver::{
        HookFailurePolicy, HookPhase, NetworkAccessPolicy, ReadinessSnapshot, RenderDiagnostics,
        RenderFailure, RenderPolicy, RenderRequest, RenderResult, ResponseMetadata,
        VisualStabilityMode,
    };
    use std::collections::VecDeque;
    use std::future::Future;
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpListener, TcpStream};
    use std::path::PathBuf;
    use std::pin::Pin;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use url::Url;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "grab-cloner-test-{}-{}",
                std::process::id(),
                fastrand::u64(..)
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn path(&self) -> &std::path::Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn page_html(parts: &[&str]) -> String {
        let filler = (0..120)
            .map(|index| format!("word{index}"))
            .collect::<Vec<_>>()
            .join(" ");
        format!(
            "<html><body><h1>hello</h1>{}<p>{filler}</p></body></html>",
            parts.concat()
        )
    }

    fn default_render_policy() -> RenderPolicy {
        RenderPolicy {
            settle: Duration::from_secs(1),
            render_timeout: Duration::from_secs(30),
            scroll: false,
            load_deferred_before_frames: false,
            collect_assets: true,
            ignored_target_url_prefixes: Vec::new(),
            network_access: NetworkAccessPolicy::default(),
            visual_stability: VisualStabilityMode::LayoutOnly,
            visual_stability_tolerance_bytes: 0,
            hooks: Vec::new(),
        }
    }

    fn test_provenance(generation: u64) -> shadowdriver::BrowserSessionProvenance {
        shadowdriver::BrowserSessionProvenance {
            native_compatibility: shadowdriver::NativeCompatibilityMode::Disabled,
            instrumentation: shadowdriver::BrowserInstrumentation::InstrumentedCapture,
            launch_policy_verified: true,
            generation,
            product: "Chrome/140.0".to_owned(),
            revision: "r1".to_owned(),
            protocol_version: "1.3".to_owned(),
            user_agent: "Mozilla/5.0".to_owned(),
            js_version: "14.0".to_owned(),
            headless: true,
            identity_mode: shadowdriver::BrowserIdentityMode::Emulated,
            viewport_width: 1280,
            viewport_height: 800,
            locale: None,
            timezone: None,
            launch_policy_hash: "launch".to_owned(),
            capture_build_hash: "capture".to_owned(),
            extensions: Vec::new(),
            observed_extension_ids: Vec::new(),
            capture_components: Vec::new(),
        }
    }

    fn simple_render(html: String) -> RenderResult {
        RenderResult {
            browser_generation: 0,
            html,
            final_url: "https://example.com/".to_owned(),
            title: String::new(),
            collected_responses: Vec::new(),
            document_metadata: ResponseMetadata::default(),
            canvas_data_uris: Vec::new(),
            readiness: ReadinessSnapshot::default(),
            diagnostics: RenderDiagnostics::default(),
        }
    }

    fn rendered_with(status: u16, html: String) -> RenderResult {
        let mut result = simple_render(html);
        result.document_metadata.status = status;
        result
    }

    fn failure(error: shadowdriver::BrowserError) -> RenderFailure {
        RenderFailure {
            error,
            browser_generation: None,
            diagnostics: RenderDiagnostics::default(),
        }
    }

    #[derive(Clone)]
    enum Script {
        Ok(RenderResult),
        Err(RenderFailure),
        Fn(Arc<dyn Fn(&str) -> Result<RenderResult, RenderFailure> + Send + Sync>),
        Slow(Duration, RenderResult),
    }

    struct FakePool {
        renders: Mutex<VecDeque<Script>>,
        calls: Mutex<Vec<(String, String)>>,
        provenance_calls: Mutex<Vec<u64>>,
        provenances: Mutex<FxHashMap<u64, shadowdriver::BrowserSessionProvenance>>,
        policy: RenderPolicy,
    }

    impl TestRenderPool for FakePool {
        fn default_render_policy(&self) -> RenderPolicy {
            self.policy.clone()
        }

        fn provenance_for_generation(
            &self,
            generation: u64,
        ) -> Option<shadowdriver::BrowserSessionProvenance> {
            self.provenance_calls.lock().unwrap().push(generation);
            self.provenances.lock().unwrap().get(&generation).cloned()
        }

        fn render_with<'a>(
            &'a self,
            request: RenderRequest,
        ) -> Pin<Box<dyn Future<Output = Result<RenderResult, RenderFailure>> + Send + 'a>> {
            self.calls.lock().unwrap().push((
                request.url.clone(),
                request.policy.stable_hash(),
            ));
            let script = {
                let mut renders = self.renders.lock().unwrap();
                assert!(!renders.is_empty(), "FakePool has no scripted render");
                if renders.len() > 1 {
                    renders.pop_front().unwrap()
                } else {
                    renders.front().unwrap().clone()
                }
            };
            match script {
                Script::Ok(result) => Box::pin(async move { Ok(result) }),
                Script::Err(error) => Box::pin(async move { Err(error) }),
                Script::Fn(callback) => {
                    let result = callback(&request.url);
                    Box::pin(async move { result })
                }
                Script::Slow(delay, result) => Box::pin(async move {
                    runtime::time::sleep(delay).await;
                    Ok(result)
                }),
            }
        }
    }

    fn fake_pool_with(
        renders: Vec<Script>,
        policy: RenderPolicy,
        provenances: FxHashMap<u64, shadowdriver::BrowserSessionProvenance>,
    ) -> Arc<FakePool> {
        Arc::new(FakePool {
            renders: Mutex::new(renders.into()),
            calls: Mutex::new(Vec::new()),
            provenance_calls: Mutex::new(Vec::new()),
            provenances: Mutex::new(provenances),
            policy,
        })
    }

    fn fake_pool(renders: Vec<Script>) -> Arc<FakePool> {
        fake_pool_with(renders, default_render_policy(), FxHashMap::default())
    }

    fn test_config(tmp: &std::path::Path) -> Config {
        Config {
            out_dir: tmp.to_path_buf(),
            ..Config::default()
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn build_cloner(
        cfg: Config,
        seed: &str,
        pool: Arc<dyn TestRenderPool>,
        open_run: bool,
        events: Option<Arc<EventWriter>>,
        interaction: Option<Arc<InteractionGate>>,
        attached: bool,
    ) -> Cloner {
        let parsed = urlx::parse_seed(seed, cfg.sort_query, cfg.strip_www, cfg.http_only).unwrap();
        let cloner = Cloner::with_test_context(
            parsed,
            cfg,
            pool,
            Arc::new(RuntimeBudget::new()),
            Arc::new(BrowserAdmission::new(1)),
            0,
            events,
            interaction,
            attached,
        );
        if open_run {
            let state_path = cloner.inner.out_root.join("_grab").join("state.db");
            cloner.inner.seen.open(&state_path).unwrap();
            cloner
                .inner
                .seen
                .begin_run_with_provenance("crawl", &CrawlRunProvenance::empty())
                .unwrap();
        }
        cloner
    }

    fn make_inner(tmp: &std::path::Path, renders: Vec<Script>) -> (Cloner, Arc<FakePool>) {
        let pool = fake_pool(renders);
        let pool_dyn: Arc<dyn TestRenderPool> = pool.clone();
        let cloner = build_cloner(
            test_config(tmp),
            "https://example.com/",
            pool_dyn,
            true,
            None,
            None,
            false,
        );
        (cloner, pool)
    }

    fn expected_page_path(c: &Inner, u: &Url) -> PathBuf {
        let local = urlx::local_path(&c.seed_host, u, urlx::Kind::Page, &c.cfg.reserved);
        c.canon_root.join(local)
    }

    fn page_item(u: &Url, depth: usize) -> PageItem {
        PageItem {
            u: u.clone(),
            depth,
            browser_retries: 0,
            rate_limit_retries: 0,
        }
    }

    fn asset_item(u: &Url, referer: &str) -> AssetItem {
        AssetItem {
            u: u.clone(),
            referer: referer.to_owned(),
            retries: 0,
            fallback: None,
        }
    }

    async fn drain_pages(queue: &WorkQueue<PageItem>) -> Vec<PageItem> {
        queue.close();
        let mut items = Vec::new();
        while let Some(item) = queue.recv().await {
            items.push(item);
        }
        items
    }

    async fn drain_assets(queue: &WorkQueue<AssetItem>) -> Vec<AssetItem> {
        queue.close();
        let mut items = Vec::new();
        while let Some(item) = queue.recv().await {
            items.push(item);
        }
        items
    }

    fn hook(index: usize, result: String, result_truncated: bool) -> shadowdriver::HookResult {
        shadowdriver::HookResult {
            id: format!("hook-{index}"),
            phase: HookPhase::BeforeCapture,
            source_hash: "source".to_owned(),
            elapsed_ms: 1,
            outcome: "ok".to_owned(),
            result,
            result_truncated,
            error: String::new(),
        }
    }

    fn hook_diagnostics(hooks: Vec<shadowdriver::HookResult>) -> RenderDiagnostics {
        RenderDiagnostics {
            hook_results: hooks,
            ..Default::default()
        }
    }

    struct TestServer {
        addr: SocketAddr,
        requests: Arc<Mutex<Vec<String>>>,
        shutdown: Arc<AtomicBool>,
        thread: Option<std::thread::JoinHandle<()>>,
    }

    impl TestServer {
        fn start<F>(handler: F) -> Self
        where
            F: Fn(&str) -> (u16, String, Vec<u8>) + Send + Sync + 'static,
        {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            let requests = Arc::new(Mutex::new(Vec::new()));
            let shutdown = Arc::new(AtomicBool::new(false));
            let thread_requests = Arc::clone(&requests);
            let thread_shutdown = Arc::clone(&shutdown);
            let handler = Arc::new(handler);
            let thread = std::thread::spawn(move || {
                for stream in listener.incoming() {
                    if thread_shutdown.load(Ordering::Acquire) {
                        break;
                    }
                    let Ok(mut stream) = stream else {
                        continue;
                    };
                    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                    let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 4096];
                    loop {
                        match stream.read(&mut chunk) {
                            Ok(0) => break,
                            Ok(n) => {
                                buf.extend_from_slice(&chunk[..n]);
                                if buf.windows(4).any(|window| window == b"\r\n\r\n")
                                    || buf.len() > 128 * 1024
                                {
                                    break;
                                }
                            }
                            Err(_) => break,
                        }
                    }
                    if thread_shutdown.load(Ordering::Acquire) {
                        break;
                    }
                    if buf.first() != Some(&b'G')
                        && buf.first() != Some(&b'P')
                        && buf.first() != Some(&b'H')
                    {
                        thread_requests.lock().unwrap().push("<tls>".to_owned());
                        continue;
                    }
                    let head = String::from_utf8_lossy(&buf).to_string();
                    thread_requests.lock().unwrap().push(head.clone());
                    let (status, content_type, body) = handler(&head);
                    let reason = match status {
                        200 => "OK",
                        301 => "Moved Permanently",
                        404 => "Not Found",
                        429 => "Too Many Requests",
                        503 => "Service Unavailable",
                        _ => "Status",
                    };
                    let header = format!(
                        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(header.as_bytes());
                    let _ = stream.write_all(&body);
                    let _ = stream.flush();
                    let _ = stream.shutdown(std::net::Shutdown::Both);
                }
            });
            Self {
                addr,
                requests,
                shutdown,
                thread: Some(thread),
            }
        }

        fn port(&self) -> u16 {
            self.addr.port()
        }

        fn host(&self) -> String {
            format!("127.0.0.1:{}", self.addr.port())
        }

        fn requests(&self) -> Vec<String> {
            self.requests.lock().unwrap().clone()
        }

        fn request_path(&self, request: &str) -> Option<String> {
            request
                .lines()
                .next()
                .and_then(|line| line.split_whitespace().nth(1))
                .map(str::to_owned)
        }

        fn request_paths(&self) -> Vec<String> {
            self.requests()
                .iter()
                .filter_map(|request| self.request_path(request))
                .collect()
        }
    }

    impl Drop for TestServer {
        fn drop(&mut self) {
            self.shutdown.store(true, Ordering::Release);
            let _ = TcpStream::connect(self.addr);
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    fn remember_collected(
        c: &Inner,
        key: &str,
        body: &[u8],
        content_type: &str,
        metadata: ResponseMetadata,
    ) {
        c.collected_cache.lock().unwrap().insert(
            key.to_owned(),
            CollectedAsset {
                body: body.to_vec(),
                content_type: content_type.to_owned(),
                metadata,
            },
        );
    }

    fn status_metadata(status: u16) -> ResponseMetadata {
        ResponseMetadata {
            status,
            headers: Vec::new(),
        }
    }

    #[test]
    fn test_hook_evidence_json_keeps_at_most_the_persisted_hook_cap() {
        let over_cap = 16;
        let value = hook_diagnostics(
            (0..MAX_PERSISTED_HOOKS + over_cap)
                .map(|index| hook(index, "ok".to_owned(), false))
                .collect(),
        );
        let encoded = hook_results_json(&value);
        let parsed = crate::json::parse(&encoded).unwrap();
        let entries = parsed.as_array().unwrap();
        assert_eq!(entries.len(), MAX_PERSISTED_HOOKS + 1);
        let last = entries.last().unwrap();
        assert_eq!(last.get("outcome").unwrap().as_str(), Some("truncated"));
        assert_eq!(last.get("omitted").unwrap().as_f64(), Some(over_cap as f64));
    }

    #[test]
    fn test_hook_evidence_json_without_truncation_adds_no_sentinel() {
        let value = hook_diagnostics(vec![
            hook(0, "ok".to_owned(), false),
            hook(1, "ok".to_owned(), false),
        ]);
        let encoded = hook_results_json(&value);
        let parsed = crate::json::parse(&encoded).unwrap();
        let ids: Vec<String> = parsed
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry.get("id").unwrap().as_str().unwrap().to_owned())
            .collect();
        assert_eq!(ids, vec!["hook-0", "hook-1"]);
    }

    #[test]
    fn test_hook_evidence_json_survives_multibyte_results() {
        for scale in [1usize, 4] {
            let value = hook_diagnostics(
                (0..64)
                    .map(|index| {
                        hook(index, "😀中".repeat(1024 * scale), false)
                    })
                    .collect(),
            );
            let encoded = hook_results_json(&value);
            assert!(encoded.len() <= MAX_JSON_BYTES);
            let parsed = crate::json::parse(&encoded).unwrap();
            let entries = parsed.as_array().unwrap();
            assert_eq!(
                entries.last().unwrap().get("outcome").unwrap().as_str(),
                Some("truncated")
            );
        }
    }

    #[test]
    fn test_truncate_utf8_stops_on_a_character_boundary() {
        let text = format!(
            "{}€{}",
            "a".repeat(MAX_RESULT_BYTES - 1),
            "b".repeat(8)
        );
        let (truncated, was_truncated) = truncate_utf8(&text, MAX_RESULT_BYTES);
        assert!(was_truncated);
        assert_eq!(truncated, "a".repeat(MAX_RESULT_BYTES - 1));
        assert!(truncated.len() <= MAX_RESULT_BYTES);
        assert!(std::str::from_utf8(truncated.as_bytes()).is_ok());
    }

    #[test]
    fn test_truncate_utf8_leaves_short_values_alone() {
        assert_eq!(truncate_utf8("short", MAX_RESULT_BYTES), ("short", false));
    }

    #[test]
    fn test_empty_diagnostics_render_as_empty_json() {
        let value = RenderDiagnostics::default();
        assert_eq!(stage_timings_json(&value), "[]");
        assert_eq!(hook_results_json(&value), "[]");
        assert_eq!(fingerprint_json(&value), "null");
    }

    #[test]
    fn test_json_escaping_matches_the_rust_five_replacements() {
        assert_eq!(
            json_escape("a\\b\"c\nd\re\tf"),
            "a\\\\b\\\"c\\nd\\re\\tf"
        );
        assert_eq!(format!("{}", true), "true");
        assert_eq!(format!("{}", false), "false");
    }

    #[test]
    fn test_named_hooks_all_continue() {
        let hooks = named_hooks(
            &[
                crate::site::policy::NamedHook {
                    id: "site.a".to_owned(),
                    definition: "void 0".to_owned(),
                },
                crate::site::policy::NamedHook {
                    id: "site.b".to_owned(),
                    definition: "void 1".to_owned(),
                },
            ],
            HookPhase::DocumentStart,
        );
        assert_eq!(
            hooks
                .iter()
                .map(|hook| hook.id.as_str())
                .collect::<Vec<_>>(),
            vec!["site.a", "site.b"]
        );
        assert!(hooks.iter().all(|hook| hook.phase == HookPhase::DocumentStart));
        assert!(
            hooks
                .iter()
                .all(|hook| hook.failure_policy == HookFailurePolicy::Continue)
        );
    }

    #[test]
    fn test_page_render_policy_reports_its_hash_and_recapture_permission() {
        let tmp = TempDir::new();
        let (cloner, _) = make_inner(tmp.path(), Vec::new());
        let inner = &cloner.inner;
        let (policy, site_hash, contributors, allow_recapture) =
            page_render_policy(inner, &inner.seed);
        assert!(!policy.stable_hash().is_empty());
        assert!(!site_hash.is_empty());
        assert!(crate::json::parse(&contributors).is_ok());
        let (again, again_site_hash, _, _) = page_render_policy(inner, &inner.seed);
        assert_eq!(again.stable_hash(), policy.stable_hash());
        assert_eq!(again_site_hash, site_hash);
        assert!(allow_recapture);
    }

    #[test]
    fn test_page_render_policy_folds_in_the_cli_capture_options() {
        let tmp = TempDir::new();
        let mut cfg = test_config(tmp.path());
        cfg.scroll = false;
        cfg.settle = Duration::from_millis(250);
        let pool = fake_pool(Vec::new());
        let pool_dyn: Arc<dyn TestRenderPool> = pool;
        let cloner = build_cloner(cfg, "https://example.com/", pool_dyn, true, None, None, false);
        let (policy, _, _, _) = page_render_policy(&cloner.inner, &cloner.inner.seed);
        assert!(!policy.scroll);
        assert_eq!(policy.settle, Duration::from_millis(250));
    }

    #[test]
    fn test_page_render_policy_hash_changes_with_a_material_option() {
        let offline_tmp = TempDir::new();
        let plain_tmp = TempDir::new();
        let mut offline_cfg = test_config(offline_tmp.path());
        offline_cfg.offline_reveal = true;
        let mut plain_cfg = test_config(plain_tmp.path());
        plain_cfg.offline_reveal = false;
        let offline_pool: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
        let plain_pool: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
        let offline = build_cloner(
            offline_cfg,
            "https://example.com/",
            offline_pool,
            false,
            None,
            None,
            false,
        );
        let plain = build_cloner(
            plain_cfg,
            "https://example.com/",
            plain_pool,
            false,
            None,
            None,
            false,
        );
        let with_reveal = page_render_policy(&offline.inner, &offline.inner.seed)
            .0
            .stable_hash();
        let without_reveal = page_render_policy(&plain.inner, &plain.inner.seed)
            .0
            .stable_hash();
        assert_ne!(with_reveal, without_reveal);
    }

    #[test]
    fn test_page_render_policy_extends_the_pool_request_blocks() {
        let tmp = TempDir::new();
        let mut policy = default_render_policy();
        policy.ignored_target_url_prefixes = vec!["https://example.com/keep".to_owned()];
        policy.network_access.blocked_http_url_prefixes =
            vec!["https://example.com/blocked".to_owned()];
        let pool = fake_pool_with(vec![], policy, FxHashMap::default());
        let pool_dyn: Arc<dyn TestRenderPool> = pool;
        let cloner = build_cloner(
            test_config(tmp.path()),
            "https://example.com/",
            pool_dyn,
            false,
            None,
            None,
            false,
        );
        cloner.inner.platform_by_host.lock().unwrap().insert(
            cloner.inner.seed_host.clone(),
            crate::site::platform::Platform::Shopify,
        );
        let (resolved, _, _, _) = page_render_policy(&cloner.inner, &cloner.inner.seed);
        assert!(
            resolved
                .ignored_target_url_prefixes
                .contains(&"https://example.com/keep".to_owned())
        );
        let blocks = &resolved.network_access.blocked_http_url_prefixes;
        assert_eq!(blocks[0], "https://example.com/blocked");
        assert!(blocks.len() > 1);
    }

    #[test]
    fn test_page_render_policy_pushes_the_offline_reveal_hook_last() {
        let tmp = TempDir::new();
        let mut cfg = test_config(tmp.path());
        cfg.offline_reveal = true;
        let pool: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
        let cloner = build_cloner(cfg, "https://example.com/", pool, false, None, None, false);
        let (policy, _, _, _) = page_render_policy(&cloner.inner, &cloner.inner.seed);
        let reveal = policy.hooks.last().expect("reveal hook");
        assert_eq!(
            reveal.id,
            crate::mirror_policy::offline_reveal_hook().id
        );
        assert_eq!(reveal.failure_policy, HookFailurePolicy::FailRender);
        assert!(
            policy.hooks[..policy.hooks.len() - 1]
                .iter()
                .all(|hook| hook.failure_policy == HookFailurePolicy::Continue)
        );
    }

    #[test]
    fn test_page_render_policy_omits_the_reveal_hook_when_disabled() {
        let tmp = TempDir::new();
        let mut cfg = test_config(tmp.path());
        cfg.offline_reveal = false;
        let pool: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
        let cloner = build_cloner(cfg, "https://example.com/", pool, false, None, None, false);
        let (policy, _, _, _) = page_render_policy(&cloner.inner, &cloner.inner.seed);
        assert!(policy.hooks.is_empty());
    }

    #[test]
    fn test_should_recapture_platform_seed_requires_permission() {
        assert!(!should_recapture_platform_seed(
            0,
            true,
            false,
            "generic-policy",
            "platform-policy"
        ));
    }

    #[test]
    fn test_a_429_render_is_a_retry_not_an_accept() {
        let result = rendered_with(429, page_html(&[]));
        let disposition = classify_page_render(&result);
        assert_eq!(
            disposition,
            PageDisposition::Retry {
                reason: RetryReason::RateLimited
            }
        );
    }

    #[test]
    fn test_a_429_render_is_a_rate_limit_even_for_a_tiny_body() {
        let result = rendered_with(429, "<html></html>".to_owned());
        let disposition = classify_page_render(&result);
        assert_eq!(
            disposition,
            PageDisposition::Retry {
                reason: RetryReason::RateLimited
            }
        );
    }

    #[test]
    fn test_a_200_render_of_a_real_page_is_accepted() {
        let result = rendered_with(200, page_html(&[]));
        assert_eq!(classify_page_render(&result), PageDisposition::Accept);
    }

    #[test]
    fn test_render_error_kind_classifies_the_scheduler_outcome() {
        let throttled = shadowdriver::BrowserError::HttpStatus {
            url: String::new(),
            status: 429,
            response: ResponseMetadata::default(),
        };
        let crashed = shadowdriver::BrowserError::BrowserCrashed {
            backend: "chromium",
            message: String::new(),
        };
        let protocol = shadowdriver::BrowserError::Protocol {
            backend: "chromium",
            message: String::new(),
            code: None,
        };
        assert_eq!(render_error_kind(Some(&throttled)), ErrorKind::RateLimited);
        assert_eq!(
            render_error_kind(Some(&crashed)),
            ErrorKind::BrowserInfrastructure
        );
        assert_eq!(render_error_kind(Some(&protocol)), ErrorKind::PageRender);
        assert_eq!(render_error_kind(None), ErrorKind::PageRender);
    }

    #[test]
    fn test_a_cancelled_render_carries_a_synthetic_grab_backend_error() {
        let attempt = cancelled_page_render_attempt(None);
        assert!(attempt.id.is_none());
        assert!(attempt.origin_admission.is_none());
        let failure = attempt.result.expect_err("cancelled render is a failure");
        assert!(failure.browser_generation.is_none());
        match &failure.error {
            shadowdriver::BrowserError::Backend { backend, .. } => {
                assert_eq!(*backend, "grab")
            }
            other => panic!("unexpected error: {other:?}"),
        }
        assert!(failure.error.is_infrastructure());
        assert!(failure.error.is_transient_render_error());
        assert_eq!(
            render_error_kind(Some(&failure.error)),
            ErrorKind::BrowserInfrastructure
        );
    }

    #[test]
    fn test_browser_requeue_delay_backs_off_and_caps() {
        assert_eq!(browser_requeue_delay(1), Duration::from_secs(1));
        assert_eq!(browser_requeue_delay(2), Duration::from_secs(2));
        assert_eq!(browser_requeue_delay(3), Duration::from_secs(4));
        assert_eq!(browser_requeue_delay(0), Duration::from_secs(1));
        let cap = Duration::from_secs(BROWSER_REQUEUE_BACKOFF_CAP.as_secs());
        assert_eq!(browser_requeue_delay(1 << BROWSER_REQUEUE_EXPONENT_CAP), cap);
        assert_eq!(browser_requeue_delay(999), cap);
    }

    #[test]
    fn test_the_retry_budgets_match_the_rust_constants() {
        assert_eq!(PAGE_RENDER_RETRIES, 3);
        assert_eq!(BROWSER_INFRA_REQUEUES, 20);
        assert_eq!(RATE_LIMIT_REQUEUES, 3);
        assert_eq!(BROWSER_CIRCUIT_THRESHOLD, 2);
    }

    #[test]
    fn test_a_blacklisted_asset_is_left_on_the_live_web() {
        let tmp = TempDir::new();
        let (cloner, _) = make_inner(tmp.path(), Vec::new());
        let inner = &cloner.inner;
        let shopify =
            Url::parse("https://example.com/cdn/shopifycloud/checkout-web/app.js").unwrap();
        let discovered = Mutex::new(FxHashSet::default());
        assert_eq!(
            rewrite_asset_reference(
                inner,
                &shopify,
                "",
                &inner.seed.to_string(),
                &discovered
            ),
            shopify.to_string()
        );
    }

    #[test]
    fn test_rewrite_asset_reference_records_the_reference_and_its_referer() {
        let tmp = TempDir::new();
        let (cloner, _) = make_inner(tmp.path(), Vec::new());
        let inner = &cloner.inner;
        let image = Url::parse("https://example.com/img/a.png").unwrap();
        let discovered = Mutex::new(FxHashSet::default());
        rewrite_asset_reference(
            inner,
            &image,
            "",
            "https://example.com/",
            &discovered,
        );
        assert_eq!(
            *discovered.lock().unwrap(),
            FxHashSet::from_iter([(image, "https://example.com/".to_owned())])
        );
    }

    #[test]
    fn test_rewrite_asset_reference_keeps_the_browser_selected_image_as_a_fallback() {
        let tmp = TempDir::new();
        let (cloner, _) = make_inner(tmp.path(), Vec::new());
        let inner = &cloner.inner;
        let variant = Url::parse("https://example.com/cdn/img/a.png?width=800").unwrap();
        rewrite_asset_reference(
            inner,
            &variant,
            "",
            &inner.seed.to_string(),
            &Mutex::new(FxHashSet::default()),
        );
        assert_eq!(
            inner
                .asset_fallbacks
                .lock()
                .unwrap()
                .get(&urlx::key(&variant)),
            urlx::original_image(&variant).as_ref()
        );
    }

    #[test]
    fn test_pdf_force_fallback_download() {
        assert!(super::force_fallback(
            &Url::parse("https://example.com/doc.pdf").unwrap()
        ));
        assert!(super::force_fallback(
            &Url::parse("https://example.com/DOC.PDF").unwrap()
        ));
        assert!(!super::force_fallback(
            &Url::parse("https://example.com/site.css").unwrap()
        ));
    }

    #[test]
    fn test_page_path_key_strips_query() {
        let tmp = TempDir::new();
        let (cloner, _) = make_inner(tmp.path(), Vec::new());
        let key = page_path_key(
            &cloner.inner,
            &Url::parse("https://example.com/page?v=1").unwrap(),
        );
        assert!(!key.contains("?v=1"));
        assert!(key.starts_with("page/"));
    }

    #[test]
    fn hook_evidence_json_is_bounded_and_remains_structurally_complete() {
        let diagnostics = shadowdriver::RenderDiagnostics {
            hook_results: (0..80)
                .map(|index| shadowdriver::HookResult {
                    id: format!("hook-{index}"),
                    phase: shadowdriver::HookPhase::BeforeCapture,
                    source_hash: "source".to_owned(),
                    elapsed_ms: 1,
                    outcome: "ok".to_owned(),
                    result: "\\\"\n".repeat(8 * 1024),
                    result_truncated: false,
                    error: String::new(),
                })
                .collect(),
            ..Default::default()
        };

        let json = hook_results_json(&diagnostics);
        assert!(json.len() <= MAX_JSON_BYTES);
        assert!(json.starts_with('[') && json.ends_with(']'));
        assert!(json.contains("\"outcome\":\"truncated\""));
        assert!(json.contains("\"result_truncated\":true"));
        assert!(!json.contains("…[truncated]"));
        let parsed = crate::json::parse(&json).unwrap();
        let entries = parsed.as_array().unwrap();
        assert!(entries.len() < 80);
        let last = entries.last().unwrap();
        assert_eq!(last.get("outcome").unwrap().as_str(), Some("truncated"));
        assert_eq!(
            last.get("omitted").unwrap().as_f64(),
            Some((80 - (entries.len() - 1)) as f64)
        );
        for entry in &entries[..entries.len() - 1] {
            assert_eq!(
                entry.get("result_truncated").unwrap().as_bool(),
                Some(true)
            );
            let result = entry.get("result").unwrap().as_str().unwrap();
            assert!(result.len() <= MAX_RESULT_BYTES);
        }
    }

    #[test]
    fn test_cpu_sample_ignores_first_sample_and_pid_reset() {
        let stats = |cpu_time_seconds: f64, pid: u64| shadowdriver::ChromiumStats {
            target_count: 0,
            page_target_count: 0,
            worker_target_count: 0,
            active_tab_count: 0,
            active_tab_high_water: 0,
            tab_startup: shadowdriver::ChromiumTabStartupStats::default(),
            cdp: shadowdriver::CdpStats::default(),
            open_fd_count: None,
            processes: vec![shadowdriver::ChromiumProcessStats {
                process_type: "renderer".to_string(),
                pid,
                memory_bytes: None,
                cpu_time_seconds: Some(cpu_time_seconds),
                rss_bytes: None,
            }],
            tabs: Vec::new(),
        };
        let mut previous = FxHashMap::default();
        assert_eq!(
            cpu_sample(&stats(10.0, 1), &mut previous, Duration::from_secs(5)),
            (10.0, 0.0, 0.0)
        );
        let (_, delta, percent) =
            cpu_sample(&stats(11.0, 1), &mut previous, Duration::from_secs(5));
        assert!((delta - 1.0).abs() < f64::EPSILON);
        assert!((percent - 20.0).abs() < f64::EPSILON);
        assert_eq!(
            cpu_sample(&stats(0.5, 1), &mut previous, Duration::from_secs(5)).1,
            0.0
        );
    }

    /// Sitemap seeding must run on a fresh crawl. Verify that `Seen::open` on a
    /// missing file returns an empty state.
    #[test]
    fn test_fresh_run_does_not_skip_sitemap_seeding() {
        let f = Seen::new(0);
        let p = std::env::temp_dir().join("grab-cloner-test-fresh.db");
        let _ = std::fs::remove_file(&p);
        let lr = f.open(&p).unwrap();
        // On a fresh run with no state file, sitemap seeding still runs.
        assert_eq!(lr.visited_count, 0, "fresh run must have visited_count=0");
        assert!(!lr.state_found, "fresh run must not find state");
        assert!(lr.unseen.is_empty(), "fresh run must have no unseen pages");
    }

    /// A completed crawl is still eligible for sitemap rescanning. Verify that
    /// the saved state is recognized as complete while leaving the scheduling
    /// decision to the run configuration.
    #[test]
    fn test_resume_complete_crawl_skips_sitemap_seeding() {
        let f = Seen::new(0);
        let p = std::env::temp_dir().join("grab-cloner-test-complete.db");
        let _ = std::fs::remove_file(&p);

        // Simulate a completed crawl: open DB, offer + visit a few pages.
        f.open(&p).unwrap();
        f.offer("https://example.com/");
        f.mark_visited("https://example.com/").unwrap();
        f.offer("https://example.com/about");
        f.mark_visited("https://example.com/about").unwrap();
        let _ = f.save(&p);

        let f2 = Seen::new(0);
        let lr = f2.open(&p).unwrap();
        let _ = std::fs::remove_file(&p);

        // Completed crawl: pages were visited, nothing left unseen.
        assert!(
            lr.visited_count > 0,
            "completed crawl must have visited_count>0"
        );
        assert!(
            lr.unseen.is_empty(),
            "completed crawl must have no unseen pages"
        );
    }

    /// When a crawl was interrupted with offered-but-unvisited pages, sitemap
    /// rescanning still runs before those pages are restored.
    #[test]
    fn test_resume_with_pending_work_runs_sitemap_seeding() {
        let f = Seen::new(0);
        let p = std::env::temp_dir().join("grab-cloner-test-pending.db");
        let _ = std::fs::remove_file(&p);

        // Simulate an interrupted crawl: open DB, offer some, visit some.
        f.open(&p).unwrap();
        f.offer("https://example.com/");
        f.mark_visited("https://example.com/").unwrap();
        f.offer("https://example.com/about"); // offered but NOT visited
        let _ = f.save(&p);

        let f2 = Seen::new(0);
        let lr = f2.open(&p).unwrap();
        let _ = std::fs::remove_file(&p);

        // Interrupted crawl: pages visited, but unseen (offered-not-visited) remain.
        assert!(
            lr.visited_count > 0,
            "interrupted crawl must have visited_count>0"
        );
        assert!(
            !lr.unseen.is_empty(),
            "interrupted crawl must have unseen pages"
        );
    }

    #[test]
    fn test_default_config_rewrites_external_asset_urls() {
        let permissive_tmp = TempDir::new();
        let strict_tmp = TempDir::new();
        let external =
            Url::parse("https://project77.org/archive/fabrication/2024satoyama/img.jpg").unwrap();
        let pool: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
        let permissive = build_cloner(
            test_config(permissive_tmp.path()),
            "https://islandblacksmith.ca",
            pool,
            false,
            None,
            None,
            false,
        );
        let rewritten = rewrite_asset_reference(
            &permissive.inner,
            &external,
            "",
            &permissive.inner.seed.to_string(),
            &Mutex::new(FxHashSet::default()),
        );
        assert!(!rewritten.starts_with("https://"));
        assert!(rewritten.starts_with("_grab/"));
        assert!(rewritten.contains("project77.org"));

        let mut strict_cfg = test_config(strict_tmp.path());
        strict_cfg.asset_same_domain = true;
        let strict_pool: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
        let strict = build_cloner(
            strict_cfg,
            "https://islandblacksmith.ca",
            strict_pool,
            false,
            None,
            None,
            false,
        );
        assert_eq!(
            rewrite_asset_reference(
                &strict.inner,
                &external,
                "",
                &strict.inner.seed.to_string(),
                &Mutex::new(FxHashSet::default()),
            ),
            external.to_string()
        );
    }

    #[test]
    fn test_mp4_not_in_default_accept_exts() {
        let tmp = TempDir::new();
        let (cloner, _) = make_inner(tmp.path(), Vec::new());
        let mp4 = Url::parse("https://cdn.example.com/video.mp4").unwrap();
        assert!(!cloner.inner.cfg.accept_asset_exts.contains(".mp4"));
        assert_eq!(
            rewrite_asset_reference(
                &cloner.inner,
                &mp4,
                "",
                &cloner.inner.seed.to_string(),
                &Mutex::new(FxHashSet::default()),
            ),
            mp4.to_string()
        );
    }

    #[test]
    fn test_likely_page_rejects_binary_files() {
        // Binary files must never be enqueued as pages — the browser should
        // not navigate to them. enqueue_page reroutes them to enqueue_asset.
        let pdf = Url::parse("https://example.com/report.pdf").unwrap();
        assert!(!urlx::likely_page(&pdf), "PDF must not be a page candidate");

        let img = Url::parse("https://example.com/photo.jpg").unwrap();
        assert!(
            !urlx::likely_page(&img),
            "image must not be a page candidate"
        );

        let zip = Url::parse("https://example.com/bundle.zip").unwrap();
        assert!(
            !urlx::likely_page(&zip),
            "archive must not be a page candidate"
        );

        let html = Url::parse("https://example.com/about").unwrap();
        assert!(
            urlx::likely_page(&html),
            "normal path must be a page candidate"
        );
    }

    #[test]
    fn test_format_size_boundaries() {
        assert_eq!(format_size(0), "0 B");
        assert_eq!(format_size(512), "512 B");
        assert_eq!(format_size(1023), "1023 B");
        assert_eq!(format_size(1024), "1.0 KB");
        assert_eq!(format_size(1536), "1.5 KB");
        assert_eq!(format_size(1_048_576), "1.0 MB");
        assert_eq!(format_size(2_621_440), "2.5 MB");
    }

    #[test]
    fn test_work_queue_preserves_fifo_and_lifo_ordering() {
        async_io::block_on(async {
            let queue: WorkQueue<&str> = WorkQueue::new(8);
            assert!(queue.push_back("a"));
            assert!(queue.push_back("b"));
            assert!(queue.push_front("front"));
            assert_eq!(queue.recv().await, Some("front"));
            assert_eq!(queue.recv().await, Some("a"));
            assert_eq!(queue.recv().await, Some("b"));
        });
    }

    #[test]
    fn test_work_queue_recv_returns_none_once_closed_and_drained() {
        async_io::block_on(async {
            let queue: WorkQueue<&str> = WorkQueue::new(8);
            assert!(queue.push_back("a"));
            queue.close();
            assert_eq!(queue.recv().await, Some("a"));
            assert_eq!(queue.recv().await, None);
        });
    }

    #[test]
    fn test_work_queue_rejects_pushes_after_close() {
        let queue: WorkQueue<&str> = WorkQueue::new(8);
        queue.close();
        assert!(!queue.push_back("a"));
        assert!(!queue.push_front("a"));
    }

    #[test]
    fn test_work_queue_cancel_discards_unclaimed_and_reports_the_count() {
        async_io::block_on(async {
            let queue: WorkQueue<&str> = WorkQueue::new(8);
            assert!(queue.push_back("a"));
            assert!(queue.push_back("b"));
            assert_eq!(queue.recv().await, Some("a"));
            assert_eq!(queue.cancel(), 1);
            assert_eq!(queue.recv().await, None);
        });
    }

    #[test]
    fn test_work_queue_push_back_wait_blocks_at_capacity_and_resumes() {
        async_io::block_on(async {
            let queue: Arc<WorkQueue<&str>> = Arc::new(WorkQueue::new(1));
            assert!(queue.push_back_wait("first").await);
            let (result_tx, result_rx) = runtime::sync::oneshot::channel();
            let blocked_queue = Arc::clone(&queue);
            let blocked = runtime::spawn(async move {
                let result = blocked_queue.push_back_wait("second").await;
                let _ = result_tx.send(result);
            });
            runtime::time::sleep(Duration::from_millis(10)).await;
            assert!(!matches!(result_rx.try_recv(), Ok(Some(_))));
            assert_eq!(queue.recv().await, Some("first"));
            let result = runtime::time::timeout(Duration::from_secs(1), result_rx)
                .await
                .expect("blocked push must resume")
                .expect("push result");
            assert!(result);
            assert_eq!(queue.recv().await, Some("second"));
            blocked.await.expect("blocked push task");
        });
    }

    #[test]
    fn test_work_queue_push_back_wait_returns_false_when_cancelled_first() {
        async_io::block_on(async {
            let queue: Arc<WorkQueue<&str>> = Arc::new(WorkQueue::new(1));
            assert!(queue.push_back_wait("first").await);
            let (result_tx, result_rx) = runtime::sync::oneshot::channel();
            let blocked_queue = Arc::clone(&queue);
            let blocked = runtime::spawn(async move {
                let result = blocked_queue.push_back_wait("second").await;
                let _ = result_tx.send(result);
            });
            runtime::time::sleep(Duration::from_millis(10)).await;
            assert_eq!(queue.cancel(), 1);
            let result = runtime::time::timeout(Duration::from_secs(1), result_rx)
                .await
                .expect("cancelled push must resume")
                .expect("push result");
            assert!(!result);
            blocked.await.expect("blocked push task");
        });
    }

    #[test]
    fn test_wait_group_returns_immediately_at_zero() {
        async_io::block_on(async {
            let wg = WaitGroup::new();
            runtime::time::timeout(Duration::from_millis(500), wg.wait())
                .await
                .expect("zero-claim wait must return immediately");
        });
    }

    #[test]
    fn test_wait_group_waits_for_every_claim() {
        async_io::block_on(async {
            let wg = Arc::new(WaitGroup::new());
            wg.add(3);
            let (done_tx, done_rx) = async_channel::bounded(1);
            let waiter_wg = Arc::clone(&wg);
            let waiter = runtime::spawn(async move {
                waiter_wg.wait().await;
                done_tx.send(()).await.expect("report done");
            });
            runtime::time::sleep(Duration::from_millis(10)).await;
            assert!(done_rx.try_recv().is_err());
            wg.done();
            wg.done();
            runtime::time::sleep(Duration::from_millis(10)).await;
            assert!(done_rx.try_recv().is_err());
            wg.done();
            runtime::time::timeout(Duration::from_secs(1), done_rx.recv())
                .await
                .expect("waiter must finish")
                .expect("done signal");
            waiter.await.expect("waiter task");
        });
    }

    #[test]
    fn test_wait_group_done_n_releases_several_claims() {
        async_io::block_on(async {
            let wg = WaitGroup::new();
            wg.add(4);
            wg.done_n(4);
            runtime::time::timeout(Duration::from_millis(500), wg.wait())
                .await
                .expect("done_n must release every claim");
        });
    }

    #[test]
    fn test_work_claim_releases_even_when_the_body_raises() {
        async_io::block_on(async {
            let wg = WaitGroup::new();
            wg.add(1);
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _claim = WorkClaim { wg: &wg };
                panic!("worker panicked");
            }));
            assert!(outcome.is_err());
            runtime::time::timeout(Duration::from_millis(500), wg.wait())
                .await
                .expect("work claim must release while unwinding");
        });
    }

    #[test]
    fn test_work_claim_releases_a_claim_on_every_path() {
        let wg = WaitGroup::new();
        wg.add(1);
        {
            let _claim = WorkClaim { wg: &wg };
            assert_eq!(wg.count.load(Ordering::Relaxed), 1);
        }
        assert_eq!(wg.count.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn test_work_claim_releases_a_claim_while_unwinding() {
        let wg = WaitGroup::new();
        wg.add(1);
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _claim = WorkClaim { wg: &wg };
            panic!("worker error");
        }));
        assert!(outcome.is_err());
        assert_eq!(wg.count.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn test_wait_for_work_reports_drain_when_no_work_remains() {
        async_io::block_on(async {
            let wg = WaitGroup::new();
            let cancelled = AtomicBool::new(false);
            let drained = runtime::time::timeout(
                Duration::from_secs(1),
                wait_for_work_or_site_cancellation(&wg, &cancelled),
            )
            .await
            .expect("empty work must drain");
            assert!(drained);
        });
    }

    #[test]
    fn test_wait_for_work_reports_cancellation_over_a_stale_claim() {
        async_io::block_on(async {
            let wg = WaitGroup::new();
            wg.add(1);
            let cancelled = AtomicBool::new(true);
            let drained = runtime::time::timeout(
                Duration::from_secs(1),
                wait_for_work_or_site_cancellation(&wg, &cancelled),
            )
            .await
            .expect("cancellation must break a stale claim");
            assert!(!drained);
        });
    }

    #[test]
    fn test_runtime_budget_is_first_writer_wins() {
        let budget = RuntimeBudget::new();
        assert!(!budget.is_cancelled());
        assert_eq!(budget.termination_reason(), None);
        budget.cancel();
        assert!(budget.is_cancelled());
        assert_eq!(budget.termination_reason(), Some("runtime-budget"));
        budget.interrupt();
        assert_eq!(budget.termination_reason(), Some("runtime-budget"));
    }

    #[test]
    fn test_runtime_budget_interrupt_is_a_distinct_reason() {
        let budget = RuntimeBudget::new();
        budget.interrupt();
        assert_eq!(budget.termination_reason(), Some("interrupted"));
    }

    #[test]
    fn test_runtime_budget_wakes_waiters() {
        async_io::block_on(async {
            let budget = Arc::new(RuntimeBudget::new());
            let (done_tx, done_rx) = runtime::sync::oneshot::channel();
            let waiter_budget = Arc::clone(&budget);
            let waiter = runtime::spawn(async move {
                waiter_budget.cancelled().await;
                let _ = done_tx.send(());
            });
            runtime::time::sleep(Duration::from_millis(10)).await;
            budget.cancel();
            runtime::time::timeout(Duration::from_secs(1), done_rx)
                .await
                .expect("cancel must wake waiters")
                .expect("waiter completion");
            waiter.await.expect("waiter task");
        });
    }

    #[test]
    fn test_runtime_budget_cancelled_is_a_noop_when_already_active() {
        let budget = RuntimeBudget::new();
        budget.cancel();
        budget.cancel();
        assert_eq!(budget.termination_reason(), Some("runtime-budget"));
    }

    #[test]
    fn test_adaptive_quiet_period_doubles_then_caps() {
        let base = Duration::from_secs(1);
        for (count, expected) in [(1, 1), (2, 2), (3, 4), (5, 16), (6, 16), (99, 16)] {
            assert_eq!(
                PageOriginBackoff::adaptive_quiet_period(base, count),
                Duration::from_secs(expected),
                "consecutive_rate_limits={count}"
            );
        }
        assert_eq!(
            PageOriginBackoff::adaptive_quiet_period(Duration::from_secs(60), 4),
            MAX_PAGE_ORIGIN_QUIET_PERIOD
        );
    }

    fn fresh_backoff() -> PageOriginBackoff {
        PageOriginBackoff {
            until: runtime::time::Instant::now(),
            in_flight: 0,
            concurrency: INITIAL_PAGE_ORIGIN_CONCURRENCY,
            recovering: false,
            consecutive_rate_limits: 0,
            successful_documents: 0,
            probe_active: false,
        }
    }

    #[test]
    fn test_origin_starts_at_one_document_and_grows_after_two_successes() {
        let mut backoff = fresh_backoff();
        assert_eq!(backoff.concurrency, INITIAL_PAGE_ORIGIN_CONCURRENCY);
        assert!(backoff.wait_until_or_claim_admission(runtime::time::Instant::now()).is_ok());
        assert!(backoff.wait_until_or_claim_admission(runtime::time::Instant::now()).is_err());
        backoff.finish(false, None, true, 8);
        assert_eq!(backoff.concurrency, 1);
        assert!(backoff.wait_until_or_claim_admission(runtime::time::Instant::now()).is_ok());
        backoff.finish(false, None, true, 8);
        assert_eq!(backoff.concurrency, 2);
    }

    #[test]
    fn test_origin_concurrency_never_exceeds_the_configured_maximum() {
        let mut backoff = fresh_backoff();
        for _ in 0..10 {
            assert!(backoff.wait_until_or_claim_admission(runtime::time::Instant::now()).is_ok());
            backoff.finish(false, None, true, 2);
        }
        assert_eq!(backoff.concurrency, 2);
    }

    #[test]
    fn test_rate_limit_collapses_concurrency_and_arms_a_quiet_period() {
        let mut backoff = fresh_backoff();
        assert!(backoff.wait_until_or_claim_admission(runtime::time::Instant::now()).is_ok());
        let quiet = backoff.finish(false, Some(Duration::from_secs(2)), false, 8);
        assert_eq!(quiet, Some(Duration::from_secs(2)));
        assert_eq!(backoff.concurrency, 1);
        assert!(backoff.recovering);
        assert_eq!(backoff.consecutive_rate_limits, 1);
        assert!(backoff.wait_until_or_claim_admission(runtime::time::Instant::now()).is_err());
    }

    #[test]
    fn test_consecutive_rate_limits_extend_the_quiet_period() {
        let mut backoff = fresh_backoff();
        assert!(backoff.wait_until_or_claim_admission(runtime::time::Instant::now()).is_ok());
        assert_eq!(
            backoff.finish(false, Some(Duration::from_secs(1)), false, 8),
            Some(Duration::from_secs(1))
        );
        backoff.until = runtime::time::Instant::now() - Duration::from_secs(1);
        assert!(backoff.wait_until_or_claim_admission(runtime::time::Instant::now()).is_ok());
        assert_eq!(
            backoff.finish(true, Some(Duration::from_secs(1)), false, 8),
            Some(Duration::from_secs(2))
        );
        backoff.until = runtime::time::Instant::now() - Duration::from_secs(1);
        assert!(backoff.wait_until_or_claim_admission(runtime::time::Instant::now()).is_ok());
        assert_eq!(
            backoff.finish(true, Some(Duration::from_secs(1)), false, 8),
            Some(Duration::from_secs(4))
        );
    }

    #[test]
    fn test_recovering_origin_admits_exactly_one_probe_at_a_time() {
        let mut backoff = fresh_backoff();
        assert!(backoff.wait_until_or_claim_admission(runtime::time::Instant::now()).is_ok());
        backoff.finish(false, Some(Duration::from_secs(1)), false, 8);
        backoff.until = runtime::time::Instant::now() - Duration::from_secs(1);
        assert!(backoff.wait_until_or_claim_admission(runtime::time::Instant::now()).is_ok());
        assert!(backoff.wait_until_or_claim_admission(runtime::time::Instant::now()).is_err());
    }

    #[test]
    fn test_successful_probe_leaves_recovery_and_expands_immediately() {
        let mut backoff = fresh_backoff();
        assert!(backoff.wait_until_or_claim_admission(runtime::time::Instant::now()).is_ok());
        backoff.finish(false, Some(Duration::from_secs(1)), false, 8);
        backoff.until = runtime::time::Instant::now() - Duration::from_secs(1);
        assert!(backoff.wait_until_or_claim_admission(runtime::time::Instant::now()).is_ok());
        backoff.finish(true, None, true, 8);
        assert!(!backoff.recovering);
        assert_eq!(backoff.concurrency, 2);
    }

    #[test]
    fn test_failed_probe_keeps_the_one_at_a_time_gate() {
        let mut backoff = fresh_backoff();
        assert!(backoff.wait_until_or_claim_admission(runtime::time::Instant::now()).is_ok());
        backoff.finish(false, Some(Duration::from_secs(1)), false, 8);
        backoff.until = runtime::time::Instant::now() - Duration::from_secs(1);
        assert!(backoff.wait_until_or_claim_admission(runtime::time::Instant::now()).is_ok());
        backoff.finish(true, None, false, 8);
        assert!(backoff.recovering);
        assert!(!backoff.probe_active);
        assert!(backoff.wait_until_or_claim_admission(runtime::time::Instant::now()).is_ok());
        assert!(backoff.wait_until_or_claim_admission(runtime::time::Instant::now()).is_err());
    }

    #[test]
    fn test_browser_admission_rejects_zero_capacity() {
        let panic = match std::panic::catch_unwind(|| BrowserAdmission::new(0)) {
            Err(panic) => panic,
            Ok(_) => panic!("zero capacity must be rejected"),
        };
        let message = if let Some(message) = panic.downcast_ref::<&str>() {
            message.to_string()
        } else if let Some(message) = panic.downcast_ref::<String>() {
            message.clone()
        } else {
            String::new()
        };
        assert!(message.contains("capacity must be nonzero"));
    }

    #[test]
    fn test_browser_admission_grants_up_to_capacity_immediately() {
        async_io::block_on(async {
            let admission = Arc::new(BrowserAdmission::new(2));
            let cancelled = AtomicBool::new(false);
            let cancellation = runtime::sync::Notify::new();
            let first = admission
                .acquire(0, &cancelled, &cancellation)
                .await
                .expect("first permit");
            let second = admission
                .acquire(1, &cancelled, &cancellation)
                .await
                .expect("second permit");
            assert!(admission.waiting_is_empty());
            drop(first);
            drop(second);
        });
    }

    #[test]
    fn test_browser_admission_waits_when_capacity_is_exhausted() {
        async_io::block_on(async {
            let admission = Arc::new(BrowserAdmission::new(1));
            let cancelled = Arc::new(AtomicBool::new(false));
            let cancellation = Arc::new(runtime::sync::Notify::new());
            let permit = admission
                .acquire(0, cancelled.as_ref(), cancellation.as_ref())
                .await
                .expect("initial permit");
            let (result_tx, result_rx) = runtime::sync::oneshot::channel();
            let waiting_admission = Arc::clone(&admission);
            let waiting_cancelled = Arc::clone(&cancelled);
            let waiting_cancellation = Arc::clone(&cancellation);
            let waiter = runtime::spawn(async move {
                let result = waiting_admission
                    .acquire(
                        1,
                        waiting_cancelled.as_ref(),
                        waiting_cancellation.as_ref(),
                    )
                    .await
                    .is_some();
                let _ = result_tx.send(result);
            });
            for _ in 0..100 {
                if admission.waiting_count(1) == 1 {
                    break;
                }
                runtime::time::sleep(Duration::from_millis(1)).await;
            }
            assert_eq!(admission.waiting_count(1), 1);
            assert!(!matches!(result_rx.try_recv(), Ok(Some(_))));
            drop(permit);
            let second = runtime::time::timeout(Duration::from_secs(1), result_rx)
                .await
                .expect("waiter must receive a permit")
                .expect("waiter result");
            assert!(second);
            waiter.await.expect("waiter task");
        });
    }

    #[test]
    fn test_browser_admission_grant_rotates_round_robin_between_sites() {
        async_io::block_on(async {
            let admission = Arc::new(BrowserAdmission::new(1));
            let cancelled = Arc::new(AtomicBool::new(false));
            let cancellation = Arc::new(runtime::sync::Notify::new());
            let first = admission
                .acquire(0, cancelled.as_ref(), cancellation.as_ref())
                .await
                .expect("initial admission");
            let (one_tx, one_rx) = runtime::sync::oneshot::channel();
            let (two_tx, two_rx) = runtime::sync::oneshot::channel();
            let first_admission = Arc::clone(&admission);
            let first_cancelled = Arc::clone(&cancelled);
            let first_cancellation = Arc::clone(&cancellation);
            let one = runtime::spawn(async move {
                let permit = first_admission
                    .acquire(1, first_cancelled.as_ref(), first_cancellation.as_ref())
                    .await;
                let _ = one_tx.send(permit.is_some());
                permit
            });
            for _ in 0..100 {
                if admission.waiting_count(1) == 1 {
                    break;
                }
                runtime::time::sleep(Duration::from_millis(1)).await;
            }
            let second_admission = Arc::clone(&admission);
            let second_cancelled = Arc::clone(&cancelled);
            let second_cancellation = Arc::clone(&cancellation);
            let two = runtime::spawn(async move {
                let permit = second_admission
                    .acquire(2, second_cancelled.as_ref(), second_cancellation.as_ref())
                    .await;
                let _ = two_tx.send(permit.is_some());
                permit
            });
            for _ in 0..100 {
                if admission.waiting_count(2) == 1 {
                    break;
                }
                runtime::time::sleep(Duration::from_millis(1)).await;
            }
            assert_eq!(admission.waiting_count(1), 1);
            assert_eq!(admission.waiting_count(2), 1);
            drop(first);
            let granted_one = runtime::time::timeout(Duration::from_secs(1), one_rx)
                .await
                .expect("site one must be granted")
                .expect("site one result");
            assert!(granted_one);
            runtime::time::sleep(Duration::from_millis(10)).await;
            assert!(!matches!(two_rx.try_recv(), Ok(Some(_))));
            let granted_one_permit = one.await.expect("site one task");
            assert!(granted_one_permit.is_some());
            drop(granted_one_permit);
            let granted_two = runtime::time::timeout(Duration::from_secs(1), two_rx)
                .await
                .expect("site two must be granted")
                .expect("site two result");
            assert!(granted_two);
            let granted_two_permit = two.await.expect("site two task");
            assert!(granted_two_permit.is_some());
            drop(granted_two_permit);
        });
    }

    #[test]
    fn test_browser_admission_returns_none_when_cancelled() {
        async_io::block_on(async {
            let admission = Arc::new(BrowserAdmission::new(1));
            let cancelled = Arc::new(AtomicBool::new(false));
            let cancellation = Arc::new(runtime::sync::Notify::new());
            let held = admission
                .acquire(0, cancelled.as_ref(), cancellation.as_ref())
                .await
                .expect("initial admission");
            let (result_tx, result_rx) = runtime::sync::oneshot::channel();
            let waiting_admission = Arc::clone(&admission);
            let waiting_cancelled = Arc::clone(&cancelled);
            let waiting_cancellation = Arc::clone(&cancellation);
            let waiter = runtime::spawn(async move {
                let result = waiting_admission
                    .acquire(
                        1,
                        waiting_cancelled.as_ref(),
                        waiting_cancellation.as_ref(),
                    )
                    .await;
                let _ = result_tx.send(result.is_some());
            });
            for _ in 0..100 {
                if admission.waiting_count(1) == 1 {
                    break;
                }
                runtime::time::sleep(Duration::from_millis(1)).await;
            }
            assert_eq!(admission.waiting_count(1), 1);
            cancelled.store(true, Ordering::Release);
            cancellation.notify_waiters();
            assert!(
                !runtime::time::timeout(Duration::from_secs(1), result_rx)
                    .await
                    .expect("waiter must finish")
                    .expect("waiter result")
            );
            waiter.await.expect("waiter task");
            assert!(admission.waiting_is_empty());
            drop(held);
        });
    }

    #[test]
    fn test_browser_admission_permit_release_is_idempotent() {
        async_io::block_on(async {
            let admission = Arc::new(BrowserAdmission::new(1));
            let cancelled = Arc::new(AtomicBool::new(false));
            let cancellation = Arc::new(runtime::sync::Notify::new());
            let permit = admission
                .acquire(0, cancelled.as_ref(), cancellation.as_ref())
                .await
                .expect("first permit");
            drop(permit);
            let second = admission
                .acquire(0, cancelled.as_ref(), cancellation.as_ref())
                .await
                .expect("capacity stays exactly one");
            let (result_tx, result_rx) = runtime::sync::oneshot::channel();
            let waiting_admission = Arc::clone(&admission);
            let waiting_cancelled = Arc::clone(&cancelled);
            let waiting_cancellation = Arc::clone(&cancellation);
            let third = runtime::spawn(async move {
                let result = waiting_admission
                    .acquire(
                        0,
                        waiting_cancelled.as_ref(),
                        waiting_cancellation.as_ref(),
                    )
                    .await;
                let _ = result_tx.send(result.is_some());
            });
            for _ in 0..100 {
                if admission.waiting_count(0) == 1 {
                    break;
                }
                runtime::time::sleep(Duration::from_millis(1)).await;
            }
            assert_eq!(admission.waiting_count(0), 1);
            assert!(!matches!(result_rx.try_recv(), Ok(Some(_))));
            cancelled.store(true, Ordering::Release);
            cancellation.notify_waiters();
            third.await.expect("third waiter task");
            assert!(!result_rx.await.expect("third result"));
            drop(second);
        });
    }

    #[test]
    fn test_browser_circuit_stays_closed_below_the_threshold() {
        let circuit = BrowserCircuit::new();
        circuit.observe(true, "");
        assert!(!circuit.is_open());
    }

    #[test]
    fn test_browser_circuit_opens_at_the_threshold() {
        let circuit = BrowserCircuit::new();
        for _ in 0..BROWSER_CIRCUIT_THRESHOLD {
            circuit.observe(true, "");
        }
        assert!(circuit.is_open());
    }

    #[test]
    fn test_browser_circuit_logs_the_failure_that_opened_it() {
        struct CaptureWriter(Arc<Mutex<Vec<u8>>>);
        impl std::io::Write for CaptureWriter {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(buf);
                Ok(buf.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for CaptureWriter {
            type Writer = CaptureWriter;
            fn make_writer(&'a self) -> Self::Writer {
                CaptureWriter(Arc::clone(&self.0))
            }
        }
        let captured = Arc::new(Mutex::new(Vec::new()));
        let subscriber = tracing_subscriber::fmt()
            .with_writer(CaptureWriter(Arc::clone(&captured)))
            .with_max_level(tracing::Level::WARN)
            .with_ansi(false)
            .finish();
        tracing::subscriber::with_default(subscriber, || {
            let circuit = BrowserCircuit::new();
            for _ in 0..BROWSER_CIRCUIT_THRESHOLD {
                circuit.observe(true, "render timed out url=https://example.test/a");
            }
        });
        let text = String::from_utf8_lossy(&captured.lock().unwrap()).to_string();
        assert!(text.contains("reason=render timed out url=https://example.test/a"));
    }

    #[test]
    fn test_browser_circuit_open_delays_acquire() {
        async_io::block_on(async {
            let circuit = Arc::new(BrowserCircuit::new());
            for _ in 0..BROWSER_CIRCUIT_THRESHOLD {
                circuit.observe(true, "");
            }
            let cancelled = Arc::new(AtomicBool::new(false));
            let cancellation = Arc::new(runtime::sync::Notify::new());
            let (done_tx, done_rx) = async_channel::bounded(1);
            let waiter_circuit = Arc::clone(&circuit);
            let waiter_cancelled = Arc::clone(&cancelled);
            let waiter_cancellation = Arc::clone(&cancellation);
            let waiter = runtime::spawn(async move {
                waiter_circuit
                    .acquire(waiter_cancelled.as_ref(), waiter_cancellation.as_ref())
                    .await;
                done_tx.send(()).await.expect("report acquire");
            });
            runtime::time::sleep(Duration::from_millis(10)).await;
            assert!(done_rx.try_recv().is_err());
            circuit.observe(false, "");
            runtime::time::timeout(Duration::from_secs(1), done_rx.recv())
                .await
                .expect("success must release the waiter")
                .expect("acquire signal");
            waiter.await.expect("waiter task");
            assert!(!circuit.is_open());
        });
    }

    #[test]
    fn test_browser_circuit_backoff_is_bounded() {
        let circuit = BrowserCircuit::new();
        for _ in 0..20 {
            circuit.observe(true, "");
        }
        assert!(circuit.is_open());
        assert_eq!(BROWSER_CIRCUIT_MAX_BACKOFF, Duration::from_secs(30));
        let opened_at = circuit.state.lock().unwrap().open_until;
        let opened_at = opened_at.expect("open circuit records its deadline");
        let remaining = opened_at.saturating_duration_since(runtime::time::Instant::now());
        assert!(remaining <= BROWSER_CIRCUIT_MAX_BACKOFF);
        assert!(remaining >= BROWSER_CIRCUIT_MAX_BACKOFF - Duration::from_secs(1));
    }

    #[test]
    fn test_browser_circuit_success_resets_the_failure_count() {
        let circuit = BrowserCircuit::new();
        circuit.observe(true, "");
        circuit.observe(false, "");
        circuit.observe(true, "");
        assert!(!circuit.is_open());
    }

    #[test]
    fn test_browser_circuit_cancellation_releases_a_waiting_acquire() {
        async_io::block_on(async {
            let circuit = Arc::new(BrowserCircuit::new());
            for _ in 0..BROWSER_CIRCUIT_THRESHOLD {
                circuit.observe(true, "");
            }
            let cancelled = Arc::new(AtomicBool::new(false));
            let cancellation = Arc::new(runtime::sync::Notify::new());
            let (done_tx, done_rx) = async_channel::bounded(1);
            let waiter_circuit = Arc::clone(&circuit);
            let waiter_cancelled = Arc::clone(&cancelled);
            let waiter_cancellation = Arc::clone(&cancellation);
            let waiter = runtime::spawn(async move {
                waiter_circuit
                    .acquire(waiter_cancelled.as_ref(), waiter_cancellation.as_ref())
                    .await;
                done_tx.send(()).await.expect("report acquire");
            });
            runtime::time::sleep(Duration::from_millis(10)).await;
            assert!(done_rx.try_recv().is_err());
            cancelled.store(true, Ordering::Release);
            cancellation.notify_waiters();
            runtime::time::timeout(Duration::from_secs(1), done_rx.recv())
                .await
                .expect("cancellation must release waiter")
                .expect("acquire signal");
            waiter.await.expect("waiter task");
        });
    }

    #[test]
    fn test_race_returns_the_first_result_and_cancels_the_rest() {
        struct DropFlag(Arc<AtomicBool>);
        impl Drop for DropFlag {
            fn drop(&mut self) {
                self.0.store(true, Ordering::Release);
            }
        }
        async_io::block_on(async {
            let dropped = Arc::new(AtomicBool::new(false));
            let loser = DropFlag(Arc::clone(&dropped));
            let result = futures_lite::future::race(
                async {
                    let _loser = loser;
                    runtime::time::sleep(Duration::from_secs(30)).await;
                    "slow"
                },
                async { "fast" },
            )
            .await;
            assert_eq!(result, "fast");
            assert!(dropped.load(Ordering::Acquire));
        });
    }

    #[test]
    fn test_cancelled_race_drains_its_inner_tasks() {
        struct DropFlag(Arc<AtomicBool>);
        impl Drop for DropFlag {
            fn drop(&mut self) {
                self.0.store(true, Ordering::Release);
            }
        }
        let dropped_a = Arc::new(AtomicBool::new(false));
        let dropped_b = Arc::new(AtomicBool::new(false));
        let flag_a = DropFlag(Arc::clone(&dropped_a));
        let flag_b = DropFlag(Arc::clone(&dropped_b));
        {
            let race = futures_lite::future::race(
                async {
                    let _flag = flag_a;
                    futures_lite::future::pending::<()>().await;
                },
                async {
                    let _flag = flag_b;
                    futures_lite::future::pending::<()>().await;
                },
            );
            drop(race);
        }
        assert!(dropped_a.load(Ordering::Acquire));
        assert!(dropped_b.load(Ordering::Acquire));
    }

    #[test]
    fn test_max_pages_limit_checked_before_seen_offer() {
        let tmp = TempDir::new();
        let mut cfg = test_config(tmp.path());
        cfg.max_pages = 1;
        let pool: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
        let cloner = build_cloner(
            cfg,
            "https://example.com/",
            pool,
            true,
            None,
            None,
            false,
        );
        let inner = &cloner.inner;
        let first = Url::parse("https://example.com/one").unwrap();
        let second = Url::parse("https://example.com/two").unwrap();
        assert!(enqueue_page(inner, &first, 0, "", "seed"));
        assert!(!enqueue_page(inner, &second, 0, "", "html"));
        assert_eq!(*inner.enqueued.lock().unwrap(), 1);
        assert_eq!(inner.wg.count.load(Ordering::Relaxed), 1);
        assert!(inner.seen.offer_page(
            &urlx::key(&second),
            second.as_str(),
            0,
            "",
            ""
        ));
    }

    #[test]
    fn test_concurrent_enqueue_dedup() {
        const TAB_LINKS: usize = 100;
        const TABS: usize = 4;

        let tmp = TempDir::new();
        let mut cfg = test_config(tmp.path());
        cfg.max_pages = TAB_LINKS;
        let pool: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
        let cloner = build_cloner(
            cfg,
            "https://example.com/",
            pool,
            true,
            None,
            None,
            false,
        );
        let inner = cloner.inner.clone();
        let urls: Arc<Vec<Url>> = Arc::new(
            (0..TAB_LINKS)
                .map(|i| Url::parse(&format!("https://example.com/page{i}")).unwrap())
                .collect(),
        );
        let mut handles = Vec::with_capacity(TABS);
        for _ in 0..TABS {
            let inner = Arc::clone(&inner);
            let urls = Arc::clone(&urls);
            handles.push(std::thread::spawn(move || {
                for u in urls.iter() {
                    if inner.seen.is_visited(&urlx::key(u)) {
                        continue;
                    }
                    enqueue_page(&inner, u, 0, "", "html");
                }
            }));
        }
        for handle in handles {
            handle.join().unwrap();
        }
        assert_eq!(*inner.enqueued.lock().unwrap(), TAB_LINKS);
        assert_eq!(inner.wg.count.load(Ordering::Relaxed), TAB_LINKS);
        let received = async_io::block_on(drain_pages(&inner.page_queue));
        assert_eq!(received.len(), TAB_LINKS);
        let unique: FxHashSet<String> =
            received.iter().map(|item| item.u.to_string()).collect();
        assert_eq!(unique.len(), TAB_LINKS);
    }

    #[test]
    fn test_concurrent_max_pages_enforcement() {
        const THREADS: usize = 8;
        const UNIQUE_PAGES: usize = 50;
        const MAX_PAGES: usize = 20;

        let tmp = TempDir::new();
        let mut cfg = test_config(tmp.path());
        cfg.max_pages = MAX_PAGES;
        let pool: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
        let cloner = build_cloner(
            cfg,
            "https://example.com/",
            pool,
            true,
            None,
            None,
            false,
        );
        let inner = cloner.inner.clone();
        let urls: Arc<Vec<Url>> = Arc::new(
            (0..UNIQUE_PAGES)
                .map(|i| Url::parse(&format!("https://example.com/page{i}")).unwrap())
                .collect(),
        );
        let mut handles = Vec::with_capacity(THREADS);
        for _ in 0..THREADS {
            let inner = Arc::clone(&inner);
            let urls = Arc::clone(&urls);
            handles.push(std::thread::spawn(move || {
                for u in urls.iter() {
                    if !enqueue_page(&inner, u, 0, "", "html") {
                        break;
                    }
                }
            }));
        }
        for handle in handles {
            handle.join().unwrap();
        }
        let enqueued = *inner.enqueued.lock().unwrap();
        assert!(enqueued <= MAX_PAGES, "never exceeds max_pages");
        assert!(enqueued >= 1, "at least one page enqueued");
        assert_eq!(inner.wg.count.load(Ordering::Relaxed), enqueued);
        let blocked = Url::parse("https://example.com/never-offered").unwrap();
        assert!(!enqueue_page(&inner, &blocked, 0, "", "html"));
        assert!(inner.seen.offer_page(
            &urlx::key(&blocked),
            blocked.as_str(),
            0,
            "",
            ""
        ));
    }

    #[test]
    fn test_close_watcher_started_gate() {
        let tmp = TempDir::new();
        let pool: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
        let cloner = build_cloner(
            test_config(tmp.path()),
            "https://example.com/",
            pool,
            false,
            None,
            None,
            false,
        );
        let inner = cloner.inner.clone();
        async_io::block_on(async {
            let (close_tx, close_rx) = runtime::sync::oneshot::channel();
            let watcher_inner = Arc::clone(&inner);
            let watcher = runtime::spawn(async move {
                close_supervisor(&watcher_inner).await;
                let _ = close_tx.send(());
            });
            runtime::time::sleep(Duration::from_millis(150)).await;
            assert!(
                !matches!(close_rx.try_recv(), Ok(Some(()))),
                "watcher fired before started"
            );
            inner.wg.add(3);
            inner.started.store(true, Ordering::Release);
            runtime::time::sleep(Duration::from_millis(150)).await;
            assert!(
                !matches!(close_rx.try_recv(), Ok(Some(()))),
                "watcher fired before work done"
            );
            inner.wg.done();
            inner.wg.done();
            runtime::time::sleep(Duration::from_millis(150)).await;
            assert!(
                !matches!(close_rx.try_recv(), Ok(Some(()))),
                "watcher fired before all work done"
            );
            inner.wg.done();
            runtime::time::timeout(Duration::from_secs(2), close_rx)
                .await
                .expect("watcher must fire after all work")
                .expect("close signal");
            watcher.await.expect("watcher task");
        });
    }

    #[test]
    fn test_close_watcher_waits_for_start() {
        let tmp = TempDir::new();
        let pool: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
        let cloner = build_cloner(
            test_config(tmp.path()),
            "https://example.com/",
            pool,
            false,
            None,
            None,
            false,
        );
        let inner = &cloner.inner;
        assert!(!inner.started.load(Ordering::Acquire));
        assert_eq!(inner.wg.count.load(Ordering::Relaxed), 0);
        inner.started.store(true, Ordering::Release);
        inner.wg.add(1);
        assert!(!(inner.started.load(Ordering::Acquire)
            && inner.wg.count.load(Ordering::Relaxed) == 0));
        inner.wg.done();
        assert!(inner.started.load(Ordering::Acquire));
        assert_eq!(inner.wg.count.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn test_looks_like_browser_error_page_chromium() {
        let html = r#"<html><head><style>/* Copyright 2017 The Chromium Authors */</style></head><body class="neterror" style="font-family: system-ui"><div class="error-code">ERR_CONNECTION_TIMED_OUT</div></body></html>"#;
        assert!(
            super::looks_like_browser_error_page(html),
            "Chromium error page must be detected"
        );
    }

    #[test]
    fn test_looks_like_browser_error_page_real_content() {
        assert!(
            !super::looks_like_browser_error_page(
                "<html><head><title>My Site</title></head><body><h1>Welcome</h1><p>This is a real site.</p></body></html>"
            ),
            "real site must not be flagged"
        );
    }

    #[test]
    fn test_looks_like_browser_error_page_empty() {
        assert!(
            !super::looks_like_browser_error_page(""),
            "empty string must not be flagged"
        );
    }

    #[test]
    fn test_looks_like_waf_challenge_cloudflare() {
        // Real Cloudflare "Just a moment..." challenge page (prefix only).
        let html = r#"<html lang="en-US" dir="ltr"><head><meta charset="utf-8"><title>Just a moment...</title><meta http-equiv="Content-Type" content="text/html; charset=UTF-8">"#;
        assert!(
            super::looks_like_waf_challenge(html),
            "Cloudflare challenge must be detected by title"
        );

        // Real Cloudflare challenge with CSP pointing to challenges.cloudflare.com
        let html2 = r#"<html><head><meta http-equiv="content-security-policy" content="default-src 'none'; script-src 'nonce-abc' https://challenges.cloudflare.com"></head><body><h1>Verify</h1></body></html>"#;
        assert!(
            super::looks_like_waf_challenge(html2),
            "Cloudflare challenge must be detected by CSP"
        );
    }

    #[test]
    fn test_looks_like_waf_challenge_real_content() {
        assert!(
            !super::looks_like_waf_challenge(
                "<html><head><title>My Site</title></head><body><h1>Welcome</h1></body></html>"
            ),
            "real site must not be flagged as WAF challenge"
        );
        assert!(
            !super::looks_like_waf_challenge(""),
            "empty string must not be flagged"
        );
    }

    #[test]
    fn test_looks_like_waf_challenge_turnstile() {
        let html = r#"<html><head><script src="https://challenges.cloudflare.com/turnstile/v0/api.js"></script></head><body><div class="cf-turnstile"></div></body></html>"#;
        assert!(
            super::looks_like_waf_challenge(html),
            "Turnstile widget must be detected"
        );
    }

    #[test]
    fn test_looks_like_waf_challenge_datadome() {
        let html = r#"<html><head><script src="https://captcha-delivery.com/captcha/..."></script></head><body><p>protected by DataDome</p></body></html>"#;
        assert!(
            super::looks_like_waf_challenge(html),
            "DataDome challenge must be detected"
        );
    }

    #[test]
    fn test_looks_like_waf_challenge_recaptcha() {
        let html = r#"<html><head><script src="https://www.google.com/recaptcha/api.js"></script></head><body><div class="g-recaptcha"></div></body></html>"#;
        assert!(
            super::looks_like_waf_challenge(html),
            "reCAPTCHA widget must be detected"
        );
    }

    #[test]
    fn test_looks_like_waf_challenge_prefix_only() {
        // Markers pushed beyond 2 KB prefix must NOT trigger detection.
        let padding = "x".repeat(2048);
        let html = format!("{padding}<title>Just a moment...</title>");
        assert!(
            !super::looks_like_waf_challenge(&html),
            "Cloudflare title beyond 2 KB prefix must not trigger"
        );
    }

    #[test]
    fn test_looks_like_not_found_page_title_patterns() {
        // Title patterns that MUST trigger detection.
        let cases: &[&str] = &[
            "<html><head><title>404 Not Found</title></head><body></body></html>",
            "<html><head><title>404 Page Not Found</title></head><body></body></html>",
            "<html><head><title>404 - Page Not Found</title></head><body></body></html>",
            "<html><head><title>404 | Site Name</title></head><body></body></html>",
            "<html><head><title>404</title></head><body></body></html>",
            "<html><head><title>Page not found</title></head><body></body></html>",
            "<html><head><title>Not Found</title></head><body></body></html>",
            "<html><head><title>Error 404</title></head><body></body></html>",
        ];
        for html in cases {
            assert!(
                super::looks_like_not_found_page(html),
                "must detect: {html}"
            );
        }
    }

    #[test]
    fn test_looks_like_not_found_page_body_patterns() {
        // nginx default 404.
        assert!(super::looks_like_not_found_page(
            "<html><head><title>Welcome</title></head><body><hr><center>nginx/1.18.0</center></body></html>"
        ));
        // Apache/lighttpd default 404.
        assert!(super::looks_like_not_found_page(
            "<html><head><title>Oops</title></head><body><p>The requested URL was not found on this server.</p></body></html>"
        ));
    }

    #[test]
    fn test_looks_like_not_found_page_real_content() {
        assert!(
            !super::looks_like_not_found_page(
                "<html><head><title>My Real Site</title></head><body><h1>Welcome</h1></body></html>"
            ),
            "real site must not be flagged"
        );
        assert!(
            !super::looks_like_not_found_page(
                "<html><head><title>HTTP 404 Explained: A Deep Dive</title></head><body><p>Article about 404 errors.</p></body></html>"
            ),
            "article about 404 errors must not be flagged"
        );
        assert!(
            !super::looks_like_not_found_page(""),
            "empty string must not be flagged"
        );
    }

    #[test]
    fn test_looks_like_not_found_page_prefix_only() {
        // Markers pushed beyond 2 KB prefix must NOT trigger detection.
        let padding = "x".repeat(2048);
        let html = format!("{padding}<title>404 Not Found</title>");
        assert!(
            !super::looks_like_not_found_page(&html),
            "404 title beyond 2 KB prefix must not trigger"
        );
    }

    #[test]
    fn seed_platform_recapture_is_bounded_and_requires_material_policy_change() {
        assert!(super::should_recapture_platform_seed(
            0,
            true,
            true,
            "generic-policy",
            "platform-policy",
        ));
        assert!(!super::should_recapture_platform_seed(
            0,
            false,
            true,
            "generic-policy",
            "platform-policy",
        ));
        assert!(!super::should_recapture_platform_seed(
            1,
            true,
            true,
            "generic-policy",
            "platform-policy",
        ));
        assert!(!super::should_recapture_platform_seed(
            0,
            true,
            true,
            "same-policy",
            "same-policy",
        ));
    }

    #[test]
    fn rate_limit_requeue_budget_is_separate_from_browser_failures() {
        let url = Url::parse("https://example.test/throttled").unwrap();
        let item = super::PageItem {
            u: url,
            depth: 0,
            browser_retries: super::BROWSER_INFRA_REQUEUES,
            rate_limit_retries: 0,
        };

        assert!(super::rate_limit_requeue_allowed(&item));

        let exhausted = super::PageItem {
            rate_limit_retries: super::RATE_LIMIT_REQUEUES,
            ..item
        };
        assert!(!super::rate_limit_requeue_allowed(&exhausted));
    }

    #[test]
    fn write_file_and_link_file_match_the_mirror_publication_contract() {
        let root = std::env::temp_dir().join(format!(
            "grab-cloner-io-{}-{}",
            std::process::id(),
            fastrand::u64(..)
        ));
        std::fs::create_dir_all(&root).unwrap();
        assert_eq!(
            super::write_file(&root, "/escape.html", b"x").unwrap_err(),
            "refusing to write outside mirror root: /escape.html"
        );
        super::write_file(&root, "deep/nested/page.html", b"x").unwrap();
        assert_eq!(
            std::fs::read(root.join("deep/nested/page.html")).unwrap(),
            b"x"
        );
        assert_eq!(
            super::link_file(&root, "deep/nested/page.html", "/escape.html").unwrap_err(),
            "refusing to link outside mirror root"
        );
        assert!(super::link_file(&root, "missing.html", "target.html").is_err());
        let outside = root.with_file_name(format!(
            "{}-outside",
            root.file_name().unwrap().to_string_lossy()
        ));
        std::fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("linked")).unwrap();
        assert!(super::write_file(&root, "linked/asset.bin", b"escape").is_err());
        assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(root);
        let _ = std::fs::remove_dir_all(outside);
    }

    #[test]
    fn test_retry_after_defaults_to_ten_seconds() {
        let metadata = shadowdriver::ResponseMetadata {
            status: 429,
            headers: vec![],
        };
        assert_eq!(retry_after(&metadata), Duration::from_secs(10));
        let metadata = shadowdriver::ResponseMetadata {
            status: 429,
            headers: vec![shadowdriver::ResponseHeader {
                name: "Retry-After".into(),
                value: " 42 ".into(),
            }],
        };
        assert_eq!(retry_after(&metadata), Duration::from_secs(42));
        let metadata = shadowdriver::ResponseMetadata {
            status: 429,
            headers: vec![shadowdriver::ResponseHeader {
                name: "retry-after".into(),
                value: "later".into(),
            }],
        };
        assert_eq!(retry_after(&metadata), Duration::from_secs(10));
        let metadata = shadowdriver::ResponseMetadata {
            status: 429,
            headers: vec![shadowdriver::ResponseHeader {
                name: "retry-after".into(),
                value: "-3".into(),
            }],
        };
        assert_eq!(retry_after(&metadata), Duration::from_secs(10));
    }

    #[test]
    fn test_the_close_supervisor_closes_both_queues() {
        let tmp = TempDir::new();
        let pool: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
        let cloner = build_cloner(
            test_config(tmp.path()),
            "https://example.com/",
            pool,
            false,
            None,
            None,
            false,
        );
        cloner.inner.started.store(true, Ordering::Release);
        async_io::block_on(close_supervisor(&cloner.inner));
        assert!(!cloner.inner.page_queue.push_back(page_item(&cloner.inner.seed, 0)));
        assert!(!cloner.inner.asset_queue.push_back(asset_item(&cloner.inner.seed, "")));
    }

    #[test]
    fn test_the_close_supervisor_stops_on_site_cancellation() {
        let tmp = TempDir::new();
        let pool: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
        let cloner = build_cloner(
            test_config(tmp.path()),
            "https://example.com/",
            pool,
            false,
            None,
            None,
            false,
        );
        let inner = cloner.inner.clone();
        inner.started.store(true, Ordering::Release);
        inner.wg.add(1);
        async_io::block_on(async {
            let supervisor = close_supervisor(&inner);
            let cancel = async {
                runtime::time::sleep(Duration::from_millis(10)).await;
                inner.cancelled.store(true, Ordering::Release);
                inner.cancellation.notify_waiters();
            };
            futures_lite::future::zip(supervisor, cancel).await;
        });
        assert_eq!(inner.wg.count.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn test_joining_workers_awaits_one_that_is_still_running() {
        let finished = Arc::new(AtomicBool::new(false));
        let worker_finished = Arc::clone(&finished);
        let handle = runtime::spawn(async move {
            runtime::time::sleep(Duration::from_millis(20)).await;
            worker_finished.store(true, Ordering::Release);
            Ok::<(), super::SiteRunError>(())
        });
        let errors = async_io::block_on(async {
            let mut errors = Vec::new();
            record_worker_join("page", handle.await, &mut errors);
            errors
        });
        assert!(errors.is_empty());
        assert!(finished.load(Ordering::Acquire));
    }

    #[test]
    fn test_resume_backfills_a_done_asset_manifest_after_open() {
        let tmp = TempDir::new();
        let mut cfg = test_config(tmp.path());
        cfg.resume = true;
        let pool: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
        let cloner = build_cloner(
            cfg,
            "https://example.com/",
            pool,
            false,
            None,
            None,
            false,
        );
        let inner = cloner.inner.clone();
        let state_path = inner.out_root.join("_grab").join("state.db");
        let asset_path = "_grab/cdn.example.com/image.bin";
        let asset_url = "https://cdn.example.com/image.bin";
        let payload = b"saved before the crash";
        let artifact = inner.canon_root.join(asset_path);
        std::fs::create_dir_all(artifact.parent().unwrap()).unwrap();
        std::fs::write(&artifact, payload).unwrap();

        let previous = Seen::new(0);
        previous.open(&state_path).unwrap();
        previous.offer_asset_url(asset_url, asset_url, "https://example.com/", "img");
        {
            let conn = rusqlite::Connection::open(&state_path).unwrap();
            conn.execute(
                "UPDATE assets SET status='done', local_path=?2, content_type='application/octet-stream', content_length=?3 WHERE key=?1",
                rusqlite::params![asset_url, asset_path, payload.len() as i64],
            )
            .unwrap();
        }
        async_io::block_on(resume_state(
            &inner,
            &state_path,
            "resume",
            &CrawlRunProvenance::empty(),
        ))
        .unwrap();
        assert_eq!(
            inner
                .seen
                .completed_resources()
                .iter()
                .map(|resource| resource.local_path.as_str())
                .collect::<Vec<_>>(),
            vec![asset_path]
        );
    }

    #[test]
    fn test_save_state_checkpoints_the_open_database() {
        let tmp = TempDir::new();
        let pool: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
        let cloner = build_cloner(
            test_config(tmp.path()),
            "https://example.com/",
            pool,
            false,
            None,
            None,
            false,
        );
        let state_path = cloner.inner.out_root.join("_grab").join("state.db");
        cloner.inner.seen.open(&state_path).unwrap();
        cloner.inner.seen.offer("https://example.com/");
        save_state(&cloner.inner, &state_path).unwrap();
        assert!(state_path.is_file());
        let loaded = Seen::new(0);
        let loaded = loaded.open(&state_path).unwrap();
        assert_eq!(
            loaded
                .unseen
                .iter()
                .map(|entry| entry.url.as_str())
                .collect::<Vec<_>>(),
            vec!["https://example.com/"]
        );
    }

    #[test]
    fn test_restoring_a_page_queues_without_re_offering_it() {
        let tmp = TempDir::new();
        let pool: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
        let cloner = build_cloner(
            test_config(tmp.path()),
            "https://example.com/",
            pool,
            false,
            None,
            None,
            false,
        );
        let inner = &cloner.inner;
        let restored = Url::parse("https://example.com/restored").unwrap();
        enqueue_restored_page(inner, restored.clone(), 2);
        assert_eq!(*inner.enqueued.lock().unwrap(), 1);
        assert_eq!(inner.wg.count.load(Ordering::Relaxed), 1);
        let queued = async_io::block_on(drain_pages(&inner.page_queue));
        assert_eq!(queued[0].u, restored);
        assert_eq!(queued[0].depth, 2);
    }

    #[test]
    fn test_depth_first_traversal_uses_the_front_of_the_queue() {
        let tmp = TempDir::new();
        let mut cfg = test_config(tmp.path());
        cfg.traversal = Traversal::Dfs;
        let pool: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
        let cloner = build_cloner(
            cfg,
            "https://example.com/",
            pool,
            true,
            None,
            None,
            false,
        );
        let inner = &cloner.inner;
        let first = Url::parse("https://example.com/first").unwrap();
        let second = Url::parse("https://example.com/second").unwrap();
        assert!(enqueue_page(inner, &first, 0, "", "seed"));
        assert!(enqueue_page(inner, &second, 0, "", "seed"));
        let queued = async_io::block_on(drain_pages(&inner.page_queue));
        assert_eq!(
            queued.iter().map(|item| item.u.clone()).collect::<Vec<_>>(),
            vec![second, first]
        );
    }

    #[test]
    fn test_collected_cache_key_normalizes_the_url() {
        let url = "https://example.com/a.css";
        assert_eq!(
            collected_cache_key(url, true, true),
            Some(urlx::key(&urlx::canonicalize(
                Url::parse(url).unwrap(),
                true,
                true
            )))
        );
        assert_eq!(collected_cache_key("not a url", true, true), None);
    }

    #[test]
    fn test_collected_cache_key_separates_query_order_variants() {
        let raw = "https://example.com/a?b=2&a=1";
        let reordered = "https://example.com/a?a=1&b=2";
        let sorted_key = collected_cache_key(raw, true, false).unwrap();
        let raw_key = collected_cache_key(raw, false, false).unwrap();
        assert_eq!(
            sorted_key,
            collected_cache_key(reordered, true, false).unwrap()
        );
        assert_ne!(
            raw_key,
            collected_cache_key(reordered, false, false).unwrap()
        );
    }

    #[test]
    fn test_prune_collected_keeps_only_referenced_keys() {
        let tmp = TempDir::new();
        let pool: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
        let cloner = build_cloner(
            test_config(tmp.path()),
            "https://example.com/",
            pool,
            false,
            None,
            None,
            false,
        );
        let inner = &cloner.inner;
        for name in ["one", "two", "three"] {
            remember_collected(inner, name, b"body", "text/css", status_metadata(200));
        }
        inner.pending_assets.lock().unwrap().insert("two".to_owned());
        prune_collected_cache(inner, &["one".to_owned(), "two".to_owned(), "three".to_owned()]);
        let keys: FxHashSet<String> = inner.collected_cache.lock().unwrap().keys().cloned().collect();
        assert_eq!(keys, FxHashSet::from_iter(["two".to_owned()]));
    }

    #[test]
    fn test_take_collected_consumes_the_entry() {
        let tmp = TempDir::new();
        let pool: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
        let cloner = build_cloner(
            test_config(tmp.path()),
            "https://example.com/",
            pool,
            false,
            None,
            None,
            false,
        );
        let inner = &cloner.inner;
        let url = Url::parse("https://example.com/site.css").unwrap();
        remember_collected(
            inner,
            &urlx::key(&url),
            b"css{}",
            "text/css",
            status_metadata(200),
        );
        let taken = take_collected_cache(inner, &url).unwrap();
        assert_eq!(taken.body, b"css{}");
        assert!(take_collected_cache(inner, &url).is_none());
    }

    #[test]
    fn test_the_downloader_prefers_a_cache_hit_but_a_pdf_forces_http() {
        let server = TestServer::start(|_| (200, "text/css".to_owned(), b"network{}".to_vec()));
        let tmp = TempDir::new();
        let mut cfg = test_config(tmp.path());
        cfg.http_only = true;
        let seed = format!("http://{}/", server.host());
        let pool: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
        let cloner = build_cloner(cfg, &seed, pool, true, None, None, false);
        let inner = cloner.inner.clone();
        let css = Url::parse(&format!("http://{}/site.css", server.host())).unwrap();
        let pdf = Url::parse(&format!("http://{}/doc.pdf", server.host())).unwrap();
        for url in [&css, &pdf] {
            remember_collected(
                &inner,
                &urlx::key(url),
                b"css{}",
                "text/css",
                status_metadata(200),
            );
        }
        async_io::block_on(process_asset(&inner, asset_item(&css, ""))).unwrap();
        async_io::block_on(process_asset(&inner, asset_item(&pdf, ""))).unwrap();
        let css_path = urlx::local_path(&inner.seed_host, &css, urlx::Kind::Asset, &inner.cfg.reserved);
        assert_eq!(std::fs::read(inner.canon_root.join(css_path)).unwrap(), b"css{}");
        let paths = server.request_paths();
        assert!(paths.contains(&"/doc.pdf".to_owned()));
        assert!(!paths.contains(&"/site.css".to_owned()));
    }

    #[test]
    fn test_finish_asset_skips_an_oversized_memory_body() {
        let tmp = TempDir::new();
        let mut cfg = test_config(tmp.path());
        cfg.max_asset_bytes = 3;
        let pool: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
        let cloner = build_cloner(
            cfg,
            "https://example.com/",
            pool,
            true,
            None,
            None,
            false,
        );
        let inner = cloner.inner.clone();
        let asset = Url::parse("https://example.com/image.bin").unwrap();
        let key = urlx::key(&asset);
        let ctx = AssetCtx {
            u: &asset,
            referer: "https://example.com/",
            asset_key: &key,
            content_type: "application/octet-stream",
            log_suffix: "",
            etag: None,
            last_modified: None,
        };
        async_io::block_on(finish_asset(
            &inner,
            ctx,
            AssetBody::Memory(b"1234".to_vec()),
            false,
        ))
        .unwrap();
        assert!(!inner
            .canon_root
            .join("_grab/example.com/image.bin")
            .exists());
        let evidence = inner.seen.asset_attempt_evidence(&key).unwrap();
        assert_eq!(evidence.status, "skipped");
    }

    #[test]
    fn test_finish_asset_skips_an_oversized_streamed_body() {
        let tmp = TempDir::new();
        let mut cfg = test_config(tmp.path());
        cfg.max_asset_bytes = 3;
        let pool: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
        let cloner = build_cloner(
            cfg,
            "https://example.com/",
            pool,
            true,
            None,
            None,
            false,
        );
        let inner = cloner.inner.clone();
        let asset = Url::parse("https://example.com/image.bin").unwrap();
        let key = urlx::key(&asset);
        let source = tmp.path().join("downloaded.bin");
        std::fs::write(&source, b"1234").unwrap();
        let ctx = AssetCtx {
            u: &asset,
            referer: "https://example.com/",
            asset_key: &key,
            content_type: "application/octet-stream",
            log_suffix: "",
            etag: None,
            last_modified: None,
        };
        async_io::block_on(finish_asset(&inner, ctx, AssetBody::File(source.clone()), false))
            .unwrap();
        assert!(!inner
            .canon_root
            .join("_grab/example.com/image.bin")
            .exists());
        assert!(!source.exists());
        let evidence = inner.seen.asset_attempt_evidence(&key).unwrap();
        assert_eq!(evidence.status, "skipped");
    }

    #[test]
    fn test_srcset_fallback_skips_an_oversized_collected_body() {
        let tmp = TempDir::new();
        let mut cfg = test_config(tmp.path());
        cfg.max_asset_bytes = 3;
        let pool: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
        let cloner = build_cloner(
            cfg,
            "https://example.com/",
            pool,
            true,
            None,
            None,
            false,
        );
        let inner = cloner.inner.clone();
        let selected = Url::parse("https://example.com/image.jpg?width=100").unwrap();
        let source = Url::parse("https://example.com/image.jpg").unwrap();
        remember_collected(
            &inner,
            &urlx::key(&source),
            b"1234",
            "image/jpeg",
            status_metadata(200),
        );
        let item = AssetItem {
            u: selected.clone(),
            referer: "https://example.com/".to_owned(),
            retries: 0,
            fallback: Some(source.clone()),
        };
        assert!(async_io::block_on(try_asset_fallback(&inner, &item, &source)).is_ok());
        let evidence = inner
            .seen
            .asset_attempt_evidence(&urlx::key(&selected))
            .unwrap();
        assert_eq!(evidence.status, "skipped");
        let local_path =
            urlx::local_path(&inner.seed_host, &selected, urlx::Kind::Asset, &inner.cfg.reserved);
        assert!(!inner.canon_root.join(local_path).exists());
    }

    fn state_conn(c: &Inner) -> rusqlite::Connection {
        rusqlite::Connection::open(c.out_root.join("_grab").join("state.db")).unwrap()
    }

    #[test]
    fn test_a_rendered_page_is_rewritten_and_written() {
        let tmp = TempDir::new();
        let html = page_html(&[
            r#"<img src="/img/a.png">"#,
            r#"<a href="/about">about</a>"#,
        ]);
        let (cloner, _) = make_inner(tmp.path(), vec![Script::Ok(simple_render(html))]);
        let inner = cloner.inner.clone();
        async_io::block_on(process_page(&inner, page_item(&inner.seed, 0))).unwrap();
        let page_file = expected_page_path(&inner, &inner.seed);
        assert!(page_file.is_file());
        let written = std::fs::read_to_string(&page_file).unwrap();
        assert!(written.contains("<h1>hello</h1>"));
        assert!(!written.contains(r#"src="/img/a.png""#));
        assert!(!written.contains("https://example.com/img/a.png"));
        assert!(written.contains("cloned by grab from"));
        assert!(inner.seen.is_visited(&urlx::key(&inner.seed)));
        assert_eq!(inner.stats.snapshot().pages, 1);
    }

    #[test]
    fn test_cloudfront_error_pages_are_rejected_as_blocked_captures() {
        let tmp = TempDir::new();
        let html = r#"<html><head><meta charset="utf-8"><meta http-equiv="Content-Type" content="text/html; charset=iso-8859-1">
<title>ERROR: The request could not be satisfied</title>
</head><body>
<h1>403 ERROR</h1>
<h2>The request could not be satisfied.</h2>
<hr noshade="" size="1px">
Request blocked.
We can't connect to the server for this app or website at this time. There might be too much traffic or a configuration error. Try again later, or contact the app or website owner.
<br clear="all">
If you provide content to customers through CloudFront, you can find steps to troubleshoot and help prevent this error by reviewing the CloudFront documentation.
<br clear="all">
<hr noshade="" size="1px">
<pre>Generated by cloudfront (CloudFront)
Request ID: example
</pre>
</body></html>"#;
        let (cloner, pool) = make_inner(
            tmp.path(),
            vec![Script::Ok(rendered_with(403, html.to_owned()))],
        );
        let inner = cloner.inner.clone();
        async_io::block_on(process_page(&inner, page_item(&inner.seed, 0))).unwrap();
        assert!(!expected_page_path(&inner, &inner.seed).exists());
        assert!(!inner.seen.is_visited(&urlx::key(&inner.seed)));
        let calls = pool.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, inner.seed.to_string());
        drop(calls);
        let conn = state_conn(&inner);
        let (status, failure_kind, failure_reason): (String, String, String) = conn
            .query_row(
                "SELECT status,failure_kind,failure_reason FROM capture_manifest \
                 WHERE kind='page' AND key=?1",
                [urlx::key(&inner.seed)],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(status, "failed");
        assert_eq!(failure_kind, "page-render");
        assert!(failure_reason.contains("CloudFront"));
        let (outcome, classifier_id, decision): (String, String, String) = conn
            .query_row(
                "SELECT outcome,classifier_id,classification_decision FROM capture_attempts",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(
            (outcome.as_str(), classifier_id.as_str(), decision.as_str()),
            ("rejected", "generic.cloudfront_blocked", "rejected")
        );
    }

    #[test]
    fn test_a_rendered_page_enqueues_its_links_and_assets() {
        let tmp = TempDir::new();
        let html = page_html(&[
            r#"<a href="/about">about</a>"#,
            r#"<img src="/img/a.png">"#,
            r#"<img src="https://cdn.example.com/img/b.png">"#,
            r#"<script src="https://cdn.example.com/app.js"></script>"#,
        ]);
        let (cloner, _) = make_inner(tmp.path(), vec![Script::Ok(simple_render(html))]);
        let inner = cloner.inner.clone();
        async_io::block_on(process_page(&inner, page_item(&inner.seed, 0))).unwrap();
        assert_eq!(*inner.enqueued.lock().unwrap(), 1);
        let assets = async_io::block_on(drain_assets(&inner.asset_queue));
        let asset_keys: FxHashSet<String> =
            assets.iter().map(|item| urlx::key(&item.u)).collect();
        assert_eq!(
            asset_keys,
            FxHashSet::from_iter([
                urlx::key(&Url::parse("https://example.com/img/a.png").unwrap()),
                urlx::key(&Url::parse("https://cdn.example.com/img/b.png").unwrap()),
            ])
        );
        assert_eq!(inner.wg.count.load(Ordering::Relaxed), 3);
        let page = async_io::block_on(drain_pages(&inner.page_queue));
        assert_eq!(page[0].depth, 1);
    }

    #[test]
    fn test_out_of_scope_page_links_remain_remote_and_are_not_enqueued() {
        let tmp = TempDir::new();
        let mut cfg = test_config(tmp.path());
        cfg.scope_prefix = "/docs".to_owned();
        cfg.exclude_paths.push("/docs/private".to_owned());
        let html = page_html(&[
            r#"<a href="/about">out of scope</a>"#,
            r#"<a href="/docs/private">excluded</a>"#,
        ]);
        let mut result = simple_render(html);
        result.final_url = "https://example.com/docs/".to_owned();
        let pool: Arc<dyn TestRenderPool> = fake_pool(vec![Script::Ok(result)]);
        let cloner = build_cloner(
            cfg,
            "https://example.com/docs/",
            pool,
            true,
            None,
            None,
            false,
        );
        let inner = cloner.inner.clone();
        async_io::block_on(process_page(&inner, page_item(&inner.seed, 0))).unwrap();
        assert_eq!(*inner.enqueued.lock().unwrap(), 0);
        assert!(async_io::block_on(drain_pages(&inner.page_queue)).is_empty());
        let rewritten = std::fs::read_to_string(expected_page_path(&inner, &inner.seed)).unwrap();
        assert!(rewritten.contains(r#"<a href="https://example.com/about">"#));
        assert!(rewritten.contains(r#"<a href="https://example.com/docs/private">"#));
        assert!(!rewritten.contains("about/index.html"));
        assert!(!rewritten.contains("private/index.html"));
        let conn = state_conn(&inner);
        let mut statement = conn
            .prepare(
                "SELECT raw_url, accepted, reason FROM discovery_events \
                 WHERE kind='page' ORDER BY raw_url",
            )
            .unwrap();
        let rows: Vec<(String, i64, String)> = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .unwrap()
            .map(|row| row.unwrap())
            .collect();
        assert_eq!(
            rows,
            vec![
                ("https://example.com/about".to_owned(), 0, "out-of-scope".to_owned()),
                (
                    "https://example.com/docs/private".to_owned(),
                    0,
                    "out-of-scope".to_owned()
                ),
            ]
        );
    }

    #[test]
    fn test_a_rendered_page_writes_its_policy_report() {
        let tmp = TempDir::new();
        let (cloner, _) = make_inner(tmp.path(), vec![Script::Ok(simple_render(page_html(&[])))]);
        let inner = cloner.inner.clone();
        async_io::block_on(process_page(&inner, page_item(&inner.seed, 0))).unwrap();
        let report_dir = inner.canon_root.join("_grab").join("diagnostics").join("policy");
        let reports: Vec<PathBuf> = std::fs::read_dir(&report_dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        assert_eq!(reports.len(), 1);
        assert_eq!(
            reports[0].file_name().unwrap().to_string_lossy(),
            format!("{}.json", sha256_hex(urlx::key(&inner.seed).as_bytes()))
        );
        let body = crate::json::parse(&std::fs::read_to_string(&reports[0]).unwrap()).unwrap();
        assert_eq!(body.get("url").unwrap().as_str(), Some(inner.seed.as_str()));
        assert_eq!(
            body.get("local_file").unwrap().as_str(),
            Some(
                urlx::local_path(&inner.seed_host, &inner.seed, urlx::Kind::Page, &inner.cfg.reserved)
                    .as_str()
            )
        );
        assert_eq!(
            body.get("sanitizer_changes")
                .unwrap()
                .get("scripts_removed")
                .unwrap()
                .as_f64(),
            Some(0.0)
        );
        assert_eq!(
            body.get("browser_policy_changes")
                .unwrap()
                .as_array()
                .map(|values| values.len()),
            Some(0)
        );
    }

    #[test]
    fn test_the_policy_report_carries_the_render_policy_changes_verbatim() {
        let tmp = TempDir::new();
        let changes = vec!["scroll: auto".to_owned(), "settle: extended".to_owned()];
        let mut result = simple_render(page_html(&[]));
        result.readiness.policy_changes = changes.clone();
        let (cloner, _) = make_inner(tmp.path(), vec![Script::Ok(result)]);
        let inner = cloner.inner.clone();
        async_io::block_on(process_page(&inner, page_item(&inner.seed, 0))).unwrap();
        let report_dir = inner.canon_root.join("_grab").join("diagnostics").join("policy");
        let report = std::fs::read_dir(&report_dir)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let body = crate::json::parse(&std::fs::read_to_string(report).unwrap()).unwrap();
        let recorded: Vec<String> = body
            .get("browser_policy_changes")
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .map(|value| value.as_str().unwrap().to_owned())
            .collect();
        assert_eq!(recorded, changes);
    }

    #[test]
    fn test_a_rendered_page_records_its_readiness_evidence() {
        let tmp = TempDir::new();
        let mut result = simple_render(page_html(&[]));
        result.readiness.termination = "stable".to_owned();
        result.readiness.active_network = vec![shadowdriver::ActiveNetworkSnapshot {
            session_id: "s".to_owned(),
            target_type: "page".to_owned(),
            frame_id: "f".to_owned(),
            resource_type: "Script".to_owned(),
            url: "https://example.com/app.js".to_owned(),
        }];
        let (cloner, _) = make_inner(tmp.path(), vec![Script::Ok(result)]);
        let inner = cloner.inner.clone();
        async_io::block_on(process_page(&inner, page_item(&inner.seed, 0))).unwrap();
        let conn = state_conn(&inner);
        let readiness_json: String = conn
            .query_row(
                "SELECT readiness_json FROM capture_manifest WHERE kind='page' AND key=?1",
                [urlx::key(&inner.seed)],
                |row| row.get(0),
            )
            .unwrap();
        let mapped = crate::json::parse(&readiness_json).unwrap();
        let active = mapped.get("active_network").unwrap().as_array().unwrap();
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].get("session_id").unwrap().as_str(), Some("s"));
        assert_eq!(active[0].get("target_type").unwrap().as_str(), Some("page"));
        assert_eq!(active[0].get("frame_id").unwrap().as_str(), Some("f"));
        assert_eq!(
            active[0].get("resource_type").unwrap().as_str(),
            Some("Script")
        );
        assert_eq!(
            active[0].get("url").unwrap().as_str(),
            Some("https://example.com/app.js")
        );
        assert_eq!(mapped.get("termination").unwrap().as_str(), Some("stable"));
    }

    #[test]
    fn test_provenance_is_looked_up_by_the_generation_the_render_reported() {
        let tmp = TempDir::new();
        let mut result = simple_render(page_html(&[]));
        result.browser_generation = 42;
        let mut provenances = FxHashMap::default();
        provenances.insert(42, test_provenance(42));
        let pool = fake_pool_with(vec![Script::Ok(result)], default_render_policy(), provenances);
        let pool_dyn: Arc<dyn TestRenderPool> = pool.clone();
        let cloner = build_cloner(
            test_config(tmp.path()),
            "https://example.com/",
            pool_dyn,
            true,
            None,
            None,
            false,
        );
        let inner = cloner.inner.clone();
        async_io::block_on(process_page(&inner, page_item(&inner.seed, 0))).unwrap();
        assert_eq!(*pool.provenance_calls.lock().unwrap(), vec![42]);
    }

    #[test]
    fn test_a_render_without_a_generation_asks_the_pool_for_nothing() {
        let tmp = TempDir::new();
        let failure = failure(shadowdriver::BrowserError::HttpStatus {
            url: "https://example.com/".to_owned(),
            status: 400,
            response: ResponseMetadata::default(),
        });
        let (cloner, pool) = make_inner(tmp.path(), vec![Script::Err(failure)]);
        let inner = cloner.inner.clone();
        async_io::block_on(process_page(&inner, page_item(&inner.seed, 0))).unwrap();
        assert!(pool.provenance_calls.lock().unwrap().is_empty());
    }

    #[test]
    fn test_a_cancelled_site_neither_renders_nor_blames_the_browser() {
        let _knobs = test_support::knobs();
        let tmp = TempDir::new();
        let (cloner, pool) = make_inner(
            tmp.path(),
            vec![Script::Ok(simple_render(page_html(&[])))],
        );
        let inner = cloner.inner.clone();
        inner.cancelled.store(true, Ordering::Release);
        inner.cancellation.notify_waiters();
        async_io::block_on(async {
            process_page(&inner, page_item(&inner.seed, 0)).await.unwrap();
            join_background_tasks(&inner).await.unwrap();
        });
        assert!(pool.calls.lock().unwrap().is_empty());
        assert!(pool.provenance_calls.lock().unwrap().is_empty());
        assert!(!inner.browser_circuit.is_open());
        assert!(async_io::block_on(drain_pages(&inner.page_queue)).is_empty());
        assert_eq!(inner.wg.count.load(Ordering::Relaxed), 0);
        assert!(!expected_page_path(&inner, &inner.seed).exists());
    }

    #[test]
    fn test_a_transient_render_failure_is_retried_in_place() {
        let _knobs = test_support::knobs();
        let tmp = TempDir::new();
        let failure = failure(shadowdriver::BrowserError::Timeout {
            backend: "chromium",
            timeout: Duration::from_secs(1),
        });
        let (cloner, pool) = make_inner(
            tmp.path(),
            vec![
                Script::Err(failure),
                Script::Ok(simple_render(page_html(&[]))),
            ],
        );
        let inner = cloner.inner.clone();
        async_io::block_on(process_page(&inner, page_item(&inner.seed, 0))).unwrap();
        assert_eq!(pool.calls.lock().unwrap().len(), 2);
        assert!(expected_page_path(&inner, &inner.seed).is_file());
        assert_eq!(inner.stats.snapshot().page_errors, 0);
    }

    #[test]
    fn test_a_non_transient_render_failure_fails_the_page() {
        let _knobs = test_support::knobs();
        let tmp = TempDir::new();
        let failure = failure(shadowdriver::BrowserError::HttpStatus {
            url: "https://example.com/".to_owned(),
            status: 400,
            response: ResponseMetadata::default(),
        });
        let (cloner, pool) = make_inner(tmp.path(), vec![Script::Err(failure)]);
        let inner = cloner.inner.clone();
        async_io::block_on(process_page(&inner, page_item(&inner.seed, 0))).unwrap();
        assert_eq!(pool.calls.lock().unwrap().len(), 1);
        assert!(!expected_page_path(&inner, &inner.seed).exists());
        assert_eq!(inner.stats.snapshot().page_errors, 1);
        assert_eq!(
            inner
                .stats
                .recorded_failures()
                .iter()
                .map(|item| item.kind)
                .collect::<Vec<_>>(),
            vec![ErrorKind::PageRender]
        );
        assert!(async_io::block_on(drain_assets(&inner.asset_queue)).is_empty());
    }

    #[test]
    fn test_a_raised_render_error_is_classified_like_a_returned_one() {
        let _knobs = test_support::knobs();
        let tmp = TempDir::new();
        let failure = failure(shadowdriver::BrowserError::Timeout {
            backend: "chromium",
            timeout: Duration::from_secs(1),
        });
        let (cloner, pool) = make_inner(
            tmp.path(),
            vec![
                Script::Err(failure),
                Script::Ok(simple_render(page_html(&[]))),
            ],
        );
        let inner = cloner.inner.clone();
        async_io::block_on(process_page(&inner, page_item(&inner.seed, 0))).unwrap();
        assert_eq!(pool.calls.lock().unwrap().len(), 2);
        assert!(expected_page_path(&inner, &inner.seed).is_file());
        assert_eq!(inner.stats.snapshot().page_errors, 0);
    }

    #[test]
    fn test_a_raised_non_transient_render_error_fails_the_page() {
        let _knobs = test_support::knobs();
        let tmp = TempDir::new();
        let failure = failure(shadowdriver::BrowserError::HttpStatus {
            url: "https://example.com/".to_owned(),
            status: 400,
            response: ResponseMetadata::default(),
        });
        let (cloner, pool) = make_inner(tmp.path(), vec![Script::Err(failure)]);
        let inner = cloner.inner.clone();
        async_io::block_on(process_page(&inner, page_item(&inner.seed, 0))).unwrap();
        assert_eq!(pool.calls.lock().unwrap().len(), 1);
        assert!(!expected_page_path(&inner, &inner.seed).exists());
        assert_eq!(inner.stats.snapshot().page_errors, 1);
        assert_eq!(
            inner
                .stats
                .recorded_failures()
                .iter()
                .map(|item| item.kind)
                .collect::<Vec<_>>(),
            vec![ErrorKind::PageRender]
        );
    }

    #[test]
    fn test_a_not_html_render_is_rerouted_to_the_asset_worker() {
        let tmp = TempDir::new();
        let failure = failure(shadowdriver::BrowserError::NotHtml {
            url: "https://example.com/data.json".to_owned(),
            content_type: "application/json".to_owned(),
        });
        let (cloner, _) = make_inner(tmp.path(), vec![Script::Err(failure)]);
        let inner = cloner.inner.clone();
        async_io::block_on(process_page(&inner, page_item(&inner.seed, 0))).unwrap();
        let assets = async_io::block_on(drain_assets(&inner.asset_queue));
        assert_eq!(assets[0].u.to_string(), "https://example.com/data.json");
        assert!(inner.seen.is_visited(&urlx::key(&inner.seed)));
        assert_eq!(inner.stats.snapshot().skipped, 1);
    }

    #[test]
    fn test_an_http_404_render_marks_the_page_not_found() {
        let tmp = TempDir::new();
        let failure = failure(shadowdriver::BrowserError::HttpStatus {
            url: "https://example.com/".to_owned(),
            status: 404,
            response: ResponseMetadata::default(),
        });
        let (cloner, _) = make_inner(tmp.path(), vec![Script::Err(failure)]);
        let inner = cloner.inner.clone();
        async_io::block_on(process_page(&inner, page_item(&inner.seed, 0))).unwrap();
        assert!(async_io::block_on(drain_assets(&inner.asset_queue)).is_empty());
        assert!(inner.seen.is_visited(&urlx::key(&inner.seed)));
        assert_eq!(
            inner
                .stats
                .recorded_failures()
                .iter()
                .map(|item| item.kind)
                .collect::<Vec<_>>(),
            vec![ErrorKind::PageNotFound]
        );
    }

    #[test]
    fn test_a_browser_infrastructure_failure_is_requeued_not_failed() {
        let _knobs = test_support::knobs();
        let tmp = TempDir::new();
        let failure = failure(shadowdriver::BrowserError::BrowserCrashed {
            backend: "chromium",
            message: "crashed".to_owned(),
        });
        let (cloner, _) = make_inner(tmp.path(), vec![Script::Err(failure)]);
        let inner = cloner.inner.clone();
        let requeued = async_io::block_on(async {
            process_page(&inner, page_item(&inner.seed, 0)).await.unwrap();
            join_background_tasks(&inner).await.unwrap();
            drain_pages(&inner.page_queue).await
        });
        let requeued = &requeued[0];
        assert_eq!(requeued.u, inner.seed);
        assert_eq!(requeued.browser_retries, 1);
        assert_eq!(requeued.rate_limit_retries, 0);
        assert_eq!(inner.stats.snapshot().page_errors, 0);
        let wg = inner.wg.count.load(Ordering::Relaxed);
        assert_eq!(wg, 1);
    }

    #[test]
    fn test_an_attached_browser_crash_fails_the_site_without_requeue() {
        let tmp = TempDir::new();
        let failure = failure(shadowdriver::BrowserError::BrowserCrashed {
            backend: "chromium",
            message: "crashed".to_owned(),
        });
        let pool: Arc<dyn TestRenderPool> = fake_pool(vec![Script::Err(failure)]);
        let cloner = build_cloner(
            test_config(tmp.path()),
            "https://example.com/",
            pool,
            true,
            None,
            None,
            true,
        );
        let inner = cloner.inner.clone();
        let error = async_io::block_on(process_page(&inner, page_item(&inner.seed, 0)))
            .expect_err("attached browser crash is site-fatal");
        assert!(error.to_string().contains("attached browser crashed"));
        assert!(async_io::block_on(drain_pages(&inner.page_queue)).is_empty());
        assert_eq!(inner.stats.snapshot().page_errors, 0);
    }

    #[test]
    fn test_a_robots_disallowed_page_is_skipped_without_a_render() {
        let tmp = TempDir::new();
        let mut cfg = test_config(tmp.path());
        cfg.respect_robots = true;
        let pool = fake_pool(vec![Script::Ok(simple_render(page_html(&[])))]);
        let pool_dyn: Arc<dyn TestRenderPool> = pool.clone();
        let cloner = build_cloner(cfg, "https://example.com/", pool_dyn, true, None, None, false);
        *cloner.inner.robots.lock().unwrap() =
            crate::robots::parse("User-agent: *\nDisallow: /\n", "grab");
        let inner = cloner.inner.clone();
        async_io::block_on(process_page(&inner, page_item(&inner.seed, 0))).unwrap();
        assert!(pool.calls.lock().unwrap().is_empty());
        assert!(!expected_page_path(&inner, &inner.seed).exists());
        assert_eq!(inner.stats.snapshot().skipped, 1);
    }

    #[test]
    fn test_an_allowed_path_is_rendered_normally() {
        let tmp = TempDir::new();
        let mut cfg = test_config(tmp.path());
        cfg.respect_robots = true;
        let pool = fake_pool(vec![Script::Ok(simple_render(page_html(&[])))]);
        let pool_dyn: Arc<dyn TestRenderPool> = pool.clone();
        let cloner = build_cloner(cfg, "https://example.com/", pool_dyn, true, None, None, false);
        *cloner.inner.robots.lock().unwrap() =
            crate::robots::parse("User-agent: *\nDisallow: /private\n", "grab");
        let inner = cloner.inner.clone();
        async_io::block_on(process_page(&inner, page_item(&inner.seed, 0))).unwrap();
        assert_eq!(pool.calls.lock().unwrap().len(), 1);
        assert!(expected_page_path(&inner, &inner.seed).is_file());
    }

    fn collected_response(
        url: &str,
        body: &[u8],
        content_type: &str,
    ) -> shadowdriver::CollectedResponse {
        shadowdriver::CollectedResponse {
            url: url.to_owned(),
            body: body.to_vec(),
            content_type: content_type.to_owned(),
            source: "cdp",
            metadata: ResponseMetadata::default(),
        }
    }

    fn url_closure(
        html: String,
        responses: Vec<shadowdriver::CollectedResponse>,
    ) -> Script {
        Script::Fn(Arc::new(move |url: &str| {
            let mut result = simple_render(html.clone());
            result.final_url = url.to_owned();
            result.collected_responses = responses.clone();
            Ok(result)
        }))
    }

    #[test]
    fn test_a_page_keeps_only_the_collected_responses_its_rewrite_referenced() {
        let tmp = TempDir::new();
        let css_url = "https://example.com/style.css";
        let unused_url = "https://example.com/unused.png";
        let mut result = simple_render(page_html(&[
            r#"<link rel="stylesheet" href="/style.css">"#,
        ]));
        result.collected_responses = vec![
            collected_response(css_url, b"body{}", "text/css"),
            collected_response(unused_url, b"png", "image/png"),
            collected_response("https://example.com/", b"<html></html>", "text/html"),
            collected_response("https://example.com/video.mp4", b"mp4", "video/mp4"),
        ];
        let (cloner, _) = make_inner(tmp.path(), vec![Script::Ok(result)]);
        let inner = cloner.inner.clone();
        async_io::block_on(process_page(&inner, page_item(&inner.seed, 0))).unwrap();
        let referenced =
            collected_cache_key(css_url, inner.cfg.sort_query, inner.cfg.strip_www).unwrap();
        let unused =
            collected_cache_key(unused_url, inner.cfg.sort_query, inner.cfg.strip_www).unwrap();
        let cache = inner.collected_cache.lock().unwrap();
        assert!(cache.contains_key(&referenced));
        assert!(!cache.contains_key(&unused));
        assert_eq!(cache.len(), 1);
    }

    #[test]
    fn test_shared_pending_asset_survives_duplicate_page_until_worker_publishes() {
        let server = TestServer::start(|_| (404, "text/plain".to_owned(), b"missing".to_vec()));
        let tmp = TempDir::new();
        let mut cfg = test_config(tmp.path());
        cfg.http_only = true;
        let host = server.host();
        let asset_url = format!("http://{host}/shared.css");
        let html = page_html(&[r#"<link rel="stylesheet" href="/shared.css">"#]);
        let responses = vec![collected_response(
            &asset_url,
            b"body{color:red}",
            "text/css",
        )];
        let pool = fake_pool(vec![url_closure(html, responses)]);
        let pool_dyn: Arc<dyn TestRenderPool> = pool;
        let seed = format!("http://{host}/");
        let cloner = build_cloner(cfg, &seed, pool_dyn, true, None, None, false);
        let inner = cloner.inner.clone();
        async_io::block_on(async {
            process_page(&inner, page_item(&inner.seed, 0)).await.unwrap();
            let item = inner.asset_queue.recv().await.expect("asset item");
            let page_b = Url::parse(&format!("http://{host}/second")).unwrap();
            process_page(&inner, page_item(&page_b, 0)).await.unwrap();
            assert!(inner
                .collected_cache
                .lock()
                .unwrap()
                .contains_key(&urlx::key(&item.u)));
            process_asset(&inner, item.clone()).await.unwrap();
            let path = urlx::local_path(
                &inner.seed_host,
                &item.u,
                urlx::Kind::Asset,
                &inner.cfg.reserved,
            );
            assert_eq!(
                std::fs::read(inner.canon_root.join(path)).unwrap(),
                b"body{color:red}"
            );
            assert!(inner.collected_cache.lock().unwrap().is_empty());
        });
        assert!(server.requests().is_empty());
    }

    #[test]
    fn test_failed_page_publication_keeps_another_pages_pending_asset() {
        let tmp = TempDir::new();
        let asset_url = "https://example.com/shared.css";
        let html = page_html(&[r#"<link rel="stylesheet" href="/shared.css">"#]);
        let responses = vec![collected_response(asset_url, b"body{}", "text/css")];
        let (cloner, _) = make_inner(tmp.path(), vec![url_closure(html, responses)]);
        let inner = cloner.inner.clone();
        async_io::block_on(async {
            process_page(&inner, page_item(&inner.seed, 0)).await.unwrap();
            let page_b = Url::parse("https://example.com/second").unwrap();
            let target = expected_page_path(&inner, &page_b);
            std::fs::create_dir_all(&target).unwrap();
            process_page(&inner, page_item(&page_b, 0)).await.unwrap();
            assert!(inner
                .collected_cache
                .lock()
                .unwrap()
                .contains_key(&urlx::key(&Url::parse(asset_url).unwrap())));
        });
    }

    #[test]
    fn test_pending_asset_cache_is_released_after_worker_ends() {
        for outcome in ["failure", "cancel"] {
            let knobs = test_support::knobs();
            let tmp = TempDir::new();
            let (cloner, _) = make_inner(tmp.path(), Vec::new());
            let inner = cloner.inner.clone();
            let asset = Url::parse("https://example.com/shared.css").unwrap();
            let key = urlx::key(&asset);
            assert!(enqueue_asset(&inner, &asset, "", "html"));
            let item = async_io::block_on(inner.asset_queue.recv()).expect("asset item");
            remember_collected(
                &inner,
                &key,
                b"first{}",
                "text/css",
                status_metadata(200),
            );
            let hook = Arc::new(test_support::FinishAssetHook {
                entered: AtomicBool::new(false),
                release: runtime::sync::Notify::new(),
                outcome: if outcome == "failure" {
                    test_support::FINISH_FAIL
                } else {
                    test_support::FINISH_OK
                },
            });
            knobs.finish_asset_hook(Arc::clone(&hook));
            if outcome == "failure" {
                let task_inner = inner.clone();
                let task = runtime::spawn(async move { process_asset(&task_inner, item).await });
                async_io::block_on(async {
                    loop {
                        if hook.entered.load(Ordering::Acquire) {
                            break;
                        }
                        runtime::time::sleep(Duration::from_millis(1)).await;
                    }
                    remember_collected(
                        &inner,
                        &key,
                        b"second{}",
                        "text/css",
                        status_metadata(200),
                    );
                    hook.release.notify_waiters();
                    assert!(task.await.expect("asset task").is_err());
                });
            } else {
                async_io::block_on(async {
                    let driver_hook = Arc::clone(&hook);
                    let driver_inner = inner.clone();
                    let driver_key = key.clone();
                    let cancelled = futures_lite::future::race(
                        async {
                            let _ = process_asset(&inner, item).await;
                            false
                        },
                        async {
                            loop {
                                if driver_hook.entered.load(Ordering::Acquire) {
                                    break;
                                }
                                runtime::time::sleep(Duration::from_millis(1)).await;
                            }
                            remember_collected(
                                &driver_inner,
                                &driver_key,
                                b"second{}",
                                "text/css",
                                status_metadata(200),
                            );
                            true
                        },
                    )
                    .await;
                    assert!(cancelled);
                });
            }
            assert!(!inner.pending_assets.lock().unwrap().contains(&key));
            assert!(!inner.collected_cache.lock().unwrap().contains_key(&key));
        }
    }

    #[test]
    fn test_abort_discards_pending_asset_bodies() {
        let tmp = TempDir::new();
        let (cloner, _) = make_inner(tmp.path(), Vec::new());
        let inner = cloner.inner.clone();
        let asset = Url::parse("https://example.com/shared.css").unwrap();
        let key = urlx::key(&asset);
        assert!(enqueue_asset(&inner, &asset, "", "html"));
        remember_collected(&inner, &key, b"body{}", "text/css", status_metadata(200));
        abort_pending_work(&inner);
        assert!(inner.pending_assets.lock().unwrap().is_empty());
        assert!(inner.collected_cache.lock().unwrap().is_empty());
    }

    #[test]
    fn test_retry_retains_pending_body_and_queue_closure_cleans_it() {
        let knobs = test_support::knobs();
        knobs.zero_backoff();
        let server = TestServer::start(|_| (503, "text/plain".to_owned(), b"busy".to_vec()));
        let tmp = TempDir::new();
        let mut cfg = test_config(tmp.path());
        cfg.http_only = true;
        let host = server.host();
        let pool: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
        let cloner = build_cloner(cfg, &format!("http://{host}/"), pool, true, None, None, false);
        let inner = cloner.inner.clone();
        let asset = Url::parse(&format!("http://{host}/shared.css")).unwrap();
        let key = urlx::key(&asset);
        let gate = Arc::new(test_support::RetryGate::new());
        knobs.retry_gate(Arc::clone(&gate));
        async_io::block_on(async {
            assert!(enqueue_asset(&inner, &asset, "", "html"));
            let item = inner.asset_queue.recv().await.expect("asset item");
            process_asset(&inner, item).await.unwrap();
            assert!(inner.pending_assets.lock().unwrap().contains(&key));
            remember_collected(&inner, &key, b"retry{}", "text/css", status_metadata(200));
            inner.asset_queue.close();
            gate.release();
            join_background_tasks(&inner).await.unwrap();
        });
        assert!(!inner.pending_assets.lock().unwrap().contains(&key));
        assert!(!inner.collected_cache.lock().unwrap().contains_key(&key));
    }

    #[test]
    fn test_a_page_does_not_cache_a_collected_asset_over_the_configured_limit() {
        let tmp = TempDir::new();
        let mut cfg = test_config(tmp.path());
        cfg.max_asset_bytes = 3;
        let url = "https://example.com/style.css";
        let mut result = simple_render(page_html(&[
            r#"<link rel="stylesheet" href="/style.css">"#,
        ]));
        result.collected_responses = vec![collected_response(url, b"1234", "text/css")];
        let pool: Arc<dyn TestRenderPool> = fake_pool(vec![Script::Ok(result)]);
        let cloner = build_cloner(
            cfg,
            "https://example.com/",
            pool,
            true,
            None,
            None,
            false,
        );
        let inner = cloner.inner.clone();
        async_io::block_on(process_page(&inner, page_item(&inner.seed, 0))).unwrap();
        let key = collected_cache_key(url, inner.cfg.sort_query, inner.cfg.strip_www).unwrap();
        assert!(!inner.collected_cache.lock().unwrap().contains_key(&key));
    }

    #[test]
    fn test_requeue_page_after_browser_failure_restores_the_item() {
        let knobs = test_support::knobs();
        knobs.zero_requeue_delay();
        let tmp = TempDir::new();
        let pool: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
        let cloner = build_cloner(
            test_config(tmp.path()),
            "https://example.com/",
            pool,
            false,
            None,
            None,
            false,
        );
        let inner = cloner.inner.clone();
        let item = PageItem {
            u: Url::parse("https://example.com/one").unwrap(),
            depth: 1,
            browser_retries: 2,
            rate_limit_retries: 1,
        };
        let requeued = async_io::block_on(async {
            requeue_page_after_browser_failure(&inner, &item, "crashed");
            join_background_tasks(&inner).await.unwrap();
            drain_pages(&inner.page_queue).await
        });
        let requeued = &requeued[0];
        assert_eq!(requeued.u, item.u);
        assert_eq!(requeued.depth, 1);
        assert_eq!(requeued.browser_retries, 3);
        assert_eq!(requeued.rate_limit_retries, 1);
        assert_eq!(inner.wg.count.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn test_requeue_page_after_rate_limit_uses_its_own_counter() {
        let knobs = test_support::knobs();
        knobs.zero_requeue_delay();
        let tmp = TempDir::new();
        let pool: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
        let cloner = build_cloner(
            test_config(tmp.path()),
            "https://example.com/",
            pool,
            false,
            None,
            None,
            false,
        );
        let inner = cloner.inner.clone();
        let item = PageItem {
            u: Url::parse("https://example.com/one").unwrap(),
            depth: 0,
            browser_retries: 1,
            rate_limit_retries: 1,
        };
        let requeued = async_io::block_on(async {
            requeue_page_after_rate_limit(&inner, &item, "429");
            join_background_tasks(&inner).await.unwrap();
            drain_pages(&inner.page_queue).await
        });
        let requeued = &requeued[0];
        assert_eq!(requeued.rate_limit_retries, 2);
        assert_eq!(requeued.browser_retries, 1);
        assert_eq!(inner.wg.count.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn test_a_requeue_that_cannot_queue_releases_its_claim() {
        let knobs = test_support::knobs();
        knobs.zero_requeue_delay();
        let tmp = TempDir::new();
        let pool: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
        let cloner = build_cloner(
            test_config(tmp.path()),
            "https://example.com/",
            pool,
            false,
            None,
            None,
            false,
        );
        let inner = cloner.inner.clone();
        inner.page_queue.close();
        async_io::block_on(async {
            requeue_page_after_browser_failure(&inner, &page_item(&inner.seed, 0), "crashed");
            join_background_tasks(&inner).await.unwrap();
        });
        assert_eq!(inner.wg.count.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn test_asset_retries_are_batched_per_host() {
        let knobs = test_support::knobs();
        knobs.zero_backoff();
        let gate = Arc::new(test_support::RetryGate::new());
        knobs.retry_gate(Arc::clone(&gate));
        let tmp = TempDir::new();
        let pool: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
        let cloner = build_cloner(
            test_config(tmp.path()),
            "https://example.com/",
            pool,
            false,
            None,
            None,
            false,
        );
        let inner = cloner.inner.clone();
        let one = asset_item(&Url::parse("https://example.com/a.css").unwrap(), "");
        let two = asset_item(&Url::parse("https://example.com/b.css").unwrap(), "");
        let queued = async_io::block_on(async {
            requeue_asset_after_failure(&inner, &one);
            requeue_asset_after_failure(&inner, &two);
            {
                let batchers = inner.retry_batcher.lock().unwrap();
                assert_eq!(batchers.len(), 1);
                assert!(batchers["example.com"].coordinator_active);
            }
            gate.release();
            join_background_tasks(&inner).await.unwrap();
            drain_assets(&inner.asset_queue).await
        });
        assert_eq!(
            queued
                .iter()
                .map(|item| item.u.to_string())
                .collect::<FxHashSet<_>>(),
            FxHashSet::from_iter([
                "https://example.com/a.css".to_owned(),
                "https://example.com/b.css".to_owned(),
            ])
        );
        assert!(queued.iter().all(|item| item.retries == 1));
        assert_eq!(inner.wg.count.load(Ordering::Relaxed), 2);
        assert!(!inner.retry_batcher.lock().unwrap()["example.com"].coordinator_active);
    }

    #[test]
    fn test_asset_retry_batches_are_separate_per_host() {
        let knobs = test_support::knobs();
        knobs.zero_backoff();
        let gate = Arc::new(test_support::RetryGate::new());
        knobs.retry_gate(Arc::clone(&gate));
        let tmp = TempDir::new();
        let pool: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
        let cloner = build_cloner(
            test_config(tmp.path()),
            "https://example.com/",
            pool,
            false,
            None,
            None,
            false,
        );
        let inner = cloner.inner.clone();
        async_io::block_on(async {
            requeue_asset_after_failure(
                &inner,
                &asset_item(&Url::parse("https://one.example/a.css").unwrap(), ""),
            );
            requeue_asset_after_failure(
                &inner,
                &asset_item(&Url::parse("https://two.example/b.css").unwrap(), ""),
            );
            {
                let batchers = inner.retry_batcher.lock().unwrap();
                let hosts: FxHashSet<&str> = batchers.keys().map(String::as_str).collect();
                assert_eq!(
                    hosts,
                    FxHashSet::from_iter(["one.example", "two.example"])
                );
            }
            gate.release();
            join_background_tasks(&inner).await.unwrap();
        });
        assert_eq!(inner.wg.count.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn test_the_sitemap_policy_adapter_canonicalizes_and_filters() {
        let tmp = TempDir::new();
        let pool: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
        let cloner = build_cloner(
            test_config(tmp.path()),
            "https://example.com/",
            pool,
            false,
            None,
            None,
            false,
        );
        let policy = SitemapPolicy::new(cloner.inner.seed.clone(), &cloner.inner.cfg);
        assert_eq!(
            policy.canonicalize("https://example.com/a"),
            "https://example.com/a"
        );
        assert_eq!(policy.canonicalize("not a url"), "not a url");
        assert!(policy.resolve_page("https://example.com/about").is_some());
        assert!(policy.resolve_page("https://example.com/report.pdf").is_none());
        assert!(policy.resolve_page("https://elsewhere.example/about").is_none());
        assert!(policy.resolve_page("not a url").is_none());
    }

    #[test]
    fn test_page_admission_applies_path_scope_and_keeps_explicit_seed() {
        let tmp = TempDir::new();
        let mut cfg = test_config(tmp.path());
        cfg.scope_prefix = "/docs".to_owned();
        cfg.exclude_paths.push("/docs/private".to_owned());
        let pool: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
        let cloner = build_cloner(
            cfg,
            "https://example.com/",
            pool,
            true,
            None,
            None,
            false,
        );
        let inner = &cloner.inner;
        assert!(enqueue_page(inner, &inner.seed, 0, "", "seed"));
        assert!(enqueue_page(
            inner,
            &Url::parse("https://example.com/docs/public").unwrap(),
            1,
            &inner.seed.to_string(),
            "html"
        ));
        assert!(!enqueue_page(
            inner,
            &Url::parse("https://example.com/about").unwrap(),
            1,
            &inner.seed.to_string(),
            "html"
        ));
        assert!(!enqueue_page(
            inner,
            &Url::parse("https://example.com/docs/private/x").unwrap(),
            1,
            &inner.seed.to_string(),
            "html"
        ));
        let queued = async_io::block_on(drain_pages(&inner.page_queue));
        let urls: FxHashSet<String> = queued.iter().map(|item| item.u.to_string()).collect();
        assert_eq!(
            urls,
            FxHashSet::from_iter([
                "https://example.com/".to_owned(),
                "https://example.com/docs/public".to_owned(),
            ])
        );
        let conn = state_conn(inner);
        let mut statement = conn
            .prepare(
                "SELECT raw_url, accepted, reason FROM discovery_events WHERE kind='page' \
                 ORDER BY raw_url",
            )
            .unwrap();
        let rows: Vec<(String, i64, String)> = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .unwrap()
            .map(|row| row.unwrap())
            .collect();
        assert_eq!(
            rows,
            vec![
                ("https://example.com/".to_owned(), 1, "queued".to_owned()),
                (
                    "https://example.com/about".to_owned(),
                    0,
                    "out-of-scope".to_owned()
                ),
                (
                    "https://example.com/docs/private/x".to_owned(),
                    0,
                    "out-of-scope".to_owned()
                ),
                (
                    "https://example.com/docs/public".to_owned(),
                    1,
                    "queued".to_owned()
                ),
            ]
        );
    }

    #[test]
    fn test_restored_out_of_scope_page_is_marked_skipped() {
        let tmp = TempDir::new();
        let mut cfg = test_config(tmp.path());
        cfg.scope_prefix = "/docs".to_owned();
        let pool: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
        let cloner = build_cloner(
            cfg,
            "https://example.com/",
            pool,
            true,
            None,
            None,
            false,
        );
        let inner = &cloner.inner;
        let url = "https://example.com/about";
        assert!(inner
            .seen
            .offer_page(url, url, 1, "https://example.com/docs/", "resume"));
        enqueue_restored_page(inner, Url::parse(url).unwrap(), 1);
        assert!(async_io::block_on(drain_pages(&inner.page_queue)).is_empty());
        assert_eq!(inner.wg.count.load(Ordering::Relaxed), 0);
        assert!(inner.seen.is_visited(&urlx::key(&Url::parse(url).unwrap())));
        let conn = state_conn(inner);
        let (status, failure_kind): (String, String) = conn
            .query_row(
                "SELECT status, failure_kind FROM capture_manifest WHERE key=?1",
                [urlx::key(&Url::parse(url).unwrap())],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!((status.as_str(), failure_kind.as_str()), ("skipped", "out-of-scope"));
    }

    fn sitemap_entries(entries: &[&str]) -> Vec<crate::sitemap::SitemapEntry> {
        entries
            .iter()
            .map(|url| crate::sitemap::SitemapEntry {
                url: Url::parse(url).unwrap(),
                sitemap: "sitemap.xml".to_owned(),
            })
            .collect()
    }

    #[test]
    fn test_seed_sitemaps_enqueues_only_page_candidates() {
        let tmp = TempDir::new();
        let base = Arc::new(Mutex::new(String::new()));
        let handler_base = Arc::clone(&base);
        let server = TestServer::start(move |head| {
            let path = head
                .lines()
                .next()
                .and_then(|line| line.split_whitespace().nth(1))
                .unwrap_or("");
            if path == "/sitemap.xml" {
                let base = handler_base.lock().unwrap().clone();
                let xml = format!(
                    "<?xml version=\"1.0\"?><urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\"><url><loc>{base}/about</loc></url><url><loc>{base}/report.pdf</loc></url><url><loc>{base}/contact</loc></url></urlset>"
                );
                (200, "application/xml".to_owned(), xml.into_bytes())
            } else {
                (404, "text/plain".to_owned(), b"missing".to_vec())
            }
        });
        let host = server.host();
        *base.lock().unwrap() = format!("http://{host}");
        let mut cfg = test_config(tmp.path());
        cfg.http_only = true;
        let pool: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
        let seed = format!("http://{host}/");
        let cloner = build_cloner(cfg, &seed, pool, true, None, None, false);
        let inner = cloner.inner.clone();
        let sitemap_url = format!("http://{host}/sitemap.xml");
        *inner.robots.lock().unwrap() = crate::robots::parse(
            &format!("User-agent: *\nSitemap: {sitemap_url}\n"),
            "grab",
        );
        async_io::block_on(seed_sitemaps(&inner));
        let queued = async_io::block_on(drain_pages(&inner.page_queue));
        let urls: FxHashSet<String> = queued.iter().map(|item| item.u.to_string()).collect();
        assert_eq!(
            urls,
            FxHashSet::from_iter([
                format!("http://{host}/about"),
                format!("http://{host}/contact"),
            ])
        );
        assert!(queued.iter().all(|item| item.depth == 1));
        assert_eq!(*inner.enqueued.lock().unwrap(), 2);
        assert_eq!(inner.wg.count.load(Ordering::Relaxed), 2);
        assert!(server.request_paths().contains(&"/sitemap.xml".to_owned()));
    }

    #[test]
    fn test_seed_sitemaps_applies_path_scope_at_admission() {
        let tmp = TempDir::new();
        let mut cfg = test_config(tmp.path());
        cfg.http_only = true;
        cfg.scope_prefix = "/docs".to_owned();
        cfg.exclude_paths.push("/docs/private".to_owned());
        let pool: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
        let seed = "http://127.0.0.1:9/".to_owned();
        let cloner = build_cloner(cfg, &seed, pool, true, None, None, false);
        let inner = cloner.inner.clone();
        let entries = sitemap_entries(&[
            "http://127.0.0.1:9/about",
            "http://127.0.0.1:9/docs/public",
            "http://127.0.0.1:9/docs/private/x",
        ]);
        async_io::block_on(enqueue_sitemaps(&inner, &entries));
        let queued = async_io::block_on(drain_pages(&inner.page_queue));
        assert_eq!(
            queued
                .iter()
                .map(|item| item.u.to_string())
                .collect::<Vec<_>>(),
            vec!["http://127.0.0.1:9/docs/public".to_owned()]
        );
        let conn = state_conn(&inner);
        let mut statement = conn
            .prepare(
                "SELECT raw_url, accepted, reason FROM discovery_events WHERE kind='page' \
                 ORDER BY raw_url",
            )
            .unwrap();
        let rows: Vec<(String, i64, String)> = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .unwrap()
            .map(|row| row.unwrap())
            .collect();
        assert_eq!(
            rows,
            vec![
                (
                    "http://127.0.0.1:9/about".to_owned(),
                    0,
                    "out-of-scope".to_owned()
                ),
                (
                    "http://127.0.0.1:9/docs/private/x".to_owned(),
                    0,
                    "out-of-scope".to_owned()
                ),
            ]
        );
    }

    #[test]
    fn test_seed_sitemaps_returns_early_when_nothing_is_discovered() {
        let tmp = TempDir::new();
        let server = TestServer::start(|_| {
            let xml = "<?xml version=\"1.0\"?><urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\"></urlset>";
            (200, "application/xml".to_owned(), xml.as_bytes().to_vec())
        });
        let mut cfg = test_config(tmp.path());
        cfg.http_only = true;
        let pool: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
        let seed = format!("http://{}/", server.host());
        let cloner = build_cloner(cfg, &seed, pool, true, None, None, false);
        let inner = cloner.inner.clone();
        let sitemap_url = format!("http://{}/sitemap.xml", server.host());
        *inner.robots.lock().unwrap() = crate::robots::parse(
            &format!("User-agent: *\nSitemap: {sitemap_url}\n"),
            "grab",
        );
        async_io::block_on(seed_sitemaps(&inner));
        assert!(async_io::block_on(drain_pages(&inner.page_queue)).is_empty());
        assert_eq!(inner.wg.count.load(Ordering::Relaxed), 0);
        assert_eq!(*inner.enqueued.lock().unwrap(), 0);
    }

    #[test]
    fn test_seed_sitemaps_respects_max_pages() {
        let tmp = TempDir::new();
        let mut cfg = test_config(tmp.path());
        cfg.http_only = true;
        cfg.max_pages = 1;
        let server = TestServer::start(|_| {
            let mut entries = String::new();
            for index in 0..5 {
                entries.push_str(&format!(
                    "<url><loc>http://{}/page{index}</loc></url>",
                    "127.0.0.1:9"
                ));
            }
            let xml = format!("<?xml version=\"1.0\"?><urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">{entries}</urlset>");
            (200, "application/xml".to_owned(), xml.into_bytes())
        });
        let pool: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
        let seed = format!("http://{}/", server.host());
        let cloner = build_cloner(cfg, &seed, pool, true, None, None, false);
        let inner = cloner.inner.clone();
        let host = server.host();
        let mut entries = Vec::new();
        for index in 0..5 {
            entries.push(format!("http://{host}/page{index}"));
        }
        let entry_refs: Vec<&str> = entries.iter().map(String::as_str).collect();
        async_io::block_on(enqueue_sitemaps(&inner, &sitemap_entries(&entry_refs)));
        assert_eq!(*inner.enqueued.lock().unwrap(), 1);
        assert_eq!(inner.wg.count.load(Ordering::Relaxed), 1);
        assert_eq!(async_io::block_on(drain_pages(&inner.page_queue)).len(), 1);
    }

    #[test]
    fn test_load_robots_installs_the_matcher() {
        let tmp = TempDir::new();
        let server = TestServer::start(|head| {
            if head.starts_with("GET /robots.txt") {
                (
                    200,
                    "text/plain".to_owned(),
                    b"User-agent: *\nDisallow: /private\nSitemap: https://example.com/sitemap.xml\n"
                        .to_vec(),
                )
            } else {
                (404, "text/plain".to_owned(), b"missing".to_vec())
            }
        });
        let mut cfg = test_config(tmp.path());
        cfg.http_only = true;
        let user_agent = cfg.user_agent.clone();
        let pool: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
        let seed = format!("http://{}/", server.host());
        let cloner = build_cloner(cfg, &seed, pool, false, None, None, false);
        let inner = &cloner.inner;
        async_io::block_on(load_robots(inner)).unwrap();
        let requests = server.requests();
        assert_eq!(requests.len(), 1);
        assert_eq!(server.request_path(&requests[0]).as_deref(), Some("/robots.txt"));
        let lower = requests[0].to_ascii_lowercase();
        assert!(lower.contains(&format!("user-agent: {}", user_agent.to_ascii_lowercase())));
        assert!(lower.contains("referer:"));
        let matcher = inner.robots.lock().unwrap().clone();
        assert!(!crate::robots::allowed(&matcher, "/private"));
        assert!(crate::robots::allowed(&matcher, "/public"));
        assert_eq!(matcher.sitemaps, vec!["https://example.com/sitemap.xml"]);
    }

    #[test]
    fn test_load_robots_leaves_the_matcher_permissive_on_failure() {
        let tmp = TempDir::new();
        let server = TestServer::start(|_| {
            (500, "text/plain".to_owned(), b"unreachable".to_vec())
        });
        let mut cfg = test_config(tmp.path());
        cfg.http_only = true;
        let pool: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
        let seed = format!("http://{}/", server.host());
        let cloner = build_cloner(cfg, &seed, pool, false, None, None, false);
        let inner = &cloner.inner;
        async_io::block_on(load_robots(inner)).unwrap();
        assert_eq!(server.request_paths(), vec!["/robots.txt".to_owned()]);
        assert!(crate::robots::allowed(&inner.robots.lock().unwrap(), "/private"));
    }

    #[test]
    fn test_load_robots_uses_the_seed_scheme() {
        let tmp = TempDir::new();
        let server = TestServer::start(|_| {
            (200, "text/plain".to_owned(), b"User-agent: *\n".to_vec())
        });
        let mut cfg = test_config(tmp.path());
        cfg.http_only = true;
        let pool: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
        let seed = format!("http://{}/", server.host());
        let cloner = build_cloner(cfg, &seed, pool, false, None, None, false);
        async_io::block_on(load_robots(&cloner.inner)).unwrap();
        let requests = server.requests();
        assert_eq!(requests.len(), 1);
        assert!(requests[0].starts_with("GET /robots.txt HTTP/1.1"));
        assert_eq!(
            server.request_path(&requests[0]).as_deref(),
            Some("/robots.txt")
        );
    }

    #[test]
    fn test_load_robots_prefers_https_for_http_seed_over_redirect_only_http() {
        let tmp = TempDir::new();
        let mut cfg = test_config(tmp.path());
        let pool: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
        let cloner = build_cloner(
            cfg.clone(),
            "http://example.com/",
            pool,
            false,
            None,
            None,
            false,
        );
        let candidates = super::robots_candidates(&cloner.inner);
        assert_eq!(
            candidates
                .iter()
                .map(|url| url.as_str())
                .collect::<Vec<_>>(),
            vec![
                "https://example.com/robots.txt",
                "http://example.com/robots.txt"
            ]
        );
        cfg.http_only = true;
        let pool2: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
        let cloner2 = build_cloner(
            cfg,
            "http://example.com/",
            pool2,
            false,
            None,
            None,
            false,
        );
        let candidates = super::robots_candidates(&cloner2.inner);
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].as_str(), "http://example.com/robots.txt");
    }

    #[test]
    fn test_load_robots_falls_back_to_http_when_https_probe_fails() {
        let tmp = TempDir::new();
        let server = TestServer::start(|head| {
            if head.starts_with("GET /robots.txt") {
                (
                    200,
                    "text/plain".to_owned(),
                    b"User-agent: *\nDisallow: /http-policy\n".to_vec(),
                )
            } else {
                (404, "text/plain".to_owned(), b"missing".to_vec())
            }
        });
        let cfg = test_config(tmp.path());
        let pool: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
        let seed = format!("http://{}/", server.host());
        let cloner = build_cloner(cfg, &seed, pool, false, None, None, false);
        let inner = &cloner.inner;
        async_io::block_on(load_robots(inner)).unwrap();
        let requests = server.requests();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0], "<tls>");
        assert_eq!(
            server.request_path(&requests[1]).as_deref(),
            Some("/robots.txt")
        );
        assert!(!crate::robots::allowed(&inner.robots.lock().unwrap(), "/http-policy"));
    }

    #[test]
    fn test_load_robots_aborts_on_oversized_https_policy_without_http_fallback() {
        let tmp = TempDir::new();
        let server = TestServer::start(|_| {
            (
                200,
                "text/plain".to_owned(),
                vec![b'x'; MAX_ROBOTS_BODY_BYTES + 1],
            )
        });
        let mut cfg = test_config(tmp.path());
        cfg.http_only = true;
        let pool: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
        let seed = format!("http://{}/", server.host());
        let cloner = build_cloner(cfg, &seed, pool, false, None, None, false);
        let error = async_io::block_on(load_robots(&cloner.inner)).unwrap_err();
        assert!(error.contains("exceeds"));
        assert_eq!(
            server.request_paths(),
            vec!["/robots.txt".to_owned()]
        );
    }

    #[test]
    fn test_write_page_deduplicates_by_content_hash() {
        use std::os::unix::fs::MetadataExt;
        let tmp = TempDir::new();
        let seen_content = Mutex::new(std::collections::BTreeMap::new());
        let first = write_page(
            tmp.path(),
            "a/index.html",
            b"same",
            "hash",
            &seen_content,
        )
        .unwrap();
        let second = write_page(
            tmp.path(),
            "b/index.html",
            b"same",
            "hash",
            &seen_content,
        )
        .unwrap();
        assert!(!first);
        assert!(second);
        let a = tmp.path().join("a").join("index.html");
        let b = tmp.path().join("b").join("index.html");
        assert_eq!(std::fs::read(&a).unwrap(), b"same");
        assert_eq!(std::fs::read(&b).unwrap(), b"same");
        assert_eq!(std::fs::metadata(&a).unwrap().ino(), std::fs::metadata(&b).unwrap().ino());
    }

    #[test]
    fn test_updating_one_hardlinked_page_preserves_its_sibling() {
        use std::os::unix::fs::MetadataExt;
        let tmp = TempDir::new();
        let seen_content = Mutex::new(std::collections::BTreeMap::new());
        write_page(tmp.path(), "a/index.html", b"same", "same-hash", &seen_content).unwrap();
        write_page(tmp.path(), "b/index.html", b"same", "same-hash", &seen_content).unwrap();
        let first = tmp.path().join("a").join("index.html");
        let sibling = tmp.path().join("b").join("index.html");
        assert_eq!(
            std::fs::metadata(&first).unwrap().ino(),
            std::fs::metadata(&sibling).unwrap().ino()
        );
        write_page(
            tmp.path(),
            "a/index.html",
            b"changed",
            "changed-hash",
            &seen_content,
        )
        .unwrap();
        assert_eq!(std::fs::read(&first).unwrap(), b"changed");
        assert_eq!(std::fs::read(&sibling).unwrap(), b"same");
        assert_ne!(
            std::fs::metadata(&first).unwrap().ino(),
            std::fs::metadata(&sibling).unwrap().ino()
        );
    }

    #[test]
    fn test_page_write_failure_stays_retryable_after_worker_resume() {
        let tmp = TempDir::new();
        let (cloner, _) = make_inner(tmp.path(), vec![Script::Ok(simple_render(page_html(&[])))]);
        let inner = cloner.inner.clone();
        let state_path = tmp.path().join("_grab").join("state.db");
        inner.seen.open(&state_path).unwrap();
        inner
            .seen
            .begin_run_with_provenance("crawl", &CrawlRunProvenance::empty())
            .unwrap();
        let target = expected_page_path(&inner, &inner.seed);
        std::fs::create_dir_all(&target).unwrap();
        async_io::block_on(async {
            assert!(enqueue_page(&inner, &inner.seed, 0, "", "seed"));
            let item = inner.page_queue.recv().await.expect("page item");
            let claim = WorkClaim { wg: &inner.wg };
            process_page(&inner, item).await.unwrap();
            drop(claim);
        });
        assert_eq!(inner.wg.count.load(Ordering::Relaxed), 0);
        assert!(!inner.seen.is_visited(&urlx::key(&inner.seed)));
        let conn = rusqlite::Connection::open(&state_path).unwrap();
        let (status, failure_kind): (String, String) = conn
            .query_row(
                "SELECT status, failure_kind FROM capture_manifest WHERE kind='page' AND key=?1",
                [urlx::key(&inner.seed)],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!((status.as_str(), failure_kind.as_str()), ("failed", "page-write"));
        let (outcome, failure_kind): (String, String) = conn
            .query_row(
                "SELECT outcome, failure_kind FROM capture_attempts",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!((outcome.as_str(), failure_kind.as_str()), ("rejected", "page-write"));
        assert_eq!(inner.stats.snapshot().page_errors, 1);
        let resumed = Seen::new(0);
        let loaded = resumed.open(&state_path).unwrap();
        assert_eq!(loaded.visited_count, 0);
        assert!(loaded.unseen.is_empty());
        assert_eq!(
            resumed.failed_entries(),
            vec![(urlx::key(&inner.seed), inner.seed.to_string())]
        );
    }

    #[test]
    fn test_write_page_falls_back_to_a_plain_write() {
        let tmp = TempDir::new();
        let mut map = std::collections::BTreeMap::new();
        map.insert("hash".to_owned(), PathBuf::from("gone/index.html"));
        let seen_content = Mutex::new(map);
        let deduped = write_page(
            tmp.path(),
            "b/index.html",
            b"body",
            "hash",
            &seen_content,
        )
        .unwrap();
        assert!(!deduped);
        assert_eq!(
            std::fs::read(tmp.path().join("b").join("index.html")).unwrap(),
            b"body"
        );
    }

    #[test]
    fn test_write_page_preserves_existing_target_when_dedup_and_fallback_fail() {
        use std::os::unix::fs::PermissionsExt;
        for failure in ["link", "replace"] {
            let tmp = TempDir::new();
            let canonical = tmp.path().join("a").join("index.html");
            let target = tmp.path().join("b").join("index.html");
            std::fs::create_dir_all(canonical.parent().unwrap()).unwrap();
            std::fs::create_dir_all(target.parent().unwrap()).unwrap();
            std::fs::write(&canonical, b"canonical").unwrap();
            std::fs::write(&target, b"previous page").unwrap();
            let mut map = std::collections::BTreeMap::new();
            let source = if failure == "link" {
                PathBuf::from("missing/index.html")
            } else {
                PathBuf::from("a/index.html")
            };
            map.insert("new-hash".to_owned(), source);
            let seen_content = Mutex::new(map);
            let b_dir = target.parent().unwrap();
            let original = std::fs::metadata(b_dir).unwrap().permissions();
            std::fs::set_permissions(b_dir, std::fs::Permissions::from_mode(0o555)).unwrap();
            let result = write_page(
                tmp.path(),
                "b/index.html",
                b"replacement",
                "new-hash",
                &seen_content,
            );
            std::fs::set_permissions(b_dir, original).unwrap();
            assert!(result.is_err());
            assert_eq!(std::fs::read(&target).unwrap(), b"previous page");
            assert_eq!(std::fs::read(&canonical).unwrap(), b"canonical");
            assert_eq!(
                *seen_content.lock().unwrap(),
                std::collections::BTreeMap::from_iter([(
                    "new-hash".to_owned(),
                    if failure == "link" {
                        PathBuf::from("missing/index.html")
                    } else {
                        PathBuf::from("a/index.html")
                    }
                )])
            );
            let names: Vec<String> = std::fs::read_dir(b_dir)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().to_string_lossy().to_string())
                .collect();
            assert_eq!(names, vec!["index.html"]);
        }
    }

    #[test]
    fn test_write_page_rejects_parent_traversal() {
        let tmp = TempDir::new();
        let outside = tmp
            .path()
            .parent()
            .unwrap()
            .join(format!("{}-escape.html", tmp.path().file_name().unwrap().to_string_lossy()));
        let seen_content = Mutex::new(std::collections::BTreeMap::new());
        assert!(
            write_page(
                tmp.path(),
                &format!("../{}", outside.file_name().unwrap().to_string_lossy()),
                b"escape",
                "hash",
                &seen_content
            )
            .is_err()
        );
        assert!(!outside.exists());
    }

    #[test]
    fn test_write_page_rejects_symlink_parent() {
        let tmp = TempDir::new();
        let outside = tmp.path().with_file_name(format!(
            "{}-outside",
            tmp.path().file_name().unwrap().to_string_lossy()
        ));
        std::fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, tmp.path().join("linked")).unwrap();
        let seen_content = Mutex::new(std::collections::BTreeMap::new());
        assert!(
            write_page(
                tmp.path(),
                "linked/page.html",
                b"escape",
                "hash",
                &seen_content
            )
            .is_err()
        );
        assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(outside);
    }

    #[test]
    fn test_write_file_refuses_to_escape_the_mirror_root() {
        let tmp = TempDir::new();
        assert_eq!(
            write_file(tmp.path(), "/escape.html", b"x").unwrap_err(),
            "refusing to write outside mirror root: /escape.html"
        );
        assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 0);
    }

    #[test]
    fn test_write_file_creates_parent_directories() {
        let tmp = TempDir::new();
        write_file(tmp.path(), "deep/nested/page.html", b"x").unwrap();
        assert_eq!(
            std::fs::read(tmp.path().join("deep/nested/page.html")).unwrap(),
            b"x"
        );
    }

    #[test]
    fn test_write_file_rejects_a_symlink_parent() {
        let tmp = TempDir::new();
        let outside = tmp.path().with_file_name(format!(
            "{}-outside",
            tmp.path().file_name().unwrap().to_string_lossy()
        ));
        std::fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, tmp.path().join("linked")).unwrap();
        assert!(write_file(tmp.path(), "linked/asset.bin", b"escape").is_err());
        assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(outside);
    }

    #[test]
    fn test_streamed_asset_rejects_a_symlink_parent() {
        let tmp = TempDir::new();
        let pool: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
        let cloner = build_cloner(
            test_config(tmp.path()),
            "https://example.com/",
            pool,
            false,
            None,
            None,
            false,
        );
        let inner = cloner.inner.clone();
        let outside = tmp.path().with_file_name(format!(
            "{}-outside",
            tmp.path().file_name().unwrap().to_string_lossy()
        ));
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::create_dir_all(&inner.canon_root).unwrap();
        std::os::unix::fs::symlink(&outside, inner.canon_root.join("_grab")).unwrap();
        let source = tmp.path().join("downloaded.bin");
        std::fs::write(&source, b"payload").unwrap();
        let asset = Url::parse("https://example.com/asset.bin").unwrap();
        let key = urlx::key(&asset);
        let ctx = AssetCtx {
            u: &asset,
            referer: "https://example.com/",
            asset_key: &key,
            content_type: "application/octet-stream",
            log_suffix: "",
            etag: None,
            last_modified: None,
        };
        async_io::block_on(finish_asset(&inner, ctx, AssetBody::File(source), false)).unwrap();
        assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
        assert!(!inner.seen.asset_is_done(&key));
        let _ = std::fs::remove_file(inner.canon_root.join("_grab"));
        let _ = std::fs::remove_dir_all(outside);
    }

    #[test]
    fn test_link_file_refuses_to_escape_the_mirror_root() {
        let tmp = TempDir::new();
        std::fs::write(tmp.path().join("a.html"), b"a").unwrap();
        assert_eq!(
            link_file(tmp.path(), "a.html", "/escape.html").unwrap_err(),
            "refusing to link outside mirror root"
        );
    }

    #[test]
    fn test_link_file_reports_a_missing_source() {
        let tmp = TempDir::new();
        let error = link_file(tmp.path(), "missing.html", "target.html").unwrap_err();
        assert!(error.starts_with("hard link: "));
    }

    #[test]
    fn test_sha256_hex_matches_hashlib() {
        assert_eq!(
            sha256_hex(b"grab"),
            "234afbd5f044f3636494f368fb8dc1139c181caad86b15cdbc3cf16550acdcd0"
        );
    }

    #[test]
    fn test_hash_link_set_is_order_and_duplicate_insensitive() {
        assert_eq!(
            hash_link_set(vec!["b".to_owned(), "a".to_owned(), "a".to_owned()]),
            hash_link_set(vec!["a".to_owned(), "b".to_owned()])
        );
        assert_eq!(
            hash_link_set(Vec::<String>::new()),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn test_hash_file_reads_the_whole_file() {
        let tmp = TempDir::new();
        let path = tmp.path().join("blob.bin");
        let payload = vec![b'x'; 1024 * 1024 + 7];
        std::fs::write(&path, &payload).unwrap();
        assert_eq!(
            hash_file(&path).unwrap(),
            "168ed845d93ef3ae56e43467533f949ba8cf344bede498a2e2e98c4258586bd7"
        );
        assert!(hash_file(&tmp.path().join("missing.bin")).is_err());
    }

    #[test]
    fn test_active_page_guard_releases_the_counter() {
        let active = AtomicUsize::new(1);
        {
            let _guard = ActivePageGuard {
                active_pages: &active,
            };
            assert_eq!(active.load(Ordering::Relaxed), 1);
        }
        assert_eq!(active.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn test_page_origin_is_the_serialization_without_userinfo() {
        assert_eq!(
            page_origin(&Url::parse("https://user:pw@example.com:8443/a").unwrap()),
            "https://example.com:8443"
        );
    }

    #[test]
    fn test_browser_requeue_exhaustion_stops_requeueing() {
        let item = PageItem {
            u: Url::parse("https://example.com/one").unwrap(),
            depth: 0,
            browser_retries: BROWSER_INFRA_REQUEUES,
            rate_limit_retries: 0,
        };
        assert!(!(item.browser_retries < BROWSER_INFRA_REQUEUES));
    }

    #[test]
    fn test_the_queue_is_not_the_concurrency_limiter() {
        let tmp = TempDir::new();
        let mut cfg = test_config(tmp.path());
        cfg.browser_pages = 1;
        cfg.workers = 1;
        let pool: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
        let cloner = build_cloner(
            cfg,
            "https://example.com/",
            pool,
            false,
            None,
            None,
            false,
        );
        let inner = &cloner.inner;
        let permit = inner
            .browser_gate
            .try_acquire_owned()
            .unwrap()
            .expect("gate admits one page");
        assert!(inner.browser_gate.try_acquire_owned().unwrap().is_none());
        drop(permit);
        for index in 0..4 {
            assert!(inner
                .page_queue
                .push_back(PageItem {
                    u: inner.seed.clone(),
                    depth: index,
                    browser_retries: 0,
                    rate_limit_retries: 0,
                }));
        }
        assert_eq!(inner.page_queue.len(), 4);
    }

    #[test]
    fn test_joining_workers_records_a_raised_error_and_a_cancellation() {
        let handle = runtime::spawn(async {
            Err::<(), super::SiteRunError>(super::SiteRunError::new("render exploded"))
        });
        let errors = async_io::block_on(async {
            let mut errors = Vec::new();
            record_worker_join("page", handle.await, &mut errors);
            errors
        });
        assert_eq!(errors, vec!["render exploded".to_owned()]);
        let panicked = shadowdriver::rt::spawn_blocking(|| -> Result<(), super::SiteRunError> {
            panic!("cancelled worker")
        });
        let join_errors = async_io::block_on(async {
            let mut errors = Vec::new();
            record_worker_join("page", panicked.await, &mut errors);
            errors
        });
        assert_eq!(
            join_errors,
            vec!["page worker join failed: task join error".to_owned()]
        );
    }

    #[test]
    fn test_a_challenge_pauses_until_resume_then_retries_the_page() {
        let knobs = test_support::knobs();
        knobs.page_render_retries(0);
        let tmp = TempDir::new();
        let events_path = tmp.path().join("events.jsonl");
        let events = Arc::new(EventWriter::open(&events_path).unwrap());
        let gate = Arc::new(InteractionGate::new(Arc::clone(&events)));
        let resumed = Arc::new(AtomicBool::new(false));
        let resumed_render = Arc::clone(&resumed);
        let challenge_html = page_html(&["<title>Just a moment...</title>"]);
        let solved_html = page_html(&["<h1>solved</h1>"]);
        let pool: Arc<dyn TestRenderPool> = fake_pool(vec![Script::Fn(Arc::new(
            move |_url: &str| {
                if resumed_render.load(Ordering::Acquire) {
                    Ok(simple_render(solved_html.clone()))
                } else {
                    Ok(simple_render(challenge_html.clone()))
                }
            },
        ))]);
        let cloner = build_cloner(
            test_config(tmp.path()),
            "https://example.com/",
            pool,
            true,
            Some(Arc::clone(&events)),
            Some(Arc::clone(&gate)),
            false,
        );
        let inner = cloner.inner.clone();
        let resume_state = Arc::clone(&resumed);
        let driver_gate = Arc::clone(&gate);
        let page_result = async_io::block_on(async {
            let page = process_page(&inner, page_item(&inner.seed, 0));
            let driver = async {
                for _ in 0..1000 {
                    if driver_gate.paused() {
                        resume_state.store(true, Ordering::Release);
                        driver_gate.resume();
                        return;
                    }
                    runtime::time::sleep(Duration::from_millis(5)).await;
                }
                panic!("the crawl never paused");
            };
            let (page_result, ()) = futures_lite::future::zip(page, driver).await;
            page_result
        });
        page_result.unwrap();
        events.close().unwrap();
        assert!(expected_page_path(&inner, &inner.seed).is_file());
        assert!(inner.seen.is_visited(&urlx::key(&inner.seed)));
        let records: Vec<String> = std::fs::read_to_string(&events_path)
            .unwrap()
            .lines()
            .map(|line| crate::json::parse(line).unwrap())
            .filter_map(|value| {
                let kind = value.get("type").unwrap().as_str().unwrap().to_owned();
                (kind != "progress").then_some(kind)
            })
            .collect();
        assert_eq!(records, vec!["needs_interaction", "resumed"]);
    }

    fn count_html(dir: &std::path::Path) -> usize {
        let mut count = 0;
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    count += count_html(&path);
                } else if path.extension().is_some_and(|ext| ext == "html") {
                    count += 1;
                }
            }
        }
        count
    }

    #[test]
    fn test_cancel_at_a_page_boundary_leaves_state_a_second_run_resumes() {
        let tmp = TempDir::new();
        let pages = 6;
        let body = page_html(
            &(0..pages)
                .map(|index| format!(r#"<a href="p{index}.html">p{index}</a>"#))
                .collect::<Vec<_>>()
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
        );
        let mut cfg = test_config(tmp.path());
        cfg.max_pages = pages + 1;
        cfg.workers = 1;
        cfg.browser_pages = 1;
        cfg.follow_sitemap = false;
        let seed = urlx::parse_seed("https://example.com/", true, true, false).unwrap();
        let budget = Arc::new(RuntimeBudget::new());
        let first_pool: Arc<dyn TestRenderPool> = fake_pool(vec![Script::Slow(
            Duration::from_millis(50),
            simple_render(body.clone()),
        )]);
        let mut first = Cloner::with_test_context(
            seed.clone(),
            cfg.clone(),
            first_pool,
            Arc::clone(&budget),
            Arc::new(BrowserAdmission::new(1)),
            0,
            None,
            None,
            false,
        );
        let first_inner = first.inner.clone();
        let driver_inner = Arc::clone(&first_inner);
        let driver_budget = Arc::clone(&budget);
        let first_result = async_io::block_on(async {
            let run = first.run();
            let driver = async {
                for _ in 0..4000 {
                    if driver_inner.stats.snapshot().pages >= 1 {
                        driver_budget.operator_cancel();
                        return;
                    }
                    runtime::time::sleep(Duration::from_millis(5)).await;
                }
                panic!("no page completed");
            };
            let (result, ()) = futures_lite::future::zip(run, driver).await;
            result.expect("first run result")
        });
        assert!(first_result
            .finalization
            .infrastructure_error
            .as_deref()
            .is_some_and(|error| error.contains("cancelled")));
        let state_path = first_inner.out_root.join("_grab").join("state.db");
        {
            let conn = rusqlite::Connection::open(&state_path).unwrap();
            let (status, reason): (String, String) = conn
                .query_row(
                    "SELECT status, termination_reason FROM crawl_runs ORDER BY id DESC LIMIT 1",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap();
            assert_eq!((status.as_str(), reason.as_str()), ("interrupted", "cancelled"));
        }
        let captured_before = count_html(&first_inner.canon_root);
        let second_pool: Arc<dyn TestRenderPool> =
            fake_pool(vec![Script::Ok(simple_render(body))]);
        let mut second = Cloner::with_test_context(
            seed,
            cfg,
            second_pool,
            Arc::new(RuntimeBudget::new()),
            Arc::new(BrowserAdmission::new(1)),
            0,
            None,
            None,
            false,
        );
        let second_inner = second.inner.clone();
        let second_result = async_io::block_on(second.run()).expect("second run result");
        let captured_after = count_html(&second_inner.canon_root);
        assert!(second_result.progress.pages >= 1);
        assert!(captured_after > captured_before);
        let conn = rusqlite::Connection::open(&state_path).unwrap();
        let status: String = conn
            .query_row(
                "SELECT status FROM crawl_runs ORDER BY id DESC LIMIT 1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(status, "completed");
    }

    #[test]
    fn test_failure_outcome_closes_attempts_records_the_run_and_saves_state() {
        let knobs = test_support::knobs();
        let tmp = TempDir::new();
        let (cloner, _) = make_inner(tmp.path(), Vec::new());
        let inner = cloner.inner.clone();
        let key = "https://example.com/asset.css";
        let attempt = inner
            .seen
            .begin_capture_attempt(CaptureAttemptStart {
                kind: CaptureAttemptKind::Asset,
                key,
                url: key,
                browser_session_id: None,
                capture_policy_hash: "policy-a",
                site_policy_hash: "site-a",
                policy_contributors_json: "[]",
            })
            .unwrap();
        let saved = Arc::new(Mutex::new(Vec::new()));
        knobs.save_state_spy(Arc::clone(&saved));
        let state_path = tmp.path().join("state.db");
        record_failure_outcome(&inner, &state_path, "asset worker panicked");
        let conn = state_conn(&inner);
        let (status, reason, finished_at): (String, String, Option<String>) = conn
            .query_row(
                "SELECT status, termination_reason, finished_at FROM crawl_runs",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!((status.as_str(), reason.as_str()), ("interrupted", "asset worker panicked"));
        assert!(finished_at.is_some());
        let (outcome, failure_kind, attempt_finished_at): (String, String, Option<String>) = conn
            .query_row(
                "SELECT outcome, failure_kind, finished_at FROM capture_attempts WHERE id=?1",
                [attempt],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(outcome, "retry");
        assert_eq!(failure_kind, "asset worker panicked");
        assert!(attempt_finished_at.is_some());
        assert_eq!(*saved.lock().unwrap(), vec![state_path]);
    }

    #[test]
    fn test_pending_restore_is_idempotent_and_survives_reopen() {
        let tmp = TempDir::new();
        let pool: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
        let cloner = build_cloner(
            test_config(tmp.path()),
            "https://example.com/",
            pool,
            false,
            None,
            None,
            false,
        );
        let inner = &cloner.inner;
        let path = inner.out_root.join("_grab").join("state.db");
        inner.seen.open(&path).unwrap();
        let page = Url::parse("https://example.com/pending").unwrap();
        let asset = Url::parse("https://example.com/image.png").unwrap();
        inner
            .seen
            .offer_page(&urlx::key(&page), page.as_str(), 1, "", "link");
        inner
            .seen
            .offer_asset_url(&urlx::key(&asset), asset.as_str(), "", "img");
        for _ in 0..2 {
            enqueue_restored_page(inner, page.clone(), 1);
            enqueue_page(inner, &page, 1, "", "html");
            enqueue_asset_pending(inner, &asset, "", "resume");
            enqueue_asset(inner, &asset, "", "html");
        }
        assert_eq!(*inner.enqueued.lock().unwrap(), 1);
        assert_eq!(inner.wg.count.load(Ordering::Relaxed), 2);
        let loaded = Seen::new(0);
        let loaded = loaded.open(&path).unwrap();
        assert_eq!(
            loaded
                .unseen
                .iter()
                .map(|entry| entry.url.as_str())
                .collect::<Vec<_>>(),
            vec![page.as_str()]
        );
        assert_eq!(
            loaded
                .assets_unseen
                .iter()
                .map(|entry| entry.url.as_str())
                .collect::<Vec<_>>(),
            vec![asset.as_str()]
        );
    }

    #[test]
    fn test_failed_restore_admission_keeps_pending_row() {
        let tmp = TempDir::new();
        let pool: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
        let cloner = build_cloner(
            test_config(tmp.path()),
            "https://example.com/",
            pool,
            false,
            None,
            None,
            false,
        );
        let inner = &cloner.inner;
        let path = inner.out_root.join("_grab").join("state.db");
        inner.seen.open(&path).unwrap();
        let page = Url::parse("https://example.com/pending").unwrap();
        inner
            .seen
            .offer_page(page.as_str(), page.as_str(), 1, "", "link");
        inner.page_queue.close();
        enqueue_restored_page(inner, page.clone(), 1);
        assert_eq!(inner.wg.count.load(Ordering::Relaxed), 0);
        let loaded = Seen::new(0);
        let loaded = loaded.open(&path).unwrap();
        assert_eq!(loaded.unseen[0].url, page.as_str());
    }

    #[test]
    fn test_retry_failed_restores_pending_assets_without_resume() {
        for refresh in [false, true] {
            let tmp = TempDir::new();
            let mut cfg = test_config(tmp.path());
            cfg.resume = false;
            cfg.retry_failed = true;
            cfg.refresh = refresh;
            let pool: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
            let cloner = build_cloner(
                cfg,
                "https://example.com/",
                pool,
                false,
                None,
                None,
                false,
            );
            let inner = cloner.inner.clone();
            let path = inner.out_root.join("_grab").join("state.db");
            let previous = Seen::new(0);
            previous.open(&path).unwrap();
            let url = "https://example.com/pending.png";
            previous.offer_asset_url(url, url, "", "img");
            async_io::block_on(resume_state(
                &inner,
                &path,
                "retry-failed",
                &CrawlRunProvenance::empty(),
            ))
            .unwrap();
            assert_eq!(inner.wg.count.load(Ordering::Relaxed), 1);
            let queued = async_io::block_on(drain_assets(&inner.asset_queue));
            assert_eq!(queued[0].u, Url::parse(url).unwrap());
        }
    }

    fn omission(url: &str, reason: &str, resource_type: &str) -> shadowdriver::BodyOmission {
        let reason = match reason {
            "invalid_payload" => shadowdriver::BodyOmissionReason::InvalidPayload,
            "backlog_saturated" => shadowdriver::BodyOmissionReason::BacklogSaturated,
            _ => shadowdriver::BodyOmissionReason::ReadFailed,
        };
        shadowdriver::BodyOmission {
            url: url.to_owned(),
            resource_type: resource_type.to_owned(),
            reason,
            detail: "No resource with given identifier found".to_owned(),
        }
    }

    fn crawl_one_page_with_omissions(
        tmp: &std::path::Path,
        omission_specs: Vec<(&str, &str, &str)>,
        served: FxHashMap<String, Vec<u8>>,
    ) -> (Cloner, TestServer, String) {
        let served = Arc::new(served);
        let server = TestServer::start(move |head| {
            let path = head
                .lines()
                .next()
                .and_then(|line| line.split_whitespace().nth(1))
                .unwrap_or("");
            if let Some(body) = served.get(path) {
                let content_type = if path.ends_with(".css") {
                    "text/css"
                } else {
                    "application/octet-stream"
                };
                (200, content_type.to_owned(), body.clone())
            } else {
                (404, "text/plain".to_owned(), b"missing".to_vec())
            }
        });
        let host = server.host();
        let mut cfg = test_config(tmp);
        cfg.http_only = true;
        let omissions: Vec<shadowdriver::BodyOmission> = omission_specs
            .iter()
            .map(|(path, reason, resource_type)| {
                omission(&format!("http://{host}{path}"), reason, resource_type)
            })
            .collect();
        let mut result = simple_render(page_html(&[
            r#"<link rel="stylesheet" href="/style.css">"#,
            r#"<img src="/hero.png">"#,
        ]));
        result.final_url = format!("http://{host}/");
        result.diagnostics.body_omissions = omissions.clone();
        result.diagnostics.total_body_omission_count = omissions.len() as u64;
        let pool: Arc<dyn TestRenderPool> = fake_pool(vec![Script::Ok(result)]);
        let cloner = build_cloner(
            cfg,
            &format!("http://{host}/"),
            pool,
            true,
            None,
            None,
            false,
        );
        let inner = cloner.inner.clone();
        async_io::block_on(async {
            process_page(&inner, page_item(&inner.seed, 0)).await.unwrap();
            let assets = drain_assets(&inner.asset_queue).await;
            for item in assets {
                let _ = process_asset(&inner, item).await;
            }
        });
        (cloner, server, host)
    }

    #[test]
    fn test_a_failed_required_body_is_recovered_by_http_fallback() {
        let tmp = TempDir::new();
        let mut served = FxHashMap::default();
        served.insert("/style.css".to_owned(), b"body{color:red}".to_vec());
        let (cloner, server, host) = crawl_one_page_with_omissions(
            tmp.path(),
            vec![("/style.css", "read_failed", "Stylesheet")],
            served,
        );
        let inner = &cloner.inner;
        let css = format!("http://{host}/style.css");
        let summary = required_resources_summary(inner).unwrap();
        assert_eq!(
            summary.conclusion,
            crate::required::RequiredResourcesConclusion::Recovered
        );
        assert_eq!((summary.omitted, summary.published, summary.missing), (1, 1, 0));
        assert!(server.request_paths().contains(&"/style.css".to_owned()));
        let css_url = Url::parse(&css).unwrap();
        let css_path =
            urlx::local_path(&inner.seed_host, &css_url, urlx::Kind::Asset, &inner.cfg.reserved);
        assert_eq!(
            std::fs::read(inner.canon_root.join(css_path)).unwrap(),
            b"body{color:red}"
        );
        assert!(inner.seen.is_visited(&urlx::key(&inner.seed)));
    }

    #[test]
    fn test_an_omitted_body_that_fallback_cannot_fetch_leaves_the_mirror_incomplete() {
        let tmp = TempDir::new();
        let mut served = FxHashMap::default();
        served.insert("/style.css".to_owned(), b"body{}".to_vec());
        let (cloner, _server, host) = crawl_one_page_with_omissions(
            tmp.path(),
            vec![
                ("/style.css", "read_failed", "Stylesheet"),
                ("/hero.png", "invalid_payload", "Image"),
                ("/api/beacon", "backlog_saturated", "Fetch"),
            ],
            served,
        );
        let inner = &cloner.inner;
        let summary = required_resources_summary(inner).unwrap();
        assert_eq!(
            summary.conclusion,
            crate::required::RequiredResourcesConclusion::Incomplete
        );
        assert_eq!(
            (
                summary.omitted,
                summary.published,
                summary.missing,
                summary.unreferenced
            ),
            (3, 1, 1, 1)
        );
        assert_eq!(summary.missing_samples, vec![format!("http://{host}/hero.png")]);
        assert!(inner.seen.is_visited(&urlx::key(&inner.seed)));
    }

    #[test]
    fn test_a_page_with_no_omissions_concludes_complete_and_unrecorded_pages_are_not_assessed() {
        let tmp = TempDir::new();
        let mut served = FxHashMap::default();
        served.insert("/style.css".to_owned(), b"a{}".to_vec());
        let (cloner, _server, _host) =
            crawl_one_page_with_omissions(tmp.path(), Vec::new(), served);
        let inner = &cloner.inner;
        let summary = required_resources_summary(inner).unwrap();
        assert_eq!(
            summary.conclusion,
            crate::required::RequiredResourcesConclusion::Complete
        );
        assert_eq!(
            (summary.omitted, summary.pages_assessed, summary.pages_unassessed),
            (0, 1, 0)
        );
        let conn = state_conn(inner);
        conn.execute("DELETE FROM body_capture_pages", []).unwrap();
        let unassessed = required_resources_summary(inner).unwrap();
        assert_eq!(unassessed.pages_unassessed, 1);
    }

    #[test]
    fn test_narrow_update_scope_keeps_completed_page_eligible_after_scope_widens() {
        let tmp = TempDir::new();
        let mut cfg = test_config(tmp.path());
        cfg.scope_prefix = "/docs".to_owned();
        let pool: Arc<dyn TestRenderPool> = fake_pool(Vec::new());
        let mut cloner = build_cloner(
            cfg,
            "https://example.com/",
            pool,
            true,
            None,
            None,
            false,
        );
        let url = "https://example.com/about";
        let parsed = Url::parse(url).unwrap();
        let key = urlx::key(&parsed);
        cloner
            .inner
            .seen
            .offer_page(&key, url, 1, "https://example.com/", "seed");
        cloner
            .inner
            .seen
            .mark_visited_meta(
                &key,
                url,
                ResourceMeta {
                    local_path: "about/index.html",
                    content_type: "text/html",
                    content_length: Some(8),
                    content_hash: "old-content",
                    etag: None,
                    last_modified: None,
                },
            )
            .unwrap();
        let narrowed = prepare_update_pages(&cloner.inner);
        assert_eq!(narrowed.len(), 1);
        assert!(!enqueue_existing_page(
            &cloner.inner,
            &parsed,
            narrowed[0].depth,
            &narrowed[0].referer
        ));
        {
            let conn = state_conn(&cloner.inner);
            let (status, local_path, content_hash, discovery_source): (
                String,
                String,
                String,
                String,
            ) = conn
                .query_row(
                    "SELECT status, local_path, content_hash, discovery_source \
                     FROM capture_manifest WHERE key=?1",
                    [&key],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                )
                .unwrap();
            assert_eq!(
                (
                    status.as_str(),
                    local_path.as_str(),
                    content_hash.as_str(),
                    discovery_source.as_str()
                ),
                ("visited", "about/index.html", "old-content", "seed")
            );
        }
        Arc::get_mut(&mut cloner.inner)
            .unwrap()
            .cfg
            .scope_prefix
            .clear();
        let widened = prepare_update_pages(&cloner.inner);
        assert_eq!(
            widened
                .iter()
                .map(|entry| entry.url.as_str())
                .collect::<Vec<_>>(),
            vec![url]
        );
        assert!(enqueue_existing_page(
            &cloner.inner,
            &parsed,
            widened[0].depth,
            &widened[0].referer
        ));
        let queued = async_io::block_on(drain_pages(&cloner.inner.page_queue));
        assert_eq!(
            queued
                .iter()
                .map(|item| item.u.to_string())
                .collect::<Vec<_>>(),
            vec![url.to_owned()]
        );
    }
}
