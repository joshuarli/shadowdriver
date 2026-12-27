use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use http_body_util::Empty;
use hyper::body::Bytes;
use hyper::body::Incoming;
use hyper::client::conn::{http1, http2};
use hyper::{Request, Response};
use rustls::client::ClientConnection;
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, StreamOwned};

pub type RequestBody = Empty<Bytes>;

const H2_MAX_IDLE_CONNECTIONS: usize = 32;
const H2_IDLE_TIMEOUT: Duration = Duration::from_secs(60);
const H1_MAX_IDLE_CONNECTIONS: usize = 32;
const H1_IDLE_TIMEOUT: Duration = Duration::from_secs(60);

struct PooledH2 {
    sender: http2::SendRequest<RequestBody>,
    last_used: Instant,
}

#[derive(Default)]
struct H2Pool {
    connections: HashMap<String, PooledH2>,
}

impl H2Pool {
    fn take(&mut self, origin: &str) -> Option<http2::SendRequest<RequestBody>> {
        self.prune();
        if self
            .connections
            .get(origin)
            .is_some_and(|connection| connection.sender.is_closed())
        {
            self.connections.remove(origin);
            return None;
        }
        let connection = self.connections.get_mut(origin)?;
        connection.last_used = Instant::now();
        Some(connection.sender.clone())
    }

    fn insert(&mut self, origin: String, sender: http2::SendRequest<RequestBody>) {
        self.prune();
        self.connections.insert(
            origin,
            PooledH2 {
                sender,
                last_used: Instant::now(),
            },
        );
        while self.connections.len() > H2_MAX_IDLE_CONNECTIONS {
            let Some(oldest) = self
                .connections
                .iter()
                .min_by_key(|(_, connection)| connection.last_used)
                .map(|(origin, _)| origin.clone())
            else {
                break;
            };
            self.connections.remove(&oldest);
        }
    }

    fn prune(&mut self) {
        let now = Instant::now();
        self.connections.retain(|_, connection| {
            !connection.sender.is_closed()
                && now.duration_since(connection.last_used) < H2_IDLE_TIMEOUT
        });
    }
}

struct PooledH1 {
    sender: Arc<async_lock::Mutex<http1::SendRequest<RequestBody>>>,
    last_used: Instant,
}

#[derive(Default)]
struct H1Pool {
    connections: HashMap<String, Vec<PooledH1>>,
}

impl H1Pool {
    fn take(
        &mut self,
        origin: &str,
    ) -> Option<Arc<async_lock::Mutex<http1::SendRequest<RequestBody>>>> {
        self.prune();
        let connections = self.connections.get_mut(origin)?;
        for connection in connections {
            if let Some(sender) = connection.sender.try_lock()
                && !sender.is_closed()
                && sender.is_ready()
            {
                connection.last_used = Instant::now();
                return Some(Arc::clone(&connection.sender));
            }
        }
        None
    }

    fn insert(
        &mut self,
        origin: String,
        sender: http1::SendRequest<RequestBody>,
    ) -> Arc<async_lock::Mutex<http1::SendRequest<RequestBody>>> {
        self.prune();
        let sender = Arc::new(async_lock::Mutex::new(sender));
        let connections = self.connections.entry(origin).or_default();
        if connections.len() < H1_MAX_IDLE_CONNECTIONS {
            connections.push(PooledH1 {
                sender: Arc::clone(&sender),
                last_used: Instant::now(),
            });
        }
        sender
    }

    fn remove(
        &mut self,
        origin: &str,
        sender: &Arc<async_lock::Mutex<http1::SendRequest<RequestBody>>>,
    ) {
        if let Some(connections) = self.connections.get_mut(origin) {
            connections.retain(|connection| !Arc::ptr_eq(&connection.sender, sender));
            if connections.is_empty() {
                self.connections.remove(origin);
            }
        }
    }

    fn prune(&mut self) {
        let now = Instant::now();
        self.connections.retain(|_, connections| {
            connections.retain(|connection| {
                now.duration_since(connection.last_used) < H1_IDLE_TIMEOUT
                    && connection
                        .sender
                        .try_lock()
                        .is_none_or(|sender| !sender.is_closed())
            });
            !connections.is_empty()
        });
    }
}

