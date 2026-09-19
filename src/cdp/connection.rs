//! Connection and session handles: the CDP transport itself.
//!
//! [`Connection`] owns a WebSocket to a DevTools endpoint; [`Session`] is a flat
//! address for one attached target on that connection. Both are handles onto the
//! shared [`Inner`] state, and both implement the generated bindings'
//! [`shadowdriver_cdp_protocol::Sender`] trait, so typed commands and typed
//! event subscriptions work the same way on either.
//!
//! # Who owns what
//!
//! The reader and writer tasks hold only [`Weak`] references. A `Connection` or
//! `Session` therefore *is* the connection's lifetime: dropping the last handle
//! drops [`Inner`], which terminates the connection, unblocks both tasks, and
//! closes the socket. Subscription streams do not retain the connection — a
//! stream outliving its connection sees a terminal `Closed` error rather than
//! keeping a dead socket alive.
//!
//! [`Connection::connect`] is the only place a socket is created. It resolves,
//! connects, and upgrades under one absolute budget, retries only transient
//! handshake failures within that same budget, and validates the upgrade
//! response itself (see [`crate::cdp::wire`]) before handing the socket to the
//! frame reader.
//!
//! # Command path
//!
//! ```text
//! deadline ──▶ state check ──▶ id ──▶ encode ──▶ pending insert ──▶ write queue ──▶ writer
//!                                                                        │
//!                                                        await rx ◀──────┘  (same deadline)
//! ```
//!
//! Each phase either happens before the deadline or is refused:
//!
//! - a terminal connection or an already-expired deadline refuses before an id
//!   is allocated or a slot is taken;
//! - the pending registry bounds admission, so a flood of commands fails with
//!   `Overloaded` instead of growing;
//! - the write queue is bounded, and a full queue rejects the command *before*
//!   it is queued (the caller learns immediately, and the pending slot is
//!   released);
//! - the writer refuses to start a frame whose command was cancelled while
//!   queued or whose deadline has passed, so a cancelled command is never
//!   deliberately sent later;
//! - the wait for the answer uses the same absolute deadline as admission.
//!
//! Exactly one of the caller, the reader, and the deadline decides the outcome,
//! and the accounting closes: every started command ends in exactly one of
//! responded, timed out, or cancelled.
//!
//! # Writer
//!
//! The writer owns the write half and drains a bounded queue of preframed work.
//! Every frame write is deadline-checked, because a peer that stops reading
//! would otherwise park the writer forever with a half-written frame on the
//! wire. When a write cannot complete in its budget the connection is
//! terminated rather than resumed: after a partial frame the byte stream is no
//! longer trustworthy. The writer is also the only place the socket is shut
//! down, after its final close frame, which is what unblocks the reader.
//!
//! # Reader
//!
//! The reader owns the read half and is never cancelled mid-frame. It decodes
//! one envelope per message, routes responses to the pending registry and
//! events to subscriptions, and answers pings. Delivery is a bounded,
//! non-blocking push that never runs user code, so reader progress cannot
//! depend on a subscriber, a handler, or another command.

use std::net::{SocketAddr, ToSocketAddrs};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use async_channel::{Receiver, Sender as ChannelSender, TrySendError};
use event_listener::Event;
use fastwebsockets::{FragmentCollectorRead, Frame, OpCode, Payload, Role, WebSocketWrite};
use futures_lite::StreamExt;
use futures_lite::io::AsyncWriteExt;
use rustc_hash::{FxHashMap, FxHashSet};
use serde::Deserialize;
use serde::de::{IgnoredAny, MapAccess, Visitor};
use shadowdriver_cdp_protocol::{
    CdpError, CdpErrorKind, Event as CdpEvent, EventStream, Method as CdpMethod,
    RawEvent as CdpRawEvent, RawEventStream,
};

use crate::cdp::metrics::{CdpMetricsRegistry, CdpTransportMetrics, CommandClass, ConnectionRole};
use crate::cdp::pending::{PendingGuard, PendingRegistry};
use crate::cdp::subscriptions::{ObserverScope, SubscriberRegistry, SubscriptionConfig};
use crate::cdp::wire::{self, Deadline, WireError};
use crate::cdp::{
    CONNECT_BUDGET, DEFAULT_COMMAND_BUDGET, UPGRADE_ATTEMPT_BUDGET, UPGRADE_ATTEMPTS,
    WRITE_QUEUE_CAPACITY,
};
use crate::rt::net::TcpStream;

/// How often the reader and writer offer the executor a cooperative yield.
///
/// Both loops can be continuously ready (an event flood, or a long command
/// queue), and the runtime is cooperative; yielding on a fixed count keeps
/// timers and other tasks runnable without measuring a duration on the hot
/// path.
const COOPERATIVE_YIELD_INTERVAL: u64 = 32;

/// Budget for writing a control frame (pong, close).
///
/// Control frames have no command deadline of their own, but an unbounded write
/// to a peer that stopped reading would park the writer forever.
const CONTROL_WRITE_BUDGET: Duration = Duration::from_secs(5);

/// Maximum inbound WebSocket message size.
///
/// Matches the transport this replaces: Chromium sends large `Network`
/// response bodies (and screencast frames) as single messages.
const DEFAULT_MAX_MESSAGE_SIZE: usize = 512 * 1024 * 1024;

/// How to establish a connection.
#[derive(Clone)]
pub struct ConnectionOptions {
    /// `ws://` DevTools endpoint.
    pub url: String,
    pub role: ConnectionRole,
    /// Default budget for one command issued without an explicit deadline.
    pub command_budget: Duration,
    /// Budget for resolve + connect + upgrade together, across every attempt.
    pub connect_budget: Duration,
    /// Budget for one upgrade attempt.
    pub upgrade_attempt_budget: Duration,
    /// Attempts (including the first) for transient handshake failures.
    pub upgrade_attempts: usize,
    pub max_message_size: usize,
    /// Queue limits and overload policy for subscriptions on this connection.
    pub subscription: SubscriptionConfig,
    metrics: Arc<CdpTransportMetrics>,
    registry: Arc<CdpMetricsRegistry>,
}

impl ConnectionOptions {
    /// Options with production defaults, registering the connection with
    /// `registry` so its telemetry is aggregated.
    pub fn new(
        url: impl Into<String>,
        role: ConnectionRole,
        registry: Arc<CdpMetricsRegistry>,
    ) -> Self {
        let metrics = registry.create_connection(role);
        Self {
            url: url.into(),
            role,
            command_budget: DEFAULT_COMMAND_BUDGET,
            connect_budget: CONNECT_BUDGET,
            upgrade_attempt_budget: UPGRADE_ATTEMPT_BUDGET,
            upgrade_attempts: UPGRADE_ATTEMPTS,
            max_message_size: DEFAULT_MAX_MESSAGE_SIZE,
            subscription: SubscriptionConfig::default(),
            metrics,
            registry,
        }
    }

    pub fn with_command_budget(mut self, budget: Duration) -> Self {
        self.command_budget = budget.max(crate::cdp::MIN_COMMAND_BUDGET);
        self
    }

    pub fn with_connect_budget(mut self, budget: Duration) -> Self {
        self.connect_budget = budget.max(crate::cdp::MIN_COMMAND_BUDGET);
        self
    }

    pub fn with_upgrade_attempts(mut self, attempts: usize) -> Self {
        self.upgrade_attempts = attempts.max(1);
        self
    }

    pub fn with_subscription_config(mut self, config: SubscriptionConfig) -> Self {
        self.subscription = config;
        self
    }

    fn metrics(&self) -> &Arc<CdpTransportMetrics> {
        &self.metrics
    }
}

/// Work for the writer task.
enum WriteItem {
    /// A fully encoded command frame. The id and deadline travel with the bytes
    /// so the writer can refuse to start work that is no longer wanted.
    Command {
        id: u64,
        method: Arc<str>,
        text: String,
        deadline: Deadline,
    },
    /// A pong answering a ping.
    Pong(Vec<u8>),
    /// A close frame: `None` initiates a normal closure, `Some(payload)` echoes
    /// the peer's close frame.
    Close(Option<Vec<u8>>),
}

/// Shared connection state.
///
/// Everything here is either lock-free, a short synchronous lock, or a bounded
/// channel. No method on `Inner` awaits, and none of them run under another
/// lock.
struct Inner {
    metrics: Arc<CdpTransportMetrics>,
    registry: Arc<CdpMetricsRegistry>,
    role: ConnectionRole,
    pending: Arc<PendingRegistry>,
    subscribers: Arc<SubscriberRegistry>,
    write_tx: ChannelSender<WriteItem>,
    ids: crate::cdp::RequestIds,
    /// First terminal reason wins; later observations cannot rewrite it.
    terminal: Mutex<Option<CdpError>>,
    /// Linearizes connection/session lifecycle transitions with command and
    /// subscription admission. It is held only for map/channel operations,
    /// never across I/O, an await, or a user callback.
    admission: Mutex<()>,
    closed: Event,
    /// Notified after both socket tasks have exited. Terminal publication and
    /// task finalization are intentionally distinct: callers awaiting
    /// `closed()` receive a cleanup barrier, not merely an early error signal.
    finalized: Event,
    live_tasks: AtomicU8,
    /// A descriptor for the socket, used only to unblock the reader at
    /// teardown and to close the transport's own end.
    socket: TcpStream,
    command_budget: Duration,
    subscription: SubscriptionConfig,
    /// Sessions invalidated by detach or target destruction.
    ///
    /// A `Session` handle is a name, not a capability: the same id can be used
    /// by any number of handles, and detach arrives by id. Recording the id
    /// here is what makes every handle for it fail from then on instead of
    /// quietly addressing a target the browser has already forgotten.
    detached: Mutex<Vec<Arc<str>>>,
    /// Generated event handlers share one ordered raw subscription. The reader
    /// only pushes into that bounded subscription; this registry is invoked by
    /// its separate dispatcher task so coupled render state observes one wire
    /// order without letting application work block response routing.
    ordered_handlers: Mutex<OrderedEventHandlers>,
}

type OrderedEventHandler = Arc<dyn Fn(&CdpRawEvent) -> Result<(), CdpError> + Send + Sync>;

#[derive(Default)]
struct OrderedEventHandlers {
    next_id: u64,
    callbacks: FxHashMap<u64, OrderedEventHandler>,
    dispatcher_started: bool,
}

