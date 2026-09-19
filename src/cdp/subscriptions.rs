//! Event subscriptions: typed streams and raw observation.
//!
//! The reader decodes one envelope per inbound message and hands the *semantic*
//! envelope (wire method, optional session id, parameters) to this registry.
//! Typed decoding happens later, when a subscriber polls: a subscriber that is
//! not reading costs nothing but its bounded queue, and two subscribers on the
//! same event share one payload allocation instead of each cloning it.
//!
//! # Registration is installation
//!
//! A subscription exists — and is visible to the reader — before
//! [`SubscriberRegistry::install`] returns. That ordering is what lets a caller
//! enable a domain or start a navigation *after* subscribing and be sure the
//! events it triggers were not missed.
//!
//! # Bounded, and explicit about overload
//!
//! Every subscription has a count limit and a retained-byte limit, and carries
//! one of two policies:
//!
//! - [`SubscriptionPolicy::Reliable`] (default) — for capture- and
//!   lifecycle-critical subscriptions. Overflow terminates that subscription
//!   with a structured error reporting how many events were lost, so an
//!   incomplete capture is never reported as success. The terminal error lives
//!   outside the data budget, so it is delivered even when the queue is full.
//! - [`SubscriptionPolicy::Lossy`] — an explicit opt-in for diagnostics and
//!   telemetry. The oldest queued events are dropped to make room, and the
//!   number of dropped events is counted in the connection metrics and logged.
//!
//! Neither policy blocks the reader: delivery is a short bounded push under the
//! subscription's own lock, never under a registry lock and never across an
//! `await`. The documented tradeoff is that bounded memory cannot guarantee
//! lossless progress to a consumer that never reads; the choice here is to fail
//! that subscription loudly (reliable) or to count the gaps (lossy) — never to
//! grow without limit and never to stall the connection.
//!
//! An event larger than the whole byte budget is not buffered under either
//! policy: buffering it would break the bound it just violated.
//!
//! Dropping a stream deregisters it immediately and frees its queue.

use std::collections::VecDeque;
use std::marker::PhantomData;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::task::{Context, Poll};

use event_listener::{Event, EventListener};
use futures_lite::Stream;
use rustc_hash::FxHashMap;
use shadowdriver_cdp_protocol::{
    CdpError, CdpErrorKind, Event as CdpEvent, EventStream, RawEvent, RawEventStream,
};

use crate::cdp::metrics::{CdpTransportMetrics, Registry};
use crate::cdp::{SUBSCRIPTION_QUEUE_BYTES, SUBSCRIPTION_QUEUE_EVENTS, lock_registry};

/// What an observer wants to see.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ObserverScope {
    /// Exactly one wire method, for example `Page.loadEventFired`.
    Method(Arc<str>),
    /// Every method whose wire name starts with this prefix, for example
    /// `Page.` or `Network.`. The match is a plain prefix test on the wire
    /// method string, so `Page.frame` matches both `Page.frameNavigated` and
    /// `Page.frameAttached`.
    Prefix(Arc<str>),
    /// Every event on the connection.
    All,
}

impl ObserverScope {
    fn matches(&self, method: &str) -> bool {
        match self {
            Self::Method(expected) => expected.as_ref() == method,
            Self::Prefix(prefix) => method.starts_with(prefix.as_ref()),
            Self::All => true,
        }
    }

    /// Exact-method scopes are indexed; patterns are scanned.
    fn key(&self) -> Option<Arc<str>> {
        match self {
            Self::Method(method) => Some(Arc::clone(method)),
            Self::Prefix(_) | Self::All => None,
        }
    }
}

/// What happens when a subscription's queue limit is reached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubscriptionPolicy {
    /// Overflow terminates the subscription with a structured error naming the
    /// number of events that could not be delivered.
    Reliable,
    /// Overflow discards the oldest queued events, counted as gaps.
    Lossy,
}

/// Queue limits and overload policy for one subscription.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SubscriptionConfig {
    pub policy: SubscriptionPolicy,
    /// Maximum queued events.
    pub max_events: usize,
    /// Maximum queued event bytes.
    pub max_bytes: usize,
}

impl Default for SubscriptionConfig {
    fn default() -> Self {
        Self {
            policy: SubscriptionPolicy::Reliable,
            max_events: SUBSCRIPTION_QUEUE_EVENTS,
            max_bytes: SUBSCRIPTION_QUEUE_BYTES,
        }
    }
}

impl SubscriptionConfig {
    /// A lossy diagnostic subscription with the default limits.
    pub fn lossy() -> Self {
        Self {
            policy: SubscriptionPolicy::Lossy,
            ..Self::default()
        }
    }
}

