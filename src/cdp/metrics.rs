//! Per-connection transport telemetry and its bounded aggregate registry.
//!
//! Two audiences exist. [`CdpStats`] (public, surfaced through
//! `ChromiumLiveStats` and the Python bindings) aggregates counters across
//! connections so a stress harness can tell "slow" from "stuck". The
//! per-connection details — lock contention, queue high-water marks, which
//! commands timed out — belong to the connection that observed them, and are
//! kept for a bounded window so that a long-lived browser process with
//! thousands of tabs cannot accumulate diagnostic objects without limit.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use crate::cdp::{gauge_add, high_water};

/// Upper bound on per-connection diagnostics retained after a connection ends.
///
/// Live connections are never evicted: their counters are still being updated,
/// and folding a live connection into the retired totals would double-count or
/// lose updates. Completed connections beyond this window are folded into
/// [`CdpMetricsRegistry`]'s retired totals, so aggregate statistics stay exact
/// while per-connection detail stays bounded.
pub(crate) const MAX_RETAINED_COMPLETED_CONNECTIONS: usize = 256;

/// Upper bound on retained command-timeout samples in a [`CdpStats`] snapshot.
pub(crate) const MAX_RECORDED_COMMAND_TIMEOUTS: usize = 128;

/// Which role a connection plays in the browser topology.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectionRole {
    /// The browser-level connection (target discovery, target creation).
    BrowserControl,
    /// A per-tab connection used for inspection and capture.
    Tab,
}

impl ConnectionRole {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::BrowserControl => "browser_control",
            Self::Tab => "tab",
        }
    }
}

/// Coarse command classification used by the response-body concurrency gate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandClass {
    /// `Network.getResponseBody`, the one command class that is
    /// byte-throughput-bound rather than latency-bound.
    ResponseBody,
    /// Everything else.
    Other,
}

impl CommandClass {
    pub(crate) fn for_method(method: &str) -> Self {
        if method == "Network.getResponseBody" {
            Self::ResponseBody
        } else {
            Self::Other
        }
    }
}

/// Counters for one connection.
///
/// Field names are the public `CdpStats` vocabulary (see [`Self::add_to`]);
/// anything named `*_high_water` is a maximum, anything else is a counter or a
/// current gauge.
pub struct CdpTransportMetrics {
    role: ConnectionRole,
    pub(crate) connection_id: u64,
    live: AtomicBool,
    connections_created: AtomicU64,
    live_connections: AtomicU64,
    live_connections_high_water: AtomicU64,
    commands_started: AtomicU64,
    commands_completed: AtomicU64,
    commands_timed_out: AtomicU64,
    commands_cancelled: AtomicU64,
    commands_rejected: AtomicU64,
    response_body_commands_timed_out: AtomicU64,
    other_commands_timed_out: AtomicU64,
    pending_commands: AtomicU64,
    pending_commands_high_water: AtomicU64,
    pending_lock_contentions: AtomicU64,
    pending_lock_wait_ns: AtomicU64,
    pending_lock_max_wait_ns: AtomicU64,
    handler_lock_contentions: AtomicU64,
    handler_lock_wait_ns: AtomicU64,
    handler_lock_max_wait_ns: AtomicU64,
    messages_sent: AtomicU64,
    messages_received: AtomicU64,
    bytes_sent: AtomicU64,
    bytes_received: AtomicU64,
    largest_received_message_bytes: AtomicU64,
    write_queue_depth: AtomicU64,
    write_queue_high_water: AtomicU64,
    write_queue_rejections: AtomicU64,
    response_body_commands: AtomicU64,
    response_body_bytes: AtomicU64,
    response_body_in_flight: AtomicU64,
    response_body_in_flight_high_water: AtomicU64,
    json_parse_ns: AtomicU64,
    json_parse_max_ns: AtomicU64,
    late_responses: AtomicU64,
    dropped_responses: AtomicU64,
    subscriptions_created: AtomicU64,
    subscription_events_delivered: AtomicU64,
    subscription_events_dropped: AtomicU64,
    subscription_overflows: AtomicU64,
    decode_failures: AtomicU64,
}