impl Inner {
    fn terminal_reason(&self) -> Option<CdpError> {
        self.terminal
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn is_terminated(&self) -> bool {
        self.terminal
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .is_some()
    }

    /// Move the connection to its terminal state, exactly once.
    ///
    /// The first reason is retained. Every waiter — pending commands,
    /// subscriptions, `closed()` — is resolved here, synchronously, so
    /// completion never depends on the writer draining its queue. The socket is
    /// shut down by the writer after its final frame; a reader that is parked
    /// on a socket whose writer already exited is unblocked by
    /// [`Inner::shutdown_socket`].
    fn terminate(&self, reason: CdpError) {
        let transitioned = {
            let _admission = self
                .admission
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let mut terminal = self
                .terminal
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if terminal.is_some() {
                return;
            }
            *terminal = Some(reason.clone());
            // No command can enter after this point: dispatch holds the same
            // admission lock across pending registration and write enqueue.
            // Drain before releasing it, so a writer that wakes on the closed
            // channel sees no pending command it could still claim.
            self.pending.terminate_all(reason.clone());
            self.subscribers.terminate_all(&reason);
            self.write_tx.close();
            true
        };
        if !transitioned {
            return;
        }
        self.registry.connection_closed(&self.metrics);
        tracing::debug!(
            role = self.role.as_str(),
            reason = %reason,
            "CDP connection terminated"
        );
        // A peer may have stopped reading while the writer is in the middle of
        // a frame. Closing our descriptor independently wakes both socket
        // tasks; they cannot rely on a queued control frame to make progress.
        self.shutdown_socket();
        self.closed.notify(usize::MAX);
    }

    /// Mark a socket task finished and wake cleanup-barrier waiters after the
    /// reader and writer have both released their transport state.
    fn task_finished(&self) {
        let previous = self.live_tasks.fetch_sub(1, Ordering::AcqRel);
        debug_assert!(previous > 0, "CDP task completion counted twice");
        if previous == 1 {
            self.finalized.notify(usize::MAX);
        }
    }

    fn task_started(&self) {
        self.live_tasks.fetch_add(1, Ordering::AcqRel);
    }

    /// Queue a control frame, or record that it could not be queued.
    fn queue_control(&self, item: WriteItem) {
        if self.write_tx.try_send(item).is_err() {
            // The queue is full, which means ordinary traffic is already
            // backed up; dropping a control frame keeps the reader
            // non-blocking, and the count makes it visible.
            self.metrics.message_send_skipped();
        }
    }

    /// Ask the writer to send a close frame, then terminate.
    fn close(&self) {
        // Queued before termination closes the channel, so a graceful close
        // frame still goes out when there is room for it.
        self.queue_control(WriteItem::Close(None));
        self.terminate(CdpError::new(
            CdpErrorKind::Closed,
            "the CDP connection was closed by shadowdriver",
        ));
    }

    /// Shut the socket down in both directions.
    ///
    /// Any descriptor of the socket can drive this, and the wakeup happens on
    /// the socket, so a reader parked in the reactor is released even though
    /// the caller holds its own clone.
    fn shutdown_socket(&self) {
        let _ = self.socket.shutdown(std::net::Shutdown::Both);
    }

    /// Wait for the connection to reach its terminal state.
    async fn wait_closed(&self) -> CdpError {
        loop {
            if let Some(reason) = self.terminal_reason()
                && self.live_tasks.load(Ordering::Acquire) == 0
            {
                return reason;
            }
            // Interest is registered before the state is re-inspected, so a
            // termination racing this loop cannot be missed.
            let terminal_listener = self.closed.listen();
            let finalized_listener = self.finalized.listen();
            if let Some(reason) = self.terminal_reason()
                && self.live_tasks.load(Ordering::Acquire) == 0
            {
                return reason;
            }
            futures_lite::future::race(terminal_listener, finalized_listener).await;
        }
    }

    /// Install a typed subscription on this connection.
    fn subscribe_typed<T: CdpEvent>(
        &self,
        session_id: Option<Arc<str>>,
    ) -> Result<EventStream<T>, CdpError> {
        let _admission = self
            .admission
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(reason) = self.terminal_reason() {
            return Err(reason);
        }
        if let Some(session_id) = session_id.as_deref()
            && self.is_detached(session_id)
        {
            return Err(CdpError::new(
                CdpErrorKind::SessionClosed,
                format!("CDP session {session_id} was detached"),
            ));
        }
        Ok(crate::cdp::subscriptions::subscribe_typed::<T>(
            &self.subscribers,
            session_id,
            self.subscription,
        ))
    }

    /// Install a raw observation matching `scope`.
    fn observe(
        &self,
        scope: ObserverScope,
        session_id: Option<Arc<str>>,
        config: SubscriptionConfig,
    ) -> Result<RawEventStream, CdpError> {
        let _admission = self
            .admission
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(reason) = self.terminal_reason() {
            return Err(reason);
        }
        if let Some(session_id) = session_id.as_deref()
            && self.is_detached(session_id)
        {
            return Err(CdpError::new(
                CdpErrorKind::SessionClosed,
                format!("CDP session {session_id} was detached"),
            ));
        }
        Ok(crate::cdp::subscriptions::observe(
            &self.subscribers,
            scope,
            session_id,
            config,
        ))
    }

    /// Install one generated-event callback into the connection-wide ordered
    /// dispatcher. The dispatcher subscription is admitted under the same
    /// lifecycle lock as terminal transition, so it cannot be installed after
    /// teardown has swept subscriptions.
    fn install_ordered_handler(
        &self,
        callback: OrderedEventHandler,
    ) -> Result<(u64, Option<RawEventStream>), CdpError> {
        let _admission = self
            .admission
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(reason) = self.terminal_reason() {
            return Err(reason);
        }
        let mut handlers = self
            .ordered_handlers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        handlers.next_id = handlers
            .next_id
            .checked_add(1)
            .expect("ordered CDP event handler id space exhausted");
        let id = handlers.next_id;
        handlers.callbacks.insert(id, callback);
        if handlers.dispatcher_started {
            return Ok((id, None));
        }

        let stream = crate::cdp::subscriptions::observe(
            &self.subscribers,
            ObserverScope::All,
            None,
            self.subscription,
        );
        handlers.dispatcher_started = true;
        // Count the dispatcher before releasing admission. A close racing the
        // first handler therefore cannot let `closed()` observe only the
        // reader/writer pair while this worker remains to settle.
        self.task_started();
        Ok((id, Some(stream)))
    }

    fn remove_ordered_handler(&self, id: u64) {
        self.ordered_handlers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .callbacks
            .remove(&id);
    }

    fn dispatch_ordered_event(&self, event: &CdpRawEvent) -> Result<(), CdpError> {
        let callbacks = self
            .ordered_handlers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .callbacks
            .values()
            .cloned()
            .collect::<Vec<_>>();
        for callback in callbacks {
            callback(event)?;
        }
        Ok(())
    }

    /// Invalidate one detached session without touching the others.
    fn detach_session(&self, session_id: &str) {
        let _admission = self
            .admission
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        {
            let mut detached = self
                .detached
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if !detached.iter().any(|known| known.as_ref() == session_id) {
                detached.push(Arc::from(session_id));
            }
        }
        self.pending.terminate_session(session_id);
        self.subscribers.terminate_session(
            session_id,
            &CdpError::new(
                CdpErrorKind::SessionClosed,
                format!("CDP session {session_id} was detached"),
            ),
        );
    }

    /// Whether `session_id` has been invalidated by a detach.
    fn is_detached(&self, session_id: &str) -> bool {
        self.detached
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .iter()
            .any(|known| known.as_ref() == session_id)
    }

    /// Send one command and await its answer under `deadline`.
    async fn dispatch(
        &self,
        method: &str,
        params: Option<serde_json::Value>,
        class: CommandClass,
        session_id: Option<Arc<str>>,
        deadline: Deadline,
    ) -> Result<serde_json::Value, CdpError> {
        let _admission = self
            .admission
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        // Refusals that must not consume an id, a pending slot, or a queue
        // entry come first.
        if let Some(reason) = self.terminal_reason() {
            self.metrics.command_rejected();
            return Err(reason.with_method(method.to_string()));
        }
        if let Some(session_id) = session_id.as_deref()
            && self.is_detached(session_id) {
                self.metrics.command_rejected();
                return Err(CdpError::new(
                    CdpErrorKind::SessionClosed,
                    format!("CDP session {session_id} was detached"),
                )
                .with_method(method.to_string()));
            }
        if deadline.remaining().is_none() {
            self.metrics.command_rejected();
            return Err(CdpError::new(
                CdpErrorKind::Timeout,
                format!("{method} was not started: its deadline had already passed"),
            )
            .with_method(method.to_string()));
        }
        let Some(id) = self.ids.next() else {
            self.metrics.command_rejected();
            return Err(CdpError::new(
                CdpErrorKind::Transport,
                "CDP request id space exhausted; the connection must be recreated",
            )
            .with_method(method.to_string()));
        };
        let text = encode_command(id, method, params.as_ref(), session_id.as_deref())?;

        let (mut guard, rx) =
            PendingGuard::register(&self.pending, id, Arc::from(method), class, session_id)
                .map_err(|error| {
                    self.metrics.command_rejected();
                    error.with_method(method.to_string())
                })?;
        self.metrics.command_started(class);

        let item = WriteItem::Command {
            id,
            method: Arc::from(method),
            text,
            deadline,
        };
        match self.write_tx.try_send(item) {
            Ok(()) => self.metrics.write_queue_changed(1),
            // The command was already admitted and counted as started, so these
            // paths end it as cancelled rather than rejected: the accounting
            // invariant is that every started command ends in exactly one of
            // responded, timed out, or cancelled.
            Err(TrySendError::Full(_)) => {
                self.metrics.write_queue_rejected();
                let error = CdpError::overloaded(format!(
                    "{method} was not sent: the write queue is full ({WRITE_QUEUE_CAPACITY} frames)"
                ))
                .with_method(method.to_string());
                self.metrics.command_cancelled();
                guard.settle(Err(error.clone()));
                return Err(error);
            }
            Err(TrySendError::Closed(_)) => {
                let error = self
                    .terminal_reason()
                    .unwrap_or_else(|| {
                        CdpError::new(CdpErrorKind::Closed, "the CDP connection is closed")
                    })
                    .with_method(method.to_string());
                self.metrics.command_cancelled();
                guard.settle(Err(error.clone()));
                return Err(error);
            }
        }

        drop(_admission);

        match deadline.run(rx).await {
            Ok(Ok(Ok(value))) => {
                guard.disarm();
                Ok(value)
            }
            Ok(Ok(Err(error))) => {
                guard.disarm();
                Err(attach_method(error, method))
            }
            // The pending registry always answers its entries, so a closed
            // response channel means the transport went away in between.
            Ok(Err(())) => {
                guard.disarm();
                Err(CdpError::new(
                    CdpErrorKind::Closed,
                    format!("{method} was never answered: the CDP connection ended"),
                ))
            }
            Err(_) => {
                // The deadline is absolute and shared with the writer, so an
                // expiry here is the same instant the writer would refuse to
                // start (or abandon) the frame.
                self.metrics.command_timed_out(class);
                self.registry
                    .record_command_timeout(&self.metrics, method, class);
                guard.time_out();
                Err(CdpError::new(
                    CdpErrorKind::Timeout,
                    format!("{method} exceeded its deadline"),
                )
                .with_method(method.to_string()))
            }
        }
    }

    /// Handle one inbound text message.
    ///
    /// Runs on the reader task, synchronously: parsing, completion, and routing
    /// are all short and none of them await. A structurally malformed envelope
    /// is a connection-level failure — the message stream can no longer be
    /// trusted — while a payload a *subscriber* cannot decode is reported to
    /// that subscriber alone.
    fn dispatch_text(&self, payload: &[u8], bytes: usize) -> Result<(), CdpError> {
        let started = Instant::now();
        serde_json::from_slice::<UniqueEnvelopeObject>(payload).map_err(|error| {
            self.metrics.record_decode_failure();
            CdpError::new(
                CdpErrorKind::Transport,
                format!("inbound CDP envelope has duplicate or invalid keys: {error}"),
            )
        })?;
        let value: serde_json::Value = match serde_json::from_slice(payload) {
            Ok(value) => value,
            Err(error) => {
                self.metrics.record_decode_failure();
                return Err(CdpError::new(
                    CdpErrorKind::Transport,
                    format!("inbound CDP message was not JSON: {error}"),
                ));
            }
        };
        self.metrics.record_json_parse(started);
        let Some(envelope) = value.as_object() else {
            self.metrics.record_decode_failure();
            return Err(CdpError::new(
                CdpErrorKind::Transport,
                "inbound CDP message was not a JSON object",
            ));
        };

        if envelope.contains_key("id") {
            if envelope.contains_key("method") {
                return Err(malformed_envelope(
                    "a response cannot also carry an event method",
                ));
            }
            let id = envelope
                .get("id")
                .and_then(serde_json::Value::as_u64)
                .ok_or_else(|| malformed_envelope("response id must be an unsigned integer"))?;
            let session_id = envelope_session_id(envelope)?;
            let outcome = match (envelope.get("result"), envelope.get("error")) {
                (Some(result), None) if result.is_object() => Ok(result.clone()),
                (None, Some(error)) => Err(protocol_error(error)?),
                (Some(_), Some(_)) => {
                    return Err(malformed_envelope(
                        "a response must contain exactly one of result or error",
                    ));
                }
                (Some(_), None) => {
                    return Err(malformed_envelope("response result must be an object"));
                }
                (None, None) => {
                    return Err(malformed_envelope(
                        "a response must contain exactly one of result or error",
                    ));
                }
            };
            if matches!(
                self.pending
                    .response_scope_matches(id, session_id.as_deref()),
                Some(false)
            ) {
                return Err(malformed_envelope(
                    "response sessionId does not match its request",
                ));
            }
            match self.pending.complete(id, outcome) {
                Some(class) => self.metrics.command_responded(class, bytes as u64),
                None => {
                    // A response for an id nobody awaits: cancelled, timed out,
                    // or duplicated. It is counted and dropped, and cannot
                    // complete a newer request because ids are never reused.
                    self.metrics.record_late_response();
                }
            }
            return Ok(());
        }

        if let Some(method) = envelope.get("method").and_then(serde_json::Value::as_str) {
            if method.is_empty() {
                return Err(malformed_envelope("event method must not be empty"));
            }
            if envelope.contains_key("result") || envelope.contains_key("error") {
                return Err(malformed_envelope("an event cannot carry result or error"));
            }
            let session_id = envelope_session_id(envelope)?;
            let params = match envelope.get("params") {
                Some(params) if params.is_object() => Arc::new(params.clone()),
                Some(_) => return Err(malformed_envelope("event params must be an object")),
                None => Arc::new(serde_json::Value::Object(serde_json::Map::new())),
            };
            let event = CdpRawEvent {
                method: Arc::from(method),
                session_id,
                params,
            };
            // Delivery is a bounded push, outside every lock this function took.
            self.subscribers.route(&event, bytes);
            // Flat-session target detach is a transport lifecycle transition,
            // not merely a browser-layer bookkeeping event. Route the raw
            // envelope first so connection-wide target observers can record
            // it, then invalidate every handle and scoped subscription for
            // the detached child.
            if method == "Target.detachedFromTarget"
                && let Some(detached_session) = event
                    .params
                    .get("sessionId")
                    .and_then(serde_json::Value::as_str)
                    .filter(|session_id| !session_id.is_empty())
            {
                self.detach_session(detached_session);
            }
            return Ok(());
        }

        self.metrics.record_decode_failure();
        Err(malformed_envelope(
            "message was neither a response nor an event",
        ))
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        // The last handle is gone. Terminate so waiters that still hold a
        // subscription or a receiver learn why, then unblock the tasks.
        self.terminate(CdpError::new(
            CdpErrorKind::Closed,
            "the CDP connection was dropped",
        ));
        self.shutdown_socket();
    }
}

/// Ensures each spawned socket task contributes exactly one cleanup completion
/// even when an early framing, upgrade, or weak-owner return exits its loop.
struct TaskCompletion {
    inner: Weak<Inner>,
}

impl Drop for TaskCompletion {
    fn drop(&mut self) {
        if let Some(inner) = self.inner.upgrade() {
            inner.task_finished();
        }
    }
}

/// Keeps one [`Connection::on_event`] handler installed.
///
/// All generated handlers on a connection share one bounded, ordered raw
/// subscription. Dropping this guard removes only its callback; the shared
/// dispatcher remains until the connection terminates.
pub struct EventHandler {
    inner: Weak<Inner>,
    id: Option<u64>,
}

impl Drop for EventHandler {
    fn drop(&mut self) {
        if let (Some(inner), Some(id)) = (self.inner.upgrade(), self.id.take()) {
            inner.remove_ordered_handler(id);
        }
    }
}

/// Attach the command's method to an error that does not name one.
fn attach_method(error: CdpError, method: &str) -> CdpError {
    if error.method().is_some() {
        error
    } else {
        error.with_method(method.to_string())
    }
}

/// Parse a protocol error object into the shared taxonomy.
fn protocol_error(error: &serde_json::Value) -> Result<CdpError, CdpError> {
    let Some(object) = error.as_object() else {
        return Err(malformed_envelope("response error must be an object"));
    };
    let Some(message) = object.get("message").and_then(serde_json::Value::as_str) else {
        return Err(malformed_envelope(
            "response error message must be a string",
        ));
    };
    if message.is_empty() {
        return Err(malformed_envelope(
            "response error message must not be empty",
        ));
    }
    let Some(code) = object.get("code").and_then(serde_json::Value::as_i64) else {
        return Err(malformed_envelope("response error code must be an integer"));
    };
    let data = error.get("data").cloned();
    Ok(CdpError::protocol(message, Some(code), data))
}

fn envelope_session_id(
    envelope: &serde_json::Map<String, serde_json::Value>,
) -> Result<Option<Arc<str>>, CdpError> {
    match envelope.get("sessionId") {
        None => Ok(None),
        Some(serde_json::Value::String(session_id)) if !session_id.is_empty() => {
            Ok(Some(Arc::from(session_id.as_str())))
        }
        Some(_) => Err(malformed_envelope("sessionId must be a non-empty string")),
    }
}

fn malformed_envelope(message: impl Into<String>) -> CdpError {
    CdpError::new(
        CdpErrorKind::Transport,
        format!("inbound CDP envelope is malformed: {}", message.into()),
    )
}

/// A first parsing pass which rejects duplicate top-level discriminator keys.
/// `serde_json::Value` intentionally preserves only the last duplicate object
/// key, which would otherwise let an ambiguous response change meaning between
/// parsers. CDP envelopes are objects, so this narrow validation does not
/// restrict unknown legal fields nested inside `params`, `result`, or `data`.
struct UniqueEnvelopeObject;

impl<'de> Deserialize<'de> for UniqueEnvelopeObject {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        deserializer.deserialize_map(UniqueEnvelopeVisitor)
    }
}