/// One queued event: the shared envelope plus the wire size it occupied.
struct QueuedEvent {
    event: RawEvent,
    bytes: usize,
}

/// What an inspection of the queue found.
enum Queued<T> {
    Item(T),
    Terminal(CdpError),
    Finished,
    Empty,
}

/// The bounded queue behind one subscription.
///
/// The terminal error is stored outside the data budget, so a full queue cannot
/// hide the reason the subscription ended.
struct EventQueue {
    inner: Mutex<QueueInner>,
    wake: Event,
    /// Events discarded without being delivered.
    dropped: AtomicU64,
    policy: SubscriptionPolicy,
    max_events: usize,
    max_bytes: usize,
    metrics: Arc<CdpTransportMetrics>,
}

struct QueueInner {
    items: VecDeque<QueuedEvent>,
    bytes: usize,
    /// Set exactly once, when the subscription ends.
    terminal: Option<CdpError>,
    /// Set once the terminal error has been handed to the consumer. `terminal`
    /// itself remains set forever, so delivery cannot resume after the caller
    /// has observed the error.
    terminal_delivered: bool,
}

impl EventQueue {
    fn new(config: SubscriptionConfig, metrics: Arc<CdpTransportMetrics>) -> Self {
        Self {
            inner: Mutex::new(QueueInner {
                items: VecDeque::new(),
                bytes: 0,
                terminal: None,
                terminal_delivered: false,
            }),
            wake: Event::new(),
            dropped: AtomicU64::new(0),
            policy: config.policy,
            max_events: config.max_events.max(1),
            max_bytes: config.max_bytes.max(1),
            metrics,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, QueueInner> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Number of events discarded for this subscription.
    pub(crate) fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Acquire)
    }

    /// Record `count` undelivered events.
    fn record_dropped(&self, count: u64, reason: &'static str) {
        let total = self.dropped.fetch_add(count, Ordering::AcqRel) + count;
        self.metrics.subscription_events_dropped(count);
        tracing::warn!(
            dropped = count,
            total_dropped = total,
            reason,
            "CDP event subscription lost events"
        );
    }

    /// Push `event` unless the subscription has already ended.
    ///
    /// Never blocks and never awaits: the reader calls this on its hot path.
    fn deliver(&self, event: RawEvent, bytes: usize) {
        let mut inner = self.lock();
        if inner.terminal.is_some() {
            // The subscription is already terminating; anything arriving now is
            // part of the same loss the terminal error reports.
            drop(inner);
            self.record_dropped(1, "delivered after the subscription ended");
            return;
        }

        let over_limit = inner.items.len() >= self.max_events
            || inner.bytes.saturating_add(bytes) > self.max_bytes;

        if over_limit {
            match self.policy {
                SubscriptionPolicy::Reliable => {
                    // Once this subscription is known incomplete, stop
                    // pretending a coherent prefix can still be delivered: clear
                    // what is buffered, report everything that will not arrive,
                    // and release the memory now.
                    let lost = inner.items.len() as u64 + 1;
                    inner.items.clear();
                    inner.bytes = 0;
                    inner.terminal = Some(CdpError::new(
                        CdpErrorKind::Overloaded,
                        format!(
                            "event subscription overflowed after {} events ({} bytes); \
                             {lost} events were not delivered, so this capture is incomplete",
                            self.max_events, self.max_bytes,
                        ),
                    ));
                    drop(inner);
                    self.metrics.subscription_overflowed();
                    self.record_dropped(lost, "subscription overflow (reliable policy)");
                }
                // An event larger than the whole byte budget is not buffered
                // under either policy: buffering it would break the bound it
                // just violated.
                SubscriptionPolicy::Lossy if bytes > self.max_bytes => {
                    drop(inner);
                    self.record_dropped(1, "event larger than the subscription byte budget");
                }
                SubscriptionPolicy::Lossy => {
                    // Drop the oldest queued events to make room for the newest,
                    // so a lagging diagnostic consumer sees recent traffic
                    // rather than a stale head of the queue.
                    let mut evicted = 0u64;
                    while (inner.items.len() >= self.max_events
                        || inner.bytes.saturating_add(bytes) > self.max_bytes)
                        && !inner.items.is_empty()
                    {
                        if let Some(old) = inner.items.pop_front() {
                            inner.bytes = inner.bytes.saturating_sub(old.bytes);
                            evicted += 1;
                        }
                    }
                    inner.items.push_back(QueuedEvent { event, bytes });
                    inner.bytes += bytes;
                    drop(inner);
                    if evicted > 0 {
                        self.record_dropped(evicted, "subscription overflow (lossy policy)");
                    }
                }
            }
            self.wake.notify(1);
            return;
        }

        inner.items.push_back(QueuedEvent { event, bytes });
        inner.bytes += bytes;
        drop(inner);
        self.metrics.subscription_event_delivered();
        self.wake.notify(1);
    }

