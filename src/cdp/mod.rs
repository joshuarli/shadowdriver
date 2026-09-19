//! Shadowdriver's CDP transport.
//!
//! This module is the only place that speaks the DevTools wire protocol:
//! it opens the WebSocket, frames messages, correlates responses with
//! requests by id, routes events to subscribers, and owns connection
//! teardown. Command and event *shapes* come from
//! `shadowdriver-cdp-protocol` (generated from the pinned protocol snapshot);
//! nothing here re-declares protocol payloads by hand.
//!
//! The old stringly-typed transport lived inside `chromium.rs` and grew there.
//! This is a re-derivation of it against an explicit contract, because the
//! things that went wrong under stress were contract problems, not bugs of
//! detail. The contract, in the order it matters:
//!
//! # Deadlines are absolute
//!
//! A command's deadline is computed once, when the caller decides to send it,
//! and that same instant governs admission, queueing, the write, and the wait.
//! A phase that finishes early leaves its unused time to the next phase; a
//! retry never restarts the budget. [`wire::Deadline`] is the representation,
//! and every wait in this module is measured against it rather than against a
//! fresh duration.
//!
//! A command whose deadline has already passed is never started: the writer
//! checks the deadline it was handed and drops expired work instead of writing
//! it and cancelling the wait afterwards. A caller that drops a command future
//! cancels that command and nothing else.
//!
//! # Exactly one terminal outcome per command
//!
//! Every admitted command is registered in [`pending`] before a byte is
//! written, and reaches exactly one of: response, protocol error, deadline,
//! cancellation, session closure, or transport failure. Request ids are
//! allocated monotonically and never reused for the lifetime of the process,
//! so a late or duplicated reply cannot complete a newer request — it is
//! counted and dropped.
//!
//! # The connection is a handle, not a task
//!
//! [`Connection`] and [`Session`] are handles onto shared state; the reader and
//! writer tasks hold only weak references. Dropping the last handle therefore
//! tears the connection down instead of leaking it through a task that owns
//! itself. [`Connection::close`] initiates teardown synchronously (so cleanup
//! never depends on the command queue draining), and [`Connection::closed`]
//! awaits the durable completion of it. The first terminal reason wins: later
//! observations cannot rewrite why the connection died.
//!
//! # Nothing is unbounded
//!
//! In-flight commands, the write queue, each subscription's queue (by count
//! *and* bytes), and the diagnostic retention in [`metrics`] all have explicit
//! caps. Exceeding one produces a structured failure with evidence — never an
//! unbounded allocation, and never a silently dropped event that a caller
//! believes it received.
//!
//! # Liveness over fairness over throughput
//!
//! The reader task is never cancelled mid-frame: it is the only consumer of the
//! socket's read half, and resuming it after a partial frame is not possible.
//! It therefore never awaits anything that a slow subscriber could stall: event
//! delivery is a bounded, non-blocking push, and delivery happens outside any
//! registry lock. Shutdown of the reader is driven by the peer's close frame or
//! by socket shutdown, not by racing the read future against a signal.
//!
//! # Sessions are flat
//!
//! Shadowdriver attaches targets with `flatten: true` and addresses them with a
//! `sessionId` on each message; there is no nested session routing. Non-flat
//! attachment is rejected before anything is written (see the generated
//! `Target.attachToTarget` validation).

pub(crate) mod bridge;
pub(crate) mod connection;
pub mod metrics;
pub(crate) mod pending;
pub(crate) mod subscriptions;
#[cfg(test)]
pub(crate) mod testkit;
pub(crate) mod wire;

pub use connection::{Connection, ConnectionOptions, Session};
pub use metrics::{CdpMetricsRegistry, CdpTransportMetrics, CommandClass, ConnectionRole};

use std::sync::atomic::{AtomicU64, Ordering};

/// Number of shards in the pending-request registry.
///
/// The registry is read on every inbound message and written on every command;
/// sharding keeps the reader's lookup from serializing against unrelated
/// writers.
pub(crate) const PENDING_SHARDS: usize = 32;

/// Maximum commands admitted but not yet completed on one connection.
pub(crate) const MAX_IN_FLIGHT_COMMANDS: usize = 4096;

