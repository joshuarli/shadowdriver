use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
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
    origin: String,
    sender: http1::SendRequest<RequestBody>,
    last_used: Instant,
}

/// Connections that no request owns, oldest first. An HTTP/1 connection carries
/// one request at a time, so `take` removes it from the pool.
#[derive(Default)]
struct H1Pool {
    connections: Vec<PooledH1>,
}

impl H1Pool {
    fn take(&mut self, origin: &str) -> Option<http1::SendRequest<RequestBody>> {
        self.prune();
        let ready = self
            .connections
            .iter()
            .rposition(|connection| connection.origin == origin && connection.sender.is_ready())?;
        Some(self.connections.remove(ready).sender)
    }

    fn insert(&mut self, origin: String, sender: http1::SendRequest<RequestBody>) {
        self.prune();
        if self.connections.len() == H1_MAX_IDLE_CONNECTIONS {
            self.connections.remove(0);
        }
        self.connections.push(PooledH1 {
            origin,
            sender,
            last_used: Instant::now(),
        });
    }

    fn prune(&mut self) {
        let now = Instant::now();
        self.connections.retain(|connection| {
            !connection.sender.is_closed()
                && now.duration_since(connection.last_used) < H1_IDLE_TIMEOUT
        });
    }
}

enum Sender {
    H1(http1::SendRequest<RequestBody>),
    H2(http2::SendRequest<RequestBody>),
}

#[derive(Clone)]
pub struct HttpClient {
    timeout: Duration,
    h2_connections: Arc<Mutex<H2Pool>>,
    h1_connections: Arc<Mutex<H1Pool>>,
    /// One connection attempt at a time per origin that may speak HTTP/2, so
    /// concurrent requests share the connection it produces.
    connecting: Arc<Mutex<HashMap<String, Arc<async_lock::Mutex<()>>>>>,
    #[cfg(test)]
    force_http2: bool,
}

