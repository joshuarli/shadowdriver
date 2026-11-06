//! Generated, runtime-neutral Chrome DevTools Protocol bindings.
//!
//! Everything under [`generated`] is emitted by
//! `shadowdriver-cdp-codegen` from the pinned protocol snapshot; nothing in
//! this crate knows about sockets, executors, or browsers. It provides
//! only the wire contract:
//!
//! - [`Method`] — a command's parameters and its associated response type.
//! - [`Event`] — an event's payload type and its wire method name.
//! - [`Sender`] — the minimal transport contract that command helpers and
//!   event subscriptions are generic over. Shadowdriver's connection and
//!   session handles implement it.
//! - [`EventStream`], [`RawEventStream`], [`RawEvent`] — event delivery.
//! - [`CdpError`] — shared failure taxonomy for protocol rejections, decode
//!   failures, deadlines, cancellation, and closure.

mod error;
// The generator owns formatting inside this subtree; its freshness check guards those bytes.
#[rustfmt::skip]
#[allow(clippy::wildcard_imports)]
mod generated;

pub use error::{CdpError, CdpErrorKind};
pub use generated::*;

use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

/// A CDP command: its parameters serialize into the `params` object of a
/// request, and its associated response type deserializes the `result` object.
pub trait Method: deser::Serialize + Send {
    /// Response payload for this method.
    type Response: deser::de::DeserializeOwned;

    /// Wire method name, for example `Page.navigate`.
    const METHOD: &'static str;

    /// Validate parameters before they go on the wire.
    ///
    /// The default accepts everything; generated commands override this only
    /// where the protocol schema states a constraint that JSON cannot carry.
    fn validate(&self) -> Result<(), CdpError> {
        Ok(())
    }
}

/// The object-shaped result of a CDP command that declares no return fields.
///
/// Chromium represents a successful no-return command as `"result": {}`.
/// This distinct type deliberately rejects a missing or `null` result, so the
/// transport cannot turn a malformed response envelope into a successful unit
/// value. Unknown fields remain accepted for forward compatibility.
#[derive(Clone, Debug, Default, PartialEq, Eq, deser::Deserialize)]
pub struct EmptyResponse {}

/// A CDP event: its payload type and wire method name.
pub trait Event: deser::de::DeserializeOwned + Send + 'static {
    /// Wire method name, for example `Page.loadEventFired`.
    const METHOD: &'static str;
}

/// The transport contract command helpers and subscriptions are generic over.
///
/// Implementations are shadowdriver's connection and session handles. The
/// trait is deliberately narrow: send one command and await its associated
/// response, or install one event subscription.
pub trait Sender {
    /// Send `command` and await its response.
    fn send_cmd<M: Method>(
        &self,
        command: M,
    ) -> impl std::future::Future<Output = Result<M::Response, CdpError>> + Send;

    /// Install a typed subscription for `method` on this handle's scope.
    ///
    /// The returned stream yields decoded payloads in arrival order and
    /// releases its listener when dropped.
    fn event_stream<T: Event>(
        &self,
        method: &'static str,
    ) -> impl std::future::Future<Output = Result<EventStream<T>, CdpError>> + Send;
}

/// A typed event stream. Dropping it releases the subscription.
pub struct EventStream<T> {
    inner: Pin<Box<dyn futures_lite::Stream<Item = Result<T, CdpError>> + Send>>,
}

impl<T> EventStream<T> {
    pub fn new(
        inner: Pin<Box<dyn futures_lite::Stream<Item = Result<T, CdpError>> + Send>>,
    ) -> Self {
        Self { inner }
    }
}

impl<T> futures_lite::Stream for EventStream<T> {
    type Item = Result<T, CdpError>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.inner.as_mut().poll_next(cx)
    }
}

/// An inbound CDP event before typed payload decoding.
///
/// Raw observation preserves the semantic envelope — wire method, optional
/// session id, and parameters — not the original bytes.
#[derive(Debug, Clone)]
pub struct RawEvent {
    pub method: Arc<str>,
    pub session_id: Option<Arc<str>>,
    pub params: Arc<deser_value::Value>,
}

/// A stream of raw inbound CDP events matching an observer's pattern.
pub struct RawEventStream {
    inner: Pin<Box<dyn futures_lite::Stream<Item = Result<RawEvent, CdpError>> + Send>>,
}

impl RawEventStream {
    pub fn new(
        inner: Pin<Box<dyn futures_lite::Stream<Item = Result<RawEvent, CdpError>> + Send>>,
    ) -> Self {
        Self { inner }
    }
}

impl futures_lite::Stream for RawEventStream {
    type Item = Result<RawEvent, CdpError>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.inner.as_mut().poll_next(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::EmptyResponse;

    #[test]
    fn empty_responses_require_an_object_result() {
        assert!(deser_value::from_value::<EmptyResponse>(&deser_value::value!({})).is_ok());
        assert!(
            deser_value::from_value::<EmptyResponse>(&deser_value::value!({ "future": true }))
                .is_ok()
        );
        assert!(deser_value::from_value::<EmptyResponse>(&deser_value::Value::null()).is_err());
    }
}