#[derive(Clone)]
pub struct HttpClient {
    timeout: Duration,
    h2_connections: Arc<async_lock::Mutex<H2Pool>>,
    h2_connect_lock: Arc<async_lock::Mutex<()>>,
    h1_connections: Arc<async_lock::Mutex<H1Pool>>,
    h1_connect_lock: Arc<async_lock::Mutex<()>>,
    #[cfg(test)]
    force_http2: bool,
}

impl HttpClient {
    pub fn new(timeout: Duration) -> Self {
        Self {
            timeout,
            h2_connections: Arc::new(async_lock::Mutex::new(H2Pool::default())),
            h2_connect_lock: Arc::new(async_lock::Mutex::new(())),
            h1_connections: Arc::new(async_lock::Mutex::new(H1Pool::default())),
            h1_connect_lock: Arc::new(async_lock::Mutex::new(())),
            #[cfg(test)]
            force_http2: false,
        }
    }

    pub async fn request(
        &self,
        mut request: Request<RequestBody>,
    ) -> Result<Response<Incoming>, HttpError> {
        let uri = request.uri().clone();
        let host = uri
            .host()
            .ok_or_else(|| HttpError::Other("request URI has no host".into()))?;
        let host = host.to_owned();
        let port = uri.port_u16().unwrap_or_else(|| {
            if uri.scheme_str() == Some("https") {
                443
            } else {
                80
            }
        });
        let origin = format!("{}://{host}:{port}", uri.scheme_str().unwrap_or("http"));
        let https = uri.scheme_str() == Some("https");
        #[cfg(test)]
        let may_use_http2 = https || self.force_http2;
        #[cfg(not(test))]
        let may_use_http2 = https;
        add_host_header(&mut request, &uri, &host, port)?;
        // Convert to origin-form (just path + query) for HTTP/1.1 connections.
        // Hyper preserves the full absolute URI for proxy-style requests, but
        // direct connections use origin-form with the Host header.
        let path_and_query = uri.path_and_query().map(|pq| pq.as_str()).unwrap_or("/");
        let origin_uri: hyper::Uri = path_and_query
            .parse()
            .map_err(|e| HttpError::Other(format!("origin-form URI {path_and_query}: {e}")))?;
        *request.uri_mut() = origin_uri;
        if let Some(mut sender) = self.h2_connections.lock().await.take(&origin) {
            return sender.send_request(request).await.map_err(HttpError::hyper);
        }
        if let Some(sender) = self.h1_connections.lock().await.take(&origin) {
            return self.send_http1(&origin, sender, request).await;
        }
        let h1_connect_guard = if !may_use_http2 {
            Some(self.h1_connect_lock.lock().await)
        } else {
            None
        };
        if !may_use_http2 && let Some(sender) = self.h1_connections.lock().await.take(&origin) {
            drop(h1_connect_guard);
            return self.send_http1(&origin, sender, request).await;
        }
        // Serialize cache misses for origins that can use HTTP/2 so concurrent
        // requests cannot each open and handshake their own connection.
        let connect_guard = if may_use_http2 {
            Some(self.h2_connect_lock.lock().await)
        } else {
            None
        };
        if connect_guard.is_some()
            && let Some(mut sender) = self.h2_connections.lock().await.take(&origin)
        {
            drop(connect_guard);
            return sender.send_request(request).await.map_err(HttpError::hyper);
        }
        let host_owned = host.clone();
        let timeout = self.timeout;
        let connected = shadowdriver::rt::spawn_blocking(move || {
            connect_blocking(&host_owned, port, timeout, https)
        })
        .await
        .map_err(|error| HttpError::connect(error.to_string()))?
        .map_err(HttpError::connect)?;
        let (connected, negotiated_http2) = connected;
        let io = match connected {
            Connected::Plain(stream) => HttpIo::Plain(
                async_io::Async::new(stream)
                    .map_err(|error| HttpError::connect(error.to_string()))?,
            ),
            Connected::Tls(stream) => HttpIo::Tls(
                async_io::Async::new(TlsIo(stream))
                    .map_err(|error| HttpError::connect(error.to_string()))?,
            ),
        };
        let http2 = {
            #[cfg(test)]
            {
                negotiated_http2 || self.force_http2
            }
            #[cfg(not(test))]
            {
                negotiated_http2
            }
        };

        if http2 {
            let (sender, connection) = http2::Builder::new(FuturesExecutor)
                .handshake(HyperIo(io))
                .await
                .map_err(HttpError::hyper)?;
            shadowdriver::rt::spawn(async move {
                let _ = connection.await;
            });
            self.h2_connections
                .lock()
                .await
                .insert(origin, sender.clone());
            drop(connect_guard);
            let mut sender = sender;
            sender.send_request(request).await.map_err(HttpError::hyper)
        } else {
            let (sender, connection) = http1::handshake(HyperIo(io))
                .await
                .map_err(HttpError::hyper)?;
            shadowdriver::rt::spawn(async move {
                let _ = connection.await;
            });
            let sender = if let Some(sender) = self.h1_connections.lock().await.take(&origin) {
                sender
            } else {
                self.h1_connections
                    .lock()
                    .await
                    .insert(origin.clone(), sender)
            };
            drop(h1_connect_guard);
            drop(connect_guard);
            self.send_http1(&origin, sender, request).await
        }
    }

