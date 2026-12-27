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
use crate::http::{HttpClient, HttpError, RequestBody};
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
    collected_cache: Mutex<FxHashMap<String, CollectedAsset>>,
    auth_cookies: Option<Arc<BrowserCookieSource>>,
    auth_host: String,
}

#[derive(Debug, Clone)]
pub struct CollectedAsset {
    pub body: Vec<u8>,
    pub content_type: String,
    pub metadata: ResponseMetadata,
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
        assert!(
            max_per_host >= 1,
            "max_per_host must be at least 1; a zero-slot semaphore never admits a request"
        );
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
            collected_cache: Mutex::new(FxHashMap::default()),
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
        if !force_fallback(url) {
            if let Some(collected) = self.take_collected(url) {
                return Ok(collected_result(collected, url));
            }
        }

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

    pub fn remember_collected(
        &self,
        key: &str,
        body: Vec<u8>,
        content_type: &str,
        metadata: ResponseMetadata,
    ) {
        self.collected_cache.lock().unwrap().insert(
            key.to_string(),
            CollectedAsset {
                body,
                content_type: content_type.to_string(),
                metadata,
            },
        );
    }

    pub fn take_collected(&self, url: &url::Url) -> Option<CollectedAsset> {
        self.collected_cache
            .lock()
            .unwrap()
            .remove(&crate::urlx::key(url))
    }

    pub fn prune_collected<I>(&self, keys: I, queued: &FxHashSet<String>)
    where
        I: IntoIterator<Item = String>,
    {
        let mut cache = self.collected_cache.lock().unwrap();
        for key in keys {
            if !queued.contains(&key) {
                cache.remove(&key);
            }
        }
    }

    pub fn clear_collected(&self) {
        self.collected_cache.lock().unwrap().clear();
    }

    pub fn remove_collected(&self, key: &str) {
        self.collected_cache.lock().unwrap().remove(key);
    }

    pub fn contains_collected(&self, key: &str) -> bool {
        self.collected_cache.lock().unwrap().contains_key(key)
    }

    pub fn collected_keys(&self) -> Vec<String> {
        self.collected_cache.lock().unwrap().keys().cloned().collect()
    }

    pub fn collected_len(&self) -> usize {
        self.collected_cache.lock().unwrap().len()
    }

    pub fn collected_is_empty(&self) -> bool {
        self.collected_cache.lock().unwrap().is_empty()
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

        client
            .request(req)
            .await
            .map_err(|error| request_error("HEAD send", error))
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

        let resp = self
            .client
            .request(req)
            .await
            .map_err(|error| request_error("send", error))?;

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

/// Deletes a partial download on every exit, including when a timeout drops the
/// request.
struct PartialFile(Option<PathBuf>);

impl PartialFile {
    fn keep(mut self) -> PathBuf {
        self.0.take().expect("kept once")
    }
}

impl Drop for PartialFile {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Stream a non-CSS response body to a temp file, enforcing the size cap.
/// The caller owns the returned file.
async fn stream_to_file(
    resp: hyper::Response<hyper::body::Incoming>,
    max_bytes: u64,
) -> Result<AssetBody, DownloadError> {
    use futures_lite::StreamExt;

    let limit = max_bytes as usize;
    let tmp = std::env::temp_dir().join(format!("grab-dl-{}", fastrand::u64(..)));
    let mut file = std::fs::File::create(&tmp)
        .map_err(|e| network_error(NetworkErrorKind::Write, format!("create temp file: {e}")))?;
    let partial = PartialFile(Some(tmp));
    let mut total: usize = 0;
    // What the HTML check reads: the first bytes after leading whitespace.
    let mut head = Vec::with_capacity(HTML_SNIFF_BYTES);
    let mut stream = resp.into_body().into_data_stream();

    while let Some(chunk) = stream.next().await {
        let chunk =
            chunk.map_err(|error| network_error(NetworkErrorKind::Read, error.to_string()))?;
        if total + chunk.len() > limit {
            return Err(DownloadError::TooLarge);
        }
        file.write_all(&chunk).map_err(|error| {
            network_error(NetworkErrorKind::Write, format!("write temp file: {error}"))
        })?;
        total += chunk.len();
        let unread = if head.is_empty() {
            chunk.trim_ascii_start()
        } else {
            &chunk[..]
        };
        head.extend(unread.iter().take(HTML_SNIFF_BYTES - head.len()));
    }

    if looks_like_html_error_page(&head, "") {
        return Err(DownloadError::Http(StatusError {
            code: 429,
            retry_after: None,
        }));
    }

    Ok(AssetBody::File(partial.keep()))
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

fn request_error(action: &str, error: HttpError) -> DownloadError {
    match error {
        HttpError::Timeout => DownloadError::Timeout,
        HttpError::Connect(_) => network_error(NetworkErrorKind::Connect, format!("{action}: {error}")),
        _ => network_error(NetworkErrorKind::Other, format!("{action}: {error}")),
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

const HTML_SNIFF_BYTES: usize = 5;

/// Detect HTML error pages served as 200 for CSS/JS/assets.
fn looks_like_html_error_page(body: &[u8], content_type: &str) -> bool {
    if is_html_ct(content_type) {
        return false;
    }
    // Non-HTML content type but the first non-whitespace looks like <html
    let start = body.iter().position(|&b| !b.is_ascii_whitespace());
    if let Some(i) = start
        && body[i..].len() >= HTML_SNIFF_BYTES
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

pub fn force_fallback(url: &url::Url) -> bool {
    url.path().to_lowercase().ends_with(".pdf")
}

fn collected_result(collected: CollectedAsset, url: &url::Url) -> AssetResult {
    let is_css = collected.content_type.starts_with("text/css") || url.path().ends_with(".css");
    AssetResult {
        body: AssetBody::Memory(collected.body),
        content_type: collected.content_type,
        is_css,
        metadata: collected.metadata,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::Instant;

    const CSS_BODY: &[u8] = b"body { color: red; }";
    const JS_BODY: &[u8] = b"console.log('hi');";
    const USER_AGENT: &str = "grab-test/0.1";

    static TEMP_GUARD: Mutex<()> = Mutex::new(());

    fn lock_temp() -> std::sync::MutexGuard<'static, ()> {
        TEMP_GUARD.lock().unwrap_or_else(|error| error.into_inner())
    }

    fn temp_files() -> HashSet<String> {
        std::fs::read_dir(std::env::temp_dir())
            .unwrap()
            .filter_map(|entry| entry.ok())
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| name.starts_with("grab-dl-"))
            .collect()
    }

    #[derive(Debug, Clone)]
    struct TestRequest {
        method: String,
        path: String,
        headers: Vec<(String, String)>,
    }

    impl TestRequest {
        fn header(&self, name: &str) -> Option<&str> {
            self.headers
                .iter()
                .find(|(header, _)| header.eq_ignore_ascii_case(name))
                .map(|(_, value)| value.as_str())
        }
    }

    #[derive(Clone)]
    struct TestResponse {
        status: u16,
        content_type: Option<String>,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
        chunks: Option<Vec<Vec<u8>>>,
        truncate: bool,
        malformed_chunk: bool,
        close: bool,
        delay: Duration,
    }

    impl Default for TestResponse {
        fn default() -> Self {
            Self {
                status: 200,
                content_type: None,
                headers: Vec::new(),
                body: Vec::new(),
                chunks: None,
                truncate: false,
                malformed_chunk: false,
                close: false,
                delay: Duration::ZERO,
            }
        }
    }

    impl TestResponse {
        fn css(body: &[u8]) -> Self {
            Self {
                content_type: Some("text/css".to_string()),
                body: body.to_vec(),
                ..Self::default()
            }
        }

        fn status(status: u16, body: &[u8]) -> Self {
            Self {
                status,
                body: body.to_vec(),
                ..Self::default()
            }
        }
    }

    struct ServerState {
        requests: Mutex<Vec<TestRequest>>,
        tls_handshakes: AtomicUsize,
        in_flight: AtomicUsize,
        max_in_flight: AtomicUsize,
        stop: AtomicBool,
        route: Box<dyn Fn(&TestRequest) -> Option<TestResponse> + Send + Sync>,
    }

    struct TestServer {
        address: String,
        state: Arc<ServerState>,
        handle: Option<std::thread::JoinHandle<()>>,
    }

    impl TestServer {
        fn start(
            route: impl Fn(&TestRequest) -> Option<TestResponse> + Send + Sync + 'static,
        ) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let address = listener.local_addr().unwrap().to_string();
            let state = Arc::new(ServerState {
                requests: Mutex::new(Vec::new()),
                tls_handshakes: AtomicUsize::new(0),
                in_flight: AtomicUsize::new(0),
                max_in_flight: AtomicUsize::new(0),
                stop: AtomicBool::new(false),
                route: Box::new(route),
            });
            let thread_state = Arc::clone(&state);
            let handle = std::thread::spawn(move || {
                while !thread_state.stop.load(Ordering::Acquire) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            let connection_state = Arc::clone(&thread_state);
                            std::thread::spawn(move || {
                                handle_connection(stream, connection_state)
                            });
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(2));
                        }
                        Err(_) => break,
                    }
                }
            });
            Self {
                address,
                state,
                handle: Some(handle),
            }
        }

        fn url(&self, path: &str) -> String {
            format!("http://{}{}", self.address, path)
        }

        fn url_parsed(&self, path: &str) -> url::Url {
            url::Url::parse(&self.url(path)).unwrap()
        }

        fn requests(&self) -> Vec<TestRequest> {
            self.state.requests.lock().unwrap().clone()
        }

        fn hits(&self, path: &str) -> usize {
            self.state
                .requests
                .lock()
                .unwrap()
                .iter()
                .filter(|request| request.path == path)
                .count()
        }

        fn methods(&self, path: &str) -> Vec<String> {
            self.state
                .requests
                .lock()
                .unwrap()
                .iter()
                .filter(|request| request.path == path)
                .map(|request| request.method.clone())
                .collect()
        }

        fn tls_handshakes(&self) -> usize {
            self.state.tls_handshakes.load(Ordering::Acquire)
        }

        fn max_in_flight(&self) -> usize {
            self.state.max_in_flight.load(Ordering::Acquire)
        }
    }

    impl Drop for TestServer {
        fn drop(&mut self) {
            self.state.stop.store(true, Ordering::Release);
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    fn header_end(buffer: &[u8]) -> Option<usize> {
        buffer
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
    }

    fn write_response(
        stream: &mut TcpStream,
        method: &str,
        response: &TestResponse,
    ) -> std::io::Result<()> {
        let mut head = format!("HTTP/1.1 {} X\r\n", response.status);
        if let Some(content_type) = &response.content_type {
            head.push_str(&format!("Content-Type: {content_type}\r\n"));
        }
        for (name, value) in &response.headers {
            head.push_str(&format!("{name}: {value}\r\n"));
        }
        if response.malformed_chunk {
            head.push_str("Transfer-Encoding: chunked\r\nConnection: close\r\n\r\n");
            stream.write_all(head.as_bytes())?;
            stream.write_all(b"7\r\npartial\r\nZZ\r\n")?;
            return stream.flush();
        }
        if let Some(chunks) = &response.chunks {
            head.push_str("Transfer-Encoding: chunked\r\nConnection: close\r\n\r\n");
            stream.write_all(head.as_bytes())?;
            for chunk in chunks {
                stream.write_all(format!("{:x}\r\n", chunk.len()).as_bytes())?;
                stream.write_all(chunk)?;
                stream.write_all(b"\r\n")?;
            }
            stream.write_all(b"0\r\n\r\n")?;
            return stream.flush();
        }
        if response.truncate {
            head.push_str(&format!(
                "Content-Length: {}\r\nConnection: close\r\n\r\n",
                response.body.len()
            ));
            stream.write_all(head.as_bytes())?;
            stream.write_all(&response.body[..response.body.len() / 2])?;
            return stream.flush();
        }
        head.push_str(&format!("Content-Length: {}\r\n", response.body.len()));
        if response.close {
            head.push_str("Connection: close\r\n");
        } else {
            head.push_str("Connection: keep-alive\r\n");
        }
        head.push_str("\r\n");
        stream.write_all(head.as_bytes())?;
        if method != "HEAD" {
            stream.write_all(&response.body)?;
        }
        stream.flush()
    }

    fn handle_connection(stream: TcpStream, state: Arc<ServerState>) {
        let mut stream = stream;
        stream.set_nonblocking(false).ok();
        stream
            .set_read_timeout(Some(Duration::from_millis(50)))
            .ok();
        stream.set_write_timeout(Some(Duration::from_secs(5))).ok();
        let mut buffer: Vec<u8> = Vec::new();
        let mut checked_tls = false;
        loop {
            if state.stop.load(Ordering::Acquire) {
                return;
            }
            if !checked_tls && !buffer.is_empty() {
                checked_tls = true;
                if buffer[0] == 0x16 {
                    state.tls_handshakes.fetch_add(1, Ordering::AcqRel);
                    return;
                }
            }
            if let Some(index) = header_end(&buffer) {
                let header_bytes: Vec<u8> = buffer.drain(..index + 4).collect();
                let head = String::from_utf8_lossy(&header_bytes);
                let mut lines = head.split("\r\n");
                let request_line = lines.next().unwrap_or("");
                let mut parts = request_line.split_whitespace();
                let method = parts.next().unwrap_or("").to_string();
                let target = parts.next().unwrap_or("/");
                let path = target.split('?').next().unwrap_or("/").to_string();
                let headers: Vec<(String, String)> = lines
                    .filter_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        Some((name.trim().to_string(), value.trim().to_string()))
                    })
                    .collect();
                let request = TestRequest {
                    method,
                    path,
                    headers,
                };
                state.requests.lock().unwrap().push(request.clone());
                let Some(response) = (state.route)(&request) else {
                    return;
                };
                let in_flight = state.in_flight.fetch_add(1, Ordering::AcqRel) + 1;
                state.max_in_flight.fetch_max(in_flight, Ordering::AcqRel);
                let mut delay = response.delay;
                while !delay.is_zero() {
                    if state.stop.load(Ordering::Acquire) {
                        state.in_flight.fetch_sub(1, Ordering::AcqRel);
                        return;
                    }
                    let step = delay.min(Duration::from_millis(10));
                    std::thread::sleep(step);
                    delay -= step;
                }
                let write_result = write_response(&mut stream, &request.method, &response);
                state.in_flight.fetch_sub(1, Ordering::AcqRel);
                if write_result.is_err()
                    || response.close
                    || response.truncate
                    || response.malformed_chunk
                    || response.chunks.is_some()
                {
                    return;
                }
                continue;
            }
            let mut chunk = [0u8; 4096];
            match stream.read(&mut chunk) {
                Ok(0) => return,
                Ok(count) => buffer.extend_from_slice(&chunk[..count]),
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) => {}
                Err(_) => return,
            }
        }
    }

