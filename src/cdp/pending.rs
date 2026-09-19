//! The outstanding-request registry.
//!
//! Every CDP command is registered here *before* its bytes are queued for the
//! writer, and leaves exactly once. That ordering is what makes a
//! reply-immediately-after-write race impossible: by the time the browser can
//! answer, the entry the answer belongs to is already present.
//!
//! Three properties are load-bearing:
//!
//! - **Exactly one terminal outcome.** [`PendingGuard`] owns the entry until it
//!   completes it. Dropping the guard — which is what happens when a caller
//!   drops a command future, or a task is torn down — cancels the request
//!   instead of leaving it to time out.
//! - **A late reply cannot complete a newer request.** Ids are allocated
//!   monotonically by [`crate::cdp::RequestIds`] and never reused, and the id
//!   is removed from the registry at completion, so a duplicate or late
//!   response finds no entry. It is counted (`late_responses`) and dropped.
//! - **Bounded memory.** Insertion fails past
//!   [`crate::cdp::MAX_IN_FLIGHT_COMMANDS`]; the connection refuses the command
//!   with [`CdpErrorKind::Overloaded`] rather than growing without limit.
//!
//! The registry is sharded so the reader's per-message lookup rarely contends
//! with command admission. No lock is ever held across an `await`, and no
//! completion is ever sent while holding one.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Instant;

use rustc_hash::FxHashMap;
use shadowdriver_cdp_protocol::{CdpError, CdpErrorKind};

use crate::cdp::metrics::{CdpTransportMetrics, CommandClass, Registry};
use crate::cdp::{PENDING_SHARDS, lock_registry};
use crate::rt::sync::oneshot;

/// A registered command awaiting its response.
pub(crate) struct PendingEntry {
    tx: oneshot::Sender<Result<serde_json::Value, CdpError>>,
    pub(crate) class: CommandClass,
    pub(crate) method: Arc<str>,
    pub(crate) session_id: Option<Arc<str>>,
    pub(crate) started: Instant,
}

impl PendingEntry {
    /// Complete the command. Returns false when the caller had already gone.
    fn complete(self, outcome: Result<serde_json::Value, CdpError>) -> bool {
        self.tx.send(outcome).is_ok()
    }
}

/// Registry of outstanding requests on one connection.
pub(crate) struct PendingRegistry {
    shards: Vec<Mutex<FxHashMap<u64, PendingEntry>>>,
    metrics: Arc<CdpTransportMetrics>,
    in_flight: AtomicU64,
}

impl PendingRegistry {
    pub(crate) fn new(metrics: Arc<CdpTransportMetrics>) -> Self {
        Self {
            shards: (0..PENDING_SHARDS)
                .map(|_| Mutex::new(FxHashMap::default()))
                .collect(),
            metrics,
            in_flight: AtomicU64::new(0),
        }
    }

    fn shard(&self, id: u64) -> &Mutex<FxHashMap<u64, PendingEntry>> {
        // Ids are sequential, so the low bits shard evenly.
        &self.shards[(id % PENDING_SHARDS as u64) as usize]
    }

    pub(crate) fn metrics(&self) -> &CdpTransportMetrics {
        &self.metrics
    }

    /// Number of commands awaiting a response.
    pub(crate) fn len(&self) -> usize {
        self.in_flight.load(Ordering::Acquire) as usize
    }

    /// Register `entry` under `id`.
    ///
    /// Returns the entry back when the command cannot be admitted, so the
    /// caller reports a rejection instead of losing the channel.
    pub(crate) fn insert(&self, id: u64, entry: PendingEntry) -> Result<(), InsertError> {
        if self.reserve_slot().is_err() {
            return Err(InsertError::Full(entry));
        }
        let mut shard = lock_registry(self.shard(id), &self.metrics, Registry::Pending);
        if shard.contains_key(&id) {
            // Ids are never reused, so this is a bug in the connection, not
            // something a peer can provoke. Replacing the entry would silently
            // orphan the command that already owned the id.
            drop(shard);
            self.release_slots(1);
            return Err(InsertError::DuplicateId(entry));
        }
        shard.insert(id, entry);
        drop(shard);
        self.metrics.pending_changed(1);
        Ok(())
    }

