//! WebSocket upgrade for the Chromium DevTools endpoint.
//!
//! Chromium's DevTools endpoint speaks RFC 6455 over a plain `ws://` URL, so
//! this module owns exactly that: build the upgrade request, validate the
//! 101 response against RFC 6455 §4.1–4.2 (including the `Sec-WebSocket-Accept`
//! digest), and hand the post-header bytes to the frame reader without losing
//! them. Framing after the upgrade belongs to `fastwebsockets`; there is no
//! second WebSocket implementation here.
//!
//! Two details matter more than they look:
//!
//! - **Nothing is trusted before validation.** A 200 with an HTML body, a
//!   redirect, a proxy error page, or a mismatched accept digest must fail
//!   loudly instead of being framed as WebSocket data. Every rejection keeps
//!   the observed status/header in the message so the cause is diagnosable.
//! - **No byte is discarded.** A DevTools endpoint routinely sends the first
//!   CDP message in the same TCP segment as the upgrade response, so whatever
//!   was read past `\r\n\r\n` is replayed to the frame reader through
//!   [`PrefixedReader`].
//!
//! The whole connect handshake shares one absolute [`Deadline`]: DNS
//! resolution, TCP connect, request write, and response read all consume the
//! same budget, and a retry of any phase never restarts it.

use std::future::Future;
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use futures_lite::io::{AsyncRead, AsyncReadExt};
use url::Url;

use shadowdriver_cdp_protocol::{CdpError, CdpErrorKind};

/// RFC 6455 §1.3 handshake GUID.
const WEBSOCKET_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

/// Upper bound on the upgrade response header block.
///
/// Chromium answers in a few hundred bytes. The bound exists so a misdirected
/// endpoint (an HTTP server that streams a body forever) cannot make the
/// handshake allocate without limit before failing.
pub(crate) const MAX_UPGRADE_HEADER_BYTES: usize = 16 * 1024;

/// Longest header value reproduced in an error message.
const MAX_DISPLAYED_VALUE_BYTES: usize = 256;

/// An absolute instant by which a phase of work must finish.
///
/// Deadlines are computed once from a budget and then carried through phases
/// (resolve → connect → upgrade, or admission → write → response) so that a
/// phase which finishes early leaves its unused time to the next one and a
/// retry cannot silently extend the budget.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Deadline {
    at: Instant,
}

/// The deadline passed before the work it guarded could start or finish.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DeadlineExpired;

impl Deadline {
    /// A deadline `budget` from now.
    pub(crate) fn after(budget: Duration) -> Self {
        Self {
            at: Instant::now() + budget,
        }
    }

    /// How much of the budget is left, or `None` when it is exhausted.
    pub(crate) fn remaining(&self) -> Option<Duration> {
        self.at
            .checked_duration_since(Instant::now())
            .filter(|remaining| !remaining.is_zero())
    }

    /// Run `future`, failing with [`DeadlineExpired`] when the deadline passes.
    ///
    /// A future that has already outlived the deadline is not polled at all:
    /// starting work known to be late only to cancel it mid-flight is how
    /// half-written requests happen.
    pub(crate) async fn run<T>(
        &self,
        future: impl Future<Output = T>,
    ) -> Result<T, DeadlineExpired> {
        let Some(remaining) = self.remaining() else {
            return Err(DeadlineExpired);
        };
        crate::rt::timeout(remaining, future)
            .await
            .map_err(|_| DeadlineExpired)
    }
}

/// A DevTools endpoint parsed out of a `ws://` URL.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Endpoint {
    /// Host as it appears in the `Host` header, bracketed when it is IPv6.
    pub(crate) authority: String,
    /// Path plus query, exactly as it must appear on the request line.
    pub(crate) request_target: String,
    /// Host name or address for DNS resolution.
    pub(crate) host: String,
    pub(crate) port: u16,
}

