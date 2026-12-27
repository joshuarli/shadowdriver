use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::runtime;
use rustc_hash::{FxHashMap, FxHashSet};

use http_body_util::BodyExt;
use hyper::Method;
use hyper::Request;

use crate::auth::BrowserCookieSource;
use crate::config::{
    ASSET_BACKOFF_CAP, BACKOFF_EXPONENT_CAP, RATE_LIMIT_INITIAL_BACKOFF, RATE_LIMIT_MAX_BACKOFF,
};
use crate::http::{HttpClient, RequestBody};
use shadowdriver::{ResponseHeader, ResponseMetadata};

/// Per-host setback state shared across all asset workers.
/// When one worker gets a 429 or a TCP Connect error, all workers
/// back off from that host.
struct HostRateState {
    next_allowed: runtime::time::Instant,
    consecutive_setbacks: u32,
}

/// Downloader fetches asset bytes over plain HTTP. It is separate from the
/// browser pool: assets are public bytes that rarely need a real browser, so a
/// fast HTTP client keeps the crawl cheap.
///
/// Per-host connection gating prevents thundering-herd TCP connection
/// refusals when many asset workers target the same host. Each host gets a
/// semaphore that limits concurrent in-flight requests; workers queue rather
/// than opening connections the server will refuse.
pub struct Downloader {
    client: HttpClient,
    user_agent: String,
    pub(crate) max_bytes: u64,
    min_bytes: u64,
    timeout: Duration,
    host_rates: Mutex<FxHashMap<String, HostRateState>>,
    /// Banned hosts are skipped immediately for the rest of the session.
    banned_hosts: Mutex<FxHashSet<String>>,
    /// When true, HTTPS is disabled — all requests use plain HTTP.
    http_only: bool,
    /// Number of consecutive setbacks before a host is banned (0 = never).
    ban_threshold: u32,
    max_per_host: usize,
    per_host_slots: Mutex<FxHashMap<String, Arc<runtime::sync::Semaphore>>>,
    /// Cached HEAD responses to avoid redundant pre-flight requests.
    head_cache: Mutex<FxHashMap<String, HeadCacheEntry>>,
    /// Hosts whose negotiated HTTP protocol has already been logged.
    protocol_seen: Mutex<FxHashSet<String>>,
    auth_cookies: Option<Arc<BrowserCookieSource>>,
    auth_host: String,
}

/// Cached result of a HEAD request.
#[derive(Debug, Clone)]
struct HeadCacheEntry {
    status: u16,
    content_length: Option<u64>,
}

/// Body of a downloaded asset — either in memory (CSS, small files) or
/// streamed to a temp file (non-CSS above a trivial size).
#[derive(Debug)]
pub enum AssetBody {
    Memory(Vec<u8>),
    File(PathBuf),
}

/// A downloaded asset.
#[derive(Debug)]
pub struct AssetResult {
    pub body: AssetBody,
    pub content_type: String,
    pub is_css: bool,
    pub metadata: ResponseMetadata,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetworkErrorKind {
    BuildRequest,
    Connect,
    Read,
    Write,
    Other,
}

impl std::fmt::Display for NetworkErrorKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = match self {
            NetworkErrorKind::BuildRequest => "build-request",
            NetworkErrorKind::Connect => "connect",
            NetworkErrorKind::Read => "read",
            NetworkErrorKind::Write => "write",
            NetworkErrorKind::Other => "other",
        };
        f.write_str(s)
    }
}

/// ErrTooLarge reports that an asset exceeds the size cap and was skipped
/// without being saved.
#[derive(Debug)]
pub struct ErrTooLarge;

impl std::fmt::Display for ErrTooLarge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "asset too large")
    }
}

/// StatusError wraps an HTTP status code and optionally the Retry-After header.
#[derive(Debug)]
pub struct StatusError {
    pub code: u16,
    pub retry_after: Option<Duration>,
}

impl std::fmt::Display for StatusError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "HTTP {}", self.code)
    }
}

#[derive(Debug)]
pub enum DownloadError {
    Http(StatusError),
    TooLarge,
    TooSmall,
    Network {
        kind: NetworkErrorKind,
        message: String,
    },
    Timeout,
    /// The host has been banned after repeated failures this session.
    HostBanned,
}