    #[derive(Clone)]
    struct Options {
        timeout: f64,
        max_bytes: u64,
        min_bytes: u64,
        ban_threshold: u32,
        max_per_host: usize,
        http_only: bool,
    }

    impl Default for Options {
        fn default() -> Self {
            Self {
                timeout: 5.0,
                max_bytes: 0,
                min_bytes: 0,
                ban_threshold: 0,
                max_per_host: 4,
                http_only: true,
            }
        }
    }

    fn make_downloader(options: Options) -> Downloader {
        Downloader::new(
            USER_AGENT,
            Duration::from_secs_f64(options.timeout),
            options.max_bytes,
            options.min_bytes,
            options.ban_threshold,
            options.max_per_host,
            options.http_only,
            None,
            "",
        )
    }

    fn downloader() -> Downloader {
        make_downloader(Options::default())
    }

    fn retry_after_header(value: &str) -> hyper::HeaderMap {
        let mut headers = hyper::HeaderMap::new();
        if let Ok(parsed) = http::HeaderValue::from_bytes(value.as_bytes()) {
            headers.insert("retry-after", parsed);
        }
        headers
    }

    #[test]
    fn test_rate_limit_constants_match_the_config() {
        assert_eq!(RATE_LIMIT_INITIAL_BACKOFF.as_secs(), 10);
        assert_eq!(RATE_LIMIT_MAX_BACKOFF.as_secs(), 120);
        assert_eq!(ASSET_BACKOFF_CAP.as_secs(), 300);
        assert_eq!(BACKOFF_EXPONENT_CAP, 8);
    }

    #[test]
    fn test_backoff_range() {
        for _ in 0..200 {
            let first = backoff(1).as_secs_f64();
            let third = backoff(3).as_secs_f64();
            assert!(first >= 0.5, "{first}");
            assert!(first <= 1.5, "{first}");
            assert!(third >= 2.0, "{third}");
            assert!(third <= 6.0, "{third}");
        }
    }

    #[test]
    fn test_backoff_capped() {
        for attempt in [30, 1000] {
            assert!(backoff(attempt).as_secs_f64() <= 450.0);
        }
    }

    #[test]
    fn test_looks_like_html_error_page() {
        assert!(looks_like_html_error_page(
            b" \n <html><body>404</body></html>",
            "text/css"
        ));
        assert!(!looks_like_html_error_page(b"body { color: red; }", "text/css"));
        assert!(looks_like_html_error_page(b"<!DOC", ""));
        assert!(!looks_like_html_error_page(b"<!DO", ""));
        assert!(looks_like_html_error_page(b"<HTML>", "application/json"));
        assert!(!looks_like_html_error_page(b"<html>", "text/html"));
        assert!(!looks_like_html_error_page(b"<html>", "application/xhtml+xml"));
        assert!(!looks_like_html_error_page(b"", "text/css"));
        assert!(!looks_like_html_error_page(b"   \n\t", "text/css"));
        assert!(!looks_like_html_error_page(b"\x0b<html>x", "text/css"));
    }

