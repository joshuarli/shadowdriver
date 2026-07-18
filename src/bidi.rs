// WebDriver BiDi protocol over WebSocket.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::rt;
use crate::rt::net::TcpStream;
use crate::rt::sync::oneshot;
use fastwebsockets_futures::{self as fws, OpCode, Role};
use rustc_hash::FxHashMap;

pub use miniserde::json;

pub type BidiResponse = json::Value;

type WsRead = fws::WebSocketRead<TcpStream>;
type WsWrite = fws::WebSocketWrite<TcpStream>;

/// Items sent through the write channel to the writer task.
enum WriteItem {
    Text(Vec<u8>),
    Pong(Vec<u8>),
    Close,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BidiErrorKind {
    Protocol,
    ConnectionDead,
    ChannelClosed,
    CommandTimeout,
}

#[derive(Debug, Clone)]
pub struct BidiError {
    pub kind: BidiErrorKind,
    pub message: String,
    pub code: Option<i64>,
}

impl std::fmt::Display for BidiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(code) = self.code {
            write!(f, "BiDi error {code}: {}", self.message)
        } else {
            write!(f, "BiDi error: {}", self.message)
        }
    }
}

impl std::error::Error for BidiError {}

pub type EventHandler = Box<dyn Fn(json::Value) + Send + Sync>;

struct RegisteredHandler {
    id: u64,
    handler: EventHandler,
}

struct Pending {
    tx: oneshot::Sender<Result<json::Value, BidiError>>,
}

/// Shared state between BidiConnection and the reader task.
struct Inner {
    next_id: AtomicU64,
    next_handler_id: AtomicU64,
    pending: Mutex<FxHashMap<u64, Pending>>,
    handlers: Mutex<FxHashMap<String, Vec<RegisteredHandler>>>,
    dead: AtomicBool,
}

/// A connection to a Firefox BiDi server.
#[derive(Clone)]
pub struct BidiConnection {
    inner: Arc<Inner>,
    write_tx: rt::sync::mpsc::UnboundedSender<WriteItem>,
}

impl BidiConnection {
    pub async fn connect(port: u16) -> Result<Self, String> {
        let conn = Self::connect_ws(port).await?;

        let mut caps_params = json::Object::new();
        caps_params.insert(
            "capabilities".into(),
            json::Value::Object(json::Object::new()),
        );
        conn.command("session.new", json::Value::Object(caps_params))
            .await
            .map_err(|e| e.to_string())?;

        Ok(conn)
    }

    /// connect_ws does the WebSocket handshake without starting a BiDi session.
    pub async fn connect_ws(port: u16) -> Result<Self, String> {
        // The WebSocket upgrade is connect + write_all + read-until-headers
        // on a synchronous TCP socket; if the BiDi endpoint accepts the
        // connection but never replies, the read loop parks the executor
        // thread forever (see HANDOFF.md Issue #3). Push the blocking
        // handshake onto a helper thread and finish the cheap
        // `after_handshake_split` back on the executor.
        let (read_conn, write_conn) = rt::spawn_blocking(move || connect_ws_blocking(port))
            .await
            .map_err(|_| "connect_ws: spawn_blocking panicked".to_string())??;
        let read_stream = TcpStream::from_std(read_conn)
            .map_err(|error| format!("connect_ws: async read stream: {error}"))?;
        let write_stream = TcpStream::from_std(write_conn)
            .map_err(|error| format!("connect_ws: async write stream: {error}"))?;

        let (mut read_ws, mut write_ws) =
            fws::after_handshake_split(read_stream, write_stream, Role::Client);
        read_ws.set_auto_close(false);
        read_ws.set_auto_pong(false);
        read_ws.set_max_message_size(512 * 1024 * 1024);
        write_ws.set_writev(true);

        let inner = Arc::new(Inner {
            next_id: AtomicU64::new(1),
            next_handler_id: AtomicU64::new(1),
            pending: Mutex::new(FxHashMap::default()),
            handlers: Mutex::new(FxHashMap::default()),
            dead: AtomicBool::new(false),
        });

        let (write_tx, write_rx) = rt::sync::mpsc::unbounded_channel::<WriteItem>();
        rt::spawn(reader_loop(read_ws, write_tx.clone(), Arc::clone(&inner)));
        rt::spawn(writer_loop(write_ws, write_rx));

        Ok(BidiConnection { inner, write_tx })
    }