struct UniqueEnvelopeVisitor;

impl<'de> Visitor<'de> for UniqueEnvelopeVisitor {
    type Value = UniqueEnvelopeObject;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("a JSON object with unique top-level keys")
    }

    fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
    where
        A: MapAccess<'de>,
    {
        let mut keys = FxHashSet::default();
        while let Some(key) = map.next_key::<String>()? {
            if !keys.insert(key.clone()) {
                return Err(serde::de::Error::custom(format!(
                    "duplicate top-level key {key:?}"
                )));
            }
            map.next_value::<IgnoredAny>()?;
        }
        Ok(UniqueEnvelopeObject)
    }
}

/// Build the request envelope: `{id, method, params?, sessionId?}`.
///
/// The session id is a sibling of `id` and `method`, which is what flat target
/// attachment (`flatten: true`) requires.
fn encode_command(
    id: u64,
    method: &str,
    params: Option<&serde_json::Value>,
    session_id: Option<&str>,
) -> Result<String, CdpError> {
    let mut envelope = serde_json::Map::with_capacity(4);
    envelope.insert("id".to_string(), serde_json::Value::from(id));
    envelope.insert("method".to_string(), serde_json::Value::from(method));
    if let Some(params) = params {
        envelope.insert("params".to_string(), params.clone());
    }
    if let Some(session_id) = session_id {
        envelope.insert("sessionId".to_string(), serde_json::Value::from(session_id));
    }
    serde_json::to_string(&serde_json::Value::Object(envelope))
        .map_err(|error| CdpError::decode(method, format!("could not encode {method}: {error}")))
}

/// A CDP connection: one WebSocket, many flat sessions.
///
/// A handle, not the connection itself: cloning it gives another way to address
/// the same socket, and the connection lives until the last clone is dropped.
#[derive(Clone)]
pub struct Connection {
    inner: Arc<Inner>,
}

impl Connection {
    /// Resolve, connect, upgrade, and start the reader and writer tasks.
    ///
    /// The whole sequence shares one absolute budget: resolution time is not
    /// repaid to the upgrade, and a retry does not restart the clock.
    pub async fn connect(options: ConnectionOptions) -> Result<Self, CdpError> {
        let endpoint = wire::endpoint_from_url(&options.url).map_err(WireError::into_cdp_error)?;
        let budget = Deadline::after(options.connect_budget);
        let addresses = resolve(&endpoint, &budget).await?;

        let attempts = options.upgrade_attempts.max(1);
        let mut last: Option<WireError> = None;
        for attempt in 0..attempts {
            let Some(remaining) = budget.remaining() else {
                return Err(connect_timed_out(&endpoint.authority));
            };
            let attempt_deadline = Deadline::after(remaining.min(options.upgrade_attempt_budget));
            // Attempts spread across the resolved addresses, so a host that
            // resolves to an unreachable family first still succeeds.
            let address = addresses[attempt % addresses.len()];
            match upgrade_once(&endpoint, address, &attempt_deadline).await {
                Ok((socket, leftover)) => {
                    return Self::from_socket(socket, leftover, options);
                }
                Err(error) if error.is_transient() => {
                    tracing::debug!(
                        attempt = attempt + 1,
                        authority = %endpoint.authority,
                        error = %error,
                        "CDP upgrade attempt failed; retrying within the same budget"
                    );
                    last = Some(error);
                }
                // A rejected or mismatched upgrade is a durable answer.
                Err(error) => return Err(error.into_cdp_error()),
            }
        }
        Err(last
            .map(WireError::into_cdp_error)
            .unwrap_or_else(|| connect_timed_out(&endpoint.authority)))
    }

    fn from_socket(
        socket: TcpStream,
        leftover: Vec<u8>,
        options: ConnectionOptions,
    ) -> Result<Self, CdpError> {
        let read_half = socket
            .try_clone()
            .map_err(|error| transport(&error.to_string()))?;
        let write_half = socket
            .try_clone()
            .map_err(|error| transport(&error.to_string()))?;
        // Bytes the upgrade read past the header terminator are the head of the
        // frame stream: dropping them would lose the first message.
        let read = wire::PrefixedReader::new(leftover, read_half);
        let (mut ws_read, ws_write) =
            fastwebsockets::after_handshake_split(read, write_half, Role::Client);
        ws_read.set_auto_close(false);
        ws_read.set_auto_pong(false);
        ws_read.set_max_message_size(options.max_message_size);

        let metrics = Arc::clone(options.metrics());
        let pending = Arc::new(PendingRegistry::new(Arc::clone(&metrics)));
        let subscribers = Arc::new(SubscriberRegistry::new(Arc::clone(&metrics)));
        let (write_tx, write_rx) = async_channel::bounded::<WriteItem>(WRITE_QUEUE_CAPACITY);
        let inner = Arc::new(Inner {
            metrics,
            registry: Arc::clone(&options.registry),
            role: options.role,
            pending,
            subscribers,
            write_tx,
            ids: crate::cdp::RequestIds::new(),
            terminal: Mutex::new(None),
            admission: Mutex::new(()),
            closed: Event::new(),
            finalized: Event::new(),
            live_tasks: AtomicU8::new(2),
            socket,
            command_budget: options.command_budget,
            subscription: options.subscription,
            detached: Mutex::new(Vec::new()),
            ordered_handlers: Mutex::new(OrderedEventHandlers::default()),
        });

        let reader = FragmentCollectorRead::new(ws_read);
        let reader_inner = Arc::downgrade(&inner);
        crate::rt::spawn(async move { reader_loop(reader, reader_inner).await });

        let shutdown = inner
            .socket
            .try_clone()
            .map_err(|error| transport(&error.to_string()))?;
        let writer_inner = Arc::downgrade(&inner);
        crate::rt::spawn(async move {
            writer_loop(ws_write, write_rx, writer_inner, shutdown).await;
        });

        Ok(Self { inner })
    }