    async fn send_http1(
        &self,
        origin: &str,
        sender: Arc<async_lock::Mutex<http1::SendRequest<RequestBody>>>,
        request: Request<RequestBody>,
    ) -> Result<Response<Incoming>, HttpError> {
        let response = {
            let mut sender_guard = sender.lock().await;
            sender_guard.send_request(request)
        };
        let result = response.await.map_err(HttpError::hyper);
        if result.is_err() {
            self.h1_connections.lock().await.remove(origin, &sender);
        }
        result
    }
}

fn add_host_header(
    request: &mut Request<RequestBody>,
    uri: &hyper::Uri,
    host: &str,
    port: u16,
) -> Result<(), HttpError> {
    if request.headers().get(hyper::header::HOST).is_some() {
        return Ok(());
    }
    let host_header = if (uri.scheme_str() == Some("https") && port == 443)
        || (uri.scheme_str() != Some("https") && port == 80)
    {
        host.to_string()
    } else {
        format!("{host}:{port}")
    };
    request.headers_mut().insert(
        hyper::header::HOST,
        host_header
            .parse()
            .map_err(|e| HttpError::Other(format!("invalid host header: {e}")))?,
    );
    Ok(())
}

#[derive(Debug)]
pub enum HttpError {
    Connect(String),
    Hyper(hyper::Error),
    Other(String),
}

impl HttpError {
    fn connect(message: String) -> Self {
        Self::Connect(message)
    }

    fn hyper(error: hyper::Error) -> Self {
        Self::Hyper(error)
    }

    pub fn is_connect(&self) -> bool {
        matches!(self, Self::Connect(_))
    }
}

impl fmt::Display for HttpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Connect(message) => write!(f, "connection failed: {message}"),
            Self::Hyper(error) => error.fmt(f),
            Self::Other(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for HttpError {}

#[derive(Clone, Copy)]
struct FuturesExecutor;

impl<F> hyper::rt::Executor<F> for FuturesExecutor
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    fn execute(&self, future: F) {
        shadowdriver::rt::spawn(future);
    }
}

enum Connected {
    Plain(TcpStream),
    Tls(StreamOwned<ClientConnection, TcpStream>),
}

fn is_localhost_name(host: &str) -> bool {
    let name = host.trim_end_matches('.').to_ascii_lowercase();
    name == "localhost" || name.ends_with(".localhost")
}