    pub async fn command(
        &self,
        method: &str,
        params: json::Value,
    ) -> Result<json::Value, BidiError> {
        if self.inner.dead.load(Ordering::Acquire) {
            return Err(BidiError {
                kind: BidiErrorKind::ConnectionDead,
                message: "BiDi connection is dead".into(),
                code: None,
            });
        }

        let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let msg = build_command(id, method, &params);
        let (tx, rx) = oneshot::channel();

        self.inner
            .pending
            .lock()
            .unwrap()
            .insert(id, Pending { tx });

        self.write_tx
            .send(WriteItem::Text(msg))
            .map_err(|e| BidiError {
                kind: BidiErrorKind::ChannelClosed,
                message: format!("write channel closed: {e}"),
                code: None,
            })?;

        // Safety net: if the reader task dies between the dead check and
        // now, the oneshot will never fire. A generous timeout prevents
        // hanging forever.
        let timeout = Duration::from_secs(60);
        match rt::timeout(timeout, rx).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err(BidiError {
                kind: BidiErrorKind::ChannelClosed,
                message: "response channel dropped".into(),
                code: None,
            }),
            Err(_elapsed) => {
                // Clean up the pending entry so it doesn't leak.
                self.inner.pending.lock().unwrap().remove(&id);
                Err(BidiError {
                    kind: BidiErrorKind::CommandTimeout,
                    message: "command timed out (60s)".into(),
                    code: None,
                })
            }
        }
    }

    pub fn is_dead(&self) -> bool {
        self.inner.dead.load(Ordering::Acquire)
    }

    pub fn add_handler(&self, method: &str, handler: EventHandler) -> EventHandlerGuard {
        let id = self.inner.next_handler_id.fetch_add(1, Ordering::Relaxed);
        self.inner
            .handlers
            .lock()
            .unwrap()
            .entry(method.to_string())
            .or_default()
            .push(RegisteredHandler { id, handler });
        EventHandlerGuard {
            inner: Arc::clone(&self.inner),
            method: method.to_string(),
            id,
        }
    }
}

#[must_use = "event handlers are unregistered when the guard is dropped"]
pub struct EventHandlerGuard {
    inner: Arc<Inner>,
    method: String,
    id: u64,
}

impl Drop for EventHandlerGuard {
    fn drop(&mut self) {
        let mut handlers = self.inner.handlers.lock().unwrap();
        if let Some(method_handlers) = handlers.get_mut(&self.method) {
            method_handlers.retain(|handler| handler.id != self.id);
            if method_handlers.is_empty() {
                handlers.remove(&self.method);
            }
        }
    }
}

fn build_command(id: u64, method: &str, params: &json::Value) -> Vec<u8> {
    let params_str = json::to_string(params);
    format!("{{\"id\":{id},\"method\":\"{method}\",\"params\":{params_str}}}").into_bytes()
}

/// Reader task: owns the read half, loops on read_frame without ever
/// cancelling it. Text frames are dispatched to handlers; Ping/Close are
/// forwarded to the writer task via the write channel.
async fn reader_loop(
    mut read_ws: WsRead,
    write_tx: rt::sync::mpsc::UnboundedSender<WriteItem>,
    inner: Arc<Inner>,
) {
    let result: Result<(), String> = (async {
        let mut noop = |_: fws::Frame<'_>| std::future::ready(Ok::<(), std::io::Error>(()));
        loop {
            match read_ws.read_frame(&mut noop).await {
                Ok(frame) => match frame.opcode {
                    OpCode::Text => {
                        let text = std::str::from_utf8(&frame.payload)
                            .map_err(|e| format!("utf8: {e}"))?;
                        handle_message(text, &inner);
                    }
                    OpCode::Ping => {
                        let payload = frame.payload.to_vec();
                        let _ = write_tx.send(WriteItem::Pong(payload));
                    }
                    OpCode::Close => {
                        let _ = write_tx.send(WriteItem::Close);
                        return Ok(());
                    }
                    _ => {}
                },
                Err(e) => {
                    let err_str = e.to_string();
                    if err_str.contains("Unexpected EOF") {
                        return Ok(());
                    }
                    tracing::warn!("BiDi reader: fatal read error: {err_str}");
                    return Err(format!("ws read: {e}"));
                }
            }
        }
    })
    .await;

    inner.dead.store(true, Ordering::Release);
    fail_pending(
        &inner,
        match &result {
            Ok(()) => "BiDi reader closed".to_string(),
            Err(e) => format!("BiDi reader exited: {e}"),
        },
    );
    match result {
        Ok(()) => tracing::info!("BiDi reader loop: closed cleanly"),
        Err(e) => tracing::warn!("BiDi reader loop exited: {e}"),
    }
}