impl std::fmt::Display for DownloadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DownloadError::Http(s) => write!(f, "{s}"),
            DownloadError::TooLarge => write!(f, "asset too large"),
            DownloadError::TooSmall => write!(f, "asset too small"),
            DownloadError::Network { kind, message } => write!(f, "network {kind}: {message}"),
            DownloadError::Timeout => write!(f, "timeout"),
            DownloadError::HostBanned => write!(f, "host banned"),
        }
    }
}

impl std::error::Error for DownloadError {}

impl Downloader {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        user_agent: &str,
        timeout: Duration,
        max_bytes: u64,
        min_bytes: u64,
        ban_threshold: u32,
        max_per_host: usize,
        http_only: bool,
        auth_cookies: Option<Arc<BrowserCookieSource>>,
        auth_host: &str,
    ) -> Self {
        let client = HttpClient::new(timeout);

        Downloader {
            client,
            user_agent: user_agent.to_string(),
            max_bytes,
            min_bytes,
            timeout,
            host_rates: Mutex::new(FxHashMap::default()),
            banned_hosts: Mutex::new(FxHashSet::default()),
            http_only,
            ban_threshold,
            max_per_host,
            per_host_slots: Mutex::new(FxHashMap::default()),
            head_cache: Mutex::new(FxHashMap::default()),
            protocol_seen: Mutex::new(FxHashSet::default()),
            auth_cookies,
            auth_host: auth_host.to_string(),
        }
    }

    async fn cookie_header(&self, url: &url::Url) -> Option<String> {
        let auth = self.auth_cookies.as_ref()?;
        auth.header_for(url.as_str(), &self.auth_host).await
    }

    /// get fetches an asset with a single attempt (retries are handled
    /// asynchronously by the caller so the worker is never blocked on backoff).
    ///
    /// On TCP Connect errors and HTTP 429/503 responses, the shared per-host
    /// setback gate is activated so all workers back off from that host.
    ///
    /// When `skip_head` is true the HEAD pre-flight is skipped. Callers
    /// should set this for retried assets where the URL is already known to
    /// exist and the extra round-trip is pure overhead.
    pub async fn get(
        &self,
        url: &url::Url,
        referer: &str,
        skip_head: bool,
    ) -> Result<AssetResult, DownloadError> {
        // If the host has been banned after repeated failures, skip immediately.
        if self.ban_threshold > 0 {
            let host = url.host_str().unwrap_or("");
            let banned = self.banned_hosts.lock().unwrap();
            if banned.contains(host) {
                return Err(DownloadError::HostBanned);
            }
        }

        // HEAD pre-check: skip assets below the minimum byte threshold.
        // Skipped for retried assets — the URL was already validated on the
        // first attempt and the extra round-trip adds latency with no benefit.
        if !skip_head
            && self.min_bytes > 0
            && let Ok(Some(cl)) = self.head_content_length(url).await
            && cl < self.min_bytes
        {
            return Err(DownloadError::TooSmall);
        }

        // Honour the shared per-host setback gate before opening a connection.
        self.wait_host_gate(url).await;

        // When http_only is set, downgrade https→http and skip the HTTPS probe.
        let url = if self.http_only && url.scheme() == "https" {
            match downgrade_to_http(url) {
                Some(u) => u,
                None => url.clone(),
            }
        } else {
            url.clone()
        };

        // For HTTP URLs, try HTTPS first — most modern servers listen on 443
        // while port 80 is often firewalled or redirect-only. If the HTTPS
        // probe succeeds we skip the HTTP attempt entirely.
        // Skip this optimisation in http_only mode.
        if !self.http_only && url.scheme() == "http" {
            let s = url.as_str().replacen("http://", "https://", 1);
            if let Ok(https_url) = s.parse::<url::Url>() {
                match self.try_fetch(&https_url, referer).await {
                    Ok(r) => {
                        self.record_host_success(&url);
                        return Ok(r);
                    }
                    Err(_) => {
                        // HTTPS probe failed — fall through to HTTP.
                        // Don't record a setback: "no TLS" is not a
                        // rate-limiting or overload signal from the server.
                    }
                }
            }
        }

        match self.try_fetch(&url, referer).await {
            Ok(r) => {
                self.record_host_success(&url);
                Ok(r)
            }
            Err(e) => {
                // HTTP 429 and 503 trigger the shared per-host rate-limit gate.
                if let DownloadError::Http(ref s) = e
                    && (s.code == 429 || s.code == 503)
                {
                    self.record_host_setback(&url, s.retry_after);
                }

                Err(e)
            }
        }
    }

    /// Block until the host's rate-limit window has passed.
    async fn wait_host_gate(&self, url: &url::Url) {
        let host = url.host_str().unwrap_or("");
        let until = {
            let map = self.host_rates.lock().unwrap();
            map.get(host).map(|s| s.next_allowed)
        };
        if let Some(until) = until {
            let now = runtime::time::Instant::now();
            if now < until {
                // Jitter to spread concurrent wake-ups.
                let jitter = Duration::from_secs_f64(
                    fastrand::f64() * until.duration_since(now).as_secs_f64().min(5.0),
                );
                runtime::time::sleep_until(until + jitter).await;
            }
        }
    }

    /// Record a setback (429, 503, or TCP Connect error) from this host
    /// so all workers back off. When consecutive setbacks reach the ban
    /// threshold, the host is banned for the rest of the session.
    fn record_host_setback(&self, url: &url::Url, retry_after: Option<Duration>) {
        let host = url.host_str().unwrap_or("").to_string();

        // Check/update host rate state.
        let should_ban = {
            let mut map = self.host_rates.lock().unwrap();
            let state = map.entry(host.clone()).or_insert(HostRateState {
                next_allowed: runtime::time::Instant::now(),
                consecutive_setbacks: 0,
            });
            state.consecutive_setbacks += 1;

            let ban = self.ban_threshold > 0 && state.consecutive_setbacks >= self.ban_threshold;
            if ban {
                map.remove(&host);
            } else {
                // Respect Retry-After if the server provides it, otherwise use
                // exponential growth starting at RATE_LIMIT_INITIAL_BACKOFF,
                // capped at RATE_LIMIT_MAX_BACKOFF.
                let base = retry_after.unwrap_or(RATE_LIMIT_INITIAL_BACKOFF);
                let multiplier = 1u32 << (state.consecutive_setbacks - 1).min(BACKOFF_EXPONENT_CAP);
                let delay = base.saturating_mul(multiplier).min(RATE_LIMIT_MAX_BACKOFF);
                state.next_allowed = runtime::time::Instant::now() + delay;
            }
            ban
        };

        if should_ban {
            tracing::warn!(
                target: "cloner::progress",
                "  ✗  host banned: {host} after {n} consecutive failures",
                n = self.ban_threshold,
            );
            let mut banned = self.banned_hosts.lock().unwrap();
            banned.insert(host);
        }
    }

    /// Ease the host rate limit on a successful request.
    fn record_host_success(&self, url: &url::Url) {
        let host = url.host_str().unwrap_or("");
        let mut map = self.host_rates.lock().unwrap();
        if let Some(state) = map.get_mut(host) {
            state.consecutive_setbacks = state.consecutive_setbacks.saturating_sub(1);
            if state.consecutive_setbacks == 0 {
                map.remove(host);
            }
        }
    }

    /// head sends a single HEAD request and returns the HTTP status code.
    /// No retries, no body — a cheap pre-flight to check if a URL exists.
    /// Results are cached so the same URL is never HEADed twice in a session.
    pub async fn head(&self, url: &url::Url) -> Result<u16, DownloadError> {
        self.head_with_timeout(url, self.timeout).await
    }

    /// Like [`Self::head`], but uses a separate socket timeout for callers
    /// that need a best-effort probe before doing more reliable work.
    pub async fn head_with_timeout(
        &self,
        url: &url::Url,
        timeout: Duration,
    ) -> Result<u16, DownloadError> {
        let key = url.as_str().to_string();
        if let Some(entry) = self.cached_head(&key) {
            return Ok(entry.status);
        }
        // Downgrade https→http when http_only is set.
        let url = if self.http_only && url.scheme() == "https" {
            downgrade_to_http(url).unwrap_or_else(|| url.clone())
        } else {
            url.clone()
        };
        let client = HttpClient::new(timeout);
        let status = runtime::time::timeout(timeout, self.head_inner(&client, &url))
            .await
            .map_err(|_| DownloadError::Timeout)??;
        self.store_head(key, status, None);
        Ok(status)
    }

    async fn head_inner(&self, client: &HttpClient, url: &url::Url) -> Result<u16, DownloadError> {
        let resp = self.head_request(client, url).await?;
        Ok(resp.status().as_u16())
    }

    /// Issue a HEAD request and return the Content-Length header value, if present.
    /// Returns None when Content-Length is absent, and Err when the HEAD fails.
    /// Results are cached so the same URL is never HEADed twice in a session.
    async fn head_content_length(&self, url: &url::Url) -> Result<Option<u64>, DownloadError> {
        let key = url.as_str().to_string();
        if let Some(entry) = self.cached_head(&key) {
            return Ok(entry.content_length);
        }
        let url = if self.http_only && url.scheme() == "https" {
            downgrade_to_http(url).unwrap_or_else(|| url.clone())
        } else {
            url.clone()
        };
        let (status, cl) = runtime::time::timeout(self.timeout, async {
            let resp = self.head_request(&self.client, &url).await?;
            let status = resp.status().as_u16();
            let cl = resp
                .headers()
                .get("content-length")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.parse().ok());
            Ok::<_, DownloadError>((status, cl))
        })
        .await
        .map_err(|_| DownloadError::Timeout)??;
        self.store_head(key, status, cl);
        Ok(cl)
    }

    fn cached_head(&self, key: &str) -> Option<HeadCacheEntry> {
        self.head_cache.lock().unwrap().get(key).cloned()
    }

    fn store_head(&self, key: String, status: u16, content_length: Option<u64>) {
        self.head_cache.lock().unwrap().insert(
            key,
            HeadCacheEntry {
                status,
                content_length,
            },
        );
    }

    async fn head_request(
        &self,
        client: &HttpClient,
        url: &url::Url,
    ) -> Result<hyper::Response<hyper::body::Incoming>, DownloadError> {
        let mut builder = Request::builder()
            .method(Method::HEAD)
            .uri(url.as_str())
            .header("User-Agent", &self.user_agent);
        if let Some(cookie) = self.cookie_header(url).await {
            builder = builder.header("Cookie", cookie);
        }
        let req = builder.body(RequestBody::new()).map_err(|e| {
            network_error(
                NetworkErrorKind::BuildRequest,
                format!("build HEAD request: {e}"),
            )
        })?;

        client.request(req).await.map_err(|e| {
            let kind = if e.is_connect() {
                NetworkErrorKind::Connect
            } else {
                NetworkErrorKind::Other
            };
            network_error(kind, format!("HEAD send: {e}"))
        })
    }

    async fn try_fetch(&self, url: &url::Url, referer: &str) -> Result<AssetResult, DownloadError> {
        let host = url.host_str().unwrap_or("");
        let sem = {
            let mut map = self.per_host_slots.lock().unwrap();
            map.entry(host.to_string())
                .or_insert_with(|| Arc::new(runtime::sync::Semaphore::new(self.max_per_host)))
                .clone()
        };
        // Block until a per-host connection slot is free. This prevents
        // thundering-herd TCP connection refusals when many asset workers
        // target the same host simultaneously.
        let _permit = sem.acquire_owned().await.expect("semaphore never closed");

        runtime::time::timeout(self.timeout, self.try_fetch_inner(url, referer))
            .await
            .map_err(|_| DownloadError::Timeout)?
    }

    async fn try_fetch_inner(
        &self,
        url: &url::Url,
        referer: &str,
    ) -> Result<AssetResult, DownloadError> {
        let url_str = url.as_str();
        let mut builder = Request::builder()
            .uri(url_str)
            .header("User-Agent", &self.user_agent)
            .header("Referer", referer);
        if let Some(cookie) = self.cookie_header(url).await {
            builder = builder.header("Cookie", cookie);
        }
        let req = builder.body(RequestBody::new()).map_err(|e| {
            network_error(
                NetworkErrorKind::BuildRequest,
                format!("build request: {e}"),
            )
        })?;

        let resp = self.client.request(req).await.map_err(|e| {
            let kind = if e.is_connect() {
                NetworkErrorKind::Connect
            } else {
                NetworkErrorKind::Other
            };
            network_error(kind, format!("send: {e}"))
        })?;

        let status = resp.status().as_u16();

        // Log the negotiated HTTP protocol once per host so operators
        // can see whether HTTP/2 ALPN negotiation is working in practice.
        let host = url.host_str().unwrap_or("");
        {
            let mut seen = self.protocol_seen.lock().unwrap();
            if seen.insert(host.to_string()) {
                let version = resp.version();
                let label = if version == hyper::Version::HTTP_2 {
                    "HTTP/2"
                } else if version == hyper::Version::HTTP_3 {
                    "HTTP/3"
                } else if version == hyper::Version::HTTP_11 {
                    "HTTP/1.1"
                } else if version == hyper::Version::HTTP_10 {
                    "HTTP/1.0"
                } else {
                    "HTTP/?"
                };
                tracing::info!(
                    target: "cloner::conn",
                    host = %host,
                    version = %label,
                    "HTTP fallback protocol",
                );
            }
        }

        let ct = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        let metadata = ResponseMetadata {
            status,
            headers: resp
                .headers()
                .iter()
                .filter_map(|(name, value)| {
                    Some(ResponseHeader {
                        name: name.as_str().to_string(),
                        value: value.to_str().ok()?.to_string(),
                    })
                })
                .collect(),
        };

        // Pre-check Content-Length against max_bytes.
        if self.max_bytes > 0
            && let Some(cl) = resp.headers().get("content-length")
            && let Ok(cl) = cl.to_str().unwrap_or("0").parse::<u64>()
            && cl > self.max_bytes
        {
            return Err(DownloadError::TooLarge);
        }

        // Parse Retry-After for rate-limit and server-overload responses.
        let retry_after = if status == 429 || status == 503 {
            parse_retry_after(resp.headers())
        } else {
            None
        };

        // Check for transient HTTP errors before reading body.
        if matches!(status, 403 | 429 | 408 | 425) || status >= 500 {
            return Err(DownloadError::Http(StatusError {
                code: status,
                retry_after,
            }));
        }

        if status >= 400 {
            return Err(DownloadError::Http(StatusError {
                code: status,
                retry_after: None,
            }));
        }

        let is_css = is_css_response(&ct, url);

        // For non-CSS assets, stream to a temp file to avoid buffering
        // large bodies in memory. CSS is always buffered for rewriting.
        let body = if !is_css && self.max_bytes > 0 {
            stream_to_file(resp, self.max_bytes).await?
        } else {
            let bytes = if self.max_bytes > 0 {
                let limit = self.max_bytes as usize;
                let mut buf = Vec::with_capacity(limit.min(65536));
                let mut stream = resp.into_body().into_data_stream();

                use futures_lite::StreamExt;
                while let Some(chunk) = stream.next().await {
                    let chunk =
                        chunk.map_err(|e| network_error(NetworkErrorKind::Read, e.to_string()))?;
                    if buf.len() + chunk.len() > limit {
                        return Err(DownloadError::TooLarge);
                    }
                    buf.extend_from_slice(&chunk);
                }
                buf
            } else {
                resp.into_body()
                    .collect()
                    .await
                    .map_err(|e| network_error(NetworkErrorKind::Read, e.to_string()))?
                    .to_bytes()
                    .to_vec()
            };

            // Check for HTML error pages masquerading as 200.
            if looks_like_html_error_page(&bytes, &ct) {
                return Err(DownloadError::Http(StatusError {
                    code: 429,
                    retry_after: None,
                }));
            }

            AssetBody::Memory(bytes)
        };

        Ok(AssetResult {
            body,
            content_type: ct,
            is_css,
            metadata,
        })
    }
}