    /// A handle addressing one attached target on this connection.
    pub fn session(&self, session_id: impl Into<Arc<str>>) -> Session {
        Session {
            inner: Arc::clone(&self.inner),
            session_id: session_id.into(),
        }
    }

    /// Send a raw command.
    ///
    /// This is the escape hatch for genuinely dynamic protocol use. Known
    /// commands go through the generated bindings via
    /// [`shadowdriver_cdp_protocol::Sender::send_cmd`]; see the migration guard
    /// for the reviewed allowlist of raw call sites.
    pub async fn send_raw(
        &self,
        method: &str,
        params: Option<serde_json::Value>,
        budget: Duration,
    ) -> Result<serde_json::Value, CdpError> {
        let deadline = Deadline::after(budget.max(crate::cdp::MIN_COMMAND_BUDGET));
        self.inner
            .dispatch(
                method,
                params,
                CommandClass::for_method(method),
                None,
                deadline,
            )
            .await
    }

    /// Install a typed subscription on the connection.
    pub fn subscribe_typed<T: CdpEvent>(&self) -> Result<EventStream<T>, CdpError> {
        self.inner.subscribe_typed::<T>(None)
    }

    /// Observe raw events matching `scope`.
    ///
    /// Raw observation keeps the semantic envelope — method, session id,
    /// parameters — so an event this build has never heard of is still
    /// observable. `config` selects the overload policy; the default is
    /// reliable (overflow terminates the stream with an error).
    pub fn observe(
        &self,
        scope: ObserverScope,
        config: SubscriptionConfig,
    ) -> Result<RawEventStream, CdpError> {
        self.inner.observe(scope, None, config)
    }

    /// Handle one generated event type for as long as the returned guard lives.
    ///
    /// Delivery is connection-wide, session id included, because the render
    /// path discovers child sessions from `Target.attachedToTarget` and keeps
    /// consuming their events into the same per-tab state; the handler decides
    /// which sessions it tracks.
    ///
    /// This is not [`Connection::subscribe_typed`] with a callback. A typed
    /// stream reports its own decode error; an installed handler has no return
    /// path for that error, so a payload that fails to decode terminates the
    /// connection rather than silently skipping a capture-critical event. The
    /// subscription is reliable: queue overflow likewise terminates delivery
    /// and the connection with the loss recorded in metrics.
    ///
    /// All handlers installed through this API share one ordered dispatcher.
    /// Dropping the guard unregisters its callback.
    pub fn on_event<E, F>(&self, handler: F) -> EventHandler
    where
        E: CdpEvent,
        F: Fn(Option<&str>, &E) + Send + Sync + 'static,
    {
        let handler = Arc::new(handler);
        let callback: OrderedEventHandler = Arc::new(move |event| {
            if event.method.as_ref() != E::METHOD {
                return Ok(());
            }
            let payload = E::deserialize(event.params.as_ref()).map_err(|error| {
                CdpError::decode(
                    E::METHOD,
                    format!("critical CDP event payload did not match its generated type: {error}"),
                )
            })?;
            handler(event.session_id.as_deref(), &payload);
            Ok(())
        });
        let (id, stream) = match self.inner.install_ordered_handler(callback) {
            Ok(installed) => installed,
            Err(error) => {
                // Already terminal: no event can arrive, so the handler can
                // never run — the same observable outcome as registering a
                // moment before the connection died. The guard is still
                // droppable, and the caller keeps a uniform shape.
                tracing::warn!(
                    method = E::METHOD,
                    %error,
                    "event handler registered on a closed CDP connection; it can never fire"
                );
                return EventHandler {
                    inner: Arc::downgrade(&self.inner),
                    id: None,
                };
            }
        };
        if let Some(stream) = stream {
            let inner = Arc::downgrade(&self.inner);
            crate::rt::spawn(async move {
                let _completion = TaskCompletion {
                    inner: inner.clone(),
                };
                let mut stream = stream;
                while let Some(next) = stream.next().await {
                    let Some(inner) = inner.upgrade() else {
                        break;
                    };
                    let result = match next {
                        Ok(event) => inner.dispatch_ordered_event(&event),
                        Err(error) => Err(error),
                    };
                    if let Err(error) = result {
                        inner.terminate(error);
                        break;
                    }
                }
            });
        }
        EventHandler {
            inner: Arc::downgrade(&self.inner),
            id: Some(id),
        }
    }

    /// Invalidate a detached session's in-flight commands and subscriptions.
    pub fn detach_session(&self, session_id: &str) {
        self.inner.detach_session(session_id);
    }

    /// Begin closing the connection. Returns immediately; await
    /// [`Connection::closed`] for completion.
    pub fn close(&self) {
        self.inner.close();
    }

    /// Fail the connection because a capture-critical observer could no longer
    /// provide a complete event history. This is crate-visible so the legacy
    /// browser facade can carry raw-observer failures to its render owner
    /// instead of logging them as if capture remained complete.
    pub(crate) fn fail(&self, error: CdpError) {
        self.inner.terminate(error);
    }

    /// Resolve once transport cleanup is finalized.
    ///
    /// Completion means the terminal state is set, pending commands and
    /// subscriptions have been resolved, and the reader and writer tasks have
    /// exited. Concurrent and late waiters observe the same first reason.
    pub async fn closed(&self) -> CdpError {
        self.inner.wait_closed().await
    }

    pub fn is_closed(&self) -> bool {
        self.inner.is_terminated()
    }

    pub fn role(&self) -> ConnectionRole {
        self.inner.role
    }

    pub fn metrics(&self) -> &Arc<CdpTransportMetrics> {
        &self.inner.metrics
    }

    /// Commands admitted but not yet completed.
    pub fn in_flight(&self) -> usize {
        self.inner.pending.len()
    }

    /// Installed subscriptions.
    pub fn subscription_count(&self) -> usize {
        self.inner.subscribers.len()
    }
}

fn transport(message: &str) -> CdpError {
    CdpError::new(CdpErrorKind::Transport, message.to_string())
}

fn connect_timed_out(authority: &str) -> CdpError {
    CdpError::new(
        CdpErrorKind::Timeout,
        format!("connecting to {authority} did not complete within its budget"),
    )
}

/// Resolve the endpoint's host on a helper thread, inside the connect budget.
///
/// Resolution is the one phase that cannot be cancelled: the system resolver is
/// blocking and has no async equivalent here. It runs on a helper thread that
/// creates no socket, so abandoning the wait abandons nothing that needs
/// closing — the thread finishes on its own, bounded by the resolver's own
/// timeouts, and its result is discarded.
async fn resolve(
    endpoint: &wire::Endpoint,
    budget: &Deadline,
) -> Result<Vec<SocketAddr>, CdpError> {
    let host = endpoint.host.clone();
    let port = endpoint.port;
    let authority = endpoint.authority.clone();
    let resolved = budget
        .run(crate::rt::spawn_blocking(move || {
            let addresses: Vec<SocketAddr> = (host.as_str(), port).to_socket_addrs()?.collect();
            std::io::Result::Ok(addresses)
        }))
        .await
        .map_err(|_| connect_timed_out(&authority))?
        .map_err(|_| {
            CdpError::new(
                CdpErrorKind::Transport,
                format!("the resolver thread for {authority} panicked"),
            )
        })?
        .map_err(|error| {
            CdpError::new(
                CdpErrorKind::Transport,
                format!("could not resolve {authority}: {error}"),
            )
        })?;
    if resolved.is_empty() {
        return Err(CdpError::new(
            CdpErrorKind::Transport,
            format!("{authority} resolved to no addresses"),
        ));
    }
    Ok(resolved)
}

/// One upgrade attempt: connect, request, validate.
///
/// Returns the socket together with every byte read past the response headers,
/// which belong to the frame stream.
async fn upgrade_once(
    endpoint: &wire::Endpoint,
    address: SocketAddr,
    deadline: &Deadline,
) -> Result<(TcpStream, Vec<u8>), WireError> {
    let authority = endpoint.authority.clone();
    let mut socket = deadline
        .run(TcpStream::connect(address))
        .await
        .map_err(|_| WireError::TimedOut(format!("connecting to {authority}")))?
        .map_err(|error| WireError::Io(error.to_string()))?;

    let key = wire::generate_key();
    let request = wire::upgrade_request(endpoint, &key);
    deadline
        .run(async {
            socket.write_all(&request).await?;
            socket.flush().await
        })
        .await
        .map_err(|_| WireError::TimedOut(format!("sending the upgrade request to {authority}")))?
        .map_err(|error| WireError::Io(error.to_string()))?;

    let (response, leftover) = deadline
        .run(wire::read_upgrade_response(
            &mut socket,
            wire::MAX_UPGRADE_HEADER_BYTES,
        ))
        .await
        .map_err(|_| {
            WireError::TimedOut(format!("waiting for the upgrade response from {authority}"))
        })??;
    wire::validate_upgrade_response(&response, &key)?;
    Ok((socket, leftover))
}

/// A handle addressing one attached target on a [`Connection`].
///
/// A session keeps the connection alive: dropping a `Connection` while a
/// `Session` is still held leaves the transport running, because the session
/// *is* a handle to it. Sessions are cheap to clone, so one can be moved into
/// whichever task needs to address that target.
#[derive(Clone)]
pub struct Session {
    inner: Arc<Inner>,
    session_id: Arc<str>,
}

impl Session {
    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    /// Send a raw command scoped to this session.
    pub async fn send_raw(
        &self,
        method: &str,
        params: Option<serde_json::Value>,
        budget: Duration,
    ) -> Result<serde_json::Value, CdpError> {
        if let Some(reason) = self.inner.terminal_reason() {
            return Err(reason);
        }
        let deadline = Deadline::after(budget.max(crate::cdp::MIN_COMMAND_BUDGET));
        self.inner
            .dispatch(
                method,
                params,
                CommandClass::for_method(method),
                Some(Arc::clone(&self.session_id)),
                deadline,
            )
            .await
    }

    /// Install a typed subscription scoped to this session.
    pub fn subscribe_typed<T: CdpEvent>(&self) -> Result<EventStream<T>, CdpError> {
        self.inner
            .subscribe_typed::<T>(Some(Arc::clone(&self.session_id)))
    }

    /// Observe raw events scoped to this session.
    pub fn observe(
        &self,
        scope: ObserverScope,
        config: SubscriptionConfig,
    ) -> Result<RawEventStream, CdpError> {
        self.inner
            .observe(scope, Some(Arc::clone(&self.session_id)), config)
    }

    /// Invalidate this session: in-flight commands fail with `SessionClosed`
    /// and its subscriptions end. Other sessions are untouched.
    pub fn detach(&self) {
        self.inner.detach_session(&self.session_id);
    }

    pub async fn closed(&self) -> CdpError {
        self.inner.wait_closed().await
    }

    pub fn is_closed(&self) -> bool {
        self.inner.is_terminated()
    }

    pub fn metrics(&self) -> &Arc<CdpTransportMetrics> {
        &self.inner.metrics
    }
}

impl shadowdriver_cdp_protocol::Sender for Connection {
    fn send_cmd<M: CdpMethod>(
        &self,
        command: M,
    ) -> impl std::future::Future<Output = Result<M::Response, CdpError>> + Send {
        let inner = Arc::clone(&self.inner);
        async move { send_typed(&inner, command, None).await }
    }

    fn event_stream<T: CdpEvent>(
        &self,
        method: &'static str,
    ) -> impl std::future::Future<Output = Result<EventStream<T>, CdpError>> + Send {
        let inner = Arc::clone(&self.inner);
        async move {
            check_event_method(method, T::METHOD)?;
            inner.subscribe_typed::<T>(None)
        }
    }
}

