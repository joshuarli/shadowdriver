#![allow(dead_code)]

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::net::TcpListener;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use async_io::Async;
use futures_lite::{AsyncReadExt, AsyncWriteExt};

pub struct HttpResponse {
    pub status: &'static str,
    pub content_type: &'static str,
    pub headers: &'static [(&'static str, &'static str)],
    pub body: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct HttpRequest {
    pub host: String,
    pub method: String,
    pub path: String,
}

impl HttpRequest {
    fn is_document(&self) -> bool {
        self.method == "GET"
            && (self.path == "/"
                || self.path.ends_with('/')
                || !self
                    .path
                    .rsplit('/')
                    .next()
                    .unwrap_or_default()
                    .contains('.'))
    }
}

#[derive(Debug, Clone, Default)]
pub struct HostRequestSnapshot {
    pub active_documents: usize,
    pub peak_documents: usize,
}

#[derive(Debug, Clone, Default)]
pub struct RequestSnapshot {
    pub requests: Vec<HttpRequest>,
    pub active_documents: usize,
    pub peak_documents: usize,
    pub by_host: BTreeMap<String, HostRequestSnapshot>,
}

#[derive(Default)]
struct RequestState {
    requests: Vec<HttpRequest>,
    active_documents: usize,
    peak_documents: usize,
    by_host: BTreeMap<String, HostRequestSnapshot>,
}

#[derive(Clone)]
pub struct RequestObserver {
    state: Arc<(Mutex<RequestState>, Condvar)>,
}

impl RequestObserver {
    fn new() -> Self {
        Self {
            state: Arc::new((Mutex::new(RequestState::default()), Condvar::new())),
        }
    }

    fn started(&self, request: &HttpRequest) -> RequestActivity {
        let (state, changed) = &*self.state;
        let mut state = state.lock().expect("lock HTTP request observer");
        state.requests.push(request.clone());
        if request.is_document() {
            state.active_documents += 1;
            state.peak_documents = state.peak_documents.max(state.active_documents);
            let host = state.by_host.entry(request.host.clone()).or_default();
            host.active_documents += 1;
            host.peak_documents = host.peak_documents.max(host.active_documents);
        }
        changed.notify_all();
        RequestActivity {
            observer: self.clone(),
            request: request.clone(),
        }
    }

    fn finished(&self, request: &HttpRequest) {
        if !request.is_document() {
            return;
        }
        let (state, changed) = &*self.state;
        let mut state = state.lock().expect("lock HTTP request observer");
        state.active_documents = state.active_documents.saturating_sub(1);
        if let Some(host) = state.by_host.get_mut(&request.host) {
            host.active_documents = host.active_documents.saturating_sub(1);
        }
        changed.notify_all();
    }

    pub fn snapshot(&self) -> RequestSnapshot {
        let (state, _) = &*self.state;
        let state = state.lock().expect("lock HTTP request observer");
        RequestSnapshot {
            requests: state.requests.clone(),
            active_documents: state.active_documents,
            peak_documents: state.peak_documents,
            by_host: state.by_host.clone(),
        }
    }

    pub fn wait_for_document_peak(&self, documents: usize, timeout: Duration) -> bool {
        let (state, changed) = &*self.state;
        let deadline = Instant::now() + timeout;
        let mut state = state.lock().expect("lock HTTP request observer");
        while state.peak_documents < documents {
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            let (next, timed_out) = changed
                .wait_timeout(state, deadline.saturating_duration_since(now))
                .expect("wait for HTTP request observer");
            state = next;
            if timed_out.timed_out() && state.peak_documents < documents {
                return false;
            }
        }
        true
    }
}

struct RequestActivity {
    observer: RequestObserver,
    request: HttpRequest,
}

impl Drop for RequestActivity {
    fn drop(&mut self) {
        self.observer.finished(&self.request);
    }
}

#[derive(Clone)]
pub struct DocumentBarrier {
    target: usize,
    state: Arc<(Mutex<DocumentBarrierState>, Condvar)>,
}

#[derive(Default)]
struct DocumentBarrierState {
    arrived: usize,
    released: bool,
}

impl DocumentBarrier {
    pub fn new(target: usize) -> Self {
        Self {
            target,
            state: Arc::new((Mutex::new(DocumentBarrierState::default()), Condvar::new())),
        }
    }

    pub fn wait(&self) {
        let (state, changed) = &*self.state;
        let mut state = state.lock().expect("lock document barrier");
        state.arrived += 1;
        changed.notify_all();
        while !state.released {
            state = changed.wait(state).expect("wait for document barrier");
        }
    }