/// Stream a non-CSS response body to a temp file, enforcing the size cap.
/// On success returns the path; on oversize deletes the temp file and errors.
async fn stream_to_file(
    resp: hyper::Response<hyper::body::Incoming>,
    max_bytes: u64,
) -> Result<AssetBody, DownloadError> {
    use futures_lite::StreamExt;

    let limit = max_bytes as usize;
    let tmp = std::env::temp_dir().join(format!("grab-dl-{}", fastrand::u64(..)));
    let mut file = std::fs::File::create(&tmp)
        .map_err(|e| network_error(NetworkErrorKind::Write, format!("create temp file: {e}")))?;
    let mut total: usize = 0;
    let mut stream = resp.into_body().into_data_stream();

    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| network_error(NetworkErrorKind::Read, e.to_string()))?;
        if total + chunk.len() > limit {
            let _ = std::fs::remove_file(&tmp);
            return Err(DownloadError::TooLarge);
        }
        file.write_all(&chunk)
            .map_err(|e| network_error(NetworkErrorKind::Write, format!("write temp file: {e}")))?;
        total += chunk.len();
    }

    // Check for HTML error pages by reading the first bytes.
    let head = std::fs::read(&tmp).unwrap_or_default();
    if looks_like_html_error_page(&head, "") {
        let _ = std::fs::remove_file(&tmp);
        return Err(DownloadError::Http(StatusError {
            code: 429,
            retry_after: None,
        }));
    }

    Ok(AssetBody::File(tmp))
}