/// Why an upgrade did not produce a WebSocket session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum WireError {
    /// The URL was unusable before any I/O was attempted.
    BadUrl(String),
    /// A scheme other than `ws` was requested.
    UnsupportedScheme(String),
    /// The response could not be parsed as an HTTP response.
    MalformedResponse(String),
    /// The endpoint answered, but not with a 101.
    UpgradeRejected { status: u16, reason: String },
    /// A required header was absent or did not carry the required token.
    MissingHeader(&'static str),
    /// A header appeared more times than the protocol allows.
    DuplicateHeader(&'static str),
    /// A response-only negotiation the client never offered.
    Unnegotiated(&'static str, String),
    /// The accept digest did not match the key this client sent.
    AcceptMismatch { expected: String, observed: String },
    /// The endpoint accepted the connection but the header block never ended.
    HeaderTooLarge { limit: usize },
    /// The connection closed before a complete header block arrived.
    ClosedDuringUpgrade,
    /// A handshake phase exhausted the budget it was given.
    ///
    /// The message names the phase that ran out, so a peer that never answered
    /// is distinguishable from one that answered badly.
    TimedOut(String),
    /// Socket-level failure while reading or writing the handshake.
    Io(String),
}

impl WireError {
    /// Whether retrying the whole handshake could plausibly succeed.
    ///
    /// Socket failures, budget expiries, and a peer that closed mid-handshake
    /// are retryable: the browser may still be starting, and the next resolved
    /// address may be a reachable family. A response this client *understood
    /// and rejected* is a durable answer — the endpoint is not a DevTools
    /// WebSocket, and asking again cannot change that.
    pub(crate) fn is_transient(&self) -> bool {
        matches!(
            self,
            Self::Io(_) | Self::TimedOut(_) | Self::ClosedDuringUpgrade
        )
    }

    pub(crate) fn into_cdp_error(self) -> CdpError {
        let kind = match self {
            Self::UnsupportedScheme(_) | Self::BadUrl(_) => CdpErrorKind::Unsupported,
            Self::TimedOut(_) => CdpErrorKind::Timeout,
            _ => CdpErrorKind::Transport,
        };
        CdpError::new(kind, self.to_string())
    }
}

impl std::fmt::Display for WireError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BadUrl(message) => write!(f, "invalid DevTools WebSocket URL: {message}"),
            Self::UnsupportedScheme(message) => write!(
                f,
                "unsupported DevTools URL scheme: {message} (only ws:// is implemented)"
            ),
            Self::MalformedResponse(message) => {
                write!(f, "malformed WebSocket upgrade response: {message}")
            }
            Self::UpgradeRejected { status, reason } => {
                if reason.is_empty() {
                    write!(f, "WebSocket upgrade rejected with HTTP {status}")
                } else {
                    write!(f, "WebSocket upgrade rejected with HTTP {status}: {reason}")
                }
            }
            Self::MissingHeader(header) => {
                write!(f, "WebSocket upgrade response missing {header}")
            }
            Self::DuplicateHeader(header) => {
                write!(f, "WebSocket upgrade response repeated {header}")
            }
            Self::Unnegotiated(header, value) => write!(
                f,
                "WebSocket upgrade response negotiated {header} ({value}), which this client never requested"
            ),
            Self::AcceptMismatch { expected, observed } => write!(
                f,
                "WebSocket accept digest mismatch: expected {expected}, observed {observed}"
            ),
            Self::HeaderTooLarge { limit } => write!(
                f,
                "WebSocket upgrade response exceeded {limit} bytes without ending its header block"
            ),
            Self::ClosedDuringUpgrade => {
                f.write_str("connection closed during the WebSocket upgrade")
            }
            Self::TimedOut(phase) => write!(f, "WebSocket handshake timed out: {phase}"),
            Self::Io(message) => write!(f, "WebSocket handshake I/O failure: {message}"),
        }
    }
}

impl std::error::Error for WireError {}