impl CdpTransportMetrics {
    fn new(role: ConnectionRole) -> Self {
        static NEXT_CONNECTION_ID: AtomicU64 = AtomicU64::new(1);
        Self {
            role,
            connection_id: NEXT_CONNECTION_ID.fetch_add(1, Ordering::Relaxed),
            live: AtomicBool::new(true),
            connections_created: AtomicU64::new(1),
            live_connections: AtomicU64::new(1),
            live_connections_high_water: AtomicU64::new(1),
            commands_started: AtomicU64::new(0),
            commands_completed: AtomicU64::new(0),
            commands_timed_out: AtomicU64::new(0),
            commands_cancelled: AtomicU64::new(0),
            commands_rejected: AtomicU64::new(0),
            response_body_commands_timed_out: AtomicU64::new(0),
            other_commands_timed_out: AtomicU64::new(0),
            pending_commands: AtomicU64::new(0),
            pending_commands_high_water: AtomicU64::new(0),
            pending_lock_contentions: AtomicU64::new(0),
            pending_lock_wait_ns: AtomicU64::new(0),
            pending_lock_max_wait_ns: AtomicU64::new(0),
            handler_lock_contentions: AtomicU64::new(0),
            handler_lock_wait_ns: AtomicU64::new(0),
            handler_lock_max_wait_ns: AtomicU64::new(0),
            messages_sent: AtomicU64::new(0),
            messages_received: AtomicU64::new(0),
            bytes_sent: AtomicU64::new(0),
            bytes_received: AtomicU64::new(0),
            largest_received_message_bytes: AtomicU64::new(0),
            write_queue_depth: AtomicU64::new(0),
            write_queue_high_water: AtomicU64::new(0),
            write_queue_rejections: AtomicU64::new(0),
            response_body_commands: AtomicU64::new(0),
            response_body_bytes: AtomicU64::new(0),
            response_body_in_flight: AtomicU64::new(0),
            response_body_in_flight_high_water: AtomicU64::new(0),
            json_parse_ns: AtomicU64::new(0),
            json_parse_max_ns: AtomicU64::new(0),
            late_responses: AtomicU64::new(0),
            dropped_responses: AtomicU64::new(0),
            subscriptions_created: AtomicU64::new(0),
            subscription_events_delivered: AtomicU64::new(0),
            subscription_events_dropped: AtomicU64::new(0),
            subscription_overflows: AtomicU64::new(0),
            decode_failures: AtomicU64::new(0),
        }
    }

    pub(crate) fn role(&self) -> ConnectionRole {
        self.role
    }

    /// Metrics for a throwaway connection, for tests of transport internals.
    #[cfg(test)]
    pub(crate) fn new_for_tests() -> Self {
        Self::new(ConnectionRole::BrowserControl)
    }

    #[cfg(test)]
    pub(crate) fn late_responses(&self) -> u64 {
        self.late_responses.load(Ordering::Acquire)
    }

    /// Whether the connection this metrics object describes is still open.
    pub(crate) fn is_live(&self) -> bool {
        self.live.load(Ordering::Acquire)
    }