fn connect_blocking(
    host: &str,
    port: u16,
    timeout: Duration,
    https: bool,
) -> Result<(Connected, bool), String> {
    let bare_host = host
        .strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'))
        .unwrap_or(host);
    let addresses = if is_localhost_name(bare_host) {
        vec![
            std::net::SocketAddr::new(
                std::net::IpAddr::V6(std::net::Ipv6Addr::LOCALHOST),
                port,
            ),
            std::net::SocketAddr::new(
                std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
                port,
            ),
        ]
    } else {
        (bare_host, port)
            .to_socket_addrs()
            .map_err(|error| error.to_string())?
            .collect::<Vec<_>>()
    };
    if addresses.is_empty() {
        return Err("DNS returned no addresses".to_string());
    }
    let mut last_error = None;
    let mut connected = None;
    for address in addresses {
        match TcpStream::connect_timeout(&address, timeout) {
            Ok(stream) => {
                connected = Some(stream);
                break;
            }
            Err(error) => last_error = Some(error),
        }
    }
    let stream = connected.ok_or_else(|| {
        last_error
            .map(|error| error.to_string())
            .unwrap_or_else(|| "DNS returned no addresses".to_string())
    })?;
    stream
        .set_read_timeout(Some(timeout))
        .map_err(|error| error.to_string())?;
    stream
        .set_write_timeout(Some(timeout))
        .map_err(|error| error.to_string())?;
    if !https {
        return Ok((Connected::Plain(stream), false));
    }

    let config = tls_client_config()?;
    let server_name = ServerName::try_from(bare_host.to_owned())
        .map_err(|error| format!("TLS setup: invalid server name: {error}"))?;
    let connection = ClientConnection::new(config, server_name)
        .map_err(|error| format!("TLS setup: {error}"))?;
    let mut stream = StreamOwned::new(connection, stream);
    while stream.conn.is_handshaking() {
        stream
            .conn
            .complete_io(&mut stream.sock)
            .map_err(|error| format!("TLS handshake: {error}"))?;
    }
    let http2 = stream
        .conn
        .alpn_protocol()
        .is_some_and(|protocol| protocol == b"h2");
    Ok((Connected::Tls(stream), http2))
}

fn tls_client_config() -> Result<Arc<ClientConfig>, String> {
    let native_certs = rustls_native_certs::load_native_certs();
    let mut roots = rustls::RootCertStore::empty();
    let (valid, _) = roots.add_parsable_certificates(native_certs.certs);
    if valid == 0 {
        return Err("TLS setup: no usable native root certificates found".to_string());
    }

    Ok(Arc::new(tls_client_config_with_roots(roots)?))
}

fn tls_client_config_with_roots(roots: rustls::RootCertStore) -> Result<ClientConfig, String> {
    let provider = Arc::new(rustls_graviola::default_provider());
    let mut config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|error| format!("TLS setup: {error}"))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Ok(config)
}

struct TlsIo(StreamOwned<ClientConnection, TcpStream>);

impl Read for TlsIo {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.0.read(buf)
    }
}

impl Write for TlsIo {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

#[cfg(unix)]
impl std::os::fd::AsFd for TlsIo {
    fn as_fd(&self) -> std::os::fd::BorrowedFd<'_> {
        self.0.get_ref().as_fd()
    }
}

#[cfg(windows)]
impl std::os::windows::io::AsSocket for TlsIo {
    fn as_socket(&self) -> std::os::windows::io::BorrowedSocket<'_> {
        self.0.get_ref().as_socket()
    }
}

// The TLS wrapper owns the same socket for its whole lifetime, so async-io's
// registration remains valid while the wrapper is moved between polls.
unsafe impl async_io::IoSafe for TlsIo {}

enum HttpIo {
    Plain(async_io::Async<TcpStream>),
    Tls(async_io::Async<TlsIo>),
}

impl futures_lite::io::AsyncRead for HttpIo {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut [u8],
    ) -> Poll<io::Result<usize>> {
        match self.as_mut().get_mut() {
            Self::Plain(stream) => Pin::new(stream).poll_read(cx, buf),
            Self::Tls(stream) => Pin::new(stream).poll_read(cx, buf),
        }
    }
}