    #[test]
    fn test_parse_retry_after_accepts_bare_integer_seconds_only() {
        assert_eq!(
            parse_retry_after(&retry_after_header("7")),
            Some(Duration::from_secs(7))
        );
        assert_eq!(
            parse_retry_after(&retry_after_header("  7  ")),
            Some(Duration::from_secs(7))
        );
        assert_eq!(
            parse_retry_after(&retry_after_header("+3")),
            Some(Duration::from_secs(3))
        );
        assert_eq!(
            parse_retry_after(&retry_after_header("0")),
            Some(Duration::ZERO)
        );
        assert_eq!(parse_retry_after(&hyper::HeaderMap::new()), None);
    }

    #[test]
    fn test_parse_retry_after_rejects_everything_else() {
        for value in [
            "Wed, 21 Oct 2015 07:28:00 GMT",
            "-1",
            "1.5",
            "1 2",
            "0x10",
            "abc",
            "",
            "١٢",
            "99999999999999999999",
        ] {
            assert_eq!(
                parse_retry_after(&retry_after_header(value)),
                None,
                "value {value:?}"
            );
        }
    }

    #[test]
    fn test_record_host_setback_grows_exponentially_and_caps() {
        let downloader = make_downloader(Options {
            ban_threshold: 0,
            ..Options::default()
        });
        let plain = url::Url::parse("http://plain.test/x").unwrap();
        let hinted = url::Url::parse("http://hinted.test/x").unwrap();
        let armed = |url: &url::Url| -> f64 {
            let rates = downloader.host_rates.lock().unwrap();
            let state = rates.get(url.host_str().unwrap()).unwrap();
            (state.next_allowed - Instant::now()).as_secs_f64()
        };

        for (index, expected) in [10.0, 20.0, 40.0, 80.0, 120.0, 120.0, 120.0]
            .into_iter()
            .enumerate()
        {
            downloader.record_host_setback(&plain, None);
            assert_eq!(
                downloader
                    .host_rates
                    .lock()
                    .unwrap()
                    .get("plain.test")
                    .unwrap()
                    .consecutive_setbacks,
                index as u32 + 1
            );
            assert!((armed(&plain) - expected).abs() < 0.5);
        }

        for expected in [5.0, 10.0, 20.0, 40.0, 80.0, 120.0, 120.0] {
            downloader.record_host_setback(&hinted, Some(Duration::from_secs(5)));
            assert!((armed(&hinted) - expected).abs() < 0.5);
        }

        downloader.record_host_setback(&hinted, Some(Duration::from_secs(3600)));
        assert!((armed(&hinted) - 120.0).abs() < 0.5);
    }

    #[test]
    fn test_record_host_setback_bans_at_the_threshold() {
        let downloader = make_downloader(Options {
            ban_threshold: 3,
            ..Options::default()
        });
        let url = url::Url::parse("http://banned.test/x").unwrap();
        let capture = crate::runtime::capture::capture();
        capture.with_events(|| {
            downloader.record_host_setback(&url, None);
            downloader.record_host_setback(&url, None);
            assert!(downloader.banned_hosts.lock().unwrap().is_empty());
            assert_eq!(
                downloader
                    .host_rates
                    .lock()
                    .unwrap()
                    .get("banned.test")
                    .unwrap()
                    .consecutive_setbacks,
                2
            );
            downloader.record_host_setback(&url, None);
        });
        assert!(
            downloader
                .banned_hosts
                .lock()
                .unwrap()
                .contains("banned.test")
        );
        assert!(!downloader.host_rates.lock().unwrap().contains_key("banned.test"));
        assert!(
            capture
                .messages()
                .iter()
                .any(|message| message.contains(
                    "host banned: banned.test after 3 consecutive failures"
                )),
            "missing warning in {:?}",
            capture.messages()
        );
    }

    #[test]
    fn test_ban_threshold_zero_disables_banning_but_not_backoff() {
        let downloader = make_downloader(Options {
            ban_threshold: 0,
            ..Options::default()
        });
        let url = url::Url::parse("http://busy.test/x").unwrap();
        for _ in 0..10 {
            downloader.record_host_setback(&url, None);
        }
        assert!(downloader.banned_hosts.lock().unwrap().is_empty());
        assert_eq!(
            downloader
                .host_rates
                .lock()
                .unwrap()
                .get("busy.test")
                .unwrap()
                .consecutive_setbacks,
            10
        );
    }

    #[test]
    fn test_record_host_success_eases_the_setback_count() {
        let downloader = make_downloader(Options {
            ban_threshold: 0,
            ..Options::default()
        });
        let url = url::Url::parse("http://recovering.test/x").unwrap();

        downloader.record_host_success(&url);
        assert!(downloader.host_rates.lock().unwrap().is_empty());

        downloader.record_host_setback(&url, None);
        downloader.record_host_setback(&url, None);
        downloader.record_host_success(&url);
        assert_eq!(
            downloader
                .host_rates
                .lock()
                .unwrap()
                .get("recovering.test")
                .unwrap()
                .consecutive_setbacks,
            1
        );

        downloader.record_host_success(&url);
        assert!(downloader.host_rates.lock().unwrap().is_empty());
    }

    #[test]
    fn test_wait_host_gate_sleeps_until_the_window_opens() {
        let downloader = make_downloader(Options {
            ban_threshold: 0,
            ..Options::default()
        });
        let url = url::Url::parse("http://gated.test/x").unwrap();

        downloader.host_rates.lock().unwrap().insert(
            "gated.test".to_string(),
            HostRateState {
                next_allowed: Instant::now() + Duration::from_millis(200),
                consecutive_setbacks: 1,
            },
        );
        let started = Instant::now();
        async_io::block_on(downloader.wait_host_gate(&url));
        let elapsed = started.elapsed();
        assert!(elapsed >= Duration::from_millis(200), "elapsed {elapsed:?}");
        assert!(elapsed < Duration::from_secs(3), "elapsed {elapsed:?}");

        downloader.host_rates.lock().unwrap().insert(
            "gated.test".to_string(),
            HostRateState {
                next_allowed: Instant::now() - Duration::from_secs(1),
                consecutive_setbacks: 1,
            },
        );
        let started = Instant::now();
        async_io::block_on(downloader.wait_host_gate(&url));
        assert!(
            started.elapsed() < Duration::from_millis(500),
            "past gate slept"
        );
    }

    #[test]
    fn test_status_classification() {
        for (status, transient) in [
            (403, true),
            (408, true),
            (425, true),
            (429, true),
            (500, true),
            (502, true),
            (503, true),
            (400, false),
            (401, false),
            (404, false),
            (410, false),
            (451, false),
        ] {
            let server = TestServer::start(move |request| {
                (request.path == "/asset").then(|| TestResponse {
                    status,
                    content_type: Some("text/plain".to_string()),
                    body: b"nope".to_vec(),
                    ..TestResponse::default()
                })
            });
            let downloader = downloader();
            let error =
                async_io::block_on(downloader.get(&server.url_parsed("/asset"), "", false))
                    .unwrap_err();
            let DownloadError::Http(http) = &error else {
                panic!("expected HTTP error for {status}, got {error:?}");
            };
            assert_eq!(http.code, status);
            assert_eq!(http.retry_after, None);
            assert_eq!(is_transient(&error), transient);
            assert!(downloader.banned_hosts.lock().unwrap().is_empty());
        }
    }

    #[test]
    fn test_retry_after_seconds_drive_the_setback_delay() {
        let server = TestServer::start(|request| {
            (request.path == "/limited").then(|| TestResponse {
                status: 429,
                headers: vec![("Retry-After".to_string(), "7".to_string())],
                ..TestResponse::default()
            })
        });
        let downloader = downloader();
        let started = Instant::now();
        let error =
            async_io::block_on(downloader.get(&server.url_parsed("/limited"), "", false))
                .unwrap_err();
        let DownloadError::Http(http) = &error else {
            panic!("expected HTTP error, got {error:?}");
        };
        assert_eq!(http.retry_after, Some(Duration::from_secs(7)));
        let rates = downloader.host_rates.lock().unwrap();
        let state = rates.get("127.0.0.1").unwrap();
        assert_eq!(state.consecutive_setbacks, 1);
        let armed = (state.next_allowed - started).as_secs_f64();
        assert!((armed - 7.0).abs() < 0.5, "armed {armed}");
    }