    pub(crate) fn command_started(&self, class: CommandClass) {
        self.commands_started.fetch_add(1, Ordering::Relaxed);
        if class == CommandClass::ResponseBody {
            self.response_body_commands.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Record a command that received a response (including a protocol error).
    ///
    /// `commands_completed` counts *answers*, not successes, and does not count
    /// deadlines or cancellations: a command that never got an answer is
    /// exactly the case the stress harness needs to see as missing.
    pub(crate) fn command_responded(&self, class: CommandClass, response_bytes: u64) {
        self.commands_completed.fetch_add(1, Ordering::Relaxed);
        if class == CommandClass::ResponseBody {
            self.response_body_bytes
                .fetch_add(response_bytes, Ordering::Relaxed);
        }
    }

    /// Record a command whose deadline elapsed before an answer arrived.
    pub(crate) fn command_timed_out(&self, class: CommandClass) {
        self.commands_timed_out.fetch_add(1, Ordering::Relaxed);
        match class {
            CommandClass::ResponseBody => {
                self.response_body_commands_timed_out
                    .fetch_add(1, Ordering::Relaxed);
            }
            CommandClass::Other => {
                self.other_commands_timed_out
                    .fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    /// Record a command cancelled by its caller or by shutdown.
    pub(crate) fn command_cancelled(&self) {
        self.command_cancelled_many(1);
    }

    /// Record `count` commands cancelled without an answer.
    ///
    /// Together with `command_responded`, `command_timed_out`, and
    /// `command_rejected` this keeps the per-connection accounting closed:
    /// every started command ends in exactly one of those counters.
    pub(crate) fn command_cancelled_many(&self, count: u64) {
        self.commands_cancelled.fetch_add(count, Ordering::Relaxed);
    }

    /// Record a command refused before it was admitted.
    pub(crate) fn command_rejected(&self) {
        self.commands_rejected.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn pending_changed(&self, delta: i64) {
        let pending = gauge_add(&self.pending_commands, delta);
        high_water(&self.pending_commands_high_water, pending);
    }

    /// Enter the response-body extraction stage on this connection.
    ///
    /// The browser layer runs this stage under its own concurrency gate, so the
    /// gauge belongs to the connection that attempted the reads: the registry
    /// tracks the aggregate, and this tracks what one connection had in flight
    /// at once, which is what a stress report needs to tell a slow connection
    /// from a busy browser.
    pub(crate) fn body_in_flight_started(&self) {
        let in_flight = self.response_body_in_flight.fetch_add(1, Ordering::AcqRel) + 1;
        high_water(&self.response_body_in_flight_high_water, in_flight);
    }

    pub(crate) fn body_in_flight_finished(&self) {
        gauge_add(&self.response_body_in_flight, -1);
    }

    /// Record a lock acquisition on a transport registry.
    pub(crate) fn record_registry_lock(
        &self,
        started: Instant,
        contended: bool,
        registry: Registry,
    ) {
        let elapsed = elapsed_ns(started);
        let (contentions, total, max) = match registry {
            Registry::Subscribers => (
                &self.handler_lock_contentions,
                &self.handler_lock_wait_ns,
                &self.handler_lock_max_wait_ns,
            ),
            Registry::Pending => (
                &self.pending_lock_contentions,
                &self.pending_lock_wait_ns,
                &self.pending_lock_max_wait_ns,
            ),
        };
        if contended {
            contentions.fetch_add(1, Ordering::Relaxed);
        }
        total.fetch_add(elapsed, Ordering::Relaxed);
        high_water(max, elapsed);
    }

    pub(crate) fn message_received(&self, bytes: u64) {
        self.messages_received.fetch_add(1, Ordering::Relaxed);
        self.bytes_received.fetch_add(bytes, Ordering::Relaxed);
        high_water(&self.largest_received_message_bytes, bytes);
    }

    pub(crate) fn message_sent(&self, bytes: u64) {
        self.messages_sent.fetch_add(1, Ordering::Relaxed);
        self.bytes_sent.fetch_add(bytes, Ordering::Relaxed);
    }

    pub(crate) fn message_send_skipped(&self) {
        // A frame that was queued but never written (deadline already passed,
        // or the connection closed first) is not a sent message.
        self.write_queue_rejections.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn record_json_parse(&self, started: Instant) {
        let elapsed = elapsed_ns(started);
        self.json_parse_ns.fetch_add(elapsed, Ordering::Relaxed);
        high_water(&self.json_parse_max_ns, elapsed);
    }

    pub(crate) fn record_late_response(&self) {
        // Both names describe the same event from different angles: a response
        // that arrived after its request had already completed is "late", and
        // it is also a response the transport dropped rather than delivered.
        self.late_responses.fetch_add(1, Ordering::Relaxed);
        self.dropped_responses.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn record_decode_failure(&self) {
        self.decode_failures.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn subscription_created(&self) {
        self.subscriptions_created.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn subscription_event_delivered(&self) {
        self.subscription_events_delivered
            .fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn subscription_events_dropped(&self, count: u64) {
        self.subscription_events_dropped
            .fetch_add(count, Ordering::Relaxed);
    }

    pub(crate) fn subscription_overflowed(&self) {
        self.subscription_overflows.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn write_queue_changed(&self, delta: i64) {
        let depth = gauge_add(&self.write_queue_depth, delta);
        high_water(&self.write_queue_high_water, depth);
    }

    /// Record a frame the writer refused because the queue was full.
    ///
    /// This is the backpressure signal: a rejected frame means the caller was
    /// told immediately instead of the queue growing.
    pub(crate) fn write_queue_rejected(&self) {
        self.write_queue_rejections.fetch_add(1, Ordering::Relaxed);
    }

    /// Fold this connection's counters into an aggregate.
    fn add_to(&self, output: &mut crate::CdpStats) {
        macro_rules! add {
            ($field:ident) => {
                output.$field += self.$field.load(Ordering::Acquire)
            };
        }
        add!(connections_created);
        add!(live_connections);
        add!(commands_started);
        add!(commands_completed);
        add!(commands_timed_out);
        add!(response_body_commands_timed_out);
        add!(other_commands_timed_out);
        add!(pending_commands);
        add!(pending_lock_contentions);
        add!(pending_lock_wait_ns);
        add!(handler_lock_contentions);
        add!(handler_lock_wait_ns);
        add!(messages_sent);
        add!(messages_received);
        add!(bytes_sent);
        add!(bytes_received);
        add!(response_body_commands);
        add!(response_body_bytes);
        add!(json_parse_ns);
        add!(late_responses);
        add!(dropped_responses);
        output.dropped_events += self.subscription_events_dropped.load(Ordering::Acquire);
        output.live_connections_high_water +=
            self.live_connections_high_water.load(Ordering::Acquire);
        output.pending_commands_high_water +=
            self.pending_commands_high_water.load(Ordering::Acquire);
        output.pending_lock_max_wait_ns = output
            .pending_lock_max_wait_ns
            .max(self.pending_lock_max_wait_ns.load(Ordering::Acquire));
        output.handler_lock_max_wait_ns = output
            .handler_lock_max_wait_ns
            .max(self.handler_lock_max_wait_ns.load(Ordering::Acquire));
        output.largest_received_message_bytes = output
            .largest_received_message_bytes
            .max(self.largest_received_message_bytes.load(Ordering::Acquire));
        output.write_queue_depth += self.write_queue_depth.load(Ordering::Acquire);
        output.write_queue_high_water += self.write_queue_high_water.load(Ordering::Acquire);
        output.per_tab_body_in_flight_high_water = output.per_tab_body_in_flight_high_water.max(
            self.response_body_in_flight_high_water
                .load(Ordering::Acquire),
        );
        output.json_parse_max_ns = output
            .json_parse_max_ns
            .max(self.json_parse_max_ns.load(Ordering::Acquire));
        if self.role == ConnectionRole::Tab {
            output.tab_connections_created += self.connections_created.load(Ordering::Acquire);
        }
    }

    /// The per-connection diagnostic blob embedded in render traces.
    ///
    /// Deliberately a `serde_json` object: this is CDP-layer diagnostics, and
    /// the trace writer serializes the whole document.
    pub(crate) fn evidence(&self) -> serde_json::Value {
        serde_json::json!({
            "connectionId": self.connection_id,
            "role": self.role.as_str(),
            "live": self.is_live(),
            "commandsStarted": self.commands_started.load(Ordering::Acquire),
            "commandsCompleted": self.commands_completed.load(Ordering::Acquire),
            "commandsTimedOut": self.commands_timed_out.load(Ordering::Acquire),
            "commandsCancelled": self.commands_cancelled.load(Ordering::Acquire),
            "commandsRejected": self.commands_rejected.load(Ordering::Acquire),
            "pendingCommands": self.pending_commands.load(Ordering::Acquire),
            "pendingCommandsHighWater": self.pending_commands_high_water.load(Ordering::Acquire),
            "pendingLockContentions": self.pending_lock_contentions.load(Ordering::Acquire),
            "pendingLockMaxWaitNs": self.pending_lock_max_wait_ns.load(Ordering::Acquire),
            "handlerLockContentions": self.handler_lock_contentions.load(Ordering::Acquire),
            "handlerLockMaxWaitNs": self.handler_lock_max_wait_ns.load(Ordering::Acquire),
            "messagesSent": self.messages_sent.load(Ordering::Acquire),
            "messagesReceived": self.messages_received.load(Ordering::Acquire),
            "bytesSent": self.bytes_sent.load(Ordering::Acquire),
            "bytesReceived": self.bytes_received.load(Ordering::Acquire),
            "writeQueueDepth": self.write_queue_depth.load(Ordering::Acquire),
            "writeQueueHighWater": self.write_queue_high_water.load(Ordering::Acquire),
            "writeQueueRejections": self.write_queue_rejections.load(Ordering::Acquire),
            "responseBodyCommands": self.response_body_commands.load(Ordering::Acquire),
            "responseBodyBytes": self.response_body_bytes.load(Ordering::Acquire),
            "lateResponses": self.late_responses.load(Ordering::Acquire),
            "decodeFailures": self.decode_failures.load(Ordering::Acquire),
            "subscriptionsCreated": self.subscriptions_created.load(Ordering::Acquire),
            "subscriptionEventsDelivered": self.subscription_events_delivered.load(Ordering::Acquire),
            "subscriptionEventsDropped": self.subscription_events_dropped.load(Ordering::Acquire),
            "subscriptionOverflows": self.subscription_overflows.load(Ordering::Acquire),
        })
    }
}

fn elapsed_ns(started: Instant) -> u64 {
    started.elapsed().as_nanos().min(u128::from(u64::MAX)) as u64
}

/// Connection-scoped telemetry registry shared by every connection a pool owns.
///
/// Retention is bounded: completed connections are folded into `retired`
/// totals once [`MAX_RETAINED_COMPLETED_CONNECTIONS`] newer ones exist, so the
/// aggregate stays exact without keeping diagnostics for every tab a
/// long-lived browser ever opened.
#[derive(Default)]
pub struct CdpMetricsRegistry {
    connections: Mutex<Vec<Arc<CdpTransportMetrics>>>,
    retired: Mutex<crate::CdpStats>,
    live_connections: AtomicU64,
    live_connections_high_water: AtomicU64,
    response_body_in_flight: AtomicU64,
    response_body_in_flight_high_water: AtomicU64,
    command_timeouts: Mutex<Vec<crate::CdpCommandTimeout>>,
}

impl CdpMetricsRegistry {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Register a new connection and return its metrics.
    pub(crate) fn create_connection(&self, role: ConnectionRole) -> Arc<CdpTransportMetrics> {
        let metrics = Arc::new(CdpTransportMetrics::new(role));
        let mut connections = self
            .connections
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        connections.push(Arc::clone(&metrics));
        self.prune_completed(&mut connections);
        drop(connections);
        let live = self.live_connections.fetch_add(1, Ordering::AcqRel) + 1;
        high_water(&self.live_connections_high_water, live);
        metrics
    }

    /// Fold completed connections beyond the retention window into `retired`.
    fn prune_completed(&self, connections: &mut Vec<Arc<CdpTransportMetrics>>) {
        let completed: Vec<usize> = connections
            .iter()
            .enumerate()
            .filter(|(_, metrics)| !metrics.is_live())
            .map(|(index, _)| index)
            .collect();
        let excess = completed
            .len()
            .saturating_sub(MAX_RETAINED_COMPLETED_CONNECTIONS);
        if excess == 0 {
            return;
        }
        let evicted: Vec<usize> = completed.into_iter().take(excess).collect();
        let mut retired = self
            .retired
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut kept = Vec::with_capacity(connections.len() - evicted.len());
        for (index, metrics) in connections.drain(..).enumerate() {
            if evicted.contains(&index) {
                metrics.add_to(&mut retired);
            } else {
                kept.push(metrics);
            }
        }
        *connections = kept;
    }

    /// Mark a connection closed: it stops counting as live and becomes eligible
    /// for retention pruning.
    ///
    /// Pruning runs here as well as on creation so the retained set is bounded
    /// the moment a connection completes, not only when the next one starts.
    pub(crate) fn connection_closed(&self, metrics: &CdpTransportMetrics) {
        metrics.live.store(false, Ordering::Release);
        metrics.mark_connection_closed();
        self.live_connections.fetch_sub(1, Ordering::AcqRel);
        let mut connections = self
            .connections
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        self.prune_completed(&mut connections);
    }

    pub(crate) fn body_started(&self) {
        let in_flight = self.response_body_in_flight.fetch_add(1, Ordering::AcqRel) + 1;
        high_water(&self.response_body_in_flight_high_water, in_flight);
    }

    pub(crate) fn body_finished(&self) {
        self.response_body_in_flight.fetch_sub(1, Ordering::AcqRel);
    }

    pub(crate) fn record_command_timeout(
        &self,
        metrics: &CdpTransportMetrics,
        method: &str,
        class: CommandClass,
    ) {
        let mut timeouts = self
            .command_timeouts
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if timeouts.len() < MAX_RECORDED_COMMAND_TIMEOUTS {
            timeouts.push(crate::CdpCommandTimeout {
                connection_id: metrics.connection_id,
                method: method.to_owned(),
                response_body: class == CommandClass::ResponseBody,
            });
        }
    }

    /// Aggregate snapshot across retained and retired connections.
    pub(crate) fn snapshot(&self) -> crate::CdpStats {
        let connections = self
            .connections
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        let mut aggregate = self
            .retired
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        for metrics in connections {
            metrics.add_to(&mut aggregate);
        }
        aggregate.response_body_in_flight = self.response_body_in_flight.load(Ordering::Acquire);
        aggregate.response_body_in_flight_high_water = self
            .response_body_in_flight_high_water
            .load(Ordering::Acquire);
        aggregate.live_connections = self.live_connections.load(Ordering::Acquire);
        aggregate.live_connections_high_water =
            self.live_connections_high_water.load(Ordering::Acquire);
        aggregate.command_timeouts = self
            .command_timeouts
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        aggregate
    }
}

impl CdpTransportMetrics {
    fn mark_connection_closed(&self) {
        self.live_connections.store(0, Ordering::Release);
    }
}

/// Which registry a lock instrumentation event belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Registry {
    Pending,
    Subscribers,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(metrics: &Arc<CdpTransportMetrics>, registry: &CdpMetricsRegistry) {
        registry.connection_closed(metrics);
    }

    #[test]
    fn completed_connections_are_pruned_but_their_totals_survive() {
        let registry = CdpMetricsRegistry::new();
        let mut closed = Vec::new();
        for _ in 0..(MAX_RETAINED_COMPLETED_CONNECTIONS + 5) {
            let metrics = registry.create_connection(ConnectionRole::Tab);
            metrics.command_started(CommandClass::Other);
            close(&metrics, &registry);
            closed.push(metrics);
        }

        assert_eq!(
            registry
                .connections
                .lock()
                .unwrap()
                .iter()
                .filter(|metrics| !metrics.is_live())
                .count(),
            MAX_RETAINED_COMPLETED_CONNECTIONS,
            "retention must be bounded"
        );

        let snapshot = registry.snapshot();
        let expected = (MAX_RETAINED_COMPLETED_CONNECTIONS + 5) as u64;
        assert_eq!(snapshot.connections_created, expected);
        assert_eq!(snapshot.tab_connections_created, expected);
        assert_eq!(snapshot.commands_started, expected);
        assert_eq!(snapshot.live_connections, 0);
    }

    #[test]
    fn live_connections_are_never_pruned() {
        let registry = CdpMetricsRegistry::new();
        let live: Vec<_> = (0..(MAX_RETAINED_COMPLETED_CONNECTIONS + 5))
            .map(|_| registry.create_connection(ConnectionRole::Tab))
            .collect();

        assert_eq!(registry.connections.lock().unwrap().len(), live.len());
        assert_eq!(
            registry
                .connections
                .lock()
                .unwrap()
                .iter()
                .filter(|metrics| metrics.is_live())
                .count(),
            live.len()
        );
        assert_eq!(registry.snapshot().live_connections, live.len() as u64);
    }

    #[test]
    fn timeout_samples_are_bounded() {
        let registry = CdpMetricsRegistry::new();
        let metrics = registry.create_connection(ConnectionRole::BrowserControl);
        for _ in 0..(MAX_RECORDED_COMMAND_TIMEOUTS + 32) {
            registry.record_command_timeout(&metrics, "Page.navigate", CommandClass::Other);
        }
        assert_eq!(
            registry.snapshot().command_timeouts.len(),
            MAX_RECORDED_COMMAND_TIMEOUTS
        );
    }

    #[test]
    fn response_body_classification_matches_the_wire_method() {
        assert_eq!(
            CommandClass::for_method("Network.getResponseBody"),
            CommandClass::ResponseBody
        );
        assert_eq!(
            CommandClass::for_method("Page.navigate"),
            CommandClass::Other
        );
    }
}