    /// End the subscription. The error is delivered after any queued events.
    fn terminate(&self, error: CdpError) {
        let mut inner = self.lock();
        if inner.terminal.is_none() {
            inner.terminal = Some(error);
        }
        drop(inner);
        self.wake.notify(1);
    }

    /// Take the next queued item, or the terminal error, without waiting.
    fn take(&self) -> Queued<QueuedEvent> {
        let mut inner = self.lock();
        if let Some(item) = inner.items.pop_front() {
            inner.bytes = inner.bytes.saturating_sub(item.bytes);
            return Queued::Item(item);
        }
        if inner.terminal_delivered {
            return Queued::Finished;
        }
        let terminal = inner.terminal.clone();
        match terminal {
            Some(error) => {
                inner.terminal_delivered = true;
                Queued::Terminal(error)
            }
            None => Queued::Empty,
        }
    }

    /// Poll the queue, arming `listener` when there is nothing yet.
    ///
    /// Order matters: interest is registered *before* the queue is inspected, so
    /// a delivery racing this poll is either found by the inspection or wakes
    /// the armed listener — never lost between the two.
    fn poll_item<T>(
        &self,
        listener: &mut Option<EventListener>,
        cx: &mut Context<'_>,
        decode: impl Fn(RawEvent) -> Result<T, CdpError>,
    ) -> Poll<Option<Result<T, CdpError>>> {
        loop {
            match self.take() {
                Queued::Item(queued) => return Poll::Ready(Some(decode(queued.event))),
                Queued::Terminal(error) => return Poll::Ready(Some(Err(error))),
                Queued::Finished => return Poll::Ready(None),
                Queued::Empty => {}
            }

            let mut armed = match listener.take() {
                Some(armed) => armed,
                // A fresh listener registers interest now, so it is armed before
                // the inspection above can be overtaken by a delivery. On the
                // next iteration the loop keeps that ordering.
                None => self.wake.listen(),
            };
            // Re-inspect with interest registered: `take` below cannot miss a
            // delivery that happened before `listen`, and the armed listener
            // catches one that happens after.
            match self.take() {
                Queued::Item(queued) => return Poll::Ready(Some(decode(queued.event))),
                Queued::Terminal(error) => return Poll::Ready(Some(Err(error))),
                Queued::Finished => return Poll::Ready(None),
                Queued::Empty => {}
            }
            match Pin::new(&mut armed).poll(cx) {
                // A notification was consumed by this listener. It has finished
                // and must not be polled again, so it is dropped: the queue was
                // already re-inspected above, and the next iteration either takes
                // a new item or arms a fresh listener.
                Poll::Ready(()) => {
                    *listener = None;
                    continue;
                }
                Poll::Pending => {
                    *listener = Some(armed);
                    return Poll::Pending;
                }
            }
        }
    }
}

/// One installed subscription.
struct Registration {
    id: u64,
    scope: ObserverScope,
    /// When set, only events for this session reach the subscription.
    session_id: Option<Arc<str>>,
    sink: Weak<EventQueue>,
}

impl Registration {
    fn matches(&self, event: &RawEvent) -> bool {
        if !self.scope.matches(&event.method) {
            return false;
        }
        match self.session_id.as_deref() {
            Some(session) => event.session_id.as_deref() == Some(session),
            None => true,
        }
    }

    /// The subscription's queue, if its stream is still alive.
    fn sink(&self) -> Option<Arc<EventQueue>> {
        self.sink.upgrade()
    }
}

/// Routes decoded envelopes to subscriptions.
///
/// Locks are held only across map operations: matching and upgrading happen
/// under the registry lock, delivery happens after it is released, and no
/// subscription's queue lock is ever taken while a registry lock is held.
pub(crate) struct SubscriberRegistry {
    metrics: Arc<CdpTransportMetrics>,
    /// Exact-method subscriptions, indexed by wire method.
    exact: Mutex<FxHashMap<Arc<str>, Vec<Registration>>>,
    /// Prefix and all-events subscriptions, scanned per event.
    observers: Mutex<Vec<Registration>>,
    next_registration: AtomicU64,
}