/// Parse a `ws://` DevTools URL into the pieces the handshake needs.
///
/// IPv6 hosts keep their brackets in the `Host` header, path and query are
/// preserved byte-for-byte, and anything the protocol forbids (a fragment,
/// embedded credentials, or a `wss://` scheme this client cannot speak) is
/// rejected before a socket is opened.
pub(crate) fn endpoint_from_url(url: &str) -> Result<Endpoint, WireError> {
    let parsed = Url::parse(url).map_err(|error| WireError::BadUrl(error.to_string()))?;
    match parsed.scheme() {
        "ws" => {}
        other => return Err(WireError::UnsupportedScheme(other.to_owned())),
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(WireError::BadUrl(
            "credentials are not valid in a DevTools endpoint".to_owned(),
        ));
    }
    if parsed.fragment().is_some() {
        return Err(WireError::BadUrl(
            "a fragment is not valid in a DevTools endpoint".to_owned(),
        ));
    }
    // `Url::host_str` renders an IPv6 host with its brackets; `resolve` wants
    // the bare address, while the request line and Host header need the
    // bracketed form back.
    let (host, ipv6) = match parsed.host() {
        Some(url::Host::Ipv6(address)) => (address.to_string(), true),
        Some(url::Host::Ipv4(address)) => (address.to_string(), false),
        Some(url::Host::Domain(domain)) => (domain.to_owned(), false),
        None => return Err(WireError::BadUrl("missing host".to_owned())),
    };
    let port = parsed.port_or_known_default().ok_or_else(|| {
        WireError::BadUrl("missing port and no default for the scheme".to_owned())
    })?;
    let authority = if ipv6 {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    let request_target = match parsed.query() {
        Some(query) => format!("{}?{query}", parsed.path()),
        None => parsed.path().to_owned(),
    };
    if !request_target.starts_with('/') {
        return Err(WireError::BadUrl(format!(
            "unusable request target {request_target:?}"
        )));
    }
    Ok(Endpoint {
        authority,
        request_target,
        host,
        port,
    })
}

/// A fresh `Sec-WebSocket-Key`: 16 random bytes, base64 encoded.
pub(crate) fn generate_key() -> String {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let mut bytes = [0u8; 16];
    fastrand::fill(&mut bytes);
    STANDARD.encode(bytes)
}

/// The `Sec-WebSocket-Accept` value for `key` (RFC 6455 §4.2.2).
pub(crate) fn accept_for(key: &str) -> String {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let mut input = String::with_capacity(key.len() + WEBSOCKET_GUID.len());
    input.push_str(key);
    input.push_str(WEBSOCKET_GUID);
    STANDARD.encode(sha1(input.as_bytes()))
}

/// The upgrade request bytes for `endpoint`.
///
/// `Origin` is deliberately absent: Chromium accepts DevTools connections
/// without it, and sending one would require `--remote-allow-origins` on
/// browsers Shadowdriver does not own.
pub(crate) fn upgrade_request(endpoint: &Endpoint, key: &str) -> Vec<u8> {
    format!(
        "GET {target} HTTP/1.1\r\n\
         Host: {authority}\r\n\
         Upgrade: websocket\r\n\
         Connection: Upgrade\r\n\
         Sec-WebSocket-Key: {key}\r\n\
         Sec-WebSocket-Version: 13\r\n\
         \r\n",
        target = endpoint.request_target,
        authority = endpoint.authority,
    )
    .into_bytes()
}

/// Validate a 101 response against the request this client sent.
///
/// `response` is the header block including its terminating blank line.
pub(crate) fn validate_upgrade_response(
    response: &[u8],
    request_key: &str,
) -> Result<(), WireError> {
    let text = std::str::from_utf8(response)
        .map_err(|_| WireError::MalformedResponse("headers are not UTF-8".to_owned()))?;
    let mut lines = text.split("\r\n");
    let status_line = lines
        .next()
        .ok_or_else(|| WireError::MalformedResponse("empty response".to_owned()))?;
    let status = parse_status_line(status_line)?;

    let mut headers: Vec<(&str, &str)> = Vec::new();
    for line in lines {
        if line.is_empty() {
            break;
        }
        if line.starts_with(' ') || line.starts_with('\t') {
            return Err(WireError::MalformedResponse(format!(
                "obsolete header folding is not accepted: {}",
                display_value(line)
            )));
        }
        let (name, value) = line.split_once(':').ok_or_else(|| {
            WireError::MalformedResponse(format!("header without a colon: {}", display_value(line)))
        })?;
        if name.is_empty() || !name.bytes().all(is_token_byte) {
            return Err(WireError::MalformedResponse(format!(
                "invalid header name: {}",
                display_value(name)
            )));
        }
        if value.bytes().any(|byte| byte.is_ascii_control()) {
            return Err(WireError::MalformedResponse(format!(
                "control byte in header value: {}",
                display_value(value)
            )));
        }
        headers.push((name, value.trim_matches([' ', '\t'])));
    }

    if status != 101 {
        let reason = text
            .split("\r\n")
            .next()
            .and_then(|line| line.splitn(3, ' ').nth(2))
            .unwrap_or_default();
        return Err(WireError::UpgradeRejected {
            status,
            reason: display_value(reason),
        });
    }

    if !headers
        .iter()
        .any(|(name, value)| name.eq_ignore_ascii_case("upgrade") && has_token(value, "websocket"))
    {
        return Err(WireError::MissingHeader("`Upgrade: websocket`"));
    }
    if !headers
        .iter()
        .any(|(name, value)| name.eq_ignore_ascii_case("connection") && has_token(value, "upgrade"))
    {
        return Err(WireError::MissingHeader("`Connection: Upgrade`"));
    }
    let mut accept = headers
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case("sec-websocket-accept"))
        .map(|(_, value)| *value);
    let observed = accept
        .next()
        .ok_or(WireError::MissingHeader("`Sec-WebSocket-Accept`"))?;
    if accept.next().is_some() {
        return Err(WireError::DuplicateHeader("`Sec-WebSocket-Accept`"));
    }
    let expected = accept_for(request_key);
    if observed != expected {
        return Err(WireError::AcceptMismatch {
            expected,
            observed: display_value(observed),
        });
    }

    // This client offers neither extensions nor subprotocols, so a non-empty
    // negotiation here means the peer is answering a different handshake.
    for (name, value) in &headers {
        if name.eq_ignore_ascii_case("sec-websocket-extensions") && !value.is_empty() {
            return Err(WireError::Unnegotiated(
                "`Sec-WebSocket-Extensions`",
                display_value(value),
            ));
        }
        if name.eq_ignore_ascii_case("sec-websocket-protocol") && !value.is_empty() {
            return Err(WireError::Unnegotiated(
                "`Sec-WebSocket-Protocol`",
                display_value(value),
            ));
        }
    }
    Ok(())
}

