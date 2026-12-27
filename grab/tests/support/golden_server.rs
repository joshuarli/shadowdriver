use std::collections::BTreeMap;
use std::convert::Infallible;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use async_net::TcpListener;
use bytes::Bytes;
use futures_channel::oneshot;
use h12tiny_core::runtime::{BoxExecutor, BoxSendFuture};
use h12tiny_server::serve;
use http::header::{ALLOW, CONTENT_LENGTH, CONTENT_TYPE, HOST};
use http::{Method, Request, Response, StatusCode};
use http_body_util::Full;
use hyper::body::Incoming;
use hyper::service::Service;

pub const FROZEN_EPOCH_MILLIS: i64 = 1_767_225_600_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedRequest {
    pub method: String,
    pub host: String,
    pub target: String,
    pub status: u16,
}

/// A frozen virtual-host origin backed by checked-in fixture files.
///
/// It is deliberately a tiny policy layer over h12tiny's HTTP/1 lifecycle
/// server. Fixture files live beneath `hosts/<virtual-host>/`; the handler
/// only resolves safe relative paths and never reaches outside that tree.
pub struct GoldenSiteServer {
    port: u16,
    requests: Arc<Mutex<Vec<RecordedRequest>>>,
    cdp_stress_hold_secs: Arc<AtomicU64>,
    cdp_stress_page_count: Arc<AtomicUsize>,
    shutdown: Option<oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl GoldenSiteServer {
    pub fn start(origin: impl Into<PathBuf>) -> Result<Self, String> {
        Self::start_with_templates(origin, &[])
    }

    pub fn start_with_templates(
        origin: impl Into<PathBuf>,
        templates: &[(&str, &str)],
    ) -> Result<Self, String> {
        // `.localhost` resolves to the IPv6 loopback first on this platform.
        // Serving that address avoids a client-specific IPv4 fallback and keeps
        // HTTP sitemap/fallback traffic on the same isolated local origin.
        let listener = futures_lite::future::block_on(TcpListener::bind("[::1]:0"))
            .map_err(|error| format!("bind golden fixture server: {error}"))?;
        let port = listener
            .local_addr()
            .map_err(|error| format!("read golden fixture server address: {error}"))?
            .port();
        let template_hosts = templates
            .iter()
            .map(|(name, host)| ((*name).to_string(), (*host).to_string()))
            .collect();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let cdp_stress_hold_secs = Arc::new(AtomicU64::new(0));
        let cdp_stress_page_count = Arc::new(AtomicUsize::new(128));
        let service = GoldenService {
            origin: origin.into(),
            port,
            template_hosts,
            requests: Arc::clone(&requests),
            cdp_stress_hold_secs: Arc::clone(&cdp_stress_hold_secs),
            cdp_stress_page_count: Arc::clone(&cdp_stress_page_count),
        };
        let (shutdown, shutdown_rx) = oneshot::channel();
        let thread = thread::spawn(move || {
            let executor = BoxExecutor::new(ThreadExecutor);
            let result = futures_lite::future::block_on(
                serve(listener, service, executor).shutdown_on(async move {
                    let _ = shutdown_rx.await;
                }),
            );
            if let Err(error) = result {
                panic!("golden fixture server stopped unexpectedly: {error}");
            }
        });

        Ok(Self {
            port,
            requests,
            cdp_stress_hold_secs,
            cdp_stress_page_count,
            shutdown: Some(shutdown),
            thread: Some(thread),
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn origin(&self, host: &str) -> String {
        format!("http://{host}:{}", self.port)
    }

    pub fn requests(&self) -> Vec<RecordedRequest> {
        self.requests
            .lock()
            .expect("lock golden request log")
            .clone()
    }

    /// Fixture-only delay for parser-blocking CDP stress scripts. Normal
    /// golden sites leave this at zero and never enter the matching route.
    pub fn set_cdp_stress_hold(&self, duration: Duration) {
        self.cdp_stress_hold_secs
            .store(duration.as_secs(), Ordering::Release);
    }

    /// Fixture-only page cardinality for CDP stress. Keeping it server-owned
    /// lets 32/64 retain their compact 128-page corpus while 256 exercises
    /// two complete tab waves.
    pub fn set_cdp_stress_page_count(&self, page_count: usize) {
        assert!(page_count > 0, "CDP stress page count must be positive");
        self.cdp_stress_page_count
            .store(page_count, Ordering::Release);
    }

    pub fn stop(&mut self) {
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for GoldenSiteServer {
    fn drop(&mut self) {
        self.stop();
    }
}

#[derive(Clone)]
struct GoldenService {
    origin: PathBuf,
    port: u16,
    template_hosts: BTreeMap<String, String>,
    requests: Arc<Mutex<Vec<RecordedRequest>>>,
    cdp_stress_hold_secs: Arc<AtomicU64>,
    cdp_stress_page_count: Arc<AtomicUsize>,
}

impl Service<Request<Incoming>> for GoldenService {
    type Response = Response<Full<Bytes>>;
    type Error = Infallible;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send>>;

    fn call(&self, request: Request<Incoming>) -> Self::Future {
        let method = request.method().clone();
        let target = request
            .uri()
            .path_and_query()
            .map_or_else(|| "/".to_string(), ToString::to_string);
        let host = request
            .headers()
            .get(HOST)
            .and_then(|value| value.to_str().ok())
            .and_then(host_without_port)
            .unwrap_or_default();
        let is_stress_hold = is_cdp_stress_hold(&host, request.uri().path());
        let response = if is_stress_hold {
            response(
                StatusCode::OK,
                "application/javascript; charset=utf-8",
                b"/* deterministic CDP stress hold */\n".to_vec(),
                method == Method::HEAD,
                None,
            )
        } else {
            self.response_for(&method, &host, request.uri().path())
        };
        self.requests
            .lock()
            .expect("lock golden request log")
            .push(RecordedRequest {
                method: method.to_string(),
                host,
                target,
                status: response.status().as_u16(),
            });
        if is_stress_hold {
            let delay = Duration::from_secs(self.cdp_stress_hold_secs.load(Ordering::Acquire));
            Box::pin(async move {
                async_io::Timer::after(delay).await;
                Ok(response)
            })
        } else {
            Box::pin(async move { Ok(response) })
        }
    }
}

impl GoldenService {
    fn response_for(&self, method: &Method, host: &str, path: &str) -> Response<Full<Bytes>> {
        if method != Method::GET && method != Method::HEAD {
            return response(
                StatusCode::METHOD_NOT_ALLOWED,
                "text/plain; charset=utf-8",
                b"method not allowed\n".to_vec(),
                false,
                Some("GET, HEAD"),
            );
        }

        // The CDP stress fixture uses one synthetic subdomain per rendered
        // page for a parser-blocking script. Per-host Chromium connection
        // limits would otherwise turn a single slow resource into a serial
        // bottleneck instead of proving 32/64 live tabs. This response is
        // fixture-server policy only; production crawling has no equivalent
        // delay behavior.
        let Some(file) = resolve_file(&self.origin, host, path) else {
            return response(
                StatusCode::NOT_FOUND,
                "text/plain; charset=utf-8",
                b"not found\n".to_vec(),
                method == Method::HEAD,
                None,
            );
        };
        let content_type = content_type(&file);
        let mut body = match std::fs::read(&file) {
            Ok(body) => self.resolve_templates(body, content_type, host),
            Err(_) => {
                return response(
                    StatusCode::NOT_FOUND,
                    "text/plain; charset=utf-8",
                    b"not found\n".to_vec(),
                    method == Method::HEAD,
                    None,
                );
            }
        };
        // Keep the checked-in CDP stress fixture small while making each
        // query-distinct SVG response substantial enough to exercise browser
        // body extraction at 32/64 tabs. This is fixture-server policy, not a
        // production response transformation.
        if host == "cdp-stress.golden.localhost" && path == "/assets/payload.svg" {
            body = body.repeat(64);
        }
        response(
            StatusCode::OK,
            content_type,
            body,
            method == Method::HEAD,
            None,
        )
    }

    fn resolve_templates(&self, body: Vec<u8>, content_type: &str, host: &str) -> Vec<u8> {
        if !is_textual(content_type) {
            return body;
        }
        let mut text = match String::from_utf8(body) {
            Ok(text) => text,
            Err(error) => return error.into_bytes(),
        };
        let origin = format!("http://{host}:{}", self.port);
        text = text.replace("{{ORIGIN}}", &origin);
        for (name, template_host) in &self.template_hosts {
            let value = format!("http://{template_host}:{}", self.port);
            text = text.replace(&format!("{{{{{name}}}}}"), &value);
        }
        if host == "cdp-stress.golden.localhost" {
            text = text.replace(
                "{{CDP_STRESS_PAGE_COUNT}}",
                &self
                    .cdp_stress_page_count
                    .load(Ordering::Acquire)
                    .to_string(),
            );
        }
        if content_type.starts_with("text/html") {
            text = inject_determinism_prelude(text);
        }
        text.into_bytes()
    }
}

fn is_cdp_stress_hold(host: &str, path: &str) -> bool {
    host.starts_with("hold-")
        && host.ends_with(".cdp-stress.golden.localhost")
        && path == "/_grab/stress-hold.js"
}

#[derive(Clone, Copy)]
struct ThreadExecutor;

impl hyper::rt::Executor<BoxSendFuture> for ThreadExecutor {
    fn execute(&self, future: BoxSendFuture) {
        thread::spawn(move || futures_lite::future::block_on(future));
    }
}

fn host_without_port(value: &str) -> Option<String> {
    let host = value.split(':').next()?.to_ascii_lowercase();
    if host.ends_with(".golden.localhost") {
        Some(host)
    } else {
        None
    }
}

fn resolve_file(origin: &Path, host: &str, request_path: &str) -> Option<PathBuf> {
    if host.is_empty() || request_path.split('/').any(|part| part == "..") {
        return None;
    }
    let host_root = origin.join("hosts").join(host);
    let requested = request_path.trim_start_matches('/');
    if requested.is_empty() {
        return Some(host_root.join("index.html"));
    }
    let candidate = host_root.join(requested);
    if candidate.is_dir() || request_path.ends_with('/') {
        Some(candidate.join("index.html"))
    } else {
        Some(candidate)
    }
}

fn response(
    status: StatusCode,
    content_type: &str,
    body: Vec<u8>,
    head: bool,
    allow: Option<&str>,
) -> Response<Full<Bytes>> {
    let body_len = body.len();
    let mut builder = Response::builder()
        .status(status)
        .header(CONTENT_TYPE, content_type)
        .header(CONTENT_LENGTH, body_len);
    if let Some(allow) = allow {
        builder = builder.header(ALLOW, allow);
    }
    builder
        .body(Full::new(if head {
            Bytes::new()
        } else {
            Bytes::from(body)
        }))
        .expect("construct golden fixture response")
}

fn content_type(path: &Path) -> &'static str {
    match path.extension().and_then(|extension| extension.to_str()) {
        Some("html" | "htm") => "text/html; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("js" | "mjs") => "application/javascript; charset=utf-8",
        Some("xml") => "application/xml; charset=utf-8",
        Some("txt") => "text/plain; charset=utf-8",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("svg") => "image/svg+xml",
        Some("json") => "application/json; charset=utf-8",
        _ => "application/octet-stream",
    }
}

fn is_textual(content_type: &str) -> bool {
    content_type.starts_with("text/")
        || content_type == "application/javascript; charset=utf-8"
        || content_type == "application/xml; charset=utf-8"
        || content_type == "application/json; charset=utf-8"
}

fn inject_determinism_prelude(html: String) -> String {
    const PRELUDE: &str = r#"<script data-golden-determinism>(function(){const NativeDate=Date;const epoch=1767225600000;function FrozenDate(...args){if(!new.target){return NativeDate();}return new NativeDate(...(args.length?args:[epoch]));}FrozenDate.prototype=NativeDate.prototype;Object.setPrototypeOf(FrozenDate,NativeDate);FrozenDate.now=()=>epoch;FrozenDate.parse=NativeDate.parse;FrozenDate.UTC=NativeDate.UTC;window.Date=FrozenDate;})();</script>"#;
    let lower = html.to_ascii_lowercase();
    if let Some(index) = lower.find("<head")
        && let Some(end) = lower[index..].find('>')
    {
        let offset = index + end + 1;
        let mut output = String::with_capacity(html.len() + PRELUDE.len());
        output.push_str(&html[..offset]);
        output.push_str(PRELUDE);
        output.push_str(&html[offset..]);
        return output;
    }
    format!("{PRELUDE}{html}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_prelude_freezes_implicit_dates_only() {
        let html = inject_determinism_prelude("<html><head></head><body></body></html>".into());
        assert!(html.starts_with("<html><head><script data-golden-determinism>"));
        assert!(html.contains(&FROZEN_EPOCH_MILLIS.to_string()));
    }

    #[test]
    fn file_resolution_rejects_parent_traversal() {
        assert!(
            resolve_file(
                Path::new("/tmp/origin"),
                "site.golden.localhost",
                "/../secret"
            )
            .is_none()
        );
    }
}
