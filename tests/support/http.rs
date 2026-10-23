use std::fs;
use std::io::{Read, Write};
use std::net::{Ipv6Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

#[derive(Clone, Debug)]
pub struct Request {
    pub method: String,
    pub target: String,
    pub headers: Vec<(String, String)>,
}

#[derive(Clone, Debug)]
pub struct RequestRecord {
    pub request: Request,
    pub status: u16,
    pub response_completed: bool,
}

pub struct Response {
    pub status: u16,
    pub content_type: &'static str,
    pub body: Vec<u8>,
    pub delay: Duration,
    pub chunk_delay: Duration,
    pub headers: Vec<(String, String)>,
    close_connection: bool,
}

impl Response {
    pub fn ok(content_type: &'static str, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status: 200,
            content_type,
            body: body.into(),
            delay: Duration::ZERO,
            chunk_delay: Duration::ZERO,
            headers: Vec::new(),
            close_connection: false,
        }
    }

    pub fn not_found() -> Self {
        Self {
            status: 404,
            content_type: "text/plain; charset=utf-8",
            body: b"not found\n".to_vec(),
            delay: Duration::ZERO,
            chunk_delay: Duration::ZERO,
            headers: Vec::new(),
            close_connection: false,
        }
    }

    pub fn with_delay(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self.close_connection = true;
        self
    }

    pub fn with_chunk_delay(mut self, delay: Duration) -> Self {
        self.chunk_delay = delay;
        self
    }

    pub fn with_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }
}

type Handler = Arc<dyn Fn(&Request) -> Response + Send + Sync + 'static>;

// Stress fixtures can open hundreds of short-lived browser connections. A
// fixed pool keeps the local origin from becoming the bottleneck or exhausting
// process thread resources while still serving independent delayed responses.
const HTTP_SERVER_WORKERS: usize = 64;

pub struct LocalHttpServer {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    port: u16,
    host: &'static str,
    requests: Arc<Mutex<Vec<RequestRecord>>>,
    changed: Arc<Condvar>,
}

impl LocalHttpServer {
    pub fn serve_dir(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        Self::bind_handler(move |request| file_response(&root, request))
    }

    pub fn bind_handler<F>(handler: F) -> Self
    where
        F: Fn(&Request) -> Response + Send + Sync + 'static,
    {
        Self::bind_handler_with_listener(
            TcpListener::bind(("127.0.0.1", 0)).expect("bind local HTTP server"),
            "127.0.0.1",
            HTTP_SERVER_WORKERS,
            handler,
        )
    }

    /// Binds an IPv6 loopback fixture with an explicit worker bound. This is
    /// used by high-tab Chromium tests whose virtual `*.localhost` hosts
    /// resolve to `::1`; normal tests retain the inexpensive IPv4 default.
    pub fn bind_ipv6_handler_with_workers<F>(workers: usize, handler: F) -> Self
    where
        F: Fn(&Request) -> Response + Send + Sync + 'static,
    {
        assert!(workers > 0, "HTTP fixture requires at least one worker");
        Self::bind_handler_with_listener(
            TcpListener::bind((Ipv6Addr::LOCALHOST, 0)).expect("bind IPv6 local HTTP server"),
            "[::1]",
            workers,
            handler,
        )
    }