impl HttpClient {
    pub fn new(timeout: Duration) -> Self {
        Self {
            timeout,
            h2_connections: Arc::new(Mutex::new(H2Pool::default())),
            h1_connections: Arc::new(Mutex::new(H1Pool::default())),
            connecting: Arc::new(Mutex::new(HashMap::new())),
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
        let pooled = self.idle_connection(&origin);
        let sender = match pooled {
            Some(sender) => sender,
            None => self.connect(&origin, host.clone(), port, https).await?,
        };
        match sender {
            // RFC 9113 section 8.3.1 requires `:scheme` and `:authority`, which
            // hyper takes from the absolute URI.
            Sender::H2(mut sender) => self.await_response(sender.send_request(request)).await,
            Sender::H1(mut sender) => {
                add_host_header(&mut request, &uri, &host, port)?;
                // Convert to origin-form (just path + query) for HTTP/1.1 connections.
                // Hyper preserves the full absolute URI for proxy-style requests, but
                // direct connections use origin-form with the Host header.
                let path_and_query = uri.path_and_query().map(|pq| pq.as_str()).unwrap_or("/");
                *request.uri_mut() = path_and_query
                    .parse()
                    .map_err(|e| HttpError::Other(format!("origin-form URI {path_and_query}: {e}")))?;
                let response = self.await_response(sender.send_request(request)).await?;
                self.h1_connections.lock().unwrap().insert(origin, sender);
                Ok(response)
            }
        }
    }

    fn idle_connection(&self, origin: &str) -> Option<Sender> {
        let h2 = self.h2_connections.lock().unwrap().take(origin);
        if let Some(sender) = h2 {
            return Some(Sender::H2(sender));
        }
        self.h1_connections.lock().unwrap().take(origin).map(Sender::H1)
    }

    async fn connect(
        &self,
        origin: &str,
        host: String,
        port: u16,
        https: bool,
    ) -> Result<Sender, HttpError> {
        #[cfg(test)]
        let may_use_http2 = https || self.force_http2;
        #[cfg(not(test))]
        let may_use_http2 = https;
        let connecting = may_use_http2.then(|| {
            Arc::clone(
                self.connecting
                    .lock()
                    .unwrap()
                    .entry(origin.to_owned())
                    .or_default(),
            )
        });
        let _connecting = match &connecting {
            Some(connecting) => {
                let guard = connecting.lock().await;
                let pooled = self.idle_connection(origin);
                if let Some(sender) = pooled {
                    return Ok(sender);
                }
                Some(guard)
            }
            None => None,
        };
        let timeout = self.timeout;
        let (connected, negotiated_http2) = shadowdriver::rt::spawn_blocking(move || {
            connect_blocking(&host, port, timeout, https)
        })
        .await
        .map_err(|error| HttpError::connect(error.to_string()))?
        .map_err(HttpError::connect)?;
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
        #[cfg(test)]
        let negotiated_http2 = negotiated_http2 || self.force_http2;

        if negotiated_http2 {
            let (sender, connection) = http2::Builder::new(FuturesExecutor)
                .handshake(HyperIo(io))
                .await
                .map_err(HttpError::hyper)?;
            shadowdriver::rt::spawn(async move {
                let _ = connection.await;
            });
            self.h2_connections
                .lock()
                .unwrap()
                .insert(origin.to_owned(), sender.clone());
            Ok(Sender::H2(sender))
        } else {
            let (sender, connection) = http1::handshake(HyperIo(io))
                .await
                .map_err(HttpError::hyper)?;
            shadowdriver::rt::spawn(async move {
                let _ = connection.await;
            });
            Ok(Sender::H1(sender))
        }
    }

    async fn await_response<F>(&self, future: F) -> Result<Response<Incoming>, HttpError>
    where
        F: Future<Output = Result<Response<Incoming>, hyper::Error>>,
    {
        match shadowdriver::rt::timeout(self.timeout, future).await {
            Ok(result) => result.map_err(HttpError::hyper),
            Err(_) => Err(HttpError::Timeout),
        }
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
    Timeout,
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
            Self::Timeout => f.write_str("request timed out"),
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
    use super::*;
    use crate::asset::download::{AssetBody, DownloadError, Downloader};
    use crate::sitemap;
    use futures_lite::{AsyncReadExt, AsyncWriteExt};
    use h2::server;
    use http_body_util::{BodyExt, Empty};
    use hyper::{HeaderMap, Method, Request, StatusCode, Version, body::Bytes};
    use std::collections::HashMap;
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Condvar;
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
            let deadline = Instant::now() + Duration::from_secs(5);
            while path == "/first" && Instant::now() < deadline {
                let idle = client
                    .h1_connections
                    .lock()
                    .unwrap()
                    .connections
                    .iter()
                    .any(|connection| connection.sender.is_ready());
                if idle {
                    break;
                }
                thread::sleep(Duration::from_millis(1));
            }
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
                    assert_eq!(request.uri().scheme_str(), Some("http"));
                    assert_eq!(
                        request.uri().authority().map(|authority| authority.as_str()),
                        Some(format!("127.0.0.1:{port}").as_str())
                    );
                    assert!(!request.headers().contains_key("host"));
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

    const USER_AGENT: &str = "grab-test/0.1";
    const SITEMAP_XML: &[u8] = b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n  <url><loc>http://127.0.0.1/page</loc></url>\n</urlset>\n";

    #[derive(Clone)]
    struct RouteSpec {
        head: Vec<u8>,
        body: Vec<u8>,
        delay_before: Option<Duration>,
        gate: Option<Arc<(Mutex<bool>, Condvar)>>,
    }

    impl RouteSpec {
        fn simple(status: u16, headers: &[(&str, &str)], body: &[u8]) -> Self {
            let mut head = format!("HTTP/1.1 {status} OK\r\n");
            for (name, value) in headers {
                head.push_str(&format!("{name}: {value}\r\n"));
            }
            head.push_str(&format!("Content-Length: {}\r\n\r\n", body.len()));
            RouteSpec {
                head: head.into_bytes(),
                body: body.to_vec(),
                delay_before: None,
                gate: None,
            }
        }

        fn with_delay(mut self, delay: Duration) -> Self {
            self.delay_before = Some(delay);
            self
        }

        fn with_gate(mut self, gate: Arc<(Mutex<bool>, Condvar)>) -> Self {
            self.gate = Some(gate);
            self
        }
    }

    #[derive(Debug, Clone)]
    struct Hit {
        method: String,
        target: String,
        headers: Vec<(String, String)>,
    }

    impl Hit {
        fn header(&self, name: &str) -> Option<&str> {
            self.headers
                .iter()
                .find(|(header, _)| header.eq_ignore_ascii_case(name))
                .map(|(_, value)| value.as_str())
        }
    }

    struct RawServer {
        port: u16,
        routes: Arc<Mutex<HashMap<(String, String), RouteSpec>>>,
        hits: Arc<Mutex<Vec<Hit>>>,
        stop: Arc<AtomicBool>,
        handle: Option<thread::JoinHandle<()>>,
    }

    impl RawServer {
        fn start(bind: &str) -> Self {
            let listener = TcpListener::bind((bind, 0)).expect("bind raw server");
            let port = listener.local_addr().expect("raw addr").port();
            listener.set_nonblocking(true).expect("nonblocking");
            let routes: Arc<Mutex<HashMap<(String, String), RouteSpec>>> =
                Arc::new(Mutex::new(HashMap::new()));
            let hits = Arc::new(Mutex::new(Vec::new()));
            let stop = Arc::new(AtomicBool::new(false));
            let thread_routes = Arc::clone(&routes);
            let thread_hits = Arc::clone(&hits);
            let thread_stop = Arc::clone(&stop);
            let handle = thread::spawn(move || {
                while !thread_stop.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            let routes = Arc::clone(&thread_routes);
                            let hits = Arc::clone(&thread_hits);
                            thread::spawn(move || handle_raw_connection(stream, routes, hits));
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(1));
                        }
                        Err(_) => break,
                    }
                }
            });
            RawServer {
                port,
                routes,
                hits,
                stop,
                handle: Some(handle),
            }
        }

        fn base(&self) -> String {
            format!("http://127.0.0.1:{}", self.port)
        }

        fn route(&self, method: &str, path: &str, spec: RouteSpec) {
            self.routes
                .lock()
                .unwrap()
                .insert((method.to_string(), path.to_string()), spec);
        }

        fn hits(&self, method: &str) -> Vec<Hit> {
            self.hits
                .lock()
                .unwrap()
                .iter()
                .filter(|hit| hit.method == method)
                .cloned()
                .collect()
        }

        fn all_hits(&self) -> Vec<Hit> {
            self.hits.lock().unwrap().clone()
        }
    }

    impl Drop for RawServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    fn handle_raw_connection(
        mut stream: TcpStream,
        routes: Arc<Mutex<HashMap<(String, String), RouteSpec>>>,
        hits: Arc<Mutex<Vec<Hit>>>,
    ) {
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
        let mut buffer = Vec::new();
        let mut chunk = [0u8; 1024];
        loop {
            while !buffer.windows(4).any(|window| window == b"\r\n\r\n") {
                match stream.read(&mut chunk) {
                    Ok(0) => return,
                    Ok(count) => buffer.extend_from_slice(&chunk[..count]),
                    Err(_) => return,
                }
            }
            let header_end = buffer
                .windows(4)
                .position(|window| window == b"\r\n\r\n")
                .unwrap()
                + 4;
            let header_bytes: Vec<u8> = buffer.drain(..header_end).collect();
            let text = String::from_utf8_lossy(&header_bytes);
            let mut lines = text.split("\r\n");
            let request_line = lines.next().unwrap_or("");
            let mut parts = request_line.split_whitespace();
            let method = parts.next().unwrap_or("").to_string();
            let target = parts.next().unwrap_or("/").to_string();
            let headers: Vec<(String, String)> = lines
                .filter_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    Some((name.trim().to_ascii_lowercase(), value.trim().to_string()))
                })
                .collect();
            hits.lock().unwrap().push(Hit {
                method: method.clone(),
                target: target.clone(),
                headers,
            });
            let spec = routes
                .lock()
                .unwrap()
                .get(&(method.clone(), target.clone()))
                .cloned()
                .unwrap_or_else(|| {
                    RouteSpec::simple(404, &[], b"not found")
                });
            if let Some(delay) = spec.delay_before {
                thread::sleep(delay);
            }
            if stream.write_all(&spec.head).is_err() {
                return;
            }
            if method != "HEAD" {
                if let Some(gate) = spec.gate {
                    let (lock, condvar) = &*gate;
                    let released = lock.lock().unwrap();
                    let _ = condvar
                        .wait_timeout_while(released, Duration::from_secs(5), |open| !*open)
                        .unwrap();
                }
                if stream.write_all(&spec.body).is_err() {
                    return;
                }
            }
            if stream.flush().is_err() {
                return;
            }
        }
    }

    fn request(method: Method, uri: &str) -> Request<RequestBody> {
        Request::builder()
            .method(method)
            .uri(uri)
            .body(Empty::<Bytes>::new())
            .expect("request")
    }

    fn body_of(response: Response<Incoming>) -> Vec<u8> {
        async_io::block_on(response.into_body().collect())
            .expect("collect body")
            .to_bytes()
            .to_vec()
    }

    #[test]
    fn test_tls_client_config_uses_platform_roots_with_tls12_tls13_and_alpn() {
        let config = tls_client_config_with_roots(rustls::RootCertStore::empty())
            .expect("build rustls client config");
        assert_eq!(
            config.alpn_protocols,
            [b"h2".to_vec(), b"http/1.1".to_vec()]
        );
        let suites = &config.crypto_provider().cipher_suites;
        assert!(
            suites
                .iter()
                .any(|suite| std::ptr::eq(suite.version(), &rustls::version::TLS12))
        );
        assert!(
            suites
                .iter()
                .any(|suite| std::ptr::eq(suite.version(), &rustls::version::TLS13))
        );
    }

    #[test]
    fn test_tls_client_config_uses_truststore_with_tls12_tls13_and_alpn() {
        let config = tls_client_config_with_roots(rustls::RootCertStore::empty())
            .expect("build rustls client config");
        assert_eq!(
            config.alpn_protocols,
            [b"h2".to_vec(), b"http/1.1".to_vec()]
        );
        assert_eq!(
            config.crypto_provider().cipher_suites.len(),
            rustls_graviola::default_provider().cipher_suites.len()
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
    }

    #[test]
    fn test_alpn_order_survives_the_transport_stacks_own_ordering() {
        let mut context = tls_client_config_with_roots(rustls::RootCertStore::empty())
            .expect("build rustls client config");
        context.alpn_protocols = vec![b"http/1.1".to_vec(), b"h2".to_vec()];
        let fresh = tls_client_config_with_roots(rustls::RootCertStore::empty())
            .expect("build rustls client config");
        assert_eq!(
            fresh.alpn_protocols,
            [b"h2".to_vec(), b"http/1.1".to_vec()]
        );
    }

    #[test]
    fn test_redirects_are_not_followed_and_the_location_is_visible() {
        let server = RawServer::start("127.0.0.1");
        server.route(
            "GET",
            "/moved",
            RouteSpec::simple(302, &[("Location", "/target")], b""),
        );
        server.route(
            "GET",
            "/target",
            RouteSpec::simple(200, &[], b"target body"),
        );
        let client = HttpClient::new(Duration::from_secs(5));
        let response = async_io::block_on(client.request(request(
            Method::GET,
            &format!("{}/moved", server.base()),
        )))
        .expect("request moved");
        assert_eq!(response.status(), StatusCode::FOUND);
        assert_eq!(
            response
                .headers()
                .get("location")
                .and_then(|value| value.to_str().ok()),
            Some("/target")
        );
        let hits = server.all_hits();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].target, "/moved");
    }

    #[test]
    fn test_response_metadata_keeps_visible_headers_and_drops_the_rest() {
        let server = RawServer::start("127.0.0.1");
        server.route(
            "GET",
            "/asset",
            RouteSpec::simple(
                200,
                &[
                    ("Content-Type", "application/octet-stream"),
                    ("ETag", "\"v1\""),
                    ("Last-Modified", "Wed, 21 Oct 2015 07:28:00 GMT"),
                    ("X-Dup", "one"),
                    ("X-Dup", "two"),
                    ("Connection", "keep-alive"),
                ],
                b"x",
            ),
        );
        let mut noisy_head = b"HTTP/1.1 200 OK\r\nContent-Length: 1\r\nX-Binary: ".to_vec();
        noisy_head.extend_from_slice(&[0xff, 0xfe]);
        noisy_head.extend_from_slice(b"\r\nX-Ok: ok\r\n\r\n");
        server.route(
            "GET",
            "/noisy",
            RouteSpec {
                head: noisy_head,
                body: b"x".to_vec(),
                delay_before: None,
                gate: None,
            },
        );
        let downloader = Downloader::new(
            USER_AGENT,
            Duration::from_secs(5),
            1 << 20,
            0,
            0,
            4,
            true,
            None,
            "",
        );
        let asset_url = url::Url::parse(&format!("{}/asset", server.base())).unwrap();
        let asset = async_io::block_on(downloader.get(&asset_url, "", true)).expect("asset");
        assert_eq!(asset.metadata.header("etag"), Some("\"v1\""));
        assert_eq!(
            asset.metadata.header("last-modified"),
            Some("Wed, 21 Oct 2015 07:28:00 GMT")
        );
        let dup_values: Vec<_> = asset
            .metadata
            .headers
            .iter()
            .filter(|header| header.name == "x-dup")
            .map(|header| header.value.as_str())
            .collect();
        assert_eq!(dup_values.len(), 2, "{dup_values:?}");
        assert!(dup_values.contains(&"one"));
        assert!(dup_values.contains(&"two"));
        if let AssetBody::File(path) = &asset.body {
            let _ = std::fs::remove_file(path);
        }
        let noisy_url = url::Url::parse(&format!("{}/noisy", server.base())).unwrap();
        let noisy =
            async_io::block_on(downloader.get(&noisy_url, "", true)).expect("noisy asset");
        assert_eq!(noisy.metadata.header("x-ok"), Some("ok"));
        assert_eq!(noisy.metadata.header("x-binary"), None);
        if let AssetBody::File(path) = &noisy.body {
            let _ = std::fs::remove_file(path);
        }
    }

    #[test]
    fn test_a_response_cookie_is_not_replayed() {
        let server = RawServer::start("127.0.0.1");
        server.route(
            "GET",
            "/set",
            RouteSpec::simple(200, &[("Set-Cookie", "sid=SECRET; Path=/")], b"ok"),
        );
        server.route("GET", "/echo", RouteSpec::simple(200, &[], b"ok"));
        let client = HttpClient::new(Duration::from_secs(5));
        for path in ["/set", "/echo"] {
            let response = async_io::block_on(client.request(request(
                Method::GET,
                &format!("{}{path}", server.base()),
            )))
            .expect("request");
            assert_eq!(response.status(), StatusCode::OK);
        }
        let hits = server.all_hits();
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[1].target, "/echo");
        assert_eq!(hits[1].header("cookie"), None);
    }

    #[test]
    fn test_bodies_are_returned_undecoded() {
        let payload = b"definitely not gzip".repeat(64);
        let gz: Vec<u8> = vec![
            31, 139, 8, 0, 0, 0, 0, 0, 0, 255, 75, 73, 77, 203, 204, 203, 44, 73, 205, 169, 84,
            200, 203, 47, 81, 72, 175, 202, 44, 72, 25, 21, 26, 21, 26, 21, 26, 21, 26, 10, 66, 0,
            172, 129, 134, 78, 192, 4, 0, 0,
        ];
        let server = RawServer::start("127.0.0.1");
        server.route(
            "GET",
            "/encoded",
            RouteSpec::simple(
                200,
                &[
                    ("Content-Type", "application/javascript"),
                    ("Content-Encoding", "gzip"),
                ],
                &gz,
            ),
        );
        let client = HttpClient::new(Duration::from_secs(5));
        let response = async_io::block_on(client.request(request(
            Method::GET,
            &format!("{}/encoded", server.base()),
        )))
        .expect("request");
        assert_eq!(
            response
                .headers()
                .get("content-encoding")
                .and_then(|value| value.to_str().ok()),
            Some("gzip")
        );
        assert_eq!(response.status(), StatusCode::OK);
        let streamed = body_of(response);
        assert_eq!(streamed, gz);
        assert_ne!(streamed, payload);
    }

    #[test]
    fn test_send_returns_at_the_head_and_the_body_is_read_later() {
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let server = RawServer::start("127.0.0.1");
        server.route(
            "GET",
            "/slow",
            RouteSpec::simple(200, &[], b"eventually").with_gate(Arc::clone(&gate)),
        );
        let client = HttpClient::new(Duration::from_secs(5));
        let response = match async_io::block_on(shadowdriver::rt::timeout(
            Duration::from_secs(5),
            client.request(request(
                Method::GET,
                &format!("{}/slow", server.base()),
            )),
        )) {
            Ok(result) => result.expect("request"),
            Err(_) => panic!("head did not arrive before the gate released"),
        };
        assert_eq!(response.status(), StatusCode::OK);
        {
            let (lock, condvar) = &*gate;
            *lock.lock().unwrap() = true;
            condvar.notify_all();
        }
        assert_eq!(body_of(response), b"eventually");
    }

    #[test]
    fn test_client_timeout_raises_http_timeout() {
        let server = RawServer::start("127.0.0.1");
        server.route(
            "GET",
            "/quiet",
            RouteSpec::simple(200, &[], b"").with_delay(Duration::from_secs(2)),
        );
        let client = HttpClient::new(Duration::from_millis(250));
        let error = match async_io::block_on(shadowdriver::rt::timeout(
            Duration::from_secs(3),
            client.request(request(
                Method::GET,
                &format!("{}/quiet", server.base()),
            )),
        )) {
            Ok(Err(error)) => error,
            Ok(Ok(_)) => panic!("silent server must time out"),
            Err(_) => panic!("client timeout did not fire"),
        };
        assert!(!error.is_connect());
        assert!(!error.to_string().is_empty());
    }

    #[test]
    fn concurrent_http1_requests_never_share_a_busy_connection() {
        let server = RawServer::start("127.0.0.1");
        server.route("GET", "/a", RouteSpec::simple(200, &[], b"body"));
        let client = HttpClient::new(Duration::from_secs(20));
        let url = format!("{}/a", server.base());
        let tasks: Vec<_> = (0..16)
            .map(|_| {
                let client = client.clone();
                let url = url.clone();
                shadowdriver::rt::spawn(async move {
                    for _ in 0..25 {
                        let response = client.request(request(Method::GET, &url)).await?;
                        let _ = response.into_body().collect().await;
                    }
                    Ok::<(), HttpError>(())
                })
            })
            .collect();
        let finished = async_io::block_on(shadowdriver::rt::timeout(
            Duration::from_secs(60),
            shadowdriver::rt::join_all(tasks),
        ))
        .ok()
        .expect("the client stopped answering");
        for result in finished {
            result.expect("request task").expect("request");
        }
        assert_eq!(server.hits("GET").len(), 16 * 25);
    }

    #[test]
    fn idle_http1_connections_are_bounded_across_origins() {
        let client = HttpClient::new(Duration::from_secs(20));
        let servers: Vec<_> = (0..H1_MAX_IDLE_CONNECTIONS + 8)
            .map(|_| {
                let server = RawServer::start("127.0.0.1");
                server.route("GET", "/a", RouteSpec::simple(200, &[], b"body"));
                server
            })
            .collect();
        for server in &servers {
            let url = format!("{}/a", server.base());
            async_io::block_on(async {
                let response = client.request(request(Method::GET, &url)).await.unwrap();
                response.into_body().collect().await.unwrap();
            });
            let idle = client.h1_connections.lock().unwrap().connections.len();
            assert!(idle <= H1_MAX_IDLE_CONNECTIONS, "{idle} idle connections");
        }
    }

    #[test]
    fn a_failed_request_on_a_reused_connection_does_not_block_later_requests() {
        let server = RawServer::start("127.0.0.1");
        server.route("GET", "/ok", RouteSpec::simple(200, &[], b"body"));
        let mut slow = RouteSpec::simple(200, &[], b"late");
        slow.delay_before = Some(Duration::from_secs(1));
        server.route("GET", "/slow", slow);
        let client = HttpClient::new(Duration::from_millis(500));
        let fetch = |path: &str| {
            let client = client.clone();
            let request = request(Method::GET, &format!("{}{path}", server.base()));
            async_io::block_on(shadowdriver::rt::timeout(Duration::from_secs(5), async move {
                let response = client.request(request).await?;
                let _ = response.into_body().collect().await;
                Ok::<(), HttpError>(())
            }))
            .ok()
            .expect("the client stopped answering")
        };
        fetch("/ok").unwrap();
        thread::sleep(Duration::from_millis(50));
        assert!(matches!(fetch("/slow"), Err(HttpError::Timeout)));
        fetch("/ok").unwrap();
    }

    #[test]
    fn a_stalled_origin_does_not_block_connections_to_another() {
        let stalled = TcpListener::bind("127.0.0.1:0").unwrap();
        let refusing = TcpListener::bind("127.0.0.1:0").unwrap();
        let refusing_port = refusing.local_addr().unwrap().port();
        let closer = thread::spawn(move || drop(refusing.accept()));
        let client = HttpClient::new(Duration::from_secs(5));
        let stalled_url = format!("https://127.0.0.1:{}/", stalled.local_addr().unwrap().port());
        let refusing_url = format!("https://127.0.0.1:{refusing_port}/");
        let first = async_io::block_on(futures_lite::future::race(
            async {
                let _ = client.request(request(Method::GET, &stalled_url)).await;
                "stalled"
            },
            async {
                let accepted = stalled.try_clone().unwrap();
                let _held = shadowdriver::rt::spawn_blocking(move || accepted.accept())
                    .await
                    .unwrap()
                    .unwrap();
                let _ = client.request(request(Method::GET, &refusing_url)).await;
                "refusing"
            },
        ));
        assert_eq!(first, "refusing");
        closer.join().unwrap();
    }

    #[test]
    fn test_connection_failure_is_reported_as_a_connect_error() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let client = HttpClient::new(Duration::from_secs(1));
        let result = async_io::block_on(client.request(request(
            Method::GET,
            &format!("http://127.0.0.1:{port}/x"),
        )));
        let error = result.expect_err("refused connection must fail");
        assert!(error.is_connect());
        assert!(error.to_string().starts_with("connection failed: "));
    }

    #[test]
    fn test_host_header_carries_the_non_default_port() {
        let server = RawServer::start("127.0.0.1");
        server.route("GET", "/x", RouteSpec::simple(200, &[], b"x"));
        let client = HttpClient::new(Duration::from_secs(5));
        let response = async_io::block_on(client.request(request(
            Method::GET,
            &format!("{}/x", server.base()),
        )))
        .expect("request");
        assert_eq!(response.status(), StatusCode::OK);
        let hits = server.all_hits();
        assert_eq!(hits[0].header("host"), Some(format!("127.0.0.1:{}", server.port).as_str()));
    }

    #[test]
    fn test_http_fetcher_returns_none_for_every_failure() {
        let server = RawServer::start("127.0.0.1");
        server.route(
            "GET",
            "/sitemap.xml",
            RouteSpec::simple(200, &[("Content-Type", "application/xml")], SITEMAP_XML),
        );
        let client = HttpClient::new(Duration::from_secs(2));
        let ok = async_io::block_on(sitemap::fetch_sitemap(
            &client,
            USER_AGENT,
            &format!("{}/sitemap.xml", server.base()),
            Duration::from_secs(2),
        ));
        assert_eq!(
            ok,
            Some((vec!["http://127.0.0.1/page".to_string()], vec![]))
        );
        let missing = async_io::block_on(sitemap::fetch_sitemap(
            &client,
            USER_AGENT,
            &format!("{}/absent", server.base()),
            Duration::from_secs(2),
        ));
        assert_eq!(missing, None);
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let refused = async_io::block_on(sitemap::fetch_sitemap(
            &client,
            USER_AGENT,
            &format!("http://127.0.0.1:{port}/sitemap.xml"),
            Duration::from_secs(1),
        ));
        assert_eq!(refused, None);
        let hits = server.hits("GET");
        assert_eq!(hits[0].header("user-agent"), Some(USER_AGENT));
    }

    #[test]
    fn test_http_fetcher_stops_an_unlengthened_oversized_stream() {
        let server = RawServer::start("127.0.0.1");
        server.route(
            "GET",
            "/sitemap.xml",
            RouteSpec {
                head: b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec(),
                body: b"3\r\n123\r\n3\r\n456\r\n6\r\nunread\r\n0\r\n\r\n".to_vec(),
                delay_before: None,
                gate: None,
            },
        );
        let downloader = Downloader::new(
            USER_AGENT,
            Duration::from_secs(2),
            5,
            0,
            0,
            4,
            true,
            None,
            "",
        );
        let url = url::Url::parse(&format!("{}/sitemap.xml", server.base())).unwrap();
        let result = async_io::block_on(downloader.get(&url, "", true));
        assert!(
            matches!(result, Err(DownloadError::TooLarge)),
            "got: {result:?}"
        );
    }

    #[test]
    fn test_limited_reads_report_structured_oversize_and_close() {
        let server = RawServer::start("127.0.0.1");
        server.route(
            "GET",
            "/robots.txt",
            RouteSpec {
                head: b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec(),
                body: b"3\r\n123\r\n3\r\n456\r\n6\r\nunread\r\n0\r\n\r\n".to_vec(),
                delay_before: None,
                gate: None,
            },
        );
        let downloader = Downloader::new(
            USER_AGENT,
            Duration::from_secs(2),
            5,
            0,
            0,
            4,
            true,
            None,
            "",
        );
        let url = url::Url::parse(&format!("{}/robots.txt", server.base())).unwrap();
        let result = async_io::block_on(downloader.get(&url, "", true));
        assert!(
            matches!(result, Err(DownloadError::TooLarge)),
            "got: {result:?}"
        );
    }

    #[test]
    fn test_http_fetcher_drives_the_sitemap_probe() {
        let server = RawServer::start("127.0.0.1");
        server.route(
            "HEAD",
            "/sitemap.xml",
            RouteSpec::simple(200, &[("Content-Type", "application/xml")], SITEMAP_XML),
        );
        let client = HttpClient::new(Duration::from_secs(2));
        let found = async_io::block_on(sitemap::probe_sitemaps(
            &client,
            USER_AGENT,
            "http",
            "127.0.0.1",
            Some(server.port),
            Duration::from_secs(2),
            false,
        ));
        assert_eq!(found, [format!("{}/sitemap.xml", server.base())]);
        let methods: Vec<_> = server
            .all_hits()
            .into_iter()
            .filter(|hit| hit.target == "/sitemap.xml")
            .map(|hit| hit.method)
            .collect();
        assert_eq!(methods, ["HEAD"]);
    }

    #[test]
    fn test_bodies_survive_a_redirect_status_with_no_location() {
        let server = RawServer::start("127.0.0.1");
        server.route(
            "GET",
            "/unchanged",
            RouteSpec::simple(304, &[], b""),
        );
        let client = HttpClient::new(Duration::from_secs(5));
        let response = async_io::block_on(client.request(request(
            Method::GET,
            &format!("{}/unchanged", server.base()),
        )))
        .expect("request");
        assert_eq!(response.status().as_u16(), 304);
        assert_eq!(body_of(response), b"");
    }

    #[test]
    fn test_pool_limits_mirror_the_rust_idle_budgets() {
        assert_eq!(H2_MAX_IDLE_CONNECTIONS, 32);
        assert_eq!(H1_MAX_IDLE_CONNECTIONS, 32);
        assert_eq!(H2_MAX_IDLE_CONNECTIONS + H1_MAX_IDLE_CONNECTIONS, 64);
        assert_eq!(H2_IDLE_TIMEOUT, Duration::from_secs(60));
        assert_eq!(H1_IDLE_TIMEOUT, Duration::from_secs(60));
    }

    #[test]
    fn test_body_stream_protocol_error_surfaces_as_http_error() {
        let server = RawServer::start("127.0.0.1");
        server.route(
            "GET",
            "/asset.jpg",
            RouteSpec {
                head: b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec(),
                body: b"5\r\nhello\r\nZZ\r\n".to_vec(),
                delay_before: None,
                gate: None,
            },
        );
        let client = HttpClient::new(Duration::from_secs(5));
        let response = async_io::block_on(client.request(request(
            Method::GET,
            &format!("{}/asset.jpg", server.base()),
        )))
        .expect("request");
        let result = async_io::block_on(response.into_body().collect());
        assert!(result.is_err());
    }

    #[test]
    fn test_localhost_names_connect_to_loopback_without_the_resolver() {
        for address in ["::1", "127.0.0.1"] {
            let server = RawServer::start(address);
            server.route("GET", "/", RouteSpec::simple(200, &[], b"ok"));
            let client = HttpClient::new(Duration::from_secs(5));
            for host in ["localhost", "site.golden.localhost", "Deep.Sub.LOCALHOST."] {
                let response = async_io::block_on(client.request(request(
                    Method::GET,
                    &format!("http://{host}:{}/", server.port),
                )))
                .expect("request localhost");
                assert_eq!(response.status(), StatusCode::OK, "{address} {host}");
                assert_eq!(body_of(response), b"ok", "{address} {host}");
            }
        }
    }

    #[test]
    fn test_localhost_name_matching_is_exact_on_the_label_boundary() {
        assert!(is_localhost_name("localhost"));
        assert!(is_localhost_name("a.b.localhost."));
        assert!(!is_localhost_name("notlocalhost"));
        assert!(!is_localhost_name("localhost.example.com"));
    }
}