impl futures_lite::io::AsyncWrite for HttpIo {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        match self.as_mut().get_mut() {
            Self::Plain(stream) => Pin::new(stream).poll_write(cx, buf),
            Self::Tls(stream) => Pin::new(stream).poll_write(cx, buf),
        }
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.as_mut().get_mut() {
            Self::Plain(stream) => Pin::new(stream).poll_flush(cx),
            Self::Tls(stream) => Pin::new(stream).poll_flush(cx),
        }
    }

    fn poll_close(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.as_mut().get_mut() {
            Self::Plain(stream) => Pin::new(stream).poll_close(cx),
            Self::Tls(stream) => Pin::new(stream).poll_close(cx),
        }
    }
}

impl Unpin for HttpIo {}

struct HyperIo<T>(T);

impl<T> hyper::rt::Read for HyperIo<T>
where
    T: futures_lite::io::AsyncRead + Unpin,
{
    fn poll_read(
        mut self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        mut buf: hyper::rt::ReadBufCursor<'_>,
    ) -> Poll<io::Result<()>> {
        let mut bytes = vec![0; buf.remaining()];
        match Pin::new(&mut self.as_mut().get_mut().0).poll_read(_cx, &mut bytes) {
            Poll::Ready(Ok(0)) => Poll::Ready(Ok(())),
            Poll::Ready(Ok(n)) => {
                buf.put_slice(&bytes[..n]);
                Poll::Ready(Ok(()))
            }
            Poll::Ready(Err(error)) => Poll::Ready(Err(error)),
            Poll::Pending => Poll::Pending,
        }
    }
}