/// Maximum queued frames awaiting the writer.
///
/// Commands are bounded by [`MAX_IN_FLIGHT_COMMANDS`]; this additionally bounds
/// pongs and close frames, which do not pass through admission.
pub(crate) const WRITE_QUEUE_CAPACITY: usize = 1024;

/// Default budget for a single command, matching the historical 60s cap.
pub(crate) const DEFAULT_COMMAND_BUDGET: std::time::Duration = std::time::Duration::from_secs(60);

/// Total budget for establishing a session (DNS, connect, upgrade, retries).
pub(crate) const CONNECT_BUDGET: std::time::Duration = std::time::Duration::from_secs(30);

/// Budget for one upgrade attempt within [`CONNECT_BUDGET`].
pub(crate) const UPGRADE_ATTEMPT_BUDGET: std::time::Duration = std::time::Duration::from_secs(10);

/// Upgrade attempts (including the first) before giving up.
pub(crate) const UPGRADE_ATTEMPTS: usize = 3;

/// Default per-subscription event queue depth.
pub(crate) const SUBSCRIPTION_QUEUE_EVENTS: usize = 4096;

/// Default per-subscription event queue byte budget.
pub(crate) const SUBSCRIPTION_QUEUE_BYTES: usize = 8 * 1024 * 1024;

/// Lower bound for the tiny test budgets callers may inject.
///
/// Test seams take real durations so producers cannot accidentally configure a
/// connection with a budget that makes every command time out immediately.
pub(crate) const MIN_COMMAND_BUDGET: std::time::Duration = std::time::Duration::from_millis(1);

/// Monotonic request-id source.
///
/// Ids are never reused: the counter is checked rather than wrapped, so a
/// response that arrives after its request completed can never be matched to a
/// different, newer request. 2^63 in-flight commands is not a reachable state;
/// if the counter ever runs out, the connection reports exhaustion instead of
/// surprising a caller with a mis-delivered response.
#[derive(Debug)]
pub(crate) struct RequestIds(AtomicU64);

impl RequestIds {
    pub(crate) fn new() -> Self {
        Self(AtomicU64::new(1))
    }

    pub(crate) fn next(&self) -> Option<u64> {
        let id = self.0.fetch_add(1, Ordering::Relaxed);
        // Keep ids inside the range JSON numbers represent exactly.
        if id >= (1 << 53) {
            return None;
        }
        Some(id)
    }
}

/// Raise `counter` to `value` if `value` is larger.
pub(crate) fn high_water(counter: &AtomicU64, value: u64) {
    let mut current = counter.load(Ordering::Relaxed);
    while value > current {
        match counter.compare_exchange_weak(current, value, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return,
            Err(observed) => current = observed,
        }
    }
}

/// Apply a signed delta to a gauge, saturating at zero.
///
/// A gauge that saturated instead of wrapping is the difference between "no
/// commands in flight" and "2^64 commands in flight" in a stress report.
pub(crate) fn gauge_add(gauge: &AtomicU64, delta: i64) -> u64 {
    let mut current = gauge.load(Ordering::Acquire);
    loop {
        let next = if delta >= 0 {
            current.saturating_add(delta.unsigned_abs())
        } else {
            current.saturating_sub(delta.unsigned_abs())
        };
        match gauge.compare_exchange_weak(current, next, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => return next,
            Err(observed) => current = observed,
        }
    }
}

/// Lock `mutex`, recording contention and long waits against `metrics`.
///
/// The registry locks are only ever held across map operations — never across
/// an `await` and never while calling user code — so a `std::sync::Mutex` is
/// the right primitive; this wrapper exists to make violations visible in
/// telemetry (contention here means the reader is waiting on a writer).
pub(crate) fn lock_registry<'a, T>(
    mutex: &'a std::sync::Mutex<T>,
    metrics: &CdpTransportMetrics,
    registry: metrics::Registry,
) -> std::sync::MutexGuard<'a, T> {
    let started = std::time::Instant::now();
    let contended = mutex.try_lock().is_err();
    let guard = mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    metrics.record_registry_lock(started, contended, registry);
    guard
}
