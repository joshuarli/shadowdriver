//! Failure taxonomy for the typed CDP boundary.
//!
//! Transport, browser supervision, and capture code must be able to tell these
//! apart: a protocol rejection is the browser answering, a decode failure is
//! the browser answering with an unexpected shape, a deadline or cancellation
//! means no answer arrived (possibly after the command already took effect),
//! and a transport or closure failure means the connection itself is gone.

use std::fmt;

/// Coarse classification of a [`CdpError`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CdpErrorKind {
    /// Chromium answered with a protocol error object.
    Protocol,
    /// A response arrived but did not decode into the expected typed shape.
    Decode,
    /// The command's absolute deadline elapsed before a response arrived.
    Timeout,
    /// The request was cancelled (caller dropped it, or shutdown) before a response arrived.
    Cancelled,
    /// The target or session was detached while the command was in flight.
    SessionClosed,
    /// The connection is closed; no further commands can complete on it.
    Closed,
    /// The transport refused to admit the command because a bound was reached
    /// (in-flight limit or write queue capacity). Nothing was written, so the
    /// command definitely did not execute.
    Overloaded,
    /// Socket-level failure: handshake, read, write, or framing.
    Transport,
    /// The caller asked for a configuration Shadowdriver's transport does not
    /// implement (for example a non-flattened target attachment). Rejected
    /// before anything is written to the socket.
    Unsupported,
}

/// A typed-boundary failure.
#[derive(Debug, Clone)]
pub struct CdpError {
    kind: CdpErrorKind,
    message: String,
    /// Protocol error code (`"error": {"code": ...}`), when Chromium supplied one.
    code: Option<i64>,
    /// Protocol error data (`"error": {"data": ...}`), when Chromium supplied it.
    data: Option<deser_value::Value>,
    /// Wire method of the command or event the failure belongs to.
    method: Option<String>,
}

impl CdpError {
    pub fn new(kind: CdpErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            code: None,
            data: None,
            method: None,
        }
    }

    /// A command that cannot be issued on this client, rejected before the
    /// request is admitted to the connection.
    pub fn unsupported_configuration(message: impl Into<String>) -> Self {
        Self {
            kind: CdpErrorKind::Unsupported,
            message: message.into(),
            code: None,
            data: None,
            method: None,
        }
    }

    /// A command the transport refused to admit because a bound was reached.
    ///
    /// Nothing reached the browser, so this failure is safe to retry; the
    /// connection itself remains usable.
    pub fn overloaded(message: impl Into<String>) -> Self {
        Self {
            kind: CdpErrorKind::Overloaded,
            message: message.into(),
            code: None,
            data: None,
            method: None,
        }
    }

    pub fn protocol(
        message: impl Into<String>,
        code: Option<i64>,
        data: Option<deser_value::Value>,
    ) -> Self {
        Self {
            kind: CdpErrorKind::Protocol,
            message: message.into(),
            code,
            data,
            method: None,
        }
    }

    pub fn decode(method: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            kind: CdpErrorKind::Decode,
            message: message.into(),
            code: None,
            data: None,
            method: Some(method.into()),
        }
    }

    pub fn with_method(mut self, method: impl Into<String>) -> Self {
        self.method = Some(method.into());
        self
    }

    pub fn kind(&self) -> CdpErrorKind {
        self.kind
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn code(&self) -> Option<i64> {
        self.code
    }

    pub fn data(&self) -> Option<&deser_value::Value> {
        self.data.as_ref()
    }

    pub fn method(&self) -> Option<&str> {
        self.method.as_deref()
    }

    /// Whether the browser may have already executed the command.
    ///
    /// True once request bytes may have reached Chromium without a matching
    /// response: a timeout, a cancellation after admission, or a connection
    /// failure mid-flight. Callers must not retry side-effecting commands
    /// (navigation, input, JavaScript evaluation) based on this alone.
    pub fn execution_is_ambiguous(&self) -> bool {
        matches!(
            self.kind,
            CdpErrorKind::Timeout | CdpErrorKind::Cancelled | CdpErrorKind::Transport
        )
    }

    /// Whether the connection this command ran on can still be used.
    pub fn connection_is_usable(&self) -> bool {
        !matches!(self.kind, CdpErrorKind::Closed | CdpErrorKind::Transport)
    }
}

impl fmt::Display for CdpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self.method.as_deref(), self.code) {
            (Some(method), Some(code)) => write!(f, "{method} failed ({code}): {}", self.message),
            (Some(method), None) => write!(f, "{method} failed: {}", self.message),
            (None, Some(code)) => write!(f, "CDP error {code}: {}", self.message),
            (None, None) => write!(f, "{}", self.message),
        }
    }
}

impl std::error::Error for CdpError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_in_flight_failures_are_ambiguous() {
        assert!(CdpError::new(CdpErrorKind::Timeout, "late").execution_is_ambiguous());
        assert!(CdpError::new(CdpErrorKind::Cancelled, "dropped").execution_is_ambiguous());
        assert!(CdpError::new(CdpErrorKind::Transport, "reset").execution_is_ambiguous());
        assert!(!CdpError::protocol("bad params", Some(-32602), None).execution_is_ambiguous());
        assert!(!CdpError::decode("Page.navigate", "shape").execution_is_ambiguous());
        assert!(!CdpError::unsupported_configuration("flatten").execution_is_ambiguous());
        assert!(!CdpError::overloaded("in-flight limit").execution_is_ambiguous());
    }

    #[test]
    fn protocol_rejections_keep_the_connection_usable() {
        let error = CdpError::protocol("no such frame", Some(-32000), None);
        assert!(error.connection_is_usable());
        assert_eq!(error.code(), Some(-32000));
        assert!(!CdpError::new(CdpErrorKind::Closed, "closed").connection_is_usable());
        assert!(!CdpError::new(CdpErrorKind::Transport, "eof").connection_is_usable());
        assert!(CdpError::unsupported_configuration("flatten").connection_is_usable());
        assert!(CdpError::overloaded("write queue full").connection_is_usable());
    }

    #[test]
    fn display_includes_method_and_code_when_known() {
        let error = CdpError::protocol("invalid parameters", Some(-32602), None)
            .with_method("Page.navigate");
        assert_eq!(
            error.to_string(),
            "Page.navigate failed (-32602): invalid parameters"
        );
    }
}