/// Writer task: owns the write half, drains the write channel and writes
/// frames. Exits when the channel is closed or a Close item is received.
async fn writer_loop(
    mut write_ws: WsWrite,
    mut write_rx: rt::sync::mpsc::UnboundedReceiver<WriteItem>,
) {
    while let Some(item) = write_rx.recv().await {
        let frame = match item {
            WriteItem::Text(data) => fws::Frame::text(data.into()),
            WriteItem::Pong(data) => fws::Frame::pong(data.into()),
            WriteItem::Close => {
                let _ = write_ws
                    .write_frame(fws::Frame::close_raw(vec![].into()))
                    .await;
                return;
            }
        };
        if let Err(e) = write_ws.write_frame(frame).await {
            tracing::debug!("BiDi writer loop exited: ws write: {e}");
            return;
        }
    }
    let _ = write_ws
        .write_frame(fws::Frame::close_raw(vec![].into()))
        .await;
}

fn fail_pending(inner: &Inner, message: String) {
    let pending = {
        let mut pending = inner.pending.lock().unwrap();
        std::mem::take(&mut *pending)
    };
    for (_, pending) in pending {
        let _ = pending.tx.send(Err(BidiError {
            kind: BidiErrorKind::ConnectionDead,
            message: message.clone(),
            code: None,
        }));
    }
}

fn handle_message(text: &str, inner: &Inner) {
    let value: json::Value = match json::from_str(text) {
        Ok(v) => v,
        Err(_) => {
            tracing::warn!("BiDi: failed to parse message: {text}");
            return;
        }
    };

    if let json::Value::Object(obj) = &value {
        if let Some(id_val) = obj.get("id")
            && let json::Value::Number(n) = id_val
            && let json::Number::U64(id) = n
        {
            let mut pending = inner.pending.lock().unwrap();
            if let Some(p) = pending.remove(id) {
                if obj.contains_key("error") {
                    let msg = obj
                        .get("message")
                        .and_then(val_str)
                        .unwrap_or("unknown")
                        .to_string();
                    let code = obj.get("error").and_then(|v| match v {
                        json::Value::String(s) => Some(s.clone()),
                        _ => None,
                    });
                    let code_num = code.as_ref().and_then(|s| s.parse().ok());
                    let _ = p.tx.send(Err(BidiError {
                        kind: BidiErrorKind::Protocol,
                        message: msg,
                        code: code_num,
                    }));
                } else {
                    let result = obj.get("result").cloned().unwrap_or(json::Value::Null);
                    let _ = p.tx.send(Ok(result));
                }
            }
        } else if let Some(method) = obj.get("method")
            && let Some(method_str) = val_str(method)
        {
            let params = obj.get("params").cloned().unwrap_or(json::Value::Null);
            let handlers = inner.handlers.lock().unwrap();
            if let Some(hs) = handlers.get(method_str) {
                for h in hs {
                    (h.handler)(params.clone());
                }
            }
        }
    }
}

fn val_str(v: &json::Value) -> Option<&str> {
    match v {
        json::Value::String(s) => Some(s),
        _ => None,
    }
}

fn generate_websocket_key() -> String {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let r: [u8; 16] = [
        fastrand::u8(..),
        fastrand::u8(..),
        fastrand::u8(..),
        fastrand::u8(..),
        fastrand::u8(..),
        fastrand::u8(..),
        fastrand::u8(..),
        fastrand::u8(..),
        fastrand::u8(..),
        fastrand::u8(..),
        fastrand::u8(..),
        fastrand::u8(..),
        fastrand::u8(..),
        fastrand::u8(..),
        fastrand::u8(..),
        fastrand::u8(..),
    ];
    STANDARD.encode(r)
}

fn is_http_101(response: &[u8]) -> bool {
    response.starts_with(b"HTTP/1.1 101") || response.starts_with(b"HTTP/1.0 101")
}