impl shadowdriver_cdp_protocol::Sender for Session {
    fn send_cmd<M: CdpMethod>(
        &self,
        command: M,
    ) -> impl std::future::Future<Output = Result<M::Response, CdpError>> + Send {
        let inner = Arc::clone(&self.inner);
        let session_id = Arc::clone(&self.session_id);
        async move { send_typed(&inner, command, Some(session_id)).await }
    }

    fn event_stream<T: CdpEvent>(
        &self,
        method: &'static str,
    ) -> impl std::future::Future<Output = Result<EventStream<T>, CdpError>> + Send {
        let inner = Arc::clone(&self.inner);
        let session_id = Arc::clone(&self.session_id);
        async move {
            check_event_method(method, T::METHOD)?;
            inner.subscribe_typed::<T>(Some(session_id))
        }
    }
}

/// Refuse a subscription whose requested method does not match the type's.
///
/// Generated events call this with their own `METHOD`, so a mismatch means the
/// caller asked for a payload type the wire will never produce for that method.
fn check_event_method(requested: &str, expected: &str) -> Result<(), CdpError> {
    if requested == expected {
        return Ok(());
    }
    Err(CdpError::new(
        CdpErrorKind::Decode,
        format!("asked for a {expected} subscription but requested {requested}"),
    ))
}

/// Validate, encode, send, and decode one typed command.
async fn send_typed<M: CdpMethod>(
    inner: &Inner,
    command: M,
    session_id: Option<Arc<str>>,
) -> Result<M::Response, CdpError> {
    command.validate()?;
    let params = serde_json::to_value(&command).map_err(|error| {
        CdpError::decode(M::METHOD, format!("could not encode parameters: {error}"))
    })?;
    let result = inner
        .dispatch(
            M::METHOD,
            Some(params),
            CommandClass::for_method(M::METHOD),
            session_id,
            Deadline::after(inner.command_budget),
        )
        .await?;
    decode_response::<M>(result)
}

/// Deserialize a validated command `result` into its generated response type.
///
/// Commands with no declared return fields use the object-shaped
/// `EmptyResponse`, so Chromium's empty object is decoded directly. A missing
/// or `null` result never reaches this function because envelope validation
/// rejects it before pending-response correlation.
fn decode_response<M: CdpMethod>(result: serde_json::Value) -> Result<M::Response, CdpError> {
    M::Response::deserialize(result).map_err(decode_error::<M>)
}

fn decode_error<M: CdpMethod>(error: serde_json::Error) -> CdpError {
    CdpError::decode(
        M::METHOD,
        format!(
            "the response to {} did not match its generated type: {error}",
            M::METHOD
        ),
    )
}

/// Reader task: owns the read half and never gets cancelled mid-frame.
async fn reader_loop(
    mut ws: FragmentCollectorRead<wire::PrefixedReader<TcpStream>>,
    weak: Weak<Inner>,
) {
    let _completion = TaskCompletion {
        inner: Weak::clone(&weak),
    };
    // Auto-close and auto-pong are disabled so control frames come to this loop
    // instead of being answered from inside the frame reader; the obligated-send
    // callback therefore never fires.
    let mut obligated = |_: Frame<'_>| std::future::ready(Ok::<(), std::io::Error>(()));
    let mut processed: u64 = 0;
    loop {
        let frame = match ws.read_frame(&mut obligated).await {
            Ok(frame) => frame,
            Err(error) => {
                if let Some(inner) = weak.upgrade() {
                    inner.terminate(read_error(error));
                }
                return;
            }
        };
        // The reader never outlives the connection handles.
        let Some(inner) = weak.upgrade() else {
            return;
        };

        let outcome = match frame.opcode {
            OpCode::Text => {
                let bytes = frame.payload.len();
                inner.metrics.message_received(bytes as u64);
                inner.dispatch_text(&frame.payload, bytes)
            }
            OpCode::Ping => {
                inner.queue_control(WriteItem::Pong(frame.payload.to_vec()));
                Ok(())
            }
            OpCode::Close => {
                // Echo the peer's close frame, then end the connection. The
                // writer sends the echo and shuts the socket down.
                inner.queue_control(WriteItem::Close(Some(frame.payload.to_vec())));
                Err(CdpError::new(
                    CdpErrorKind::Closed,
                    "the DevTools endpoint closed the WebSocket",
                ))
            }
            OpCode::Pong => Ok(()),
            // CDP is text only, and a continuation that reaches here was not
            // reassembled by the fragment collector: both mean the frame stream
            // is no longer what this transport thinks it is.
            OpCode::Binary | OpCode::Continuation => Err(CdpError::new(
                CdpErrorKind::Transport,
                format!(
                    "unexpected {:?} frame from the DevTools endpoint",
                    frame.opcode
                ),
            )),
        };

        if let Err(reason) = outcome {
            inner.terminate(reason);
            return;
        }

        processed += 1;
        if processed.is_multiple_of(COOPERATIVE_YIELD_INTERVAL) {
            futures_lite::future::yield_now().await;
        }
    }
}

/// Classify a frame-read failure into the shared taxonomy.
fn read_error(error: fastwebsockets::WebSocketError) -> CdpError {
    use fastwebsockets::WebSocketError;
    match error {
        WebSocketError::UnexpectedEOF | WebSocketError::ConnectionClosed => CdpError::new(
            CdpErrorKind::Closed,
            "the DevTools endpoint closed the WebSocket connection",
        ),
        other => CdpError::new(
            CdpErrorKind::Transport,
            format!("WebSocket read failed: {other}"),
        ),
    }
}

/// Writer task: owns the write half, and the only place the socket is closed.
async fn writer_loop(
    mut ws: WebSocketWrite<TcpStream>,
    queue: Receiver<WriteItem>,
    weak: Weak<Inner>,
    shutdown: TcpStream,
) {
    let _completion = TaskCompletion {
        inner: Weak::clone(&weak),
    };
    let mut wrote_close = false;
    let mut stream_trustworthy = true;
    let mut written: u64 = 0;
    loop {
        // Nothing is held across the wait. A writer that upgraded the weak
        // reference *before* parking on an empty queue would keep the
        // connection — and its socket — alive forever after the last handle was
        // dropped, since the strong count would never reach zero.
        let item = match queue.recv().await {
            Ok(item) => item,
            // Closed and drained: every handle is gone, or the connection is
            // terminating.
            Err(_) => break,
        };
        let Some(inner) = weak.upgrade() else {
            break;
        };
        inner.metrics.write_queue_changed(-1);

        match item {
            WriteItem::Command {
                id,
                method,
                text,
                deadline,
            } => {
                // Refuse to *start* work that is already unwanted: a command
                // cancelled while queued must not be executed now, and one
                // whose deadline passed must not be sent at all.
                if !inner.pending.contains(id) {
                    inner.metrics.message_send_skipped();
                    continue;
                }
                let bytes = text.len() as u64;
                let frame = Frame::text(Payload::Owned(text.into_bytes()));
                match deadline.run(ws.write_frame(frame)).await {
                    Ok(Ok(())) => {
                        inner.metrics.message_sent(bytes);
                    }
                    Ok(Err(error)) => {
                        stream_trustworthy = false;
                        inner.terminate(CdpError::new(
                            CdpErrorKind::Transport,
                            format!("writing {method} failed: {error}"),
                        ));
                        break;
                    }
                    Err(_) => {
                        // The frame may be half written, so the stream cannot be
                        // reused; the connection ends and the command's wait
                        // ends with it.
                        stream_trustworthy = false;
                        inner.terminate(CdpError::new(
                            CdpErrorKind::Transport,
                            format!("writing {method} did not complete within its deadline"),
                        ));
                        break;
                    }
                }
            }
            WriteItem::Pong(payload) => {
                let bytes = payload.len() as u64;
                let frame = Frame::pong(Payload::Owned(payload));
                if !write_control(&mut ws, frame, &inner).await {
                    stream_trustworthy = false;
                    break;
                }
                inner.metrics.message_sent(bytes);
            }
            WriteItem::Close(payload) => {
                let frame = match payload {
                    Some(payload) => Frame::close_raw(Payload::Owned(payload)),
                    None => Frame::close(1000, b""),
                };
                wrote_close = true;
                if !write_control(&mut ws, frame, &inner).await {
                    stream_trustworthy = false;
                }
                break;
            }
        }

        written += 1;
        if written.is_multiple_of(COOPERATIVE_YIELD_INTERVAL) {
            futures_lite::future::yield_now().await;
        }
    }

    // A close frame is the polite ending, but it is bounded: a peer that stopped
    // reading must not keep this task (or the reader) alive.
    if stream_trustworthy && !wrote_close && !ws.is_closed() {
        let deadline = Deadline::after(CONTROL_WRITE_BUDGET);
        let _ = deadline.run(ws.write_frame(Frame::close(1000, b""))).await;
    }
    let _ = ws.flush().await;
    // Unblocks the reader, which may be parked in the reactor.
    let _ = shutdown.shutdown(std::net::Shutdown::Both);
}