    fn bind_handler_with_listener<F>(
        listener: TcpListener,
        host: &'static str,
        workers: usize,
        handler: F,
    ) -> Self
    where
        F: Fn(&Request) -> Response + Send + Sync + 'static,
    {
        listener
            .set_nonblocking(true)
            .expect("make local HTTP listener nonblocking");
        let port = listener
            .local_addr()
            .expect("read local HTTP address")
            .port();
        let stop = Arc::new(AtomicBool::new(false));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let changed = Arc::new(Condvar::new());
        let handler: Handler = Arc::new(handler);
        let stop_for_thread = Arc::clone(&stop);
        let (stream_tx, stream_rx) = mpsc::channel::<TcpStream>();
        let stream_rx = Arc::new(Mutex::new(stream_rx));
        let workers = (0..workers)
            .map(|_| {
                let handler = Arc::clone(&handler);
                let requests = Arc::clone(&requests);
                let changed = Arc::clone(&changed);
                let stream_rx = Arc::clone(&stream_rx);
                thread::spawn(move || {
                    loop {
                        let stream = match stream_rx.lock().expect("lock HTTP stream queue").recv()
                        {
                            Ok(stream) => stream,
                            Err(_) => return,
                        };
                        serve_connection(
                            stream,
                            Arc::clone(&handler),
                            Arc::clone(&requests),
                            Arc::clone(&changed),
                        );
                    }
                })
            })
            .collect::<Vec<_>>();
        let thread = thread::spawn(move || {
            while !stop_for_thread.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        if stream_tx.send(stream).is_err() {
                            return;
                        }
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(2));
                    }
                    Err(error) => panic!("local HTTP accept failed: {error}"),
                }
            }
            drop(stream_tx);
            for worker in workers {
                let _ = worker.join();
            }
        });
        Self {
            stop,
            thread: Some(thread),
            port,
            host,
            requests,
            changed,
        }
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn base_url(&self) -> String {
        format!("http://{}:{}", self.host, self.port)
    }

    pub fn url(&self, path: &str) -> String {
        format!("{}{}", self.base_url(), path)
    }

    pub fn requests(&self) -> Vec<RequestRecord> {
        self.requests.lock().expect("lock HTTP requests").clone()
    }

    pub fn wait_for_target(&self, target: &str, timeout: Duration) -> bool {
        let deadline = std::time::Instant::now() + timeout;
        let mut requests = self.requests.lock().expect("lock HTTP requests");
        loop {
            if requests
                .iter()
                .any(|record| record.request.target == target)
            {
                return true;
            }
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                return false;
            }
            let (next, result) = self
                .changed
                .wait_timeout(requests, remaining)
                .expect("wait for HTTP request");
            requests = next;
            if result.timed_out() {
                return requests
                    .iter()
                    .any(|record| record.request.target == target);
            }
        }
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Release);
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

fn serve_connection(
    mut stream: TcpStream,
    handler: Handler,
    requests: Arc<Mutex<Vec<RequestRecord>>>,
    changed: Arc<Condvar>,
) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
    let mut bytes = Vec::new();
    loop {
        let Some(request) = read_request(&mut stream, &mut bytes) else {
            return;
        };
        let response = handler(&request);
        let keep_alive = request_keeps_connection_alive(&request) && !response.close_connection;
        let status = response.status;
        if !response.delay.is_zero() {
            // Delayed stress responses should not monopolize an origin worker.
            thread::spawn(move || {
                thread::sleep(response.delay);
                let response_completed =
                    write_response(&mut stream, &request, response, keep_alive).is_ok();
                record_request(requests, changed, request, status, response_completed);
            });
            return;
        }
        let response_completed =
            write_response(&mut stream, &request, response, keep_alive).is_ok();
        record_request(
            Arc::clone(&requests),
            Arc::clone(&changed),
            request,
            status,
            response_completed,
        );
        if !response_completed || !keep_alive {
            return;
        }
    }
}

fn read_request(stream: &mut TcpStream, bytes: &mut Vec<u8>) -> Option<Request> {
    let mut buffer = [0u8; 1024];
    loop {
        if let Some(end) = bytes.windows(4).position(|window| window == b"\r\n\r\n") {
            let request_bytes = bytes.drain(..end + 4).collect::<Vec<_>>();
            let mut lines = request_bytes.split(|byte| *byte == b'\r' || *byte == b'\n');
            let request_line = String::from_utf8_lossy(lines.next().unwrap_or_default());
            let mut fields = request_line.split_whitespace();
            return Some(Request {
                method: fields.next().unwrap_or_default().to_owned(),
                target: fields.next().unwrap_or("/").to_owned(),
                headers: lines
                    .filter_map(|line| {
                        let line = String::from_utf8_lossy(line);
                        let (name, value) = line.split_once(':')?;
                        Some((name.trim().to_owned(), value.trim().to_owned()))
                    })
                    .collect(),
            });
        }
        let Ok(count) = stream.read(&mut buffer) else {
            return None;
        };
        if count == 0 {
            return None;
        }
        bytes.extend_from_slice(&buffer[..count]);
        if bytes.len() > 16 * 1024 {
            return None;
        }
    }
}