    /// Reserve one pending slot before the entry is made visible. The compare
    /// and increment are one atomic transition, so concurrent producers cannot
    /// all pass a stale below-limit observation.
    fn reserve_slot(&self) -> Result<(), ()> {
        let limit = crate::cdp::MAX_IN_FLIGHT_COMMANDS as u64;
        let mut observed = self.in_flight.load(Ordering::Acquire);
        loop {
            if observed >= limit {
                return Err(());
            }
            match self.in_flight.compare_exchange_weak(
                observed,
                observed + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return Ok(()),
                Err(actual) => observed = actual,
            }
        }
    }

    /// Release slots owned by entries removed from the registry. Every caller
    /// has already removed exactly this many entries while holding its shard
    /// lock, so an underflow is an internal invariant violation rather than a
    /// value to saturate away.
    fn release_slots(&self, count: u64) {
        let previous = self.in_flight.fetch_sub(count, Ordering::AcqRel);
        debug_assert!(previous >= count, "pending slot accounting underflowed");
    }

    /// Remove and return the entry for `id`, if it is still outstanding.
    pub(crate) fn take(&self, id: u64) -> Option<PendingEntry> {
        let mut shard = lock_registry(self.shard(id), &self.metrics, Registry::Pending);
        let entry = shard.remove(&id);
        drop(shard);
        if entry.is_some() {
            self.release_slots(1);
            self.metrics.pending_changed(-1);
        }
        entry
    }

    /// Complete `id` with `outcome`, reporting the class of the command that
    /// was answered.
    ///
    /// Returns `None` when no entry existed — the case the reader reports as a
    /// late response.
    pub(crate) fn complete(
        &self,
        id: u64,
        outcome: Result<serde_json::Value, CdpError>,
    ) -> Option<CommandClass> {
        match self.take(id) {
            Some(entry) => {
                let class = entry.class;
                entry.complete(outcome);
                Some(class)
            }
            None => None,
        }
    }

    /// Whether `id` is still outstanding.
    ///
    /// The writer asks this before starting a queued frame: an id that is no
    /// longer pending belongs to a command that was cancelled or already
    /// answered, and starting it now would execute something nobody awaits.
    pub(crate) fn contains(&self, id: u64) -> bool {
        let shard = lock_registry(self.shard(id), &self.metrics, Registry::Pending);
        shard.contains_key(&id)
    }

    /// Whether a live request's expected session scope matches an inbound
    /// response. An unknown id returns `None`: it may be a late response and
    /// must not turn a valid connection into a protocol failure.
    pub(crate) fn response_scope_matches(&self, id: u64, session_id: Option<&str>) -> Option<bool> {
        let shard = lock_registry(self.shard(id), &self.metrics, Registry::Pending);
        shard.get(&id).map(|entry| match session_id {
            // CDP permits the response scope to be omitted even when the
            // request was addressed through a flattened session. When scope
            // is present, however, it must name that exact session.
            None => true,
            Some(session_id) => entry.session_id.as_deref() == Some(session_id),
        })
    }

    /// Remove every outstanding entry without completing it.
    ///
    /// The caller completes them afterwards, outside the lock: completing a
    /// command may run the receiver's task synchronously on this thread, and
    /// this thread is the reader.
    fn drain(&self) -> Vec<(u64, PendingEntry)> {
        let mut drained = Vec::new();
        for shard in &self.shards {
            let mut shard = lock_registry(shard, &self.metrics, Registry::Pending);
            drained.extend(shard.drain().collect::<Vec<_>>());
        }
        if !drained.is_empty() {
            self.release_slots(drained.len() as u64);
            self.metrics.pending_changed(-(drained.len() as i64));
        }
        drained
    }

    /// Terminate every outstanding command with `error`.
    ///
    /// Used for connection teardown and for session detach (with a
    /// session-scoped filter), so an in-flight command never outlives the thing
    /// it was sent to. Terminated commands are counted as cancelled: the
    /// browser never answered them, so they are neither completions nor
    /// deadlines.
    pub(crate) fn terminate_all(&self, error: CdpError) {
        let drained = self.drain();
        if !drained.is_empty() {
            self.metrics.command_cancelled_many(drained.len() as u64);
        }
        for (_, entry) in drained {
            entry.complete(Err(error.clone()));
        }
    }