impl SubscriberRegistry {
    pub(crate) fn new(metrics: Arc<CdpTransportMetrics>) -> Self {
        Self {
            metrics,
            exact: Mutex::new(FxHashMap::default()),
            observers: Mutex::new(Vec::new()),
            next_registration: AtomicU64::new(1),
        }
    }

    /// Install a subscription and return its handle.
    ///
    /// The registration is visible to [`Self::route`] before this returns.
    pub(crate) fn install(
        self: &Arc<Self>,
        scope: ObserverScope,
        session_id: Option<Arc<str>>,
        config: SubscriptionConfig,
    ) -> SubscriptionHandle {
        let queue = Arc::new(EventQueue::new(config, Arc::clone(&self.metrics)));
        let id = self.next_registration.fetch_add(1, Ordering::Relaxed);
        let registration = Registration {
            id,
            scope: scope.clone(),
            session_id,
            sink: Arc::downgrade(&queue),
        };
        match scope.key() {
            Some(method) => {
                let mut exact = lock_registry(&self.exact, &self.metrics, Registry::Subscribers);
                exact.entry(method).or_default().push(registration);
            }
            None => {
                let mut observers =
                    lock_registry(&self.observers, &self.metrics, Registry::Subscribers);
                observers.push(registration);
            }
        }
        self.metrics.subscription_created();
        SubscriptionHandle {
            queue,
            deregistration: Deregistration {
                registry: Arc::downgrade(self),
                scope,
                id,
            },
        }
    }

    fn deregister(&self, scope: &ObserverScope, id: u64) {
        let prune = |registrations: &mut Vec<Registration>| {
            registrations.retain(|registration| registration.id != id);
        };
        match scope.key() {
            Some(method) => {
                let mut exact = lock_registry(&self.exact, &self.metrics, Registry::Subscribers);
                if let Some(registrations) = exact.get_mut(&method) {
                    prune(registrations);
                    if registrations.is_empty() {
                        exact.remove(&method);
                    }
                }
            }
            None => {
                let mut observers =
                    lock_registry(&self.observers, &self.metrics, Registry::Subscribers);
                prune(&mut observers);
            }
        }
    }

    /// Number of installed subscriptions.
    pub(crate) fn len(&self) -> usize {
        let exact: usize = lock_registry(&self.exact, &self.metrics, Registry::Subscribers)
            .values()
            .map(Vec::len)
            .sum();
        let observers = lock_registry(&self.observers, &self.metrics, Registry::Subscribers).len();
        exact + observers
    }

    /// Route one inbound event to every matching subscription.
    ///
    /// `bytes` is the wire size of the message the event arrived in, so
    /// byte-budget accounting costs no extra measurement.
    pub(crate) fn route(&self, event: &RawEvent, bytes: usize) {
        let mut targets: Vec<Arc<EventQueue>> = Vec::new();
        {
            let mut exact = lock_registry(&self.exact, &self.metrics, Registry::Subscribers);
            if let Some(registrations) = exact.get_mut(&event.method) {
                registrations.retain(|registration| match registration.sink() {
                    Some(sink) => {
                        if registration.matches(event) {
                            targets.push(sink);
                        }
                        true
                    }
                    // A subscription whose stream was dropped without reaching
                    // its deregistration (a future dropped mid-registration) is
                    // pruned here.
                    None => false,
                });
            }
        }
        if !lock_registry(&self.observers, &self.metrics, Registry::Subscribers).is_empty() {
            let mut observers =
                lock_registry(&self.observers, &self.metrics, Registry::Subscribers);
            observers.retain(|registration| match registration.sink() {
                Some(sink) => {
                    if registration.matches(event) {
                        targets.push(sink);
                    }
                    true
                }
                None => false,
            });
        }
        for sink in targets {
            sink.deliver(event.clone(), bytes);
        }
    }

    /// Terminate every subscription with `error`.
    ///
    /// Used when the connection reaches a terminal state. A subscription sees
    /// the error even if its data queue is full, because the terminal slot is
    /// separate from the data budget.
    pub(crate) fn terminate_all(&self, error: &CdpError) {
        let mut targets: Vec<Arc<EventQueue>> = Vec::new();
        {
            let mut exact = lock_registry(&self.exact, &self.metrics, Registry::Subscribers);
            for registrations in exact.values_mut() {
                registrations.retain(|registration| match registration.sink() {
                    Some(sink) => {
                        targets.push(sink);
                        true
                    }
                    None => false,
                });
            }
        }
        {
            let mut observers =
                lock_registry(&self.observers, &self.metrics, Registry::Subscribers);
            observers.retain(|registration| match registration.sink() {
                Some(sink) => {
                    targets.push(sink);
                    true
                }
                None => false,
            });
        }
        for sink in targets {
            sink.terminate(error.clone());
        }
    }