fn request_keeps_connection_alive(request: &Request) -> bool {
    !request.headers.iter().any(|(name, value)| {
        name.eq_ignore_ascii_case("connection") && value.eq_ignore_ascii_case("close")
    })
}

fn record_request(
    requests: Arc<Mutex<Vec<RequestRecord>>>,
    changed: Arc<Condvar>,
    request: Request,
    status: u16,
    response_completed: bool,
) {
    requests
        .lock()
        .expect("lock HTTP requests")
        .push(RequestRecord {
            request,
            status,
            response_completed,
        });
    changed.notify_all();
}

fn write_response(
    stream: &mut TcpStream,
    request: &Request,
    response: Response,
    keep_alive: bool,
) -> std::io::Result<()> {
    let reason = match response.status {
        200 => "OK",
        404 => "Not Found",
        500 => "Internal Server Error",
        _ => "Test Response",
    };
    let connection = if keep_alive { "keep-alive" } else { "close" };
    let headers = format!(
        "HTTP/1.1 {} {reason}\r\nContent-Length: {}\r\nContent-Type: {}\r\nConnection: {connection}\r\n",
        response.status,
        response.body.len(),
        response.content_type,
    );
    stream.write_all(headers.as_bytes())?;
    for (name, value) in response.headers {
        writeln!(stream, "{name}: {value}\r")?;
    }
    stream.write_all(b"\r\n")?;
    if request.method == "HEAD" {
        return Ok(());
    }
    let chunks = response.body.chunks(4096);
    for (index, chunk) in chunks.enumerate() {
        if index > 0 && !response.chunk_delay.is_zero() {
            thread::sleep(response.chunk_delay);
        }
        stream.write_all(chunk)?;
    }
    stream.flush()
}

fn file_response(root: &Path, request: &Request) -> Response {
    let path = request.target.split('?').next().unwrap_or("/");
    let relative = path.trim_start_matches('/');
    if relative.split('/').any(|part| part == "..") {
        return Response::not_found();
    }
    let mut path = root.join(relative);
    if relative.is_empty() || path.is_dir() {
        path = path.join("index.html");
    }
    match fs::read(&path) {
        Ok(body) => Response::ok(content_type(&path), body),
        Err(_) => Response::not_found(),
    }
}

fn content_type(path: &Path) -> &'static str {
    match path.extension().and_then(|extension| extension.to_str()) {
        Some("css") => "text/css; charset=utf-8",
        Some("html" | "htm") => "text/html; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("json") => "application/json",
        Some("xml") => "application/xml",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("woff") => "font/woff",
        Some("woff2") => "font/woff2",
        Some("mp4") => "video/mp4",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_types_cover_browser_fixture_resources() {
        assert_eq!(
            content_type(Path::new("page.html")),
            "text/html; charset=utf-8"
        );
        assert_eq!(
            content_type(Path::new("site.css")),
            "text/css; charset=utf-8"
        );
        assert_eq!(content_type(Path::new("font.woff2")), "font/woff2");
        assert_eq!(content_type(Path::new("video.mp4")), "video/mp4");
    }

    #[test]
    fn dynamic_routes_record_requests_and_support_head() {
        let server = LocalHttpServer::bind_handler(|request| {
            Response::ok("text/plain; charset=utf-8", request.target.clone())
        });
        let mut stream = TcpStream::connect(("127.0.0.1", server.port())).expect("connect server");
        stream
            .write_all(
                b"HEAD /dynamic?case=one HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
            )
            .expect("write HEAD request");
        let mut response = Vec::new();
        stream
            .read_to_end(&mut response)
            .expect("read HEAD response");
        let response = String::from_utf8(response).expect("response is UTF-8");
        assert!(response.starts_with("HTTP/1.1 200 OK"));
        assert!(response.ends_with("\r\n\r\n"));
        assert_eq!(server.requests()[0].request.target, "/dynamic?case=one");
    }

    #[test]
    fn file_routes_reject_parent_traversal() {
        let request = Request {
            method: "GET".to_owned(),
            target: "/../secret.txt".to_owned(),
            headers: Vec::new(),
        };
        assert_eq!(file_response(Path::new("/tmp"), &request).status, 404);
    }
}