    pub fn wait_until_arrived(&self, timeout: Duration) -> bool {
        let (state, changed) = &*self.state;
        let deadline = Instant::now() + timeout;
        let mut state = state.lock().expect("lock document barrier");
        while state.arrived < self.target {
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            let (next, timed_out) = changed
                .wait_timeout(state, deadline.saturating_duration_since(now))
                .expect("wait for document barrier");
            state = next;
            if timed_out.timed_out() && state.arrived < self.target {
                return false;
            }
        }
        true
    }

    pub fn release(&self) {
        let (state, changed) = &*self.state;
        state.lock().expect("lock document barrier").released = true;
        changed.notify_all();
    }
}

type RequestHandler = Arc<dyn Fn(&HttpRequest) -> HttpResponse + Send + Sync>;

/// Test-only response control: advertise a body then close the socket before
/// sending it. Chromium reports this as an incomplete main document, allowing
/// browser-infrastructure recovery tests without an external fault injector.
const CLOSE_AFTER_HEADERS: (&str, &str) = ("X-Grab-Test-Close-After-Headers", "1");

pub struct LocalHttpServer {
    stop: Option<shadowdriver::rt::sync::oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
    port: u16,
    #[allow(dead_code)]
    connections: Arc<AtomicUsize>,
}

impl LocalHttpServer {
    #[allow(dead_code)]
    pub fn bind(site: std::path::PathBuf, log: std::path::PathBuf) -> Self {
        Self::bind_with_delay(site, log, None)
    }

    #[allow(dead_code)]
    pub fn bind_slow(site: std::path::PathBuf, log: std::path::PathBuf, delay: Duration) -> Self {
        Self::bind_with_delay(site, log, Some(delay))
    }

    fn bind_with_delay(
        site: std::path::PathBuf,
        log: std::path::PathBuf,
        delay: Option<Duration>,
    ) -> Self {
        let handler = Arc::new(move |request: &HttpRequest| {
            file_response(&site, &request.method, &request.path)
        });
        Self::bind_handler(handler, Some(log), delay, None)
    }

    #[allow(dead_code)]
    pub fn bind_dynamic<F>(handler: F) -> Self
    where
        F: Fn(&str, &str) -> HttpResponse + Send + Sync + 'static,
    {
        Self::bind_handler(
            Arc::new(move |request| handler(&request.method, &request.path)),
            None,
            None,
            None,
        )
    }

    pub fn bind_observed<F>(handler: F) -> (Self, RequestObserver)
    where
        F: Fn(&HttpRequest) -> HttpResponse + Send + Sync + 'static,
    {
        let observer = RequestObserver::new();
        let server = Self::bind_handler(Arc::new(handler), None, None, Some(observer.clone()));
        (server, observer)
    }