    /// Terminate only the outstanding commands addressed to `session_id`.
    pub(crate) fn terminate_session(&self, session_id: &str) {
        let mut terminated = Vec::new();
        for shard in &self.shards {
            let mut shard = lock_registry(shard, &self.metrics, Registry::Pending);
            let ids: Vec<u64> = shard
                .iter()
                .filter(|(_, entry)| entry.session_id.as_deref() == Some(session_id))
                .map(|(id, _)| *id)
                .collect();
            for id in ids {
                if let Some(entry) = shard.remove(&id) {
                    terminated.push(entry);
                }
            }
        }
        if !terminated.is_empty() {
            self.release_slots(terminated.len() as u64);
            self.metrics.pending_changed(-(terminated.len() as i64));
            self.metrics.command_cancelled_many(terminated.len() as u64);
        }
        for entry in terminated {
            entry.complete(Err(CdpError::new(
                CdpErrorKind::SessionClosed,
                format!("CDP session {session_id} was detached while the command was in flight"),
            )));
        }
    }

    /// Diagnostic view of what is still outstanding, for render traces.
    pub(crate) fn evidence(&self, limit: usize) -> serde_json::Value {
        let mut outstanding: Vec<(u64, Arc<str>, Option<Arc<str>>, u64)> = Vec::new();
        for shard in &self.shards {
            let shard = lock_registry(shard, &self.metrics, Registry::Pending);
            for (id, entry) in shard.iter() {
                if outstanding.len() >= limit {
                    break;
                }
                outstanding.push((
                    *id,
                    Arc::clone(&entry.method),
                    entry.session_id.clone(),
                    entry.started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
                ));
            }
        }
        outstanding.sort_by_key(|(id, ..)| *id);
        let commands: Vec<serde_json::Value> = outstanding
            .iter()
            .map(|(id, method, session_id, elapsed_ms)| {
                serde_json::json!({
                    "id": id,
                    "method": method.as_ref(),
                    "sessionId": session_id.as_deref(),
                    "elapsedMs": elapsed_ms,
                })
            })
            .collect();
        serde_json::json!({
            "inFlight": self.len(),
            "commands": commands,
        })
    }
}

/// Why an entry could not be registered.
pub(crate) enum InsertError {
    /// The in-flight bound was reached.
    Full(PendingEntry),
    /// An entry already exists for this id; the id allocator is broken.
    DuplicateId(PendingEntry),
}

impl InsertError {
    pub(crate) fn into_error(self) -> CdpError {
        match self {
            Self::Full(_) => CdpError::overloaded(format!(
                "CDP connection already has {} commands in flight",
                crate::cdp::MAX_IN_FLIGHT_COMMANDS
            )),
            Self::DuplicateId(entry) => CdpError::new(
                CdpErrorKind::Transport,
                format!(
                    "duplicate CDP request id for {}; the id allocator is broken",
                    entry.method
                ),
            ),
        }
    }
}

/// RAII ownership of one outstanding command.
///
/// The guard is the single owner of the entry's terminal transition. Its `Drop`
/// is the cancellation path: dropping a command future removes the request and
/// completes it as cancelled, rather than leaving a pending entry behind that
/// the browser's eventual reply would resolve into nothing.
pub(crate) struct PendingGuard {
    registry: Arc<PendingRegistry>,
    id: u64,
    method: Arc<str>,
    class: CommandClass,
    settled: bool,
}

impl PendingGuard {
    /// Register a new command, returning its guard and response receiver.
    pub(crate) fn register(
        registry: &Arc<PendingRegistry>,
        id: u64,
        method: Arc<str>,
        class: CommandClass,
        session_id: Option<Arc<str>>,
    ) -> Result<(Self, oneshot::Receiver<Result<serde_json::Value, CdpError>>), CdpError> {
        let (tx, rx) = oneshot::channel();
        let entry = PendingEntry {
            tx,
            class,
            method: Arc::clone(&method),
            session_id,
            started: Instant::now(),
        };
        registry
            .insert(id, entry)
            .map_err(InsertError::into_error)?;
        Ok((
            Self {
                registry: Arc::clone(registry),
                id,
                method,
                class,
                settled: false,
            },
            rx,
        ))
    }

    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    pub(crate) fn method(&self) -> &str {
        &self.method
    }