    /// Terminate this session's subscriptions and unregister them.
    ///
    /// Only subscriptions bound to `session_id` are affected; the connection's
    /// own subscriptions and every other session's continue. Registrations are
    /// removed rather than left in place, because a detached session produces
    /// no further events.
    pub(crate) fn terminate_session(&self, session_id: &str, error: &CdpError) {
        let mut targets: Vec<Arc<EventQueue>> = Vec::new();
        {
            let mut exact = lock_registry(&self.exact, &self.metrics, Registry::Subscribers);
            for registrations in exact.values_mut() {
                registrations.retain(|registration| {
                    if registration.session_id.as_deref() != Some(session_id) {
                        return true;
                    }
                    match registration.sink() {
                        Some(sink) => {
                            targets.push(sink);
                            false
                        }
                        None => false,
                    }
                });
            }
        }
        {
            let mut observers =
                lock_registry(&self.observers, &self.metrics, Registry::Subscribers);
            observers.retain(|registration| {
                if registration.session_id.as_deref() != Some(session_id) {
                    return true;
                }
                match registration.sink() {
                    Some(sink) => {
                        targets.push(sink);
                        false
                    }
                    None => false,
                }
            });
        }
        for sink in targets {
            sink.terminate(error.clone());
        }
    }
}

/// Deregisters a subscription when its stream is dropped, freeing the queue.
struct Deregistration {
    registry: Weak<SubscriberRegistry>,
    scope: ObserverScope,
    id: u64,
}

impl Deregistration {
    fn release(&self) {
        if let Some(registry) = self.registry.upgrade() {
            registry.deregister(&self.scope, self.id);
        }
        // Without a registry the connection is already gone; the queue is freed
        // when the stream's own `Arc` drops, so nothing leaks either way.
    }
}

/// A live subscription: its queue plus what is needed to deregister it.
///
/// The handle holds the only strong reference to the queue, so the registration
/// in the registry (a `Weak`) dies with it.
pub(crate) struct SubscriptionHandle {
    queue: Arc<EventQueue>,
    deregistration: Deregistration,
}

impl SubscriptionHandle {
    /// Number of events discarded before the stream was created.
    pub(crate) fn dropped(&self) -> u64 {
        self.queue.dropped()
    }
}

/// Decode an event payload into its typed shape.
///
/// Decoding borrows the shared payload rather than cloning it: the payload
/// lives behind an `Arc` precisely so several subscribers can read the same
/// allocation.
fn decode_event<T: CdpEvent>(method: &'static str, event: RawEvent) -> Result<T, CdpError> {
    T::deserialize(event.params.as_ref()).map_err(|error| {
        CdpError::decode(method, format!("{method} payload did not decode: {error}"))
    })
}

/// A typed subscription stream.
struct TypedSubscription<T> {
    queue: Arc<EventQueue>,
    deregistration: Deregistration,
    method: &'static str,
    listener: Option<EventListener>,
    finished: bool,
    _marker: PhantomData<fn() -> T>,
}

impl<T: CdpEvent> Stream for TypedSubscription<T> {
    type Item = Result<T, CdpError>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        if this.finished {
            return Poll::Ready(None);
        }
        let method = this.method;
        let poll = this
            .queue
            .poll_item(&mut this.listener, cx, |event| decode_event(method, event));
        match &poll {
            // A payload that does not match the generated shape breaks this
            // subscriber's contract, so the failure is this stream's final item
            // instead of a log line the caller never sees.
            Poll::Ready(Some(Err(_))) => {
                this.finished = true;
                this.deregistration.release();
            }
            Poll::Ready(None) => this.finished = true,
            _ => {}
        }
        poll
    }
}

impl<T> Drop for TypedSubscription<T> {
    fn drop(&mut self) {
        self.deregistration.release();
    }
}

/// A raw observation stream.
struct RawSubscription {
    queue: Arc<EventQueue>,
    deregistration: Deregistration,
    listener: Option<EventListener>,
    finished: bool,
}

impl Stream for RawSubscription {
    type Item = Result<RawEvent, CdpError>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        if this.finished {
            return Poll::Ready(None);
        }
        match this.queue.poll_item(&mut this.listener, cx, Ok) {
            Poll::Ready(Some(Ok(event))) => Poll::Ready(Some(Ok(event))),
            Poll::Ready(Some(Err(error))) => {
                this.finished = true;
                this.deregistration.release();
                Poll::Ready(Some(Err(error)))
            }
            Poll::Ready(None) => {
                this.finished = true;
                this.deregistration.release();
                Poll::Ready(None)
            }
            Poll::Pending => Poll::Pending,
        }
    }
}