/// Write a control frame under the control budget.
///
/// Returns false when the write failed or could not complete, in which case the
/// caller ends the connection: after a partial write the byte stream is not
/// trustworthy.
async fn write_control(
    ws: &mut WebSocketWrite<TcpStream>,
    frame: Frame<'_>,
    inner: &Inner,
) -> bool {
    let deadline = Deadline::after(CONTROL_WRITE_BUDGET);
    match deadline.run(ws.write_frame(frame)).await {
        Ok(Ok(())) => true,
        Ok(Err(error)) => {
            inner.terminate(CdpError::new(
                CdpErrorKind::Transport,
                format!("writing a control frame failed: {error}"),
            ));
            false
        }
        Err(_) => {
            inner.terminate(CdpError::new(
                CdpErrorKind::Transport,
                "writing a control frame did not complete within its budget",
            ));
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cdp::subscriptions::{ObserverScope, SubscriptionConfig, SubscriptionPolicy};
    use crate::cdp::testkit::{
        self, CONTINUATION, FakePeer, Handshake, PING, PONG, PeerDirective, PeerReport, TEXT,
    };
    use futures_lite::StreamExt;
    use futures_lite::future::poll_once;
    use shadowdriver_cdp_protocol::page;
    use std::pin::Pin;
    use std::sync::Mutex;

    /// Command and connect budgets for tests.
    ///
    /// Generous compared to what a loopback round trip needs, so a slow machine
    /// cannot turn a healthy path into a spurious deadline. Tests that assert
    /// deadline behavior pass their own, much shorter, budget.
    const BUDGET: Duration = Duration::from_secs(10);

    fn options(peer: &FakePeer) -> ConnectionOptions {
        ConnectionOptions::new(
            peer.url(),
            ConnectionRole::BrowserControl,
            Arc::new(CdpMetricsRegistry::new()),
        )
        .with_command_budget(BUDGET)
        .with_connect_budget(BUDGET)
        // Tests assert single attempts; retrying would only add latency.
        .with_upgrade_attempts(1)
    }

    /// Connect and confirm the peer saw the request this client meant to send.
    fn connected(peer: &FakePeer) -> Connection {
        async_io::block_on(async {
            let connection = Connection::connect(options(peer))
                .await
                .expect("connect to the fake peer");
            let request_line = peer.handshake().await;
            assert_eq!(request_line, "GET /devtools/browser/fake HTTP/1.1");
            connection
        })
    }

    /// One counter from a connection's evidence blob.
    fn counter(connection: &Connection, key: &str) -> u64 {
        connection.metrics().evidence()[key]
            .as_u64()
            .unwrap_or_else(|| panic!("no counter named {key}"))
    }

    /// An event frame carrying `method` and `params`.
    fn event_bytes(method: &str, params: serde_json::Value) -> Vec<u8> {
        let message = serde_json::json!({ "method": method, "params": params }).to_string();
        testkit::encode_frame(TEXT, message.as_bytes())
    }

    fn decode_request(text: &str) -> serde_json::Value {
        serde_json::from_str(text).expect("a request is JSON")
    }

    /// Assert the peer observes the socket closing.
    ///
    /// A close frame is the polite ending and is expected first, but the
    /// assertion is about the end of stream: a shutdown without a close frame
    /// still leaves the peer reading EOF, which is the property that matters.
    fn assert_peer_sees_the_socket_close(peer: &FakePeer) {
        async_io::block_on(peer.send(PeerDirective::ReadFrame));
        match async_io::block_on(peer.report()) {
            PeerReport::Eof => {}
            PeerReport::Frame { opcode, .. } => {
                assert_eq!(
                    opcode,
                    testkit::CLOSE,
                    "expected a close frame, got {opcode:#x}"
                );
                async_io::block_on(peer.send(PeerDirective::ReadFrame));
                match async_io::block_on(peer.report()) {
                    PeerReport::Eof => {}
                    other => panic!("expected end of stream after the close frame, got {other:?}"),
                }
            }
            other => panic!("expected the socket to close, got {other:?}"),
        }
    }

    /// Start `future` without waiting for it: `true` when it is still pending.
    ///
    /// A synchronous test body uses this to put a command in flight — its frame
    /// is queued and its reply is awaited — while the test goes on to drive the
    /// peer.
    fn poll_once_pending<F: Future>(future: Pin<&mut F>) -> bool {
        async_io::block_on(poll_once(future)).is_none()
    }

    /// Wait until `condition` holds, bounded by `timeout`.
    ///
    /// This is how a test waits for a *task* to observe something that no
    /// channel reports; it polls an observed condition instead of sleeping for
    /// a guessed duration, and the bound turns a missed wakeup into a failure
    /// rather than a hang.
    fn wait_until(timeout: Duration, mut condition: impl FnMut() -> bool) -> bool {
        let started = Instant::now();
        while started.elapsed() < timeout {
            if condition() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        condition()
    }

    // ── Handshake and framing ────────────────────────────────────────

    #[test]
    fn a_message_that_shares_the_upgrade_segment_is_not_lost() {
        let first = event_bytes(
            "Target.targetCreated",
            serde_json::json!({ "targetInfo": { "targetId": "T1" } }),
        );
        let peer = FakePeer::start(Handshake::ValidWithLeftover(first));
        let connection = connected(&peer);

        // Round-trip one command: the reply can only be parsed if the frame
        // stream is still aligned after replaying the leftover bytes.
        let mut command = Box::pin(connection.send_raw("Browser.getVersion", None, BUDGET));
        assert!(poll_once_pending(command.as_mut()));
        let request = decode_request(&async_io::block_on(peer.read_text()));
        assert_eq!(request["method"], "Browser.getVersion");
        let id = request["id"].as_u64().expect("the request carries an id");
        async_io::block_on(peer.reply(id, serde_json::json!({ "product": "fake" })));
        let result = async_io::block_on(command).expect("the reply correlates");
        assert_eq!(result["product"], "fake");

        // Two messages read in total: the one that shared the handshake segment
        // and the reply.
        assert_eq!(counter(&connection, "messagesReceived"), 2);
        assert_eq!(counter(&connection, "decodeFailures"), 0);
    }

    #[test]
    fn an_upgrade_this_client_did_not_negotiate_is_rejected() {
        for (handshake, expected) in [
            (Handshake::BadAccept, "accept digest mismatch"),
            (Handshake::HttpStatus(403), "403"),
            (Handshake::NegotiatesExtension, "Sec-WebSocket-Extensions"),
        ] {
            let peer = FakePeer::start(handshake.clone());
            let error = async_io::block_on(Connection::connect(options(&peer)))
                .map(|_| ())
                .expect_err("a handshake the client did not ask for must fail");
            assert_eq!(error.kind(), CdpErrorKind::Transport, "{handshake:?}");
            assert!(
                error.message().contains(expected),
                "{handshake:?} produced {error}"
            );
        }
    }

    #[test]
    fn a_silent_peer_times_out_within_the_connect_budget() {
        let peer = FakePeer::start(Handshake::Silent);
        let options = options(&peer).with_connect_budget(Duration::from_millis(200));
        let started = Instant::now();
        let error = async_io::block_on(Connection::connect(options))
            .map(|_| ())
            .expect_err("a peer that never answers cannot connect");
        assert_eq!(error.kind(), CdpErrorKind::Timeout, "{error}");
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "the connect budget was not respected: {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn an_upgrade_split_across_segments_completes() {
        let peer = FakePeer::start(Handshake::SplitHeader);
        let connection = connected(&peer);
        assert!(!connection.is_closed());
    }

    #[test]
    fn an_endless_header_block_fails_within_its_budget() {
        let peer = FakePeer::start(Handshake::EndlessHeaders);
        let started = Instant::now();
        let error = async_io::block_on(Connection::connect(options(&peer)))
            .map(|_| ())
            .expect_err("an unbounded header block must fail");
        assert_eq!(error.kind(), CdpErrorKind::Transport, "{error}");
        assert!(
            error.message().contains("header block"),
            "the failure must name the bound: {error}"
        );
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_ping_is_answered_with_the_same_payload() {
        let peer = FakePeer::start(Handshake::Valid);
        let connection = connected(&peer);

        async_io::block_on(peer.send(PeerDirective::Write {
            opcode: PING,
            payload: b"ping-payload".to_vec(),
        }));
        let (opcode, _, payload) = async_io::block_on(peer.read_frame());
        assert_eq!(opcode, PONG, "a ping must be answered with a pong");
        assert_eq!(payload, b"ping-payload", "the pong echoes the ping");
        assert!(
            !connection.is_closed(),
            "a ping must not end the connection"
        );
    }

    #[test]
    fn a_fragmented_message_is_reassembled_before_delivery() {
        let peer = FakePeer::start(Handshake::Valid);
        let connection = connected(&peer);
        let mut observer = connection
            .observe(ObserverScope::All, SubscriptionConfig::default())
            .expect("observe");

        let message =
            r#"{"method":"Target.targetCreated","params":{"targetInfo":{"targetId":"T7"}}}"#;
        let (head, rest) = message.split_at(20);
        let (middle, tail) = rest.split_at(15);
        let mut bytes = testkit::encode_fragment(TEXT, head.as_bytes(), false);
        bytes.extend_from_slice(&testkit::encode_fragment(
            CONTINUATION,
            middle.as_bytes(),
            false,
        ));
        bytes.extend_from_slice(&testkit::encode_fragment(
            CONTINUATION,
            tail.as_bytes(),
            true,
        ));
        async_io::block_on(peer.send(PeerDirective::WriteRaw(bytes)));

        let event = async_io::block_on(observer.next())
            .expect("one reassembled message")
            .expect("the raw stream remains healthy");
        assert_eq!(&*event.method, "Target.targetCreated");
        assert_eq!(event.params["targetInfo"]["targetId"], "T7");
        assert_eq!(counter(&connection, "messagesReceived"), 1);
    }

    #[test]
    fn several_frames_in_one_write_are_delivered_in_order() {
        let peer = FakePeer::start(Handshake::Valid);
        let connection = connected(&peer);
        let mut observer = connection
            .observe(ObserverScope::All, SubscriptionConfig::default())
            .expect("observe");

        let mut bytes = Vec::new();
        for index in 0..3 {
            bytes.extend_from_slice(&event_bytes(
                "Target.targetCreated",
                serde_json::json!({ "targetInfo": { "targetId": format!("T{index}") } }),
            ));
        }
        async_io::block_on(peer.send(PeerDirective::WriteRaw(bytes)));

        for index in 0..3 {
            let event = async_io::block_on(observer.next())
                .expect("three events")
                .expect("the raw stream remains healthy");
            assert_eq!(event.params["targetInfo"]["targetId"], format!("T{index}"));
        }
        assert_eq!(counter(&connection, "messagesReceived"), 3);
    }

    #[test]
    fn a_binary_frame_ends_the_connection() {
        let peer = FakePeer::start(Handshake::Valid);
        let connection = connected(&peer);

        async_io::block_on(peer.send(PeerDirective::Write {
            opcode: testkit::BINARY,
            payload: b"not CDP".to_vec(),
        }));
        let reason = async_io::block_on(connection.closed());
        assert_eq!(reason.kind(), CdpErrorKind::Transport, "{reason}");
        assert!(reason.message().contains("Binary"), "{reason}");
    }

    #[test]
    fn malformed_json_ends_the_connection_and_fails_pending_commands() {
        let peer = FakePeer::start(Handshake::Valid);
        let connection = connected(&peer);

        let mut command = Box::pin(connection.send_raw("Browser.getVersion", None, BUDGET));
        assert!(poll_once_pending(command.as_mut()));
        async_io::block_on(peer.read_text());

        async_io::block_on(peer.send_text("{this is not json"));
        let error = async_io::block_on(command).expect_err("the pending command must fail");
        assert_eq!(error.kind(), CdpErrorKind::Transport, "{error}");
        let reason = async_io::block_on(connection.closed());
        assert_eq!(reason.kind(), CdpErrorKind::Transport, "{reason}");
        assert!(counter(&connection, "decodeFailures") >= 1);
        // The accounting still closes: nothing is left in flight.
        assert_eq!(connection.in_flight(), 0);
    }

    // ── Correlation ──────────────────────────────────────────────────

    #[test]
    fn concurrent_replies_correlate_in_any_order() {
        let peer = FakePeer::start(Handshake::Valid);
        let connection = connected(&peer);

        let mut first = Box::pin(connection.send_raw(
            "Runtime.evaluate",
            Some(serde_json::json!({ "expression": "1" })),
            BUDGET,
        ));
        let mut second = Box::pin(connection.send_raw(
            "Runtime.evaluate",
            Some(serde_json::json!({ "expression": "2" })),
            BUDGET,
        ));
        assert!(poll_once_pending(first.as_mut()));
        assert!(poll_once_pending(second.as_mut()));
        let one = decode_request(&async_io::block_on(peer.read_text()));
        let two = decode_request(&async_io::block_on(peer.read_text()));
        assert_eq!(one["params"]["expression"], "1");
        assert_eq!(two["params"]["expression"], "2");
        assert_eq!(connection.in_flight(), 2);

        // Answer the second command first.
        async_io::block_on(peer.reply(
            two["id"].as_u64().expect("id"),
            serde_json::json!({ "result": { "value": "two" } }),
        ));
        async_io::block_on(peer.reply(
            one["id"].as_u64().expect("id"),
            serde_json::json!({ "result": { "value": "one" } }),
        ));

        let second_result = async_io::block_on(second).expect("the second reply");
        let first_result = async_io::block_on(first).expect("the first reply");
        assert_eq!(second_result["result"]["value"], "two");
        assert_eq!(first_result["result"]["value"], "one");
        assert_eq!(connection.in_flight(), 0);
        assert_eq!(counter(&connection, "commandsCompleted"), 2);
        assert_eq!(counter(&connection, "lateResponses"), 0);
    }

    #[test]
    fn a_reply_to_an_unknown_id_is_counted_and_ignored() {
        let peer = FakePeer::start(Handshake::Valid);
        let connection = connected(&peer);

        async_io::block_on(peer.reply(4242, serde_json::json!({ "ok": true })));
        assert!(
            wait_until(Duration::from_secs(5), || counter(
                &connection,
                "lateResponses"
            ) == 1),
            "an unknown id must be counted as a late response"
        );

        // The connection is unaffected: the next command still works.
        let mut command = Box::pin(connection.send_raw("Browser.getVersion", None, BUDGET));
        assert!(poll_once_pending(command.as_mut()));
        let request = decode_request(&async_io::block_on(peer.read_text()));
        async_io::block_on(peer.reply(
            request["id"].as_u64().expect("id"),
            serde_json::json!({ "product": "fake" }),
        ));
        let result = async_io::block_on(command).expect("a fresh command still correlates");
        assert_eq!(result["product"], "fake");
    }

    #[test]
    fn an_empty_response_command_accepts_the_empty_object_chromium_actually_sends() {
        let peer = FakePeer::start(Handshake::Valid);
        let connection = connected(&peer);

        // Generated commands with no meaningful return value use
        // `EmptyResponse`, which deliberately accepts Chromium's real empty
        // result object without treating a missing or null result as success.
        let mut command = Box::pin(page::methods::Enable::new().send(&connection));
        assert!(poll_once_pending(command.as_mut()));
        let request = decode_request(&async_io::block_on(peer.read_text()));
        assert_eq!(request["method"], "Page.enable");
        async_io::block_on(peer.reply(request["id"].as_u64().expect("id"), serde_json::json!({})));

        async_io::block_on(command).expect("an empty object must decode into EmptyResponse");
    }

    #[test]
    fn a_protocol_error_preserves_code_message_and_data() {
        let peer = FakePeer::start(Handshake::Valid);
        let connection = connected(&peer);

        let mut command = Box::pin(connection.send_raw("Runtime.evaluate", None, BUDGET));
        assert!(poll_once_pending(command.as_mut()));
        let request = decode_request(&async_io::block_on(peer.read_text()));
        let id = request["id"].as_u64().expect("id");
        async_io::block_on(peer.send_json(serde_json::json!({
            "id": id,
            "error": {
                "code": -32_000,
                "message": "Cannot find context",
                "data": "execution context was destroyed",
            },
        })));

        let error = async_io::block_on(command).expect_err("a protocol error is a failure");
        assert_eq!(error.kind(), CdpErrorKind::Protocol, "{error}");
        assert_eq!(error.code(), Some(-32_000));
        assert_eq!(error.message(), "Cannot find context");
        assert_eq!(
            error.data(),
            Some(&serde_json::Value::from("execution context was destroyed"))
        );
        assert_eq!(error.method(), Some("Runtime.evaluate"));
        // A protocol error is a real answer: it counts as completed, not lost.
        assert_eq!(counter(&connection, "commandsCompleted"), 1);
    }

    #[test]
    fn a_late_reply_does_not_resolve_a_later_command() {
        let peer = FakePeer::start(Handshake::Valid);
        let connection = connected(&peer);

        let mut timed_out =
            Box::pin(connection.send_raw("Runtime.evaluate", None, Duration::from_millis(200)));
        assert!(poll_once_pending(timed_out.as_mut()));
        let request = decode_request(&async_io::block_on(peer.read_text()));
        let abandoned_id = request["id"].as_u64().expect("id");

        let error = async_io::block_on(timed_out).expect_err("the deadline must fire");
        assert_eq!(error.kind(), CdpErrorKind::Timeout, "{error}");
        assert_eq!(counter(&connection, "commandsTimedOut"), 1);
        assert_eq!(connection.in_flight(), 0);

        // The abandoned reply arrives late and is counted, not delivered.
        async_io::block_on(peer.reply(abandoned_id, serde_json::json!({ "stale": true })));

        let mut fresh = Box::pin(connection.send_raw("Browser.getVersion", None, BUDGET));
        assert!(poll_once_pending(fresh.as_mut()));
        let request = decode_request(&async_io::block_on(peer.read_text()));
        assert!(request["id"].as_u64().expect("id") > abandoned_id);
        async_io::block_on(peer.reply(
            request["id"].as_u64().expect("id"),
            serde_json::json!({ "product": "fake" }),
        ));
        let result = async_io::block_on(fresh).expect("the fresh command gets its own reply");
        assert_eq!(result["product"], "fake");
        assert!(wait_until(Duration::from_secs(5), || counter(
            &connection,
            "lateResponses"
        ) >= 1));
    }

    #[test]
    fn a_response_without_result_or_error_terminates_the_connection() {
        let peer = FakePeer::start(Handshake::Valid);
        let connection = connected(&peer);
        let mut command = Box::pin(connection.send_raw("Browser.getVersion", None, BUDGET));
        assert!(poll_once_pending(command.as_mut()));
        let request = decode_request(&async_io::block_on(peer.read_text()));

        async_io::block_on(
            peer.send_text(
                &serde_json::json!({
                    "id": request["id"],
                })
                .to_string(),
            ),
        );

        let error = async_io::block_on(command).expect_err("missing result is malformed");
        assert_eq!(error.kind(), CdpErrorKind::Transport, "{error}");
        assert_eq!(
            async_io::block_on(connection.closed()).kind(),
            CdpErrorKind::Transport
        );
    }

    #[test]
    fn an_answered_command_is_not_also_counted_as_cancelled() {
        let peer = FakePeer::start(Handshake::Valid);
        let connection = connected(&peer);
        let mut command = Box::pin(connection.send_raw("Browser.getVersion", None, BUDGET));
        assert!(poll_once_pending(command.as_mut()));
        let request = decode_request(&async_io::block_on(peer.read_text()));
        async_io::block_on(peer.reply(
            request["id"].as_u64().expect("id"),
            serde_json::json!({ "product": "fake" }),
        ));
        async_io::block_on(command).expect("response succeeds");

        assert_eq!(counter(&connection, "commandsCompleted"), 1);
        assert_eq!(counter(&connection, "commandsCancelled"), 0);
    }

    #[test]
    fn session_commands_carry_the_session_id_and_stay_scoped() {
        let peer = FakePeer::start(Handshake::Valid);
        let connection = connected(&peer);

        let session = connection.session("SESSION-A");
        let mut scoped = Box::pin(session.send_raw(
            "Runtime.evaluate",
            Some(serde_json::json!({ "expression": "1" })),
            BUDGET,
        ));
        assert!(poll_once_pending(scoped.as_mut()));
        let request = decode_request(&async_io::block_on(peer.read_text()));
        assert_eq!(request["sessionId"], "SESSION-A");
        assert_eq!(request["method"], "Runtime.evaluate");
        async_io::block_on(peer.reply(
            request["id"].as_u64().expect("id"),
            serde_json::json!({ "result": {} }),
        ));
        async_io::block_on(scoped).expect("the session command is answered");

        // A connection-level command carries no session id: the flat envelope
        // only has one when the caller addressed a target.
        let mut browser = Box::pin(connection.send_raw("Target.getTargets", None, BUDGET));
        assert!(poll_once_pending(browser.as_mut()));
        let request = decode_request(&async_io::block_on(peer.read_text()));
        assert!(request.get("sessionId").is_none(), "{request}");
        async_io::block_on(peer.reply(
            request["id"].as_u64().expect("id"),
            serde_json::json!({ "targetInfos": [] }),
        ));
        async_io::block_on(browser).expect("the browser command is answered");
    }

    // ── Cancellation ─────────────────────────────────────────────────

    #[test]
    fn a_cancelled_command_releases_its_pending_slot() {
        let peer = FakePeer::start(Handshake::Valid);
        let connection = connected(&peer);

        let mut cancelled = Box::pin(connection.send_raw("Runtime.evaluate", None, BUDGET));
        assert!(poll_once_pending(cancelled.as_mut()));
        let request = decode_request(&async_io::block_on(peer.read_text()));
        assert_eq!(connection.in_flight(), 1);

        // Dropping the future is the cancellation path: the caller is gone.
        drop(cancelled);
        assert_eq!(connection.in_flight(), 0, "no orphan pending entry");
        assert_eq!(counter(&connection, "commandsCancelled"), 1);

        // The browser's eventual answer is late, and staying alive afterwards
        // proves the cancellation left nothing behind.
        async_io::block_on(peer.reply(
            request["id"].as_u64().expect("id"),
            serde_json::json!({ "result": {} }),
        ));
        let mut next = Box::pin(connection.send_raw("Browser.getVersion", None, BUDGET));
        assert!(poll_once_pending(next.as_mut()));
        let request = decode_request(&async_io::block_on(peer.read_text()));
        async_io::block_on(peer.reply(
            request["id"].as_u64().expect("id"),
            serde_json::json!({ "product": "fake" }),
        ));
        async_io::block_on(next).expect("a later command still completes");
    }

    #[test]
    fn a_command_cancelled_while_queued_is_never_started() {
        let peer = FakePeer::start(Handshake::Valid);
        let connection = connected(&peer);
        let session = connection.session("S");

        // A frame far larger than any socket buffer: the writer starts it and
        // cannot finish while the peer is not reading, which is what parks the
        // queue behind it.
        let blob = "x".repeat(8 * 1024 * 1024);
        let blocking_session = session.clone();
        let blocking = crate::rt::spawn(async move {
            blocking_session
                .send_raw(
                    "Test.blocking",
                    Some(serde_json::json!({ "blob": blob })),
                    Duration::from_secs(30),
                )
                .await
        });
        assert!(
            wait_until(Duration::from_secs(5), || connection.in_flight() == 1),
            "the blocking command must be admitted"
        );

        // Both of these queue behind it: the writer is stuck mid-frame.
        let queued_session = session.clone();
        let queued = crate::rt::spawn(async move {
            queued_session
                .send_raw("Test.queued", None, Duration::from_secs(30))
                .await
        });
        assert!(wait_until(Duration::from_secs(5), || connection
            .in_flight()
            == 2));

        let mut cancelled =
            Box::pin(session.send_raw("Test.cancelled", None, Duration::from_secs(30)));
        assert!(poll_once_pending(cancelled.as_mut()));
        assert!(wait_until(Duration::from_secs(5), || connection
            .in_flight()
            == 3));
        drop(cancelled);

        // The peer starts reading, which lets the writer finish the big frame
        // and reach the queue: the cancelled command must be skipped, the live
        // one sent.
        let mut methods = Vec::new();
        for _ in 0..2 {
            let text = async_io::block_on(peer.read_text());
            methods.push(
                decode_request(&text)["method"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
            );
        }
        assert_eq!(methods, vec!["Test.blocking", "Test.queued"]);
        assert!(
            wait_until(Duration::from_secs(5), || counter(
                &connection,
                "messagesSent"
            ) == 2),
            "exactly two frames were written; a skipped command is not one of them"
        );

        connection.close();
        drop(blocking);
        drop(queued);
    }

    #[test]
    fn a_blocked_writer_ends_the_connection_instead_of_hanging() {
        let peer = FakePeer::start(Handshake::Valid);
        let connection = connected(&peer);

        // The peer never reads. This command's frame cannot be written in full.
        let blob = "x".repeat(8 * 1024 * 1024);
        let started = Instant::now();
        let error = async_io::block_on(connection.send_raw(
            "Test.blocking",
            Some(serde_json::json!({ "blob": blob })),
            Duration::from_millis(250),
        ))
        .expect_err("a frame that cannot be written must not be awaited forever");
        assert!(error.execution_is_ambiguous(), "{error}");

        let reason = async_io::block_on(connection.closed());
        assert_eq!(reason.kind(), CdpErrorKind::Transport, "{reason}");
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "teardown must be bounded: {:?}",
            started.elapsed()
        );
        assert_eq!(connection.in_flight(), 0);
    }

    // ── Events ───────────────────────────────────────────────────────

    #[test]
    fn raw_observation_preserves_the_envelope_of_an_unknown_method() {
        let peer = FakePeer::start(Handshake::Valid);
        let connection = connected(&peer);
        let mut observer = connection
            .observe(ObserverScope::All, SubscriptionConfig::default())
            .expect("observe");

        // No generated binding exists for this method: raw observation is what
        // keeps an unmigrated domain, or one newer than these bindings,
        // observable.
        async_io::block_on(peer.send_event(
            "SomeFutureDomain.thingHappened",
            Some("SESSION-9"),
            serde_json::json!({ "nested": { "value": 7 } }),
        ));

        let event = async_io::block_on(observer.next())
            .expect("the event arrives")
            .expect("the raw stream remains healthy");
        assert_eq!(event.method.as_ref(), "SomeFutureDomain.thingHappened");
        assert_eq!(event.session_id.as_deref(), Some("SESSION-9"));
        assert_eq!(event.params["nested"]["value"], 7);
        assert!(
            async_io::block_on(poll_once(observer.next())).is_none(),
            "no second event was invented"
        );
    }

    #[test]
    fn generated_handlers_observe_cross_method_wire_order() {
        let peer = FakePeer::start(Handshake::Valid);
        let connection = connected(&peer);
        let seen = Arc::new(Mutex::new(Vec::new()));

        let attached_seen = Arc::clone(&seen);
        let _attached = connection.on_event::<page::events::FrameAttached, _>(move |_, event| {
            attached_seen
                .lock()
                .unwrap()
                .push(format!("attached:{}", event.frame_id));
        });
        let detached_seen = Arc::clone(&seen);
        let _detached = connection.on_event::<page::events::FrameDetached, _>(move |_, event| {
            detached_seen
                .lock()
                .unwrap()
                .push(format!("detached:{}", event.frame_id));
        });

        let mut bytes = event_bytes(
            page::events::FrameAttached::METHOD,
            serde_json::json!({ "frameId": "F", "parentFrameId": "P" }),
        );
        bytes.extend_from_slice(&event_bytes(
            page::events::FrameDetached::METHOD,
            serde_json::json!({ "frameId": "F", "reason": "remove" }),
        ));
        async_io::block_on(peer.send(PeerDirective::WriteRaw(bytes)));

        assert!(
            wait_until(Duration::from_secs(5), || seen.lock().unwrap().len() == 2),
            "both callbacks must run"
        );
        assert_eq!(
            *seen.lock().unwrap(),
            vec!["attached:F", "detached:F"],
            "one dispatcher must preserve order across different event methods"
        );
    }

    #[test]
    fn a_typed_subscription_decodes_and_is_scoped_to_its_session() {
        let peer = FakePeer::start(Handshake::Valid);
        let connection = connected(&peer);
        let session = connection.session("SESSION-A");

        let mut attached = async_io::block_on(page::events::FrameAttached::subscribe(&session))
            .expect("subscribe to the session");
        assert_eq!(connection.subscription_count(), 1);

        // The same method for another target must not reach this subscription.
        async_io::block_on(peer.send_event(
            page::events::FrameAttached::METHOD,
            Some("SESSION-B"),
            serde_json::json!({ "frameId": "F-B", "parentFrameId": "P", "stack": null }),
        ));
        async_io::block_on(peer.send_event(
            page::events::FrameAttached::METHOD,
            Some("SESSION-A"),
            serde_json::json!({ "frameId": "F-A", "parentFrameId": "P", "stack": null }),
        ));

        let event = async_io::block_on(attached.next())
            .expect("the scoped event arrives")
            .expect("the payload decodes into the generated type");
        assert_eq!(event.frame_id.as_str(), "F-A");
        assert_eq!(event.parent_frame_id.as_str(), "P");
        assert!(
            async_io::block_on(poll_once(attached.next())).is_none(),
            "another session's event must not reach this subscription"
        );
    }

    #[test]
    fn an_event_flood_that_overflows_a_subscriber_does_not_stall_the_connection() {
        let peer = FakePeer::start(Handshake::Valid);
        // A queue small enough that the flood overflows it deterministically.
        let options = options(&peer).with_subscription_config(SubscriptionConfig {
            policy: SubscriptionPolicy::Reliable,
            max_events: 2,
            max_bytes: 4096,
        });
        let connection = async_io::block_on(async {
            let connection = Connection::connect(options)
                .await
                .expect("connect to the fake peer");
            peer.handshake().await;
            connection
        });
        let mut events = connection
            .subscribe_typed::<page::events::FrameAttached>()
            .expect("subscribe");

        // A reply is in flight while the flood arrives. If a full subscriber
        // queue could block the reader, this reply would be stuck behind it.
        let mut command = Box::pin(connection.send_raw("Browser.getVersion", None, BUDGET));
        assert!(poll_once_pending(command.as_mut()));
        let request = decode_request(&async_io::block_on(peer.read_text()));
        assert_eq!(request["method"], "Browser.getVersion");

        let mut flood = Vec::new();
        for index in 0..8 {
            flood.extend_from_slice(&event_bytes(
                page::events::FrameAttached::METHOD,
                serde_json::json!({
                    "frameId": format!("F{index}"),
                    "parentFrameId": "P",
                    "stack": null,
                }),
            ));
        }
        async_io::block_on(peer.send(PeerDirective::WriteRaw(flood)));
        async_io::block_on(peer.reply(
            request["id"].as_u64().expect("id"),
            serde_json::json!({ "product": "fake" }),
        ));

        async_io::block_on(command).expect("the reply is correlated past the full queue");

        // The overflow is reported as a structured failure with the queued
        // events released into it: a capture known to be incomplete must not be
        // handed back as a clean prefix.
        let error = async_io::block_on(events.next())
            .expect("the overflow is a terminal item")
            .expect_err("overflow terminates a reliable subscription");
        assert_eq!(error.kind(), CdpErrorKind::Overloaded, "{error}");
        assert!(error.message().contains("incomplete"), "{error}");
        assert!(counter(&connection, "subscriptionOverflows") >= 1);
        assert!(
            matches!(async_io::block_on(poll_once(events.next())), Some(None)),
            "the terminated subscription is finished, not merely empty"
        );

        // The connection itself is untouched: another command still completes.
        let mut next = Box::pin(connection.send_raw("Browser.getVersion", None, BUDGET));
        assert!(poll_once_pending(next.as_mut()));
        let request = decode_request(&async_io::block_on(peer.read_text()));
        async_io::block_on(peer.reply(
            request["id"].as_u64().expect("id"),
            serde_json::json!({ "product": "fake" }),
        ));
        async_io::block_on(next).expect("the connection is still healthy");
        assert!(!connection.is_closed());
    }

    // ── Lifecycle ────────────────────────────────────────────────────

    #[test]
    fn every_waiter_observes_the_same_first_terminal_reason() {
        let peer = FakePeer::start(Handshake::Valid);
        let connection = connected(&peer);
        let session = connection.session("S");

        let mut first = Box::pin(connection.closed());
        let mut second = Box::pin(connection.closed());
        let mut scoped = Box::pin(session.closed());
        assert!(poll_once_pending(first.as_mut()));
        assert!(poll_once_pending(second.as_mut()));
        assert!(poll_once_pending(scoped.as_mut()));

        // The peer drops the socket, so the reader observes the end first.
        async_io::block_on(peer.disconnect());
        let reason = async_io::block_on(first);
        assert_eq!(reason.kind(), CdpErrorKind::Closed, "{reason}");

        // A close racing that observation cannot rewrite the reason the first
        // waiter already saw.
        connection.close();
        assert!(connection.is_closed());
        let later = async_io::block_on(second);
        let scoped_reason = async_io::block_on(scoped);
        assert_eq!(later.to_string(), reason.to_string());
        assert_eq!(scoped_reason.to_string(), reason.to_string());
    }

    #[test]
    fn dropping_the_last_handle_terminates_the_stream_and_closes_the_socket() {
        let peer = FakePeer::start(Handshake::Valid);
        let connection = connected(&peer);
        let session = connection.session("S");

        // A session handle is a handle to the same transport, so the transport
        // is alive until the last of them is gone.
        drop(session);
        assert!(!connection.is_closed());
        drop(connection);

        assert_peer_sees_the_socket_close(&peer);
    }

    #[test]
    fn a_session_handle_keeps_the_connection_alive() {
        let peer = FakePeer::start(Handshake::Valid);
        let connection = connected(&peer);
        let session = connection.session("SESSION-A");
        drop(connection);

        let mut command = Box::pin(session.send_raw("Browser.getVersion", None, BUDGET));
        assert!(poll_once_pending(command.as_mut()));
        let request = decode_request(&async_io::block_on(peer.read_text()));
        assert_eq!(request["sessionId"], "SESSION-A");
        async_io::block_on(peer.reply(
            request["id"].as_u64().expect("id"),
            serde_json::json!({ "product": "fake" }),
        ));
        async_io::block_on(command).expect("the transport outlived the connection handle");

        drop(session);
        assert_peer_sees_the_socket_close(&peer);
    }

    #[test]
    fn detaching_a_session_invalidates_only_that_session() {
        let peer = FakePeer::start(Handshake::Valid);
        let connection = connected(&peer);
        let detached = connection.session("SESSION-A");
        let live = connection.session("SESSION-B");
        let mut events = async_io::block_on(page::events::FrameAttached::subscribe(&detached))
            .expect("subscribe to the session about to be detached");
        assert_eq!(connection.subscription_count(), 1);

        detached.detach();
        assert_eq!(
            connection.subscription_count(),
            0,
            "the detached session's subscription was released"
        );

        // Its subscription ends with a structured reason, not silence.
        let error = async_io::block_on(events.next())
            .expect("a terminal item")
            .expect_err("a detached session cannot keep delivering");
        assert_eq!(error.kind(), CdpErrorKind::SessionClosed, "{error}");

        // New commands on the detached session are refused before admission...
        let error = async_io::block_on(detached.send_raw("Runtime.evaluate", None, BUDGET))
            .expect_err("a detached session is not addressable");
        assert_eq!(error.kind(), CdpErrorKind::SessionClosed, "{error}");

        // ...while the other session and the connection are untouched.
        let mut command = Box::pin(live.send_raw("Runtime.evaluate", None, BUDGET));
        assert!(poll_once_pending(command.as_mut()));
        let request = decode_request(&async_io::block_on(peer.read_text()));
        assert_eq!(request["sessionId"], "SESSION-B");
        async_io::block_on(peer.reply(
            request["id"].as_u64().expect("id"),
            serde_json::json!({ "result": {} }),
        ));
        async_io::block_on(command).expect("the other session is healthy");
        assert!(!connection.is_closed());
    }

    #[test]
    fn a_target_detach_envelope_invalidates_its_session() {
        let peer = FakePeer::start(Handshake::Valid);
        let connection = connected(&peer);
        let detached = connection.session("SESSION-A");
        let live = connection.session("SESSION-B");

        let mut command = Box::pin(detached.send_raw("Runtime.evaluate", None, BUDGET));
        assert!(poll_once_pending(command.as_mut()));
        let request = decode_request(&async_io::block_on(peer.read_text()));
        assert_eq!(request["sessionId"], "SESSION-A");

        async_io::block_on(peer.send_event(
            "Target.detachedFromTarget",
            None,
            serde_json::json!({ "sessionId": "SESSION-A", "targetId": "TARGET-A" }),
        ));
        let error = async_io::block_on(command).expect_err("wire detach ends pending work");
        assert_eq!(error.kind(), CdpErrorKind::SessionClosed, "{error}");

        let error = async_io::block_on(detached.send_raw("Runtime.evaluate", None, BUDGET))
            .expect_err("detached handles stay invalid");
        assert_eq!(error.kind(), CdpErrorKind::SessionClosed, "{error}");

        let mut live_command = Box::pin(live.send_raw("Runtime.evaluate", None, BUDGET));
        assert!(poll_once_pending(live_command.as_mut()));
        let request = decode_request(&async_io::block_on(peer.read_text()));
        assert_eq!(request["sessionId"], "SESSION-B");
        async_io::block_on(peer.reply(
            request["id"].as_u64().expect("id"),
            serde_json::json!({ "result": {} }),
        ));
        async_io::block_on(live_command).expect("unrelated sessions remain usable");
    }
}