impl<T> hyper::rt::Write for HyperIo<T>
where
    T: futures_lite::io::AsyncWrite + Unpin,
{
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.as_mut().get_mut().0).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.as_mut().get_mut().0).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.as_mut().get_mut().0).poll_close(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::{HttpClient, tls_client_config_with_roots};
    use futures_lite::{AsyncReadExt, AsyncWriteExt};
    use h2::server;
    use http_body_util::{BodyExt, Empty};
    use hyper::{HeaderMap, Method, Request, StatusCode, Version, body::Bytes};
    use std::net::TcpListener;
    use std::thread;
    use std::time::Duration;

    #[test]
    fn tls_client_config_uses_graviola_with_tls12_tls13_and_alpn() {
        let config = tls_client_config_with_roots(rustls::RootCertStore::empty())
            .expect("build rustls client config");
        assert_eq!(
            config.alpn_protocols,
            [b"h2".to_vec(), b"http/1.1".to_vec()]
        );
        assert!(
            config
                .crypto_provider()
                .cipher_suites
                .iter()
                .any(|suite| std::ptr::eq(suite.version(), &rustls::version::TLS12))
        );
        assert!(
            config
                .crypto_provider()
                .cipher_suites
                .iter()
                .any(|suite| std::ptr::eq(suite.version(), &rustls::version::TLS13))
        );
        assert_eq!(
            config.crypto_provider().cipher_suites.len(),
            rustls_graviola::default_provider().cipher_suites.len()
        );
    }

    #[test]
    fn http_client_rejects_relative_uri() {
        let request = Request::builder()
            .method(Method::GET)
            .uri("/relative")
            .body(Empty::<hyper::body::Bytes>::new())
            .expect("request");
        let error = async_io::block_on(HttpClient::new(Duration::from_secs(1)).request(request))
            .expect_err("relative URI should be rejected");
        assert_eq!(error.to_string(), "request URI has no host");
    }

    #[test]
    fn http1_pool_reuses_one_connection() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("test listener");
        let port = listener.local_addr().expect("test address").port();
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().expect("accept client");
            async_io::block_on(async move {
                let mut stream = async_io::Async::new(stream).expect("async test stream");
                let mut request = Vec::new();
                let mut buffer = [0u8; 1024];
                for (path, body) in [
                    ("/first", b"first".as_slice()),
                    ("/second", b"second".as_slice()),
                ] {
                    request.clear();
                    while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                        let count = stream.read(&mut buffer).await.expect("read request");
                        assert!(count > 0, "client opened a new connection");
                        request.extend_from_slice(&buffer[..count]);
                    }
                    let request_line = String::from_utf8_lossy(
                        request
                            .split(|byte| *byte == b'\r' || *byte == b'\n')
                            .next()
                            .expect("request line"),
                    );
                    assert!(
                        request_line.contains(path),
                        "unexpected request: {request_line}"
                    );
                    let headers = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n",
                        body.len()
                    );
                    stream
                        .write_all(headers.as_bytes())
                        .await
                        .expect("write response headers");
                    stream.write_all(body).await.expect("write response body");
                }
            });
        });

        let client = HttpClient::new(Duration::from_secs(5));
        for (path, expected) in [
            ("/first", b"first".as_slice()),
            ("/second", b"second".as_slice()),
        ] {
            let request = Request::builder()
                .method(Method::GET)
                .uri(format!("http://127.0.0.1:{port}{path}"))
                .body(Empty::<hyper::body::Bytes>::new())
                .expect("request");
            let response = async_io::block_on(client.request(request)).expect("HTTP/1 request");
            let body = async_io::block_on(response.into_body().collect())
                .expect("response body")
                .to_bytes();
            assert_eq!(&body[..], expected);
        }
        server.join().expect("server thread");
    }

    #[test]
    fn http2_prior_knowledge_concurrent_requests_reuse_one_connection() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("test listener");
        let port = listener.local_addr().expect("test address").port();

        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().expect("accept client");
            async_io::block_on(async move {
                let stream = async_io::Async::new(stream).expect("async test stream");
                let mut connection = server::handshake(stream).await.expect("h2 handshake");
                for _ in 0..3 {
                    let (request, mut respond) = connection
                        .accept()
                        .await
                        .expect("request result")
                        .expect("request");
                    assert_eq!(request.version(), Version::HTTP_2);
                    assert_eq!(request.method(), Method::GET);
                    assert_eq!(
                        request
                            .headers()
                            .get("x-test")
                            .and_then(|value| value.to_str().ok()),
                        Some("present")
                    );
                    let body = match request.uri().path() {
                        "/h2-proof" => b"http2 works" as &[u8],
                        "/h2-proof-again" => b"same connection",
                        "/h2-proof-third" => b"still same connection",
                        path => panic!("unexpected path: {path}"),
                    };

                    respond
                        .send_informational(
                            hyper::Response::builder()
                                .status(103)
                                .header("x-h2-info", "yes")
                                .body(())
                                .expect("informational response"),
                        )
                        .expect("send informational response");
                    let mut send = respond
                        .send_response(
                            hyper::Response::builder()
                                .status(StatusCode::OK)
                                .header("content-type", "text/plain")
                                .body(())
                                .expect("response"),
                            false,
                        )
                        .expect("send response");
                    send.send_data(Bytes::copy_from_slice(body), false)
                        .expect("send body");
                    let mut trailers = HeaderMap::new();
                    trailers.insert("x-h2-trailer", "yes".parse().expect("trailer value"));
                    send.send_trailers(trailers).expect("send trailers");
                }
                connection.graceful_shutdown();
                futures_lite::future::poll_fn(|cx| connection.poll_closed(cx))
                    .await
                    .expect("close h2 connection");
            });
        });

        let mut client = HttpClient::new(Duration::from_secs(5));
        // macOS's Security Framework backend does not expose server-side ALPN
        // selection, so this portable test uses HTTP/2 prior knowledge. The
        // production HTTPS path still selects HTTP/2 from client-side ALPN.
        client.force_http2 = true;
        let request = |path: &str| {
            Request::builder()
                .method(Method::GET)
                .uri(format!("http://127.0.0.1:{port}{path}"))
                .header("x-test", "present")
                .body(Empty::<hyper::body::Bytes>::new())
                .expect("request")
        };
        let first = request("/h2-proof");
        let second = request("/h2-proof-again");
        let (first, second) = async_io::block_on(futures_lite::future::zip(
            client.request(first),
            client.request(second),
        ));
        for (response, expected_body) in [
            (
                first.expect("first HTTP/2 request"),
                b"http2 works" as &[u8],
            ),
            (second.expect("second HTTP/2 request"), b"same connection"),
        ] {
            assert_eq!(response.version(), Version::HTTP_2);
            assert_eq!(response.status(), StatusCode::OK);
            let collected =
                async_io::block_on(response.into_body().collect()).expect("response body");
            let trailers = collected.trailers().cloned().expect("response trailers");
            let body = collected.to_bytes();
            assert_eq!(&body[..], expected_body);
            assert_eq!(trailers["x-h2-trailer"], "yes");
        }

        let request = request("/h2-proof-third");
        let response = async_io::block_on(client.request(request)).expect("third HTTP/2 request");
        assert_eq!(response.version(), Version::HTTP_2);
        assert_eq!(response.status(), StatusCode::OK);
        let collected = async_io::block_on(response.into_body().collect()).expect("response body");
        let trailers = collected.trailers().cloned().expect("response trailers");
        let body = collected.to_bytes();
        assert_eq!(&body[..], b"still same connection");
        assert_eq!(trailers["x-h2-trailer"], "yes");
        server.join().expect("server thread");
    }

    #[test]
    fn http2_pool_reconnects_after_connection_close() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("test listener");
        let port = listener.local_addr().expect("test address").port();
        let (closed_tx, closed_rx) = std::sync::mpsc::channel();

        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().expect("accept first client");
            async_io::block_on(async move {
                let stream = async_io::Async::new(stream).expect("async first stream");
                let mut connection = server::handshake(stream).await.expect("first h2 handshake");
                let (request, mut respond) = connection
                    .accept()
                    .await
                    .expect("first request result")
                    .expect("first request");
                assert_eq!(request.uri().path(), "/first");
                let mut send = respond
                    .send_response(
                        hyper::Response::builder()
                            .status(StatusCode::OK)
                            .body(())
                            .expect("first response"),
                        false,
                    )
                    .expect("send first response");
                send.send_data(Bytes::from_static(b"first"), true)
                    .expect("send first body");
                connection.graceful_shutdown();
                futures_lite::future::poll_fn(|cx| connection.poll_closed(cx))
                    .await
                    .expect("close first h2 connection");
            });
            closed_tx.send(()).expect("signal closed connection");

            let (stream, _) = listener.accept().expect("accept second client");
            async_io::block_on(async move {
                let stream = async_io::Async::new(stream).expect("async second stream");
                let mut connection = server::handshake(stream)
                    .await
                    .expect("second h2 handshake");
                let (request, mut respond) = connection
                    .accept()
                    .await
                    .expect("second request result")
                    .expect("second request");
                assert_eq!(request.uri().path(), "/second");
                let mut send = respond
                    .send_response(
                        hyper::Response::builder()
                            .status(StatusCode::OK)
                            .body(())
                            .expect("second response"),
                        false,
                    )
                    .expect("send second response");
                send.send_data(Bytes::from_static(b"second"), true)
                    .expect("send second body");
                connection.graceful_shutdown();
                futures_lite::future::poll_fn(|cx| connection.poll_closed(cx))
                    .await
                    .expect("close second h2 connection");
            });
        });

        let mut client = HttpClient::new(Duration::from_secs(5));
        client.force_http2 = true;
        let request = |path: &str| {
            Request::builder()
                .method(Method::GET)
                .uri(format!("http://127.0.0.1:{port}{path}"))
                .body(Empty::<hyper::body::Bytes>::new())
                .expect("request")
        };

        let first = async_io::block_on(client.request(request("/first"))).expect("first request");
        let first_body = async_io::block_on(first.into_body().collect())
            .expect("first response body")
            .to_bytes();
        assert_eq!(&first_body[..], b"first");
        closed_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("first connection closes");
        thread::sleep(Duration::from_millis(25));

        let second =
            async_io::block_on(client.request(request("/second"))).expect("second request");
        let second_body = async_io::block_on(second.into_body().collect())
            .expect("second response body")
            .to_bytes();
        assert_eq!(&second_body[..], b"second");
        server.join().expect("server thread");
    }
}