impl Drop for RawSubscription {
    fn drop(&mut self) {
        self.deregistration.release();
    }
}

/// Install a typed subscription for `T::METHOD`, scoped to `session_id`.
pub(crate) fn subscribe_typed<T: CdpEvent>(
    registry: &Arc<SubscriberRegistry>,
    session_id: Option<Arc<str>>,
    config: SubscriptionConfig,
) -> EventStream<T> {
    let handle = registry.install(
        ObserverScope::Method(Arc::from(T::METHOD)),
        session_id,
        config,
    );
    EventStream::new(Box::pin(TypedSubscription::<T> {
        queue: handle.queue,
        deregistration: handle.deregistration,
        method: T::METHOD,
        listener: None,
        finished: false,
        _marker: PhantomData,
    }))
}

/// Install a raw observation matching `scope`.
pub(crate) fn observe(
    registry: &Arc<SubscriberRegistry>,
    scope: ObserverScope,
    session_id: Option<Arc<str>>,
    config: SubscriptionConfig,
) -> RawEventStream {
    let handle = registry.install(scope, session_id, config);
    RawEventStream::new(Box::pin(RawSubscription {
        queue: handle.queue,
        deregistration: handle.deregistration,
        listener: None,
        finished: false,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_lite::StreamExt;
    use shadowdriver_cdp_protocol::page::events::FrameAttached;

    fn registry() -> (Arc<SubscriberRegistry>, Arc<CdpTransportMetrics>) {
        let metrics = Arc::new(CdpTransportMetrics::new_for_tests());
        let registry = Arc::new(SubscriberRegistry::new(Arc::clone(&metrics)));
        (registry, metrics)
    }

    fn event(method: &str, session: Option<&str>) -> RawEvent {
        RawEvent {
            method: Arc::from(method),
            session_id: session.map(Arc::from),
            params: Arc::new(serde_json::json!({"frameId": "F1", "parentFrameId": "P0"})),
        }
    }

    /// Poll a stream once without waiting: `None` means "nothing available yet".
    fn poll_once_now<T>(stream: &mut EventStream<T>) -> Option<Option<Result<T, CdpError>>> {
        async_io::block_on(futures_lite::future::poll_once(stream.next()))
    }

    #[test]
    fn a_typed_subscription_decodes_what_was_routed() {
        let (registry, _metrics) = registry();
        let mut stream =
            subscribe_typed::<FrameAttached>(&registry, None, SubscriptionConfig::default());
        assert_eq!(registry.len(), 1, "registration must precede delivery");

        registry.route(&event(FrameAttached::METHOD, None), 128);

        let decoded = async_io::block_on(stream.next())
            .expect("one event")
            .expect("decoded");
        assert_eq!(decoded.frame_id.as_str(), "F1");
        assert_eq!(decoded.parent_frame_id.as_str(), "P0");
    }

    #[test]
    fn dropping_a_stream_releases_its_listener_and_queued_memory() {
        let (registry, _metrics) = registry();
        let stream =
            subscribe_typed::<FrameAttached>(&registry, None, SubscriptionConfig::default());
        assert_eq!(registry.len(), 1);
        registry.route(&event(FrameAttached::METHOD, None), 64);
        drop(stream);
        assert_eq!(registry.len(), 0, "dropping the stream deregisters it");

        // The registration is gone, so nothing further is retained.
        registry.route(&event(FrameAttached::METHOD, None), 64);
        assert_eq!(registry.len(), 0);
    }

    #[test]
    fn arrival_order_is_preserved_per_subscription() {
        let (registry, _metrics) = registry();
        let mut stream =
            subscribe_typed::<FrameAttached>(&registry, None, SubscriptionConfig::default());
        for frame in ["a", "b", "c"] {
            let params = Arc::new(serde_json::json!({
                "frameId": frame, "parentFrameId": "P0",
            }));
            registry.route(
                &RawEvent {
                    method: Arc::from(FrameAttached::METHOD),
                    session_id: None,
                    params,
                },
                32,
            );
        }
        let mut seen = Vec::new();
        async_io::block_on(async {
            for _ in 0..3 {
                let event = stream.next().await.expect("event").expect("decoded");
                seen.push(event.frame_id.to_string());
            }
        });
        assert_eq!(seen, ["a", "b", "c"]);
    }

    #[test]
    fn exact_and_pattern_scopes_select_the_right_events() {
        let (registry, _metrics) = registry();
        let mut exact = observe(
            &registry,
            ObserverScope::Method(Arc::from("Page.loadEventFired")),
            None,
            SubscriptionConfig::lossy(),
        );
        let mut page = observe(
            &registry,
            ObserverScope::Prefix(Arc::from("Page.")),
            None,
            SubscriptionConfig::lossy(),
        );

        registry.route(&event("Page.loadEventFired", None), 16);
        registry.route(&event("Network.requestWillBeSent", None), 16);
        registry.route(&event("Page.frameAttached", None), 16);

        let first = async_io::block_on(exact.next())
            .expect("exact match")
            .expect("raw stream is healthy");
        assert_eq!(first.method.as_ref(), "Page.loadEventFired");
        assert!(
            poll_once_now_raw(&mut exact).is_none(),
            "the exact scope takes only its own method"
        );

        let mut page_methods = Vec::new();
        async_io::block_on(async {
            for _ in 0..2 {
                page_methods.push(
                    page.next()
                        .await
                        .expect("page event")
                        .expect("raw stream is healthy")
                        .method
                        .to_string(),
                );
            }
        });
        assert_eq!(page_methods, ["Page.loadEventFired", "Page.frameAttached"]);
    }

    /// Poll a raw stream once without waiting.
    fn poll_once_now_raw(
        stream: &mut RawEventStream,
    ) -> Option<Option<Result<RawEvent, CdpError>>> {
        async_io::block_on(futures_lite::future::poll_once(stream.next()))
    }

    #[test]
    fn session_scoped_observers_only_see_their_session() {
        let (registry, _metrics) = registry();
        let mut scoped = observe(
            &registry,
            ObserverScope::Prefix(Arc::from("Page.")),
            Some(Arc::from("session-a")),
            SubscriptionConfig::lossy(),
        );

        registry.route(&event("Page.frameAttached", Some("session-b")), 16);
        registry.route(&event("Page.frameAttached", Some("session-a")), 16);

        let seen = async_io::block_on(scoped.next())
            .expect("own session only")
            .expect("raw stream is healthy");
        assert_eq!(seen.session_id.as_deref(), Some("session-a"));
        assert!(poll_once_now_raw(&mut scoped).is_none());
    }

    #[test]
    fn reliable_overflow_terminates_the_subscription_with_evidence() {
        let (registry, metrics) = registry();
        let mut stream = subscribe_typed::<FrameAttached>(
            &registry,
            None,
            SubscriptionConfig {
                policy: SubscriptionPolicy::Reliable,
                max_events: 2,
                max_bytes: 1024,
            },
        );
        for _ in 0..3 {
            registry.route(&event(FrameAttached::METHOD, None), 32);
        }

        async_io::block_on(async {
            // Queued events are released with the failure: a capture that is
            // known incomplete must not be reported as a clean prefix.
            let error = stream
                .next()
                .await
                .expect("terminal item")
                .expect_err("overflow is an error");
            assert_eq!(error.kind(), CdpErrorKind::Overloaded);
            assert!(error.message().contains("incomplete"));
            assert!(stream.next().await.is_none(), "the stream is finished");
        });
        assert!(
            metrics.evidence()["subscriptionOverflows"].as_u64() >= Some(1),
            "the overflow is counted in the connection's own evidence"
        );
        assert!(metrics.evidence()["subscriptionEventsDropped"].as_u64() >= Some(3));
    }

    #[test]
    fn an_overflowed_stream_never_resumes_after_its_terminal_error() {
        let (registry, _metrics) = registry();
        let mut stream = subscribe_typed::<FrameAttached>(
            &registry,
            None,
            SubscriptionConfig {
                policy: SubscriptionPolicy::Reliable,
                max_events: 1,
                max_bytes: 1024,
            },
        );

        registry.route(&event(FrameAttached::METHOD, None), 128);
        registry.route(&event(FrameAttached::METHOD, None), 128);
        let error = async_io::block_on(stream.next())
            .expect("the overflow is reported")
            .expect_err("reliable overflow is terminal");
        assert_eq!(error.kind(), CdpErrorKind::Overloaded);
        assert_eq!(registry.len(), 0, "terminal delivery deregisters promptly");

        registry.route(&event(FrameAttached::METHOD, None), 128);
        assert!(matches!(poll_once_now(&mut stream), Some(None)));
    }

    #[test]
    fn a_full_queue_still_reports_the_terminal_reason() {
        let (registry, _metrics) = registry();
        let mut stream = subscribe_typed::<FrameAttached>(
            &registry,
            None,
            SubscriptionConfig {
                policy: SubscriptionPolicy::Reliable,
                max_events: 8,
                max_bytes: 4096,
            },
        );
        // Fill the queue without reading, then close the connection.
        for _ in 0..8 {
            registry.route(&event(FrameAttached::METHOD, None), 32);
        }
        registry.terminate_all(&CdpError::new(CdpErrorKind::Closed, "connection closed"));

        async_io::block_on(async {
            let mut terminal = None;
            while let Some(item) = stream.next().await {
                if let Err(error) = item {
                    terminal = Some(error);
                }
            }
            let error = terminal.expect("the closure reason survives a full queue");
            assert_eq!(error.kind(), CdpErrorKind::Closed);
        });
    }

    #[test]
    fn a_typed_payload_that_does_not_match_surfaces_a_decode_error() {
        let (registry, _metrics) = registry();
        let mut stream =
            subscribe_typed::<FrameAttached>(&registry, None, SubscriptionConfig::default());
        registry.route(
            &RawEvent {
                method: Arc::from(FrameAttached::METHOD),
                session_id: None,
                // Wrong shape: `frameId` must be a string.
                params: Arc::new(serde_json::json!({"frameId": 7, "parentFrameId": "P0"})),
            },
            32,
        );

        async_io::block_on(async {
            let error = stream
                .next()
                .await
                .expect("terminal item")
                .expect_err("decode failure is visible");
            assert_eq!(error.kind(), CdpErrorKind::Decode);
            assert!(stream.next().await.is_none());
        });
    }

    #[test]
    fn lossy_overflow_counts_gaps_instead_of_terminating() {
        let (registry, _metrics) = registry();
        let mut stream = observe(
            &registry,
            ObserverScope::Method(Arc::from("Page.loadEventFired")),
            None,
            SubscriptionConfig {
                policy: SubscriptionPolicy::Lossy,
                max_events: 2,
                max_bytes: 4096,
            },
        );
        for _ in 0..4 {
            registry.route(&event("Page.loadEventFired", None), 16);
        }
        // The two most recent events survive; the oldest two were dropped.
        let first = async_io::block_on(stream.next())
            .expect("event")
            .expect("raw stream is healthy");
        assert_eq!(first.method.as_ref(), "Page.loadEventFired");
        assert!(async_io::block_on(stream.next()).is_some());
        assert!(
            poll_once_now_raw(&mut stream).is_none(),
            "lossy overflow does not terminate the stream"
        );
    }

    #[test]
    fn an_event_larger_than_the_byte_budget_is_never_buffered() {
        let (registry, _metrics) = registry();
        let mut stream = observe(
            &registry,
            ObserverScope::Method(Arc::from("Page.loadEventFired")),
            None,
            SubscriptionConfig {
                policy: SubscriptionPolicy::Lossy,
                max_events: 8,
                max_bytes: 64,
            },
        );
        registry.route(&event("Page.loadEventFired", None), 4096);
        assert!(
            poll_once_now_raw(&mut stream).is_none(),
            "an oversized event is dropped, not buffered"
        );

        let mut reliable = subscribe_typed::<FrameAttached>(
            &registry,
            None,
            SubscriptionConfig {
                policy: SubscriptionPolicy::Reliable,
                max_events: 8,
                max_bytes: 64,
            },
        );
        registry.route(&event(FrameAttached::METHOD, None), 4096);
        let error = async_io::block_on(reliable.next())
            .expect("terminal item")
            .expect_err("an unbufferable event is an incomplete capture");
        assert_eq!(error.kind(), CdpErrorKind::Overloaded);
    }

    #[test]
    fn routing_while_a_subscriber_polls_cannot_deadlock() {
        // Delivery must not happen under a registry lock: a subscription whose
        // queue is being polled on this thread while another thread routes
        // events would otherwise deadlock (registry -> queue lock ordering).
        let (registry, _metrics) = registry();
        let mut stream = observe(
            &registry,
            ObserverScope::All,
            None,
            SubscriptionConfig::lossy(),
        );
        let router = {
            let registry = Arc::clone(&registry);
            std::thread::spawn(move || {
                for _ in 0..1000 {
                    registry.route(&event("Page.frameAttached", None), 8);
                }
            })
        };
        async_io::block_on(async {
            for _ in 0..10 {
                let _ = stream.next().await.expect("event");
            }
        });
        router.join().expect("router thread");
        drop(stream);
        assert_eq!(registry.len(), 0);
    }
}