/// Exponential backoff with jitter. Attempt 1 = 1s, 2 = 2s, 3 = 4s, ...
/// capped at ASSET_BACKOFF_CAP, with ±25% jitter.
pub fn backoff(attempt: u32) -> Duration {
    let mut d = Duration::from_secs(1u64 << (attempt.saturating_sub(1)).min(BACKOFF_EXPONENT_CAP));
    if d > ASSET_BACKOFF_CAP {
        d = ASSET_BACKOFF_CAP;
    }
    let jit = fastrand::f64() * d.as_secs_f64() * 0.5;
    if fastrand::bool() {
        d += Duration::from_secs_f64(jit);
    } else {
        d -= Duration::from_secs_f64(jit);
    }
    d
}

pub fn is_transient(err: &DownloadError) -> bool {
    match err {
        DownloadError::Http(s) => matches!(s.code, 403 | 429 | 408 | 425) || s.code >= 500,
        DownloadError::Network { .. } => true,
        DownloadError::Timeout => true,
        DownloadError::TooLarge | DownloadError::TooSmall | DownloadError::HostBanned => false,
    }
}

fn network_error(kind: NetworkErrorKind, message: impl Into<String>) -> DownloadError {
    DownloadError::Network {
        kind,
        message: message.into(),
    }
}