fn parse_status_line(line: &str) -> Result<u16, WireError> {
    let mut parts = line.splitn(3, ' ');
    let version = parts
        .next()
        .ok_or_else(|| WireError::MalformedResponse("missing status line".to_owned()))?;
    if version != "HTTP/1.1" {
        return Err(WireError::MalformedResponse(format!(
            "expected an HTTP/1.1 status line, got {}",
            display_value(line)
        )));
    }
    let code = parts
        .next()
        .ok_or_else(|| WireError::MalformedResponse("missing status code".to_owned()))?;
    if code.len() != 3 || !code.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(WireError::MalformedResponse(format!(
            "invalid status code {}",
            display_value(code)
        )));
    }
    code.parse::<u16>().map_err(|_| {
        WireError::MalformedResponse(format!("invalid status code {}", display_value(code)))
    })
}

/// Whether `value` is a comma-separated list containing `token` (ASCII
/// case-insensitive), per RFC 9110 §5.6.1 field-value list rules.
fn has_token(value: &str, token: &str) -> bool {
    value.split(',').any(|candidate| {
        candidate
            .trim_matches([' ', '\t'])
            .eq_ignore_ascii_case(token)
    })
}

fn is_token_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte)
}

/// Bounded, lossy rendering of an untrusted header value for diagnostics.
fn display_value(value: &str) -> String {
    let value = value.trim();
    if value.len() <= MAX_DISPLAYED_VALUE_BYTES {
        return value.to_owned();
    }
    let mut end = MAX_DISPLAYED_VALUE_BYTES;
    while end > 0 && !value.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &value[..end])
}

/// Read the upgrade response header block, returning it together with every
/// byte that followed it.
///
/// The reader stops at the first `\r\n\r\n`, so bytes of the first CDP message
/// that arrived in the same read are handed back rather than dropped.
pub(crate) async fn read_upgrade_response<R>(
    reader: &mut R,
    limit: usize,
) -> Result<(Vec<u8>, Vec<u8>), WireError>
where
    R: AsyncRead + Unpin,
{
    let mut buffer: Vec<u8> = Vec::with_capacity(512);
    let mut chunk = [0u8; 4096];
    loop {
        let read = reader
            .read(&mut chunk)
            .await
            .map_err(|error| WireError::Io(error.to_string()))?;
        if read == 0 {
            return Err(WireError::ClosedDuringUpgrade);
        }
        buffer.extend_from_slice(&chunk[..read]);
        // The terminator can only straddle the boundary we just appended to.
        let search_from = buffer.len().saturating_sub(read + 3);
        if let Some(offset) = find_terminator(&buffer[search_from..]) {
            let split = search_from + offset + 4;
            let rest = buffer.split_off(split);
            return Ok((buffer, rest));
        }
        if buffer.len() > limit {
            return Err(WireError::HeaderTooLarge { limit });
        }
    }
}

fn find_terminator(haystack: &[u8]) -> Option<usize> {
    haystack.windows(4).position(|window| window == b"\r\n\r\n")
}

/// Replay bytes that were read during the handshake before the socket.
///
/// The upgrade response and the first CDP message commonly arrive in one TCP
/// segment; `fastwebsockets` must see those bytes as the head of the stream or
/// the connection loses its first message (and desynchronizes framing).
pub(crate) struct PrefixedReader<R> {
    prefix: Vec<u8>,
    position: usize,
    inner: R,
}

impl<R> PrefixedReader<R> {
    pub(crate) fn new(prefix: Vec<u8>, inner: R) -> Self {
        Self {
            prefix,
            position: 0,
            inner,
        }
    }