    #[test]
    fn test_malformed_retry_after_arms_the_default_backoff() {
        let server = TestServer::start(|request| {
            (request.path == "/limited").then(|| TestResponse {
                status: 503,
                headers: vec![(
                    "Retry-After".to_string(),
                    "Wed, 21 Oct 2015 07:28:00 GMT".to_string(),
                )],
                ..TestResponse::default()
            })
        });
        let downloader = downloader();
        let started = Instant::now();
        let error =
            async_io::block_on(downloader.get(&server.url_parsed("/limited"), "", false))
                .unwrap_err();
        let DownloadError::Http(http) = &error else {
            panic!("expected HTTP error, got {error:?}");
        };
        assert_eq!(http.retry_after, None);
        let rates = downloader.host_rates.lock().unwrap();
        let state = rates.get("127.0.0.1").unwrap();
        let armed = (state.next_allowed - started).as_secs_f64();
        let expected = RATE_LIMIT_INITIAL_BACKOFF.as_secs_f64();
        assert!((armed - expected).abs() < 0.5, "armed {armed}");
    }

    #[test]
    fn test_redirects_are_returned_as_content_and_never_followed() {
        let server = TestServer::start(|request| match request.path.as_str() {
            "/moved" => Some(TestResponse {
                status: 302,
                content_type: Some("text/plain".to_string()),
                headers: vec![("location".to_string(), "/target".to_string())],
                body: b"moved along".to_vec(),
                ..TestResponse::default()
            }),
            "/target" => Some(TestResponse {
                body: b"target body".to_vec(),
                ..TestResponse::default()
            }),
            _ => None,
        });
        let downloader = downloader();
        let result =
            async_io::block_on(downloader.get(&server.url_parsed("/moved"), "", false)).unwrap();
        let AssetBody::Memory(data) = result.body else {
            panic!("expected a buffered body");
        };
        assert_eq!(data, b"moved along");
        assert_eq!(result.metadata.status, 302);
        assert_eq!(result.metadata.header("location"), Some("/target"));
        assert_eq!(server.hits("/target"), 0);
    }

    #[test]
    fn test_oversize_content_length_is_rejected_before_the_body() {
        let server = TestServer::start(|request| {
            (request.path == "/big").then(|| TestResponse {
                content_type: Some("application/octet-stream".to_string()),
                body: vec![b'z'; 100],
                ..TestResponse::default()
            })
        });
        let downloader = make_downloader(Options {
            max_bytes: 50,
            ..Options::default()
        });
        let error = async_io::block_on(downloader.get(&server.url_parsed("/big"), "", false))
            .unwrap_err();
        assert!(matches!(&error, DownloadError::TooLarge));
        assert!(!is_transient(&error));
        assert!(downloader.host_rates.lock().unwrap().is_empty());
    }

    #[test]
    fn test_oversize_streamed_body_is_rejected_without_content_length() {
        let _temp = lock_temp();
        let before = temp_files();
        let server = TestServer::start(|request| {
            (request.path == "/big.js").then(|| TestResponse {
                content_type: Some("application/javascript".to_string()),
                chunks: Some(vec![vec![b'z'; 100]]),
                ..TestResponse::default()
            })
        });
        let downloader = make_downloader(Options {
            max_bytes: 50,
            ..Options::default()
        });
        let error = async_io::block_on(downloader.get(&server.url_parsed("/big.js"), "", false))
            .unwrap_err();
        assert!(matches!(&error, DownloadError::TooLarge));
        assert_eq!(temp_files(), before);
    }

    #[test]
    fn test_buffer_cap_preserves_or_rejects_complete_body() {
        let cases: Vec<(Vec<usize>, u64, bool)> = vec![
            (vec![99], 100, true),
            (vec![50, 50], 100, true),
            (vec![101], 100, false),
            (vec![50, 51], 100, false),
            (vec![100, 1], 100, false),
            (vec![40, 40, 40], 100, false),
            (vec![40, 40, 40], 0, true),
        ];
        for (sizes, cap, succeeds) in cases {
            let total: usize = sizes.iter().sum();
            let chunks: Vec<Vec<u8>> = sizes.iter().map(|size| vec![b'c'; *size]).collect();
            let server = TestServer::start(move |request| {
                (request.path == "/a.css").then(|| TestResponse {
                    content_type: Some("text/css".to_string()),
                    chunks: Some(chunks.clone()),
                    ..TestResponse::default()
                })
            });
            let downloader = make_downloader(Options {
                max_bytes: cap,
                ..Options::default()
            });
            let result =
                async_io::block_on(downloader.get(&server.url_parsed("/a.css"), "", false));
            if succeeds {
                let result = result.expect("body within cap must succeed");
                let AssetBody::Memory(data) = result.body else {
                    panic!("expected memory body");
                };
                assert_eq!(data, vec![b'c'; total]);
            } else {
                assert!(matches!(result, Err(DownloadError::TooLarge)));
            }
        }
    }

    #[test]
    fn test_oversize_streamed_body_leaves_no_partial_temp_file() {
        let _temp = lock_temp();
        let before = temp_files();
        let server = TestServer::start(|request| {
            (request.path == "/big.bin").then(|| TestResponse {
                content_type: Some("application/octet-stream".to_string()),
                chunks: Some(vec![vec![b'z'; 4096]]),
                ..TestResponse::default()
            })
        });
        let downloader = make_downloader(Options {
            max_bytes: 1024,
            ..Options::default()
        });
        let error = async_io::block_on(downloader.get(&server.url_parsed("/big.bin"), "", false))
            .unwrap_err();
        assert!(matches!(&error, DownloadError::TooLarge));
        assert_eq!(temp_files(), before);
    }