fn parse_retry_after(headers: &hyper::HeaderMap) -> Option<Duration> {
    let val = headers.get("retry-after")?;
    let s = val.to_str().ok()?.trim();
    // Try integer seconds first: "Retry-After: 120"
    // This is the most common form and is sufficient; HTTP-date
    // parsing would require a date library so we skip it and
    // fall back to the exponential default.
    s.parse::<u64>().ok().map(Duration::from_secs)
}

/// Detect HTML error pages served as 200 for CSS/JS/assets.
fn looks_like_html_error_page(body: &[u8], content_type: &str) -> bool {
    if is_html_ct(content_type) {
        return false;
    }
    // Non-HTML content type but the first non-whitespace looks like <html
    let start = body.iter().position(|&b| !b.is_ascii_whitespace());
    if let Some(i) = start
        && body[i..].len() >= 5
        && (body[i..].starts_with(b"<html")
            || body[i..].starts_with(b"<HTML")
            || body[i..].starts_with(b"<!DOC"))
    {
        return true;
    }
    false
}

fn is_html_ct(ct: &str) -> bool {
    ct.starts_with("text/html") || ct.starts_with("application/xhtml")
}

/// Downgrade an https:// URL to http://. Returns None when the URL has no
/// host or the scheme replacement would produce an invalid URL.
fn downgrade_to_http(url: &url::Url) -> Option<url::Url> {
    if url.scheme() != "https" {
        return Some(url.clone());
    }
    let s = url.as_str().replacen("https://", "http://", 1);
    s.parse().ok()
}

fn is_css_response(content_type: &str, url: &url::Url) -> bool {
    if content_type.starts_with("text/css") {
        return true;
    }
    if let Some(seg) = url.path().rsplit('/').next()
        && seg.ends_with(".css")
    {
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_backoff_range() {
        let d = backoff(1);
        let secs = d.as_secs_f64();
        // Should be roughly 1s ± 50%
        assert!((0.5..=1.5).contains(&secs), "got {secs}");

        let d = backoff(3);
        let secs = d.as_secs_f64();
        // Should be roughly 4s ± 50%
        assert!((2.0..=6.0).contains(&secs), "got {secs}");
    }

    #[test]
    fn test_backoff_capped() {
        let d = backoff(30);
        // Should be capped at 300s ± 50%
        assert!(d.as_secs_f64() <= 450.0);
    }

    #[test]
    fn test_looks_like_html_error_page() {
        assert!(looks_like_html_error_page(
            b" \n <html><body>404</body></html>",
            "text/css"
        ));
        assert!(!looks_like_html_error_page(
            b"body { color: red; }",
            "text/css"
        ));
    }
}