    /// Bytes of the prefix not yet handed to the frame reader.
    #[cfg(test)]
    pub(crate) fn pending_prefix(&self) -> usize {
        self.prefix.len() - self.position
    }
}

impl<R: AsyncRead + Unpin> AsyncRead for PrefixedReader<R> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut [u8],
    ) -> Poll<io::Result<usize>> {
        if self.position < self.prefix.len() && !buf.is_empty() {
            let available = &self.prefix[self.position..];
            let count = available.len().min(buf.len());
            buf[..count].copy_from_slice(&available[..count]);
            self.position += count;
            if self.position == self.prefix.len() {
                // The buffer is no longer needed once fully replayed.
                self.prefix = Vec::new();
                self.position = 0;
            }
            return Poll::Ready(Ok(count));
        }
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

/// FIPS 180-1 SHA-1.
///
/// The only consumer is the RFC 6455 accept digest, and the alternative would
/// be a new dependency for a 40-line, fully specified function that is pinned
/// by published test vectors. It is not used for anything security-sensitive:
/// the digest authenticates the *server's* handshake echo, and the connection
/// is a loopback DevTools socket.
pub(crate) fn sha1(input: &[u8]) -> [u8; 20] {
    let mut state: [u32; 5] = [
        0x6745_2301,
        0xEFCD_AB89,
        0x98BA_DCFE,
        0x1032_5476,
        0xC3D2_E1F0,
    ];
    let bit_length = (input.len() as u64).wrapping_mul(8);

    let mut block = [0u8; 64];
    let mut chunks = input.chunks_exact(64);
    for chunk in &mut chunks {
        block.copy_from_slice(chunk);
        compress(&mut state, &block);
    }
    let rest = chunks.remainder();
    block = [0u8; 64];
    block[..rest.len()].copy_from_slice(rest);
    block[rest.len()] = 0x80;
    if rest.len() >= 56 {
        compress(&mut state, &block);
        block = [0u8; 64];
    }
    block[56..].copy_from_slice(&bit_length.to_be_bytes());
    compress(&mut state, &block);

    let mut digest = [0u8; 20];
    for (index, word) in state.iter().enumerate() {
        digest[index * 4..index * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    digest
}

fn compress(state: &mut [u32; 5], block: &[u8; 64]) {
    let mut words = [0u32; 80];
    for (index, chunk) in block.as_chunks::<4>().0.iter().enumerate() {
        words[index] = u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
    }
    for index in 16..80 {
        words[index] =
            (words[index - 3] ^ words[index - 8] ^ words[index - 14] ^ words[index - 16])
                .rotate_left(1);
    }

    let [mut a, mut b, mut c, mut d, mut e] = *state;
    for (index, word) in words.iter().enumerate() {
        let (function, constant) = match index {
            0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999u32),
            20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
            40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
            _ => (b ^ c ^ d, 0xCA62_C1D6),
        };
        let temp = a
            .rotate_left(5)
            .wrapping_add(function)
            .wrapping_add(e)
            .wrapping_add(constant)
            .wrapping_add(*word);
        e = d;
        d = c;
        c = b.rotate_left(30);
        b = a;
        a = temp;
    }

    state[0] = state[0].wrapping_add(a);
    state[1] = state[1].wrapping_add(b);
    state[2] = state[2].wrapping_add(c);
    state[3] = state[3].wrapping_add(d);
    state[4] = state[4].wrapping_add(e);
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_lite::io::AsyncReadExt;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    fn valid_response(key: &str) -> Vec<u8> {
        format!(
            "HTTP/1.1 101 Switching Protocols\r\n\
             Upgrade: websocket\r\n\
             Connection: Upgrade\r\n\
             Sec-WebSocket-Accept: {}\r\n\
             \r\n",
            accept_for(key)
        )
        .into_bytes()
    }

    #[test]
    fn sha1_matches_fips_180_1_vectors() {
        assert_eq!(hex(&sha1(b"")), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        assert_eq!(
            hex(&sha1(b"abc")),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        assert_eq!(
            hex(&sha1(
                b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"
            )),
            "84983e441c3bd26ebaae4aa1f95129e5e54670f1"
        );
        // Padding boundaries: 55 (fits), 56 (forces a second block), 63 and
        // 64 (exact multiple plus padding), and the multi-block case above.
        assert_eq!(
            hex(&sha1(&[b'a'; 55])),
            "c1c8bbdc22796e28c0e15163d20899b65621d65a"
        );
        assert_eq!(
            hex(&sha1(&[b'a'; 56])),
            "c2db330f6083854c99d4b5bfb6e8f29f201be699"
        );
        assert_eq!(
            hex(&sha1(&[b'a'; 64])),
            "0098ba824b5c16427bd7a1122a5a442a25ec644d"
        );
        assert_eq!(
            hex(&sha1(&[b'a'; 119])),
            "ee971065aaa017e0632a8ca6c77bb3bf8b1dfc56"
        );
        let million = vec![b'a'; 1_000_000];
        assert_eq!(
            hex(&sha1(&million)),
            "34aa973cd4c4daa4f61eeb2bdbad27316534016f"
        );
    }

    #[test]
    fn accept_matches_the_rfc_6455_example() {
        // RFC 6455 §4.2.2.
        assert_eq!(
            accept_for("dGhlIHNhbXBsZSBub25jZQ=="),
            "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        );
    }

    #[test]
    fn generated_keys_are_sixteen_bytes_of_base64() {
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        let key = generate_key();
        let decoded = STANDARD.decode(&key).expect("key must be base64");
        assert_eq!(decoded.len(), 16);
        assert_ne!(generate_key(), key, "keys must not repeat");
    }

    #[test]
    fn endpoint_renders_ipv6_and_preserves_path_and_query() {
        let endpoint =
            endpoint_from_url("ws://[::1]:9222/devtools/page/ABC?x=1&y=%2F").expect("valid URL");
        assert_eq!(endpoint.authority, "[::1]:9222");
        assert_eq!(endpoint.request_target, "/devtools/page/ABC?x=1&y=%2F");
        assert_eq!(endpoint.host, "::1");
        assert_eq!(endpoint.port, 9222);

        let endpoint =
            endpoint_from_url("ws://127.0.0.1:9222/devtools/browser/abc").expect("valid URL");
        assert_eq!(endpoint.authority, "127.0.0.1:9222");
        assert_eq!(endpoint.host, "127.0.0.1");

        let request = String::from_utf8(upgrade_request(&endpoint, "key")).unwrap();
        assert!(request.starts_with("GET /devtools/browser/abc HTTP/1.1\r\n"));
        assert!(request.contains("\r\nHost: 127.0.0.1:9222\r\n"));
        assert!(request.ends_with("\r\n\r\n"));
        assert!(!request.contains("Origin:"));
        assert!(!request.contains("Sec-WebSocket-Extensions"));
        assert!(!request.contains("Sec-WebSocket-Protocol"));
    }

    #[test]
    fn endpoint_defaults_the_port_for_a_bare_ws_url() {
        let endpoint = endpoint_from_url("ws://localhost/").expect("valid URL");
        assert_eq!(endpoint.port, 80);
        assert_eq!(endpoint.authority, "localhost:80");
        assert_eq!(endpoint.request_target, "/");
    }

    #[test]
    fn endpoint_rejects_everything_it_cannot_speak() {
        assert!(matches!(
            endpoint_from_url("wss://127.0.0.1:9222/x"),
            Err(WireError::UnsupportedScheme(scheme)) if scheme == "wss"
        ));
        assert!(matches!(
            endpoint_from_url("http://127.0.0.1:9222/x"),
            Err(WireError::UnsupportedScheme(_))
        ));
        assert!(matches!(
            endpoint_from_url("ws://user:pass@127.0.0.1:9222/x"),
            Err(WireError::BadUrl(_))
        ));
        assert!(matches!(
            endpoint_from_url("ws://127.0.0.1:9222/x#frag"),
            Err(WireError::BadUrl(_))
        ));
        assert!(matches!(
            endpoint_from_url("not a url"),
            Err(WireError::BadUrl(_))
        ));
    }

    #[test]
    fn a_valid_response_is_accepted() {
        let key = generate_key();
        validate_upgrade_response(&valid_response(&key), &key).expect("well-formed 101");
    }

    #[test]
    fn header_names_and_tokens_are_matched_case_insensitively() {
        let key = generate_key();
        let response = format!(
            "HTTP/1.1 101 Switching Protocols\r\n\
             upgrade: WebSocket\r\n\
             CONNECTION: keep-alive, Upgrade\r\n\
             sec-websocket-accept: {}\r\n\
             \r\n",
            accept_for(&key)
        );
        validate_upgrade_response(response.as_bytes(), &key).expect("case-insensitive tokens");
    }

    #[test]
    fn a_mismatched_accept_digest_is_rejected() {
        let response = valid_response(&generate_key());
        let error = validate_upgrade_response(&response, &generate_key())
            .expect_err("digest must be checked against this client's key");
        assert!(
            matches!(error, WireError::AcceptMismatch { .. }),
            "{error:?}"
        );
    }

    #[test]
    fn a_non_101_status_is_rejected_with_its_code_and_reason() {
        let response = b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n";
        let error = validate_upgrade_response(response, "key").expect_err("404 is not an upgrade");
        assert_eq!(
            error,
            WireError::UpgradeRejected {
                status: 404,
                reason: "Not Found".to_owned()
            }
        );
        assert!(error.to_string().contains("404"));

        let ok_body = b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n";
        assert!(matches!(
            validate_upgrade_response(ok_body, "key"),
            Err(WireError::UpgradeRejected { status: 200, .. })
        ));
    }

    #[test]
    fn malformed_status_lines_and_versions_are_rejected() {
        for response in [
            &b"HTTP/1.0 101 Switching Protocols\r\n\r\n"[..],
            &b"HTTP/1.1 10 Switching Protocols\r\n\r\n"[..],
            &b"HTTP/1.1 1o1 Switching Protocols\r\n\r\n"[..],
            &b"garbage\r\n\r\n"[..],
        ] {
            let error = validate_upgrade_response(response, "key")
                .expect_err("malformed status lines must fail");
            assert!(
                matches!(error, WireError::MalformedResponse(_)),
                "{response:?} -> {error:?}"
            );
        }
    }

    #[test]
    fn missing_and_duplicated_required_headers_are_rejected() {
        let key = "key";
        let without_upgrade = format!(
            "HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
            accept_for(key)
        );
        assert!(matches!(
            validate_upgrade_response(without_upgrade.as_bytes(), key),
            Err(WireError::MissingHeader(_))
        ));

        let without_connection = format!(
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nSec-WebSocket-Accept: {}\r\n\r\n",
            accept_for(key)
        );
        assert!(matches!(
            validate_upgrade_response(without_connection.as_bytes(), key),
            Err(WireError::MissingHeader(_))
        ));

        let without_accept =
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n";
        assert!(matches!(
            validate_upgrade_response(without_accept.as_bytes(), key),
            Err(WireError::MissingHeader(_))
        ));

        let duplicate_accept = format!(
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
             Sec-WebSocket-Accept: {accept}\r\nSec-WebSocket-Accept: {accept}\r\n\r\n",
            accept = accept_for(key)
        );
        assert!(matches!(
            validate_upgrade_response(duplicate_accept.as_bytes(), key),
            Err(WireError::DuplicateHeader(_))
        ));
    }

    #[test]
    fn wrong_upgrade_tokens_are_rejected() {
        let key = "key";
        let response = format!(
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: h2c\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
            accept_for(key)
        );
        assert!(matches!(
            validate_upgrade_response(response.as_bytes(), key),
            Err(WireError::MissingHeader(_))
        ));
    }

    #[test]
    fn negotiated_extensions_and_subprotocols_are_rejected() {
        let key = "key";
        let with_extension = format!(
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
             Sec-WebSocket-Accept: {}\r\nSec-WebSocket-Extensions: permessage-deflate\r\n\r\n",
            accept_for(key)
        );
        assert!(matches!(
            validate_upgrade_response(with_extension.as_bytes(), key),
            Err(WireError::Unnegotiated("`Sec-WebSocket-Extensions`", _))
        ));

        let with_protocol = format!(
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
             Sec-WebSocket-Accept: {}\r\nSec-WebSocket-Protocol: chat\r\n\r\n",
            accept_for(key)
        );
        assert!(matches!(
            validate_upgrade_response(with_protocol.as_bytes(), key),
            Err(WireError::Unnegotiated("`Sec-WebSocket-Protocol`", _))
        ));

        // An empty negotiation value is what a server sends when it agrees to
        // nothing; it is not a negotiation.
        let empty_extension = format!(
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
             Sec-WebSocket-Accept: {}\r\nSec-WebSocket-Extensions: \r\n\r\n",
            accept_for(key)
        );
        validate_upgrade_response(empty_extension.as_bytes(), key)
            .expect("an empty extension list negotiates nothing");
    }

    #[test]
    fn folded_and_unparsable_headers_are_rejected() {
        let key = "key";
        let folded = format!(
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\n Connection: Upgrade\r\n\
             Sec-WebSocket-Accept: {}\r\n\r\n",
            accept_for(key)
        );
        assert!(matches!(
            validate_upgrade_response(folded.as_bytes(), key),
            Err(WireError::MalformedResponse(_))
        ));

        let no_colon = format!(
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade websocket\r\nSec-WebSocket-Accept: {}\r\n\r\n",
            accept_for(key)
        );
        assert!(matches!(
            validate_upgrade_response(no_colon.as_bytes(), key),
            Err(WireError::MalformedResponse(_))
        ));

        let bad_name = format!(
            "HTTP/1.1 101 Switching Protocols\r\nUp grade: websocket\r\nSec-WebSocket-Accept: {}\r\n\r\n",
            accept_for(key)
        );
        assert!(matches!(
            validate_upgrade_response(bad_name.as_bytes(), key),
            Err(WireError::MalformedResponse(_))
        ));
    }

    async fn read_from(chunks: &[&[u8]]) -> Result<(Vec<u8>, Vec<u8>), WireError> {
        let mut reader = futures_lite::io::Cursor::new(chunks.concat());
        read_upgrade_response(&mut reader, MAX_UPGRADE_HEADER_BYTES).await
    }

    #[test]
    fn a_response_and_the_first_message_in_one_read_are_split() {
        let key = generate_key();
        let mut bytes = valid_response(&key);
        let first_message = br#"{"id":1,"result":{}}"#;
        bytes.extend_from_slice(first_message);

        let (header, rest) = async_io::block_on(read_from(&[&bytes])).expect("complete response");
        validate_upgrade_response(&header, &key).expect("header block validates");
        assert_eq!(rest, first_message);
    }

    #[test]
    fn a_terminator_split_across_reads_is_still_found() {
        let key = generate_key();
        let response = valid_response(&key);
        let (head, tail) = response.split_at(response.len() - 2);
        let (header, rest) =
            async_io::block_on(read_from(&[head, tail])).expect("complete response");
        assert_eq!(header, response);
        assert!(rest.is_empty());
    }

    #[test]
    fn an_unterminated_response_is_bounded() {
        // One byte past the limit, delivered in read-sized pieces: without the
        // bound the reader would keep accumulating until the peer stopped.
        let bytes = vec![b'x'; MAX_UPGRADE_HEADER_BYTES + 1];
        let (first, rest) = bytes.split_at(4096);
        let (second, rest) = rest.split_at(4096);
        let (third, last) = rest.split_at(4096);
        let error = async_io::block_on(read_from(&[first, second, third, last]))
            .expect_err("an unbounded header block must fail");
        assert!(
            matches!(
                error,
                WireError::HeaderTooLarge {
                    limit: MAX_UPGRADE_HEADER_BYTES
                }
            ),
            "{error:?}"
        );
    }

    #[test]
    fn a_closed_connection_during_the_upgrade_is_reported() {
        let error = async_io::block_on(read_from(&[b"HTTP/1.1 101 Swit"]))
            .expect_err("EOF before the terminator must fail");
        assert_eq!(error, WireError::ClosedDuringUpgrade);
    }

    #[test]
    fn the_prefixed_reader_replays_every_byte_before_the_socket() {
        async_io::block_on(async {
            let socket = futures_lite::io::Cursor::new(b"socket bytes".to_vec());
            let mut reader = PrefixedReader::new(b"prefix ".to_vec(), socket);
            let mut collected = Vec::new();
            let mut chunk = [0u8; 3];
            loop {
                let read = reader.read(&mut chunk).await.expect("read");
                if read == 0 {
                    break;
                }
                collected.extend_from_slice(&chunk[..read]);
            }
            assert_eq!(collected, b"prefix socket bytes");
            assert_eq!(reader.pending_prefix(), 0);
        });
    }

    #[test]
    fn the_prefixed_reader_yields_the_prefix_in_the_requested_sizes() {
        async_io::block_on(async {
            let socket = futures_lite::io::Cursor::new(Vec::new());
            let mut reader = PrefixedReader::new(b"abcd".to_vec(), socket);
            let mut chunk = [0u8; 2];
            reader.read_exact(&mut chunk).await.expect("first two");
            assert_eq!(&chunk, b"ab");
            assert_eq!(reader.pending_prefix(), 2);
            let mut rest = [0u8; 4];
            let read = reader.read(&mut rest).await.expect("remaining");
            assert_eq!(&rest[..read], b"cd");
            assert_eq!(reader.read(&mut rest).await.expect("eof"), 0);
        });
    }

    #[test]
    fn deadlines_never_restart_and_report_exhaustion() {
        let deadline = Deadline::after(Duration::from_millis(50));
        assert!(deadline.remaining().is_some());
        let expired = Deadline::after(Duration::ZERO);
        assert!(expired.remaining().is_none());
        assert_eq!(
            async_io::block_on(expired.run(async { 1 })),
            Err(DeadlineExpired)
        );
        assert_eq!(async_io::block_on(deadline.run(async { 1 })), Ok(1));
    }
}