    #[test]
    fn a_download_that_times_out_leaves_no_partial_temp_file() {
        let _temp = lock_temp();
        let before = temp_files();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = url::Url::parse(&format!("http://{}/a.bin", listener.local_addr().unwrap()));
        let (release, released) = std::sync::mpsc::channel::<()>();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0_u8; 4096];
            let _ = std::io::Read::read(&mut stream, &mut request);
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\npartial")
                .unwrap();
            let _ = released.recv();
        });
        let downloader = make_downloader(Options {
            timeout: 0.5,
            max_bytes: 1024,
            ..Options::default()
        });
        let error = async_io::block_on(downloader.get(&url.unwrap(), "", false)).unwrap_err();
        release.send(()).unwrap();
        server.join().unwrap();
        assert!(matches!(&error, DownloadError::Timeout), "{error:?}");
        assert_eq!(temp_files(), before);
    }

    #[test]
    fn an_html_error_page_is_recognized_across_chunks() {
        let _temp = lock_temp();
        let server = TestServer::start(|request| {
            (request.path == "/a.bin").then(|| TestResponse {
                content_type: Some("application/octet-stream".to_string()),
                chunks: Some(vec![b" \n".to_vec(), b"\n<ht".to_vec(), b"ml>slow down".to_vec()]),
                ..TestResponse::default()
            })
        });
        let downloader = make_downloader(Options {
            max_bytes: 1024,
            ..Options::default()
        });
        let error = async_io::block_on(downloader.get(&server.url_parsed("/a.bin"), "", false))
            .unwrap_err();
        assert!(matches!(&error, DownloadError::Http(http) if http.code == 429), "{error:?}");
    }

    #[test]
    fn test_html_error_page_served_as_css_is_a_rate_limit_signal() {
        let server = TestServer::start(|request| {
            (request.path == "/fake.css").then(|| TestResponse {
                content_type: Some("text/css".to_string()),
                body: b"<html><body>slow down</body></html>".to_vec(),
                ..TestResponse::default()
            })
        });
        let downloader = make_downloader(Options {
            max_bytes: 1024,
            ban_threshold: 0,
            ..Options::default()
        });
        let error =
            async_io::block_on(downloader.get(&server.url_parsed("/fake.css"), "", false))
                .unwrap_err();
        let DownloadError::Http(http) = &error else {
            panic!("expected HTTP error, got {error:?}");
        };
        assert_eq!(http.code, 429);
        assert_eq!(http.retry_after, None);
        assert!(is_transient(&error));
        assert_eq!(
            downloader
                .host_rates
                .lock()
                .unwrap()
                .get("127.0.0.1")
                .unwrap()
                .consecutive_setbacks,
            1
        );
    }

    #[test]
    fn test_html_error_page_streamed_to_a_file_is_a_rate_limit_signal() {
        let _temp = lock_temp();
        let before = temp_files();
        let server = TestServer::start(|request| {
            (request.path == "/fake.js").then(|| TestResponse {
                content_type: Some("application/javascript".to_string()),
                body: b"<html>denied</html>".to_vec(),
                ..TestResponse::default()
            })
        });
        let downloader = make_downloader(Options {
            max_bytes: 1024,
            ban_threshold: 0,
            ..Options::default()
        });
        let error = async_io::block_on(downloader.get(&server.url_parsed("/fake.js"), "", false))
            .unwrap_err();
        let DownloadError::Http(http) = &error else {
            panic!("expected HTTP error, got {error:?}");
        };
        assert_eq!(http.code, 429);
        assert_eq!(temp_files(), before);
    }

    #[test]
    fn test_html_error_page_padded_past_one_read_is_still_a_rate_limit_signal() {
        let _temp = lock_temp();
        let mut body = vec![b'\n'; 8192];
        body.extend_from_slice(b"<!DOCTYPE html><html><body>slow down</body></html>");
        let before = temp_files();
        let server = TestServer::start(move |request| {
            (request.path == "/padded.js").then(|| TestResponse {
                content_type: Some("application/javascript".to_string()),
                body: body.clone(),
                ..TestResponse::default()
            })
        });
        let downloader = make_downloader(Options {
            max_bytes: 1024 * 1024,
            ban_threshold: 0,
            ..Options::default()
        });
        let error =
            async_io::block_on(downloader.get(&server.url_parsed("/padded.js"), "", false))
                .unwrap_err();
        let DownloadError::Http(http) = &error else {
            panic!("expected HTTP error, got {error:?}");
        };
        assert_eq!(http.code, 429);
        assert_eq!(temp_files(), before);
    }

    #[test]
    fn test_genuine_asset_bodies_are_not_flagged() {
        let server = TestServer::start(|request| match request.path.as_str() {
            "/real.css" => Some(TestResponse::css(CSS_BODY)),
            "/page.html" => Some(TestResponse {
                content_type: Some("text/html".to_string()),
                body: b"<html><body>hi</body></html>".to_vec(),
                ..TestResponse::default()
            }),
            _ => None,
        });
        let downloader = downloader();
        let css =
            async_io::block_on(downloader.get(&server.url_parsed("/real.css"), "", false))
                .unwrap();
        let page =
            async_io::block_on(downloader.get(&server.url_parsed("/page.html"), "", false))
                .unwrap();
        let AssetBody::Memory(css_data) = css.body else {
            panic!("expected memory css");
        };
        assert_eq!(css_data, CSS_BODY);
        let AssetBody::Memory(page_data) = page.body else {
            panic!("expected memory page");
        };
        assert_eq!(page_data, b"<html><body>hi</body></html>");
    }

    #[test]
    fn test_css_detection() {
        let cases = [
            ("text/css", "/style", "/style", true),
            ("text/css; charset=utf-8", "/style", "/style", true),
            ("application/javascript", "/style.css", "/style.css", true),
            ("application/javascript", "/style.CSS", "/style.CSS", false),
            ("text/plain", "/style.min.css", "/style.min.css?v=2", true),
            ("text/plain", "/style", "/style", false),
        ];
        for (content_type, path, target, is_css) in cases {
            let route_path = path.to_string();
            let route_ct = content_type.to_string();
            let server = TestServer::start(move |request| {
                (request.path == route_path).then(|| TestResponse {
                    content_type: Some(route_ct.clone()),
                    body: CSS_BODY.to_vec(),
                    ..TestResponse::default()
                })
            });
            let downloader = downloader();
            let result =
                async_io::block_on(downloader.get(&server.url_parsed(target), "", false)).unwrap();
            assert_eq!(result.is_css, is_css, "content_type {content_type} path {path}");
            assert_eq!(result.content_type, content_type);
        }
    }

    #[test]
    fn test_is_css_response() {
        let cases = [
            ("text/css", "/style.css", true),
            ("text/css", "/style", true),
            ("text/css; charset=utf-8", "/style", true),
            ("text/plain", "/style.css", true),
            ("text/plain", "/style.CSS", false),
            ("text/plain", "/style", false),
        ];
        for (content_type, path, expected) in cases {
            let url = url::Url::parse(&format!("http://host{path}")).unwrap();
            assert_eq!(is_css_response(content_type, &url), expected);
        }
    }

    #[test]
    fn test_non_css_bodies_stream_to_a_temp_file() {
        let _temp = lock_temp();
        let server = TestServer::start(|request| {
            (request.path == "/app.js").then(|| TestResponse {
                content_type: Some("application/javascript".to_string()),
                body: JS_BODY.to_vec(),
                ..TestResponse::default()
            })
        });
        let downloader = make_downloader(Options {
            max_bytes: 1024,
            ..Options::default()
        });
        let result =
            async_io::block_on(downloader.get(&server.url_parsed("/app.js"), "", false)).unwrap();
        let AssetBody::File(path) = result.body else {
            panic!("expected a file body");
        };
        assert_eq!(path.parent(), Some(std::env::temp_dir().as_path()));
        assert!(
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("grab-dl-")
        );
        assert_eq!(std::fs::read(&path).unwrap(), JS_BODY);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn test_without_a_size_cap_everything_is_buffered() {
        let server = TestServer::start(|request| {
            (request.path == "/app.js").then(|| TestResponse {
                content_type: Some("application/javascript".to_string()),
                body: JS_BODY.to_vec(),
                ..TestResponse::default()
            })
        });
        let downloader = make_downloader(Options {
            max_bytes: 0,
            ..Options::default()
        });
        let result =
            async_io::block_on(downloader.get(&server.url_parsed("/app.js"), "", false)).unwrap();
        let AssetBody::Memory(data) = result.body else {
            panic!("expected a memory body");
        };
        assert_eq!(data, JS_BODY);
    }

    #[test]
    fn test_metadata_carries_the_revalidation_evidence() {
        let server = TestServer::start(|request| {
            (request.path == "/asset.css").then(|| TestResponse {
                content_type: Some("text/css".to_string()),
                headers: vec![
                    ("ETag".to_string(), "\"v1\"".to_string()),
                    (
                        "Last-Modified".to_string(),
                        "Wed, 21 Oct 2015 07:28:00 GMT".to_string(),
                    ),
                ],
                body: CSS_BODY.to_vec(),
                ..TestResponse::default()
            })
        });
        let downloader = downloader();
        let result =
            async_io::block_on(downloader.get(&server.url_parsed("/asset.css"), "", false))
                .unwrap();
        assert_eq!(result.metadata.status, 200);
        assert_eq!(result.metadata.header("etag"), Some("\"v1\""));
        assert_eq!(
            result.metadata.header("last-modified"),
            Some("Wed, 21 Oct 2015 07:28:00 GMT")
        );
        assert_eq!(result.metadata.header("content-type"), Some("text/css"));
    }

    #[test]
    fn test_slow_response_times_out() {
        let server = TestServer::start(|request| {
            (request.path == "/slow.css").then(|| TestResponse {
                delay: Duration::from_secs(5),
                ..TestResponse::css(CSS_BODY)
            })
        });
        let downloader = make_downloader(Options {
            timeout: 0.1,
            ..Options::default()
        });
        let started = Instant::now();
        let error = async_io::block_on(downloader.get(&server.url_parsed("/slow.css"), "", false))
            .unwrap_err();
        assert!(started.elapsed() < Duration::from_secs(4));
        assert!(matches!(&error, DownloadError::Timeout));
        assert!(is_transient(&error));
    }

    #[test]
    fn test_truncated_body_is_a_read_error() {
        let server = TestServer::start(|request| {
            (request.path == "/cut.css").then(|| TestResponse {
                truncate: true,
                ..TestResponse::css(&vec![b'a'; 64])
            })
        });
        let downloader = downloader();
        let error = async_io::block_on(downloader.get(&server.url_parsed("/cut.css"), "", false))
            .unwrap_err();
        let DownloadError::Network { kind, .. } = &error else {
            panic!("expected network error, got {error:?}");
        };
        assert_eq!(*kind, NetworkErrorKind::Read);
        assert!(is_transient(&error));
    }

    #[test]
    fn test_truncated_streamed_body_leaves_no_temp_file() {
        let _temp = lock_temp();
        let before = temp_files();
        let server = TestServer::start(|request| {
            (request.path == "/cut.js").then(|| TestResponse {
                content_type: Some("application/javascript".to_string()),
                truncate: true,
                ..TestResponse::status(200, &vec![b'a'; 4096])
            })
        });
        let downloader = make_downloader(Options {
            max_bytes: 1024 * 1024,
            ..Options::default()
        });
        let error = async_io::block_on(downloader.get(&server.url_parsed("/cut.js"), "", false))
            .unwrap_err();
        let DownloadError::Network { kind, .. } = &error else {
            panic!("expected network error, got {error:?}");
        };
        assert_eq!(*kind, NetworkErrorKind::Read);
        assert_eq!(temp_files(), before);
    }

    #[test]
    fn test_unexpected_body_error_is_a_transient_read_error() {
        let server = TestServer::start(|request| {
            (request.path == "/broken.css").then(|| TestResponse {
                content_type: Some("text/css".to_string()),
                malformed_chunk: true,
                ..TestResponse::default()
            })
        });
        let downloader = downloader();
        let error = async_io::block_on(downloader.get(
            &server.url_parsed("/broken.css"),
            "",
            false,
        ))
        .unwrap_err();
        let DownloadError::Network { kind, .. } = &error else {
            panic!("expected network error, got {error:?}");
        };
        assert_eq!(*kind, NetworkErrorKind::Read);
        assert!(is_transient(&error));
    }

    fn unused_port() -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    }

    #[test]
    fn test_connection_failure_is_a_connect_error_and_no_setback() {
        let downloader = make_downloader(Options {
            ban_threshold: 2,
            ..Options::default()
        });
        let url = url::Url::parse(&format!(
            "http://127.0.0.1:{}/gone.css",
            unused_port()
        ))
        .unwrap();
        let error = async_io::block_on(downloader.get(&url, "", false)).unwrap_err();
        let DownloadError::Network { kind, .. } = &error else {
            panic!("expected network error, got {error:?}");
        };
        assert_eq!(*kind, NetworkErrorKind::Connect);
        assert!(is_transient(&error));
        assert!(downloader.host_rates.lock().unwrap().is_empty());
        assert!(downloader.banned_hosts.lock().unwrap().is_empty());
    }

    #[test]
    fn test_unknown_host_is_a_connect_error() {
        let downloader = make_downloader(Options {
            timeout: 5.0,
            ..Options::default()
        });
        let url = url::Url::parse("http://no-such-host.invalid/x.css").unwrap();
        let error = async_io::block_on(downloader.get(&url, "", false)).unwrap_err();
        let DownloadError::Network { kind, .. } = &error else {
            panic!("expected network error, got {error:?}");
        };
        assert_eq!(*kind, NetworkErrorKind::Connect);
    }

    #[test]
    fn test_per_host_slots_bound_concurrency() {
        for slots in [1, 2, 3] {
            let server = TestServer::start(|request| {
                (request.path == "/work.css").then(|| TestResponse {
                    delay: Duration::from_millis(250),
                    ..TestResponse::css(CSS_BODY)
                })
            });
            let downloader = Arc::new(make_downloader(Options {
                max_per_host: slots,
                timeout: 10.0,
                ..Options::default()
            }));
            let mut set = crate::runtime::task::JoinSet::new();
            for index in 0..6 {
                let downloader = Arc::clone(&downloader);
                let url = server.url_parsed(&format!("/work.css?i={index}"));
                set.spawn(async move { downloader.get(&url, "", false).await.map(|r| r.is_css) });
            }
            let results = async_io::block_on(async {
                let mut results = Vec::new();
                while let Some(result) = set.join_next().await {
                    results.push(result.expect("join failed").expect("fetch failed"));
                }
                results
            });
            assert_eq!(results.len(), 6);
            assert!(results.into_iter().all(|is_css| is_css));
            assert_eq!(server.max_in_flight(), slots);
        }
    }

    #[test]
    fn test_the_host_gate_is_keyed_by_host_not_by_url() {
        let server = TestServer::start(|request| {
            matches!(request.path.as_str(), "/a.css" | "/b.css").then(|| TestResponse {
                delay: Duration::from_millis(100),
                ..TestResponse::css(CSS_BODY)
            })
        });
        let downloader = Arc::new(make_downloader(Options {
            max_per_host: 1,
            timeout: 10.0,
            ..Options::default()
        }));
        let mut set = crate::runtime::task::JoinSet::new();
        for path in ["/a.css", "/b.css"] {
            let downloader = Arc::clone(&downloader);
            let url = server.url_parsed(path);
            set.spawn(async move { downloader.get(&url, "", false).await.map(|_| ()) });
        }
        async_io::block_on(async {
            while let Some(result) = set.join_next().await {
                result.expect("join failed").expect("fetch failed");
            }
        });
        assert_eq!(server.max_in_flight(), 1);
    }

    #[test]
    #[should_panic(expected = "max_per_host")]
    fn test_a_zero_slot_gate_is_rejected() {
        let _ = Downloader::new(
            USER_AGENT,
            Duration::from_secs(5),
            0,
            0,
            0,
            0,
            true,
            None,
            "",
        );
    }

    #[test]
    fn test_http_only_downgrades_https_and_skips_the_probe() {
        let server = TestServer::start(|request| {
            (request.path == "/style.css").then(|| TestResponse::css(CSS_BODY))
        });
        let downloader = make_downloader(Options {
            http_only: true,
            ..Options::default()
        });
        let https_url = url::Url::parse(
            &server
                .url("/style.css")
                .replacen("http://", "https://", 1),
        )
        .unwrap();
        let result = async_io::block_on(downloader.get(&https_url, "", false)).unwrap();
        let AssetBody::Memory(data) = result.body else {
            panic!("expected memory body");
        };
        assert_eq!(data, CSS_BODY);
        assert_eq!(server.tls_handshakes(), 0);
        assert_eq!(
            server
                .requests()
                .into_iter()
                .map(|request| request.path)
                .collect::<Vec<_>>(),
            vec!["/style.css"]
        );
    }

    #[test]
    fn test_the_fallback_protocol_is_logged_under_the_target_status_reads() {
        let server = TestServer::start(|request| {
            (request.path == "/a.bin").then(|| TestResponse {
                content_type: Some("application/octet-stream".to_string()),
                body: vec![b'x'; 32],
                ..TestResponse::default()
            })
        });
        let downloader = make_downloader(Options {
            http_only: true,
            ..Options::default()
        });
        let capture = crate::runtime::capture::capture();
        capture
            .with_events(|| {
                async_io::block_on(downloader.get(&server.url_parsed("/a.bin"), "", false))
            })
            .unwrap();
        let records = capture.records();
        assert!(
            records.iter().any(|(target, message)| {
                target == "cloner::conn" && message.contains("HTTP fallback protocol")
            }),
            "missing fallback protocol log in {records:?}"
        );
    }

    #[test]
    fn test_http_urls_try_https_first_and_fall_back_without_a_setback() {
        let server = TestServer::start(|request| {
            (request.path == "/style.css").then(|| TestResponse::css(CSS_BODY))
        });
        let downloader = make_downloader(Options {
            http_only: false,
            timeout: 5.0,
            ..Options::default()
        });
        let result =
            async_io::block_on(downloader.get(&server.url_parsed("/style.css"), "", false))
                .unwrap();
        let AssetBody::Memory(data) = result.body else {
            panic!("expected memory body");
        };
        assert_eq!(data, CSS_BODY);
        assert_eq!(server.tls_handshakes(), 1);
        assert_eq!(server.hits("/style.css"), 1);
        assert!(downloader.host_rates.lock().unwrap().is_empty());
    }

    #[test]
    fn test_head_pre_flight_skips_assets_below_the_minimum() {
        let server = TestServer::start(|request| {
            (request.path == "/tiny.css").then(|| TestResponse::css(b"tiny"))
        });
        let downloader = make_downloader(Options {
            min_bytes: 100,
            ..Options::default()
        });
        let error =
            async_io::block_on(downloader.get(&server.url_parsed("/tiny.css"), "", false))
                .unwrap_err();
        assert!(matches!(&error, DownloadError::TooSmall));
        assert!(!is_transient(&error));
        assert_eq!(server.methods("/tiny.css"), vec!["HEAD"]);
        assert!(downloader.host_rates.lock().unwrap().is_empty());
    }

    #[test]
    fn test_skip_head_fetches_a_small_asset_anyway() {
        let server = TestServer::start(|request| {
            (request.path == "/tiny.css").then(|| TestResponse::css(b"tiny"))
        });
        let downloader = make_downloader(Options {
            min_bytes: 100,
            ..Options::default()
        });
        let result =
        async_io::block_on(downloader.get(&server.url_parsed("/tiny.css"), "", true)).unwrap();
        let AssetBody::Memory(data) = result.body else {
            panic!("expected memory body");
        };
        assert_eq!(data, b"tiny");
        assert_eq!(server.methods("/tiny.css"), vec!["GET"]);
    }

    #[test]
    fn test_a_failed_pre_flight_does_not_fail_the_fetch() {
        let server = TestServer::start(|request| {
            if request.path != "/slow-head.css" {
                return None;
            }
            if request.method == "HEAD" {
                return None;
            }
            Some(TestResponse::css(CSS_BODY))
        });
        let downloader = make_downloader(Options {
            min_bytes: 1,
            ..Options::default()
        });
        let result = async_io::block_on(downloader.get(
            &server.url_parsed("/slow-head.css"),
            "",
            false,
        ))
        .unwrap();
        let AssetBody::Memory(data) = result.body else {
            panic!("expected memory body");
        };
        assert_eq!(data, CSS_BODY);
        assert_eq!(
            server.methods("/slow-head.css"),
            vec!["HEAD", "GET"]
        );
    }

    #[test]
    fn test_head_results_are_cached_per_url() {
        let server = TestServer::start(|request| {
            (request.path == "/cached.css").then(|| TestResponse::css(CSS_BODY))
        });
        let downloader = make_downloader(Options {
            min_bytes: 1,
            ..Options::default()
        });
        for _ in 0..3 {
            async_io::block_on(downloader.get(&server.url_parsed("/cached.css"), "", false))
                .unwrap();
        }
        assert_eq!(
            server.methods("/cached.css"),
            vec!["HEAD", "GET", "GET", "GET"]
        );
        let url = server.url_parsed("/cached.css");
        assert_eq!(async_io::block_on(downloader.head(&url)).unwrap(), 200);
        assert_eq!(
            async_io::block_on(downloader.head_with_timeout(&url, Duration::from_secs(5))).unwrap(),
            200
        );
        assert_eq!(
            server
                .methods("/cached.css")
                .into_iter()
                .filter(|method| method == "HEAD")
                .count(),
            1
        );
    }

    #[test]
    fn test_head_reports_the_status_without_reading_a_body() {
        let server = TestServer::start(|request| match request.path.as_str() {
            "/there.css" => Some(TestResponse::css(CSS_BODY)),
            _ => Some(TestResponse::status(404, b"missing")),
        });
        let downloader = downloader();
        assert_eq!(
            async_io::block_on(downloader.head(&server.url_parsed("/there.css"))).unwrap(),
            200
        );
        assert_eq!(
            async_io::block_on(downloader.head(&server.url_parsed("/absent.css"))).unwrap(),
            404
        );
        assert_eq!(
            async_io::block_on(downloader.head(&server.url_parsed("/absent.css"))).unwrap(),
            404
        );
    }

    #[test]
    fn test_head_timeout_is_a_timeout_error() {
        let server = TestServer::start(|request| {
            (request.path == "/slow.css").then(|| TestResponse {
                delay: Duration::from_secs(2),
                ..TestResponse::css(CSS_BODY)
            })
        });
        let downloader = downloader();
        let error = async_io::block_on(downloader.head_with_timeout(
            &server.url_parsed("/slow.css"),
            Duration::from_millis(100),
        ))
        .unwrap_err();
        assert!(matches!(error, DownloadError::Timeout));
    }

    #[test]
    fn test_head_content_length_is_cached_with_its_value() {
        let server = TestServer::start(|request| {
            (request.path == "/sized.css").then(|| TestResponse {
                content_type: Some("text/css".to_string()),
                body: vec![b'x'; 40],
                ..TestResponse::default()
            })
        });
        let downloader = downloader();
        let url = server.url_parsed("/sized.css");
        assert_eq!(
            async_io::block_on(downloader.head_content_length(&url)).unwrap(),
            Some(40)
        );
        let cached = downloader.cached_head(&server.url("/sized.css")).unwrap();
        assert_eq!(cached.status, 200);
        assert_eq!(cached.content_length, Some(40));
        assert_eq!(
            async_io::block_on(downloader.head_content_length(&url)).unwrap(),
            Some(40)
        );
        assert_eq!(server.methods("/sized.css"), vec!["HEAD"]);
    }

    #[test]
    fn test_repeated_429s_ban_the_host_and_stop_the_requests() {
        let server = TestServer::start(|request| {
            (request.path == "/limited.css").then(|| TestResponse {
                status: 429,
                headers: vec![("Retry-After".to_string(), "0".to_string())],
                ..TestResponse::default()
            })
        });
        let downloader = make_downloader(Options {
            ban_threshold: 2,
            ..Options::default()
        });
        for _ in 0..2 {
            let error = async_io::block_on(downloader.get(
                &server.url_parsed("/limited.css"),
                "",
                false,
            ))
            .unwrap_err();
            assert!(matches!(&error, DownloadError::Http(_)));
        }
        assert!(
            downloader
                .banned_hosts
                .lock()
                .unwrap()
                .contains("127.0.0.1")
        );
        assert!(downloader.host_rates.lock().unwrap().is_empty());

        let error = async_io::block_on(downloader.get(
            &server.url_parsed("/limited.css"),
            "",
            false,
        ))
        .unwrap_err();
        assert!(matches!(&error, DownloadError::HostBanned));
        assert!(!is_transient(&error));
        assert_eq!(server.hits("/limited.css"), 2);
    }

    #[test]
    fn test_the_setback_gate_delays_the_next_request() {
        let response = Arc::new(Mutex::new(TestResponse {
            status: 429,
            headers: vec![("Retry-After".to_string(), "0".to_string())],
            ..TestResponse::default()
        }));
        let route_response = Arc::clone(&response);
        let server = TestServer::start(move |request| {
            (request.path == "/limited.css")
                .then(|| route_response.lock().unwrap().clone())
        });
        let downloader = downloader();
        let url = server.url_parsed("/limited.css");
        let error = async_io::block_on(downloader.get(&url, "", false)).unwrap_err();
        let DownloadError::Http(http) = &error else {
            panic!("expected HTTP error, got {error:?}");
        };
        assert_eq!(http.retry_after, Some(Duration::ZERO));
        assert!(
            downloader
                .host_rates
                .lock()
                .unwrap()
                .get("127.0.0.1")
                .unwrap()
                .next_allowed
                <= Instant::now()
        );

        downloader.host_rates.lock().unwrap().insert(
            "127.0.0.1".to_string(),
            HostRateState {
                next_allowed: Instant::now() + Duration::from_millis(250),
                consecutive_setbacks: 1,
            },
        );
        *response.lock().unwrap() = TestResponse::css(CSS_BODY);
        let started = Instant::now();
        let result = async_io::block_on(downloader.get(&url, "", false)).unwrap();
        assert!(started.elapsed() >= Duration::from_millis(250));
        let AssetBody::Memory(data) = result.body else {
            panic!("expected memory body");
        };
        assert_eq!(data, CSS_BODY);
    }

    #[test]
    fn test_a_collected_body_is_used_instead_of_the_network() {
        let server = TestServer::start(|request| {
            (request.path == "/collected.css").then(|| TestResponse {
                content_type: Some("text/css".to_string()),
                body: b"network".to_vec(),
                ..TestResponse::default()
            })
        });
        let downloader = downloader();
        let target = server.url("/collected.css");
        let key = crate::cloner::collected_cache_key(&target, false, false).unwrap();
        let metadata = ResponseMetadata {
            status: 200,
            headers: vec![ResponseHeader {
                name: "content-type".to_string(),
                value: "text/css".to_string(),
            }],
        };
        downloader.remember_collected(&key, b"from the browser".to_vec(), "text/css", metadata);

        let url = server.url_parsed("/collected.css");
        let result = async_io::block_on(downloader.get(&url, "", false)).unwrap();
        let AssetBody::Memory(data) = result.body else {
            panic!("expected memory body");
        };
        assert_eq!(data, b"from the browser");
        assert!(result.is_css);
        assert_eq!(result.metadata.status, 200);
        assert!(server.requests().is_empty());

        let second = async_io::block_on(downloader.get(&url, "", false)).unwrap();
        let AssetBody::Memory(data) = second.body else {
            panic!("expected memory body");
        };
        assert_eq!(data, b"network");
        assert_eq!(server.hits("/collected.css"), 1);
    }

    #[test]
    fn test_a_collected_body_is_used_even_when_the_host_is_banned() {
        let server = TestServer::start(|request| {
            (request.path == "/collected.css").then(|| TestResponse {
                content_type: Some("text/css".to_string()),
                body: b"network".to_vec(),
                ..TestResponse::default()
            })
        });
        let downloader = make_downloader(Options {
            ban_threshold: 1,
            ..Options::default()
        });
        let key = crate::cloner::collected_cache_key(
            &server.url("/collected.css"),
            false,
            false,
        )
        .unwrap();
        downloader.remember_collected(
            &key,
            b"cached".to_vec(),
            "text/css",
            ResponseMetadata {
                status: 200,
                headers: Vec::new(),
            },
        );
        downloader
            .banned_hosts
            .lock()
            .unwrap()
            .insert("127.0.0.1".to_string());

        let result = async_io::block_on(downloader.get(
            &server.url_parsed("/collected.css"),
            "",
            false,
        ))
        .unwrap();
        let AssetBody::Memory(data) = result.body else {
            panic!("expected memory body");
        };
        assert_eq!(data, b"cached");

        let error = async_io::block_on(downloader.get(
            &server.url_parsed("/favicon.ico"),
            "",
            false,
        ))
        .unwrap_err();
        assert!(matches!(error, DownloadError::HostBanned));
    }

    #[test]
    fn test_pdf_urls_bypass_the_collected_cache() {
        let _temp = lock_temp();
        let server = TestServer::start(|request| {
            (request.path == "/doc.pdf").then(|| TestResponse {
                content_type: Some("application/pdf".to_string()),
                body: b"%PDF-1.4 real".to_vec(),
                ..TestResponse::default()
            })
        });
        let downloader = make_downloader(Options {
            max_bytes: 1024,
            ..Options::default()
        });
        let target = server.url("/doc.pdf");
        let key = crate::cloner::collected_cache_key(&target, false, false).unwrap();
        downloader.remember_collected(
            &key,
            b"%PDF-1.4 cached".to_vec(),
            "application/pdf",
            ResponseMetadata {
                status: 200,
                headers: Vec::new(),
            },
        );

        let url = server.url_parsed("/doc.pdf");
        let result = async_io::block_on(downloader.get(&url, "", false)).unwrap();
        let AssetBody::File(path) = result.body else {
            panic!("expected file body");
        };
        assert_eq!(std::fs::read(&path).unwrap(), b"%PDF-1.4 real");
        std::fs::remove_file(&path).unwrap();
        assert_eq!(server.hits("/doc.pdf"), 1);
        assert!(downloader.take_collected(&url).is_some());
    }

    #[test]
    fn test_force_fallback() {
        for (path, expected) in [
            ("/doc.pdf", true),
            ("/DOC.PDF", true),
            ("/doc.pdf?v=1", true),
            ("/doc.pdfx", false),
            ("/pdf", false),
        ] {
            let url = url::Url::parse(&format!("http://host{path}")).unwrap();
            assert_eq!(force_fallback(&url), expected);
        }
    }

    #[test]
    fn test_collected_cache_key_rejects_unparseable_urls() {
        assert_eq!(
            crate::cloner::collected_cache_key("not a url", false, false),
            None
        );
        assert_eq!(
            crate::cloner::collected_cache_key("http://host/a/", false, false),
            Some("http://host/a".to_string())
        );
    }

    #[test]
    fn test_take_collected_uses_the_canonical_key() {
        let downloader = downloader();
        let key = crate::cloner::collected_cache_key("http://host/a/", false, false).unwrap();
        downloader.remember_collected(
            &key,
            b"body{}".to_vec(),
            "text/css",
            ResponseMetadata {
                status: 200,
                headers: Vec::new(),
            },
        );
        let url = url::Url::parse("http://host/a").unwrap();
        let collected = downloader.take_collected(&url).unwrap();
        assert_eq!(collected.body, b"body{}");
        assert!(downloader.take_collected(&url).is_none());
    }

    #[test]
    fn test_prune_collected_drops_bodies_that_are_no_longer_queued() {
        let downloader = downloader();
        downloader.remember_collected(
            "keep",
            b"a".to_vec(),
            "text/css",
            ResponseMetadata {
                status: 200,
                headers: Vec::new(),
            },
        );
        downloader.remember_collected(
            "drop",
            b"b".to_vec(),
            "text/css",
            ResponseMetadata {
                status: 200,
                headers: Vec::new(),
            },
        );
        let queued: FxHashSet<String> = ["keep".to_string()].into_iter().collect();
        downloader.prune_collected(
            ["keep".to_string(), "drop".to_string()],
            &queued,
        );
        let keys: HashSet<String> = downloader
            .collected_cache
            .lock()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        assert_eq!(keys, HashSet::from(["keep".to_string()]));
    }

    fn variant(error: &DownloadError) -> &'static str {
        match error {
            DownloadError::Http(_) => "http",
            DownloadError::TooLarge => "too_large",
            DownloadError::TooSmall => "too_small",
            DownloadError::Network { .. } => "network",
            DownloadError::Timeout => "timeout",
            DownloadError::HostBanned => "host_banned",
        }
    }

    fn status_code(error: &DownloadError) -> Option<u16> {
        match error {
            DownloadError::Http(status) => Some(status.code),
            _ => None,
        }
    }

    #[test]
    fn test_download_errors_expose_the_taxonomy_attributes() {
        let cases: Vec<(DownloadError, &str, Option<u16>)> = vec![
            (
                DownloadError::Http(StatusError {
                    code: 429,
                    retry_after: Some(Duration::from_secs(2)),
                }),
                "http",
                Some(429),
            ),
            (DownloadError::TooLarge, "too_large", None),
            (DownloadError::TooSmall, "too_small", None),
            (
                DownloadError::Network {
                    kind: NetworkErrorKind::Read,
                    message: "boom".to_string(),
                },
                "network",
                None,
            ),
            (DownloadError::Timeout, "timeout", None),
            (DownloadError::HostBanned, "host_banned", None),
            ];
        for (error, expected_variant, code) in cases {
            assert_eq!(variant(&error), expected_variant);
            assert_eq!(status_code(&error), code);
            if expected_variant != "network" {
                assert!(!matches!(&error, DownloadError::Network { .. }));
            } else {
                assert!(matches!(
                    &error,
                    DownloadError::Network {
                        kind: NetworkErrorKind::Read,
                        ..
                    }
                ));
            }
            assert!(!error.to_string().is_empty());
        }
    }

    #[test]
    fn test_errors_module_maps_the_variants() {
        use crate::errors::{CrawlError, ErrorKind};

        let status = |code| {
            DownloadError::Http(StatusError {
                code,
                retry_after: None,
            })
        };
        assert_eq!(
            ErrorKind::from_download_error(&status(404)),
            ErrorKind::AssetHttp
        );
        assert_eq!(
            ErrorKind::from_download_error(&DownloadError::TooLarge),
            ErrorKind::AssetTooLarge
        );
        assert_eq!(
            ErrorKind::from_download_error(&DownloadError::TooSmall),
            ErrorKind::AssetTooSmall
        );
        assert_eq!(
            ErrorKind::from_download_error(&DownloadError::Timeout),
            ErrorKind::Timeout
        );
        assert_eq!(
            ErrorKind::from_download_error(&DownloadError::HostBanned),
            ErrorKind::HostBanned
        );
        assert_eq!(
            ErrorKind::from_download_error(&DownloadError::Network {
                kind: NetworkErrorKind::Write,
                message: "disk".to_string(),
            }),
            ErrorKind::AssetWrite
        );
        assert_eq!(
            ErrorKind::from_download_error(&DownloadError::Network {
                kind: NetworkErrorKind::Read,
                message: "eof".to_string(),
            }),
            ErrorKind::AssetNetwork
        );
        assert_eq!(
            CrawlError::from_download_error(&status(503)).http_status,
            Some(503)
        );
        assert_eq!(
            CrawlError::from_download_error(&DownloadError::TooLarge).http_status,
            None
        );
    }

    #[test]
    fn test_is_transient_matrix() {
        let status = |code| {
            DownloadError::Http(StatusError {
                code,
                retry_after: None,
            })
        };
        assert!(is_transient(&status(403)));
        assert!(is_transient(&status(408)));
        assert!(is_transient(&status(425)));
        assert!(is_transient(&status(429)));
        assert!(is_transient(&status(500)));
        assert!(is_transient(&status(503)));
        assert!(!is_transient(&status(302)));
        assert!(!is_transient(&status(400)));
        assert!(!is_transient(&status(404)));
        assert!(is_transient(&DownloadError::Network {
            kind: NetworkErrorKind::Connect,
            message: "refused".to_string(),
        }));
        assert!(is_transient(&DownloadError::Network {
            kind: NetworkErrorKind::Write,
            message: "disk".to_string(),
        }));
        assert!(is_transient(&DownloadError::Timeout));
        assert!(!is_transient(&DownloadError::TooLarge));
        assert!(!is_transient(&DownloadError::TooSmall));
        assert!(!is_transient(&DownloadError::HostBanned));
    }

    #[test]
    fn test_network_error_kind_display_matches_the_rust() {
        assert_eq!(NetworkErrorKind::BuildRequest.to_string(), "build-request");
        assert_eq!(NetworkErrorKind::Connect.to_string(), "connect");
        assert_eq!(NetworkErrorKind::Read.to_string(), "read");
        assert_eq!(NetworkErrorKind::Write.to_string(), "write");
        assert_eq!(NetworkErrorKind::Other.to_string(), "other");
        assert_eq!(
            DownloadError::Network {
                kind: NetworkErrorKind::Read,
                message: "boom".to_string(),
            }
            .to_string(),
            "network read: boom"
        );
    }

    #[test]
    fn test_asset_result_carries_what_the_cloner_needs() {
        let server = TestServer::start(|request| {
            (request.path == "/style.css").then(|| TestResponse::css(CSS_BODY))
        });
        let downloader = downloader();
        let result =
            async_io::block_on(downloader.get(&server.url_parsed("/style.css"), "", false))
                .unwrap();
        assert_eq!(result.content_type, "text/css");
        assert!(result.is_css);
        assert_eq!(result.metadata.status, 200);
        let AssetBody::Memory(data) = result.body else {
            panic!("expected memory body");
        };
        assert_eq!(data, CSS_BODY);
    }
}