    pub(crate) fn class(&self) -> CommandClass {
        self.class
    }

    /// Complete this command with `outcome`.
    pub(crate) fn settle(&mut self, outcome: Result<serde_json::Value, CdpError>) {
        if self.settled {
            return;
        }
        self.settled = true;
        self.registry.complete(self.id, outcome);
    }

    /// Cancel this command because its deadline elapsed.
    pub(crate) fn time_out(&mut self) {
        if self.settled {
            return;
        }
        self.settled = true;
        self.registry.complete(
            self.id,
            Err(CdpError::new(
                CdpErrorKind::Timeout,
                format!("{} timed out", self.method),
            )
            .with_method(self.method.to_string())),
        );
    }

    /// The response path already removed and completed this guard's entry.
    /// Dropping the future after that must not invent a cancellation outcome.
    pub(crate) fn disarm(&mut self) {
        self.settled = true;
    }
}

impl Drop for PendingGuard {
    fn drop(&mut self) {
        if self.settled {
            return;
        }
        self.settled = true;
        // The caller is gone: the reply, if it ever arrives, is late.
        self.registry.metrics().command_cancelled();
        self.registry.complete(
            self.id,
            Err(CdpError::new(
                CdpErrorKind::Cancelled,
                format!("{} was cancelled by its caller", self.method),
            )
            .with_method(self.method.to_string())),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cdp::RequestIds;

    fn registry() -> (Arc<PendingRegistry>, Arc<CdpTransportMetrics>) {
        let metrics = Arc::new(CdpTransportMetrics::new_for_tests());
        (Arc::new(PendingRegistry::new(Arc::clone(&metrics))), metrics)
    }

    fn method() -> Arc<str> {
        Arc::from("Page.navigate")
    }

    #[test]
    fn ids_are_never_reused_within_a_process() {
        let ids = RequestIds::new();
        let mut previous = ids.next().expect("id");
        for _ in 0..1000 {
            let next = ids.next().expect("id");
            assert!(next > previous, "{next} must exceed {previous}");
            previous = next;
        }
    }

    #[test]
    fn a_duplicate_id_cannot_replace_a_live_entry() {
        let (registry, _metrics) = registry();
        let (first, _rx) = PendingGuard::register(
            &registry,
            7,
            method(),
            CommandClass::Other,
            None,
        )
        .expect("first registration");

        let error = PendingGuard::register(&registry, 7, method(), CommandClass::Other, None)
            .map(|_| ())
            .expect_err("the same id must not be registered twice");

        assert_eq!(error.kind(), CdpErrorKind::Transport);
        assert_eq!(registry.len(), 1, "the original entry must survive");
        drop(first);
        assert_eq!(registry.len(), 0);
    }

    #[test]
    fn dropping_a_command_cancels_it_and_late_replies_are_dropped() {
        let (registry, _metrics) = registry();
        let (guard, rx) = PendingGuard::register(
            &registry,
            1,
            method(),
            CommandClass::Other,
            None,
        )
        .expect("registration");
        drop(guard);

        assert_eq!(registry.len(), 0);
        assert!(
            registry
                .complete(1, Ok(serde_json::Value::Null))
                .is_none(),
            "a reply for a cancelled command must not be delivered"
        );
        let outcome = async_io::block_on(rx)
            .expect("the cancelled command still completes")
            .expect_err("cancellation is an error");
        assert_eq!(outcome.kind(), CdpErrorKind::Cancelled);
    }

    #[test]
    fn a_response_completes_the_command_exactly_once() {
        let (registry, _metrics) = registry();
        let (mut guard, rx) = PendingGuard::register(
            &registry,
            2,
            method(),
            CommandClass::Other,
            None,
        )
        .expect("registration");

        guard.settle(Ok(serde_json::json!({"frameId": "A"})));
        assert_eq!(registry.len(), 0);
        assert!(
            registry
                .complete(2, Ok(serde_json::Value::Null))
                .is_none()
        );

        // Dropping after settling must not cancel anything.
        drop(guard);
        assert_eq!(registry.len(), 0);
        let value = async_io::block_on(rx)
            .expect("the receiver is open")
            .expect("the settled value");
        assert_eq!(value, serde_json::json!({"frameId": "A"}));
    }

    #[test]
    fn the_first_terminal_outcome_wins() {
        let (registry, _metrics) = registry();
        let (mut guard, rx) = PendingGuard::register(
            &registry,
            3,
            method(),
            CommandClass::Other,
            None,
        )
        .expect("registration");

        guard.settle(Err(CdpError::protocol("bad", Some(-32602), None)));
        guard.settle(Ok(serde_json::Value::Null));
        drop(guard);

        let outcome = async_io::block_on(rx).expect("value").expect_err("error");
        assert_eq!(outcome.kind(), CdpErrorKind::Protocol);
        assert_eq!(outcome.code(), Some(-32602));
    }

    #[test]
    fn termination_completes_every_outstanding_command() {
        let (registry, _metrics) = registry();
        let mut receivers = Vec::new();
        for id in 0..4 {
            let (guard, rx) = PendingGuard::register(
                &registry,
                id,
                method(),
                CommandClass::Other,
                None,
            )
            .expect("registration");
            std::mem::forget(guard); // simulate in-flight commands
            receivers.push(rx);
        }
        assert_eq!(registry.len(), 4);

        registry.terminate_all(CdpError::new(CdpErrorKind::Closed, "connection closed"));

        assert_eq!(registry.len(), 0);
        for rx in receivers {
            let outcome = async_io::block_on(rx).expect("value").expect_err("error");
            assert_eq!(outcome.kind(), CdpErrorKind::Closed);
        }
    }

    #[test]
    fn detaching_a_session_only_terminates_that_session() {
        let (registry, _metrics) = registry();
        let (tab_a, rx_a) = PendingGuard::register(
            &registry,
            1,
            method(),
            CommandClass::Other,
            Some(Arc::from("session-a")),
        )
        .expect("registration");
        let (browser, rx_browser) = PendingGuard::register(
            &registry,
            2,
            method(),
            CommandClass::Other,
            None,
        )
        .expect("registration");
        let (tab_b, rx_b) = PendingGuard::register(
            &registry,
            3,
            method(),
            CommandClass::Other,
            Some(Arc::from("session-b")),
        )
        .expect("registration");
        std::mem::forget(tab_a);
        std::mem::forget(browser);
        std::mem::forget(tab_b);

        registry.terminate_session("session-a");

        assert_eq!(registry.len(), 2, "unrelated sessions must survive");
        let outcome = async_io::block_on(rx_a)
            .expect("value")
            .expect_err("detach terminates the command");
        assert_eq!(outcome.kind(), CdpErrorKind::SessionClosed);
        assert!(rx_b.try_recv().expect("still open").is_none());
        assert!(rx_browser.try_recv().expect("still open").is_none());
    }

    #[test]
    fn the_in_flight_bound_refuses_rather_than_grows() {
        let (registry, _metrics) = registry();
        let mut guards = Vec::new();
        for id in 0..crate::cdp::MAX_IN_FLIGHT_COMMANDS as u64 {
            let (guard, rx) = PendingGuard::register(
                &registry,
                id,
                method(),
                CommandClass::Other,
                None,
            )
            .expect("registration");
            std::mem::forget(rx);
            guards.push(guard);
        }

        let error = PendingGuard::register(
            &registry,
            u64::MAX,
            method(),
            CommandClass::Other,
            None,
        )
        .map(|_| ())
        .expect_err("the bound must refuse further commands");
        assert_eq!(error.kind(), CdpErrorKind::Overloaded);
        assert!(!error.execution_is_ambiguous());
        assert!(error.connection_is_usable());

        guards.clear();
        assert_eq!(registry.len(), 0, "clearing the guards releases the bound");
    }

    #[test]
    fn evidence_reports_what_is_outstanding_without_holding_the_lock() {
        let (registry, _metrics) = registry();
        let (guard, _rx) = PendingGuard::register(
            &registry,
            11,
            Arc::from("Runtime.evaluate"),
            CommandClass::Other,
            Some(Arc::from("session-a")),
        )
        .expect("registration");

        let evidence = registry.evidence(8);
        assert_eq!(evidence["inFlight"], 1);
        assert_eq!(evidence["commands"][0]["id"], 11);
        assert_eq!(evidence["commands"][0]["method"], "Runtime.evaluate");
        assert_eq!(evidence["commands"][0]["sessionId"], "session-a");
        drop(guard);
    }
}