/// Blocking WebSocket upgrade handshake. Returns two clones of the upgraded
/// TCP socket (one for the read loop, one for the write loop). Bounded by
/// `WS_HANDSHAKE_TIMEOUT` so a non-replying BiDi endpoint fails instead of
/// parking forever. See HANDOFF.md Issue #3.
fn connect_ws_blocking(port: u16) -> Result<(std::net::TcpStream, std::net::TcpStream), String> {
    use std::io::{Read, Write};
    const WS_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

    let addr = format!("127.0.0.1:{port}");
    let mut stream =
        std::net::TcpStream::connect(&addr).map_err(|e| format!("tcp connect: {e}"))?;
    stream
        .set_read_timeout(Some(WS_HANDSHAKE_TIMEOUT))
        .map_err(|e| format!("set read timeout: {e}"))?;
    stream
        .set_write_timeout(Some(WS_HANDSHAKE_TIMEOUT))
        .map_err(|e| format!("set write timeout: {e}"))?;

    let key = generate_websocket_key();
    let req = format!(
        "GET /session HTTP/1.1\r\n\
         Host: 127.0.0.1:{port}\r\n\
         Upgrade: websocket\r\n\
         Connection: upgrade\r\n\
         Sec-WebSocket-Key: {key}\r\n\
         Sec-WebSocket-Version: 13\r\n\
         \r\n"
    );
    stream
        .write_all(req.as_bytes())
        .map_err(|e| format!("write upgrade request: {e}"))?;

    let mut response = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        let n = stream
            .read(&mut buf)
            .map_err(|e| format!("read upgrade response: {e}"))?;
        if n == 0 {
            return Err("connection closed during upgrade".into());
        }
        response.extend_from_slice(&buf[..n]);
        if response.windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
    }

    if !is_http_101(&response) {
        let body = String::from_utf8_lossy(&response);
        return Err(format!("WebSocket upgrade failed: {body}"));
    }

    // The handshake timeout must not leak into the long-lived async WebSocket
    // connection. Otherwise an idle BiDi socket returns EAGAIN after 10s and
    // the reader falsely treats the healthy browser as disconnected.
    stream
        .set_read_timeout(None)
        .map_err(|e| format!("clear read timeout: {e}"))?;
    stream
        .set_write_timeout(None)
        .map_err(|e| format!("clear write timeout: {e}"))?;

    let read_conn = stream
        .try_clone()
        .map_err(|e| format!("clone stream: {e}"))?;
    let write_conn = stream
        .try_clone()
        .map_err(|e| format!("clone stream: {e}"))?;
    Ok((read_conn, write_conn))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn test_build_command() {
        let mut params = json::Object::new();
        params.insert(
            "url".into(),
            json::Value::String("https://example.com".into()),
        );
        let msg = build_command(42, "browsingContext.navigate", &json::Value::Object(params));
        let s = String::from_utf8_lossy(&msg);
        assert!(s.contains("\"id\":42"));
        assert!(s.contains("\"method\":\"browsingContext.navigate\""));
        assert!(s.contains("https://example.com"));
    }

    #[test]
    fn test_event_handler_guard_controls_event_lifetime() {
        let inner = Arc::new(Inner {
            next_id: AtomicU64::new(1),
            next_handler_id: AtomicU64::new(1),
            pending: Mutex::new(FxHashMap::default()),
            handlers: Mutex::new(FxHashMap::default()),
            dead: AtomicBool::new(false),
        });
        let (write_tx, _write_rx) = rt::sync::mpsc::unbounded_channel::<WriteItem>();
        let conn = BidiConnection {
            inner: Arc::clone(&inner),
            write_tx,
        };
        let seen = Arc::new(AtomicUsize::new(0));
        let seen2 = Arc::clone(&seen);

        let guard = conn.add_handler(
            "network.responseCompleted",
            Box::new(move |_| {
                seen2.fetch_add(1, Ordering::Relaxed);
            }),
        );

        handle_message(
            r#"{"method":"network.responseCompleted","params":{"request":{"request":"r1"}}}"#,
            &inner,
        );
        assert_eq!(seen.load(Ordering::Relaxed), 1);

        drop(guard);
        handle_message(
            r#"{"method":"network.responseCompleted","params":{"request":{"request":"r2"}}}"#,
            &inner,
        );
        assert_eq!(seen.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn test_fail_pending_wakes_waiting_commands() {
        let inner = Inner {
            next_id: AtomicU64::new(1),
            next_handler_id: AtomicU64::new(1),
            pending: Mutex::new(FxHashMap::default()),
            handlers: Mutex::new(FxHashMap::default()),
            dead: AtomicBool::new(false),
        };
        let (tx, mut rx) = rt::sync::oneshot::channel();
        inner.pending.lock().unwrap().insert(42, Pending { tx });

        fail_pending(&inner, "reader exited".into());

        assert!(inner.pending.lock().unwrap().is_empty());
        match rx.try_recv() {
            Ok(Some(Err(e))) => assert_eq!(e.message, "reader exited"),
            other => panic!("expected pending command error, got {other:?}"),
        }
    }
}