    fn bind_handler(
        handler: RequestHandler,
        log_path: Option<std::path::PathBuf>,
        delay: Option<Duration>,
        observer: Option<RequestObserver>,
    ) -> Self {
        let listener =
            Async::<TcpListener>::bind(([127, 0, 0, 1], 0)).expect("bind local HTTP server");
        let port = listener
            .get_ref()
            .local_addr()
            .expect("read local HTTP address")
            .port();
        let (stop, stop_rx) = shadowdriver::rt::sync::oneshot::channel();
        let connections = Arc::new(AtomicUsize::new(0));
        let connections_for_thread = Arc::clone(&connections);
        let thread = thread::spawn(move || {
            futures_lite::future::block_on(async move {
                let mut stop_rx = std::pin::pin!(stop_rx);
                let log = log_path.map(|path| {
                    Arc::new(Mutex::new(
                        fs::OpenOptions::new()
                            .create(true)
                            .append(true)
                            .open(path)
                            .expect("open local HTTP log"),
                    ))
                });
                loop {
                    let event = futures_lite::future::race(
                        async { Some(listener.accept().await) },
                        async {
                            let _ = stop_rx.as_mut().await;
                            None
                        },
                    )
                    .await;
                    let Some(connection) = event else { break };
                    match connection {
                        Ok((stream, _)) => {
                            connections_for_thread.fetch_add(1, Ordering::Relaxed);
                            let handler = Arc::clone(&handler);
                            let log = log.clone();
                            let observer = observer.clone();
                            thread::spawn(move || {
                                futures_lite::future::block_on(serve_connection(
                                    stream, handler, log, delay, observer,
                                ));
                            });
                        }
                        Err(error) => panic!("local HTTP accept failed: {error}"),
                    }
                }
            });
        });
        Self {
            stop: Some(stop),
            thread: Some(thread),
            port,
            connections,
        }
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    #[allow(dead_code)]
    pub fn connection_count(&self) -> usize {
        self.connections.load(Ordering::Relaxed)
    }

    pub fn stop(&mut self) {
        if let Some(stop) = self.stop.take() {
            stop.send(()).ok();
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for LocalHttpServer {
    fn drop(&mut self) {
        self.stop();
    }
}

async fn serve_connection(
    mut stream: Async<std::net::TcpStream>,
    handler: RequestHandler,
    log: Option<Arc<Mutex<fs::File>>>,
    delay: Option<Duration>,
    observer: Option<RequestObserver>,
) {
    let mut request = Vec::new();
    let mut buffer = [0u8; 1024];
    loop {
        while !request.windows(4).any(|window| window == b"\r\n\r\n") {
            let Ok(count) = stream.read(&mut buffer).await else {
                return;
            };
            if count == 0 {
                return;
            }
            request.extend_from_slice(&buffer[..count]);
            if request.len() > 16 * 1024 {
                return;
            }
        }
        let header_end = request
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .expect("request header")
            + 4;
        let header = request.drain(..header_end).collect::<Vec<_>>();
        let request_line = String::from_utf8_lossy(
            header
                .split(|byte| *byte == b'\r' || *byte == b'\n')
                .next()
                .unwrap_or_default(),
        );
        let mut fields = request_line.split_whitespace();
        let method = fields.next().unwrap_or("");
        let target = fields.next().unwrap_or("/");
        let host = header
            .split(|byte| *byte == b'\n')
            .find_map(|line| {
                let line = String::from_utf8_lossy(line);
                line.strip_prefix("Host:")
                    .or_else(|| line.strip_prefix("host:"))
                    .map(|value| value.trim().trim_end_matches('\r').to_string())
            })
            .unwrap_or_default();
        let request = HttpRequest {
            host,
            method: method.to_string(),
            path: target.split('?').next().unwrap_or(target).to_string(),
        };
        if let Some(log) = &log {
            writeln!(log.lock().expect("lock local HTTP log"), "{request_line}")
                .expect("write local HTTP log");
        }

        let _activity = observer.as_ref().map(|observer| observer.started(&request));
        let response = handler(&request);
        let close_after_headers = response.headers.iter().any(|header| {
            header.0.eq_ignore_ascii_case(CLOSE_AFTER_HEADERS.0) && header.1 == CLOSE_AFTER_HEADERS.1
        });
        let extra_headers = response
            .headers
            .iter()
            .filter(|header| !header.0.eq_ignore_ascii_case(CLOSE_AFTER_HEADERS.0))
            .map(|(name, value)| format!("{name}: {value}\r\n"))
            .collect::<String>();
        let headers = format!(
            "HTTP/1.1 {}\r\nContent-Length: {}\r\nContent-Type: {}\r\n{extra_headers}Connection: keep-alive\r\n\r\n",
            response.status,
            response.body.len(),
            response.content_type,
        );
        if stream.write_all(headers.as_bytes()).await.is_err() {
            return;
        }
        if close_after_headers {
            return;
        }
        if method != "HEAD" {
            let chunk_size = response.body.len().div_ceil(4).max(1);
            for chunk in response.body.chunks(chunk_size) {
                if let Some(delay) = delay {
                    async_io::Timer::after(delay).await;
                }
                if stream.write_all(chunk).await.is_err() {
                    return;
                }
            }
        }
    }
}

fn file_response(site: &Path, _method: &str, target: &str) -> HttpResponse {
    let path = target.split('?').next().unwrap_or("/");
    let relative = path.trim_start_matches('/');
    let relative = if relative.is_empty() {
        "index.html"
    } else {
        relative
    };
    let file_path = site.join(relative);
    let file_path = if file_path.is_dir() {
        file_path.join("index.html")
    } else {
        file_path
    };
    let file = if relative.split('/').any(|part| part == "..") {
        None
    } else {
        fs::read(file_path).ok()
    };
    let (status, body) = match file {
        Some(body) => ("200 OK", body),
        None => ("404 Not Found", b"not found\n".to_vec()),
    };
    let content_type = if relative.ends_with(".png") {
        "image/png"
    } else if relative.ends_with(".gif") {
        "image/gif"
    } else if relative.ends_with(".xml") {
        "application/xml"
    } else {
        "text/html; charset=utf-8"
    };
    HttpResponse {
        status,
        content_type,
        headers: &[],
        body,
    }
}
