//! A controllable fake DevTools peer for transport tests.
//!
//! The peer is a real socket speaking a real RFC 6455 handshake and real
//! frames, so tests exercise the transport end to end without a browser. What
//! it is not is autonomous: it reads and writes only when a test tells it to
//! and reports everything it observes, so a test synchronizes on protocol
//! progress instead of sleeping.
//!
//! Frames it writes are unmasked (the server role never masks) and frames it
//! reads are unmasked and asserted to have been masked (the client role must
//! mask). A read that stalls is bounded by [`READ_TIMEOUT`] and reported as
//! [`PeerReport::Failed`], so a test that deadlocks fails instead of hanging
//! forever.

// The harness offers more control points than any one test uses.
#![allow(dead_code)]

use std::io::{BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::Duration;

use async_channel::{Receiver, Sender};

use crate::cdp::wire;

/// Frame opcodes, as they appear on the wire.
pub(crate) const CONTINUATION: u8 = 0x0;
pub(crate) const TEXT: u8 = 0x1;
pub(crate) const BINARY: u8 = 0x2;
pub(crate) const CLOSE: u8 = 0x8;
pub(crate) const PING: u8 = 0x9;
pub(crate) const PONG: u8 = 0xA;

/// How long a peer read may stall before the test is declared stuck.
const READ_TIMEOUT: Duration = Duration::from_secs(15);

/// How the peer answers the upgrade request.
#[derive(Clone, Debug)]
pub(crate) enum Handshake {
    /// A correct 101.
    Valid,
    /// A correct 101 immediately followed by `bytes` in the same write, the way
    /// Chromium sends the first CDP message in the segment that ends the
    /// handshake.
    ValidWithLeftover(Vec<u8>),
    /// A 101 whose accept digest does not match the key the client sent.
    BadAccept,
    /// An HTTP response that is not an upgrade, with a body.
    HttpStatus(u16),
    /// A valid 101 that also negotiates an extension the client never offered.
    NegotiatesExtension,
    /// A 101 whose header terminator arrives across two writes.
    SplitHeader,
    /// Headers that never end.
    EndlessHeaders,
    /// No answer at all.
    Silent,
}

/// Something the test tells the peer to do.
#[derive(Clone, Debug)]
pub(crate) enum PeerDirective {
    /// Read exactly one frame and report it.
    ReadFrame,
    /// Read frames until a text frame arrives, reporting control frames as
    /// they are seen.
    ReadText,
    /// Write an unmasked frame.
    Write { opcode: u8, payload: Vec<u8> },
    /// Write raw bytes, for cases that cannot be expressed as whole frames:
    /// fragmentation, several frames in one write, a truncated frame.
    WriteRaw(Vec<u8>),
    /// Drop the socket.
    Disconnect,
}

/// Something the peer observed.
#[derive(Clone, Debug)]
pub(crate) enum PeerReport {
    /// The upgrade request as it arrived.
    Handshake { request_line: String, key: String },
    /// One inbound frame.
    Frame {
        opcode: u8,
        fin: bool,
        payload: Vec<u8>,
        masked: bool,
    },
    /// A text frame's payload, decoded as UTF-8.
    Text(String),
    /// The peer reached end of stream.
    Eof,
    /// The peer could not do what it was told; the message says why.
    Failed(String),
}

impl PeerReport {
    /// The payload of an inbound frame, or a panic describing what arrived.
    pub(crate) fn frame(&self) -> (u8, bool, &[u8], bool) {
        match self {
            Self::Frame {
                opcode,
                fin,
                payload,
                masked,
            } => (*opcode, *fin, payload, *masked),
            other => panic!("expected a frame, got {other:?}"),
        }
    }

    /// The decoded text of an inbound text frame.
    pub(crate) fn text(&self) -> &str {
        match self {
            Self::Text(text) => text,
            other => panic!("expected text, got {other:?}"),
        }
    }
}

/// A fake DevTools endpoint: one listener, one accepted connection.
pub(crate) struct FakePeer {
    url: String,
    directives: Sender<PeerDirective>,
    reports: Receiver<PeerReport>,
}

impl FakePeer {
    /// Bind a listener on loopback and start waiting for one client.
    pub(crate) fn start(handshake: Handshake) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback listener");
        let port = listener.local_addr().expect("listener address").port();
        let (directive_tx, directive_rx) = async_channel::unbounded();
        let (report_tx, report_rx) = async_channel::unbounded();
        std::thread::Builder::new()
            .name(format!("fake-peer-{port}"))
            .spawn(move || serve(listener, handshake, directive_rx, report_tx))
            .expect("spawn fake peer thread");
        Self {
            url: format!("ws://127.0.0.1:{port}/devtools/browser/fake"),
            directives: directive_tx,
            reports: report_rx,
        }
    }

    /// The `ws://` URL a connection should be pointed at.
    pub(crate) fn url(&self) -> &str {
        &self.url
    }

    /// Tell the peer to do something.
    pub(crate) async fn send(&self, directive: PeerDirective) {
        self.directives
            .send(directive)
            .await
            .expect("the fake peer is gone");
    }

    /// Await the peer's next observation.
    pub(crate) async fn report(&self) -> PeerReport {
        self.reports
            .recv()
            .await
            .expect("the fake peer reported nothing and exited")
    }

    /// Await the handshake report, asserting the request line.
    pub(crate) async fn handshake(&self) -> String {
        match self.report().await {
            PeerReport::Handshake { request_line, .. } => request_line,
            other => panic!("expected the handshake, got {other:?}"),
        }
    }

    /// Read one frame from the client and return `(opcode, fin, payload)`.
    ///
    /// Panics unless the frame arrived masked, which is what RFC 6455 §5.1
    /// requires of a client.
    pub(crate) async fn read_frame(&self) -> (u8, bool, Vec<u8>) {
        self.send(PeerDirective::ReadFrame).await;
        let report = self.report().await;
        let (opcode, fin, payload, masked) = report.frame();
        assert!(masked, "a client frame must be masked");
        (opcode, fin, payload.to_vec())
    }

    /// Read one text frame and return its payload as a string.
    ///
    /// Control frames that arrive first are reported as they are seen, so this
    /// keeps reading until the text frame shows up.
    pub(crate) async fn read_text(&self) -> String {
        self.request_text().await;
        loop {
            match self.report().await {
                PeerReport::Text(text) => return text,
                PeerReport::Frame { .. } => continue,
                other => panic!("expected text, got {other:?}"),
            }
        }
    }

    /// Ask the peer to read one text frame (the report arrives with
    /// [`Self::report`]).
    pub(crate) async fn request_text(&self) {
        self.send(PeerDirective::ReadText).await;
    }

    /// Send a text frame carrying `payload`.
    pub(crate) async fn send_text(&self, payload: impl Into<String>) {
        self.send(PeerDirective::Write {
            opcode: TEXT,
            payload: payload.into().into_bytes(),
        })
        .await;
    }

    /// Send a JSON text frame.
    pub(crate) async fn send_json(&self, value: deser_value::Value) {
        self.send_text(deser_json::to_string(&value).expect("test frame must serialize"))
            .await;
    }

    /// Answer a command with a result.
    pub(crate) async fn reply(&self, id: u64, result: deser_value::Value) {
        self.send_json(deser_value::value!({ "id": id, "result": result }))
            .await;
    }

    /// Answer a command with a protocol error.
    pub(crate) async fn reply_error(&self, id: u64, code: i64, message: &str) {
        self.send_json(deser_value::value!({
            "id": id,
            "error": { "code": code, "message": message },
        }))
        .await;
    }

    /// Deliver an event.
    pub(crate) async fn send_event(
        &self,
        method: &str,
        session_id: Option<&str>,
        params: deser_value::Value,
    ) {
        let mut message = deser_value::value!({ "method": method, "params": params });
        if let Some(session_id) = session_id {
            message["sessionId"] = deser_value::Value::from(session_id);
        }
        self.send_json(message).await;
    }

    /// Ask the peer to drop the socket.
    pub(crate) async fn disconnect(&self) {
        self.send(PeerDirective::Disconnect).await;
    }
}

/// The peer thread: accept one client, complete the handshake, then follow
/// directives until the test drops the handle.
fn serve(
    listener: TcpListener,
    handshake: Handshake,
    directives: Receiver<PeerDirective>,
    reports: Sender<PeerReport>,
) {
    let mut report = |event: PeerReport| {
        let _ = reports.send_blocking(event);
    };
    let stream = match listener.accept() {
        Ok((stream, _)) => stream,
        Err(error) => {
            report(PeerReport::Failed(format!("accept failed: {error}")));
            return;
        }
    };
    let _ = stream.set_read_timeout(Some(READ_TIMEOUT));
    let _ = stream.set_write_timeout(Some(READ_TIMEOUT));
    let mut writer = match stream.try_clone() {
        Ok(clone) => clone,
        Err(error) => {
            report(PeerReport::Failed(format!("try_clone failed: {error}")));
            return;
        }
    };
    let mut reader = BufReader::new(stream);

    let Some(key) = read_upgrade_request(&mut reader, &mut report) else {
        return;
    };
    if !answer_upgrade(&mut writer, &handshake, &key, &mut report) {
        return;
    }

    loop {
        let Ok(directive) = directives.recv_blocking() else {
            // The test dropped the peer.
            return;
        };
        match directive {
            PeerDirective::ReadFrame => match read_frame(&mut reader) {
                Ok(frame) => report(PeerReport::Frame {
                    opcode: frame.opcode,
                    fin: frame.fin,
                    payload: frame.payload,
                    masked: frame.masked,
                }),
                Err(error) => {
                    if error.kind() == std::io::ErrorKind::UnexpectedEof {
                        report(PeerReport::Eof);
                    } else {
                        report(PeerReport::Failed(format!("read failed: {error}")));
                    }
                }
            },
            PeerDirective::ReadText => loop {
                match read_frame(&mut reader) {
                    Ok(frame) if frame.opcode == TEXT && frame.fin => {
                        match String::from_utf8(frame.payload) {
                            Ok(text) => {
                                report(PeerReport::Text(text));
                                break;
                            }
                            Err(error) => {
                                report(PeerReport::Failed(format!("text was not UTF-8: {error}")));
                                break;
                            }
                        }
                    }
                    Ok(frame) => report(PeerReport::Frame {
                        opcode: frame.opcode,
                        fin: frame.fin,
                        payload: frame.payload,
                        masked: frame.masked,
                    }),
                    Err(error) => {
                        if error.kind() == std::io::ErrorKind::UnexpectedEof {
                            report(PeerReport::Eof);
                        } else {
                            report(PeerReport::Failed(format!("read failed: {error}")));
                        }
                        break;
                    }
                }
            },
            PeerDirective::Write { opcode, payload } => {
                if let Err(error) = writer.write_all(&encode_frame(opcode, &payload)) {
                    report(PeerReport::Failed(format!("write failed: {error}")));
                    return;
                }
                let _ = writer.flush();
            }
            PeerDirective::WriteRaw(bytes) => {
                if let Err(error) = writer.write_all(&bytes) {
                    report(PeerReport::Failed(format!("write failed: {error}")));
                    return;
                }
                let _ = writer.flush();
            }
            PeerDirective::Disconnect => return,
        }
    }
}

/// Read the HTTP upgrade request, returning its `Sec-WebSocket-Key`.
fn read_upgrade_request(
    reader: &mut BufReader<TcpStream>,
    report: &mut impl FnMut(PeerReport),
) -> Option<String> {
    let mut request_line = String::new();
    if let Err(error) = read_line(reader, &mut request_line) {
        report(PeerReport::Failed(format!(
            "reading the request line failed: {error}"
        )));
        return None;
    }
    let mut key = None;
    loop {
        let mut line = String::new();
        if let Err(error) = read_line(reader, &mut line) {
            report(PeerReport::Failed(format!(
                "reading headers failed: {error}"
            )));
            return None;
        }
        if line == "\r\n" || line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("sec-websocket-key")
        {
            key = Some(value.trim().to_owned());
        }
    }
    let Some(key) = key else {
        report(PeerReport::Failed(
            "the upgrade request carried no Sec-WebSocket-Key".to_owned(),
        ));
        return None;
    };
    report(PeerReport::Handshake {
        request_line: request_line.trim_end().to_owned(),
        key: key.clone(),
    });
    Some(key)
}

fn read_line(reader: &mut BufReader<TcpStream>, line: &mut String) -> std::io::Result<()> {
    let mut bytes = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        let read = reader.read(&mut byte)?;
        if read == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "request ended before its header block did",
            ));
        }
        bytes.push(byte[0]);
        if bytes.ends_with(b"\r\n") {
            break;
        }
    }
    line.push_str(&String::from_utf8_lossy(&bytes));
    Ok(())
}

/// Write the upgrade response. Returns false when the peer deliberately never
/// answers, in which case the caller gives up.
fn answer_upgrade(
    writer: &mut TcpStream,
    handshake: &Handshake,
    key: &str,
    report: &mut impl FnMut(PeerReport),
) -> bool {
    let accept = wire::accept_for(key);
    let valid = format!(
        "HTTP/1.1 101 Switching Protocols\r\n\
         Upgrade: websocket\r\n\
         Connection: Upgrade\r\n\
         Sec-WebSocket-Accept: {accept}\r\n\
         \r\n"
    );
    match handshake {
        Handshake::Valid => handshake_write(writer, valid.as_bytes(), report),
        Handshake::ValidWithLeftover(leftover) => {
            let mut bytes = valid.into_bytes();
            bytes.extend_from_slice(leftover);
            handshake_write(writer, &bytes, report)
        }
        Handshake::BadAccept => {
            let response = format!(
                "HTTP/1.1 101 Switching Protocols\r\n\
                 Upgrade: websocket\r\n\
                 Connection: Upgrade\r\n\
                 Sec-WebSocket-Accept: {}\r\n\
                 \r\n",
                wire::accept_for("a key this client never sent")
            );
            handshake_write(writer, response.as_bytes(), report)
        }
        Handshake::HttpStatus(status) => {
            let response = format!(
                "HTTP/1.1 {status} Not Here\r\nContent-Type: text/html\r\nContent-Length: 3\r\n\r\nno"
            );
            handshake_write(writer, response.as_bytes(), report)
        }
        Handshake::NegotiatesExtension => {
            let response = format!(
                "HTTP/1.1 101 Switching Protocols\r\n\
                 Upgrade: websocket\r\n\
                 Connection: Upgrade\r\n\
                 Sec-WebSocket-Accept: {accept}\r\n\
                 Sec-WebSocket-Extensions: permessage-deflate\r\n\
                 \r\n"
            );
            handshake_write(writer, response.as_bytes(), report)
        }
        Handshake::SplitHeader => {
            // The pause is not synchronization: it exists so the header
            // terminator lands in a second TCP segment, which is the case a
            // streaming reader has to handle.
            let (head, tail) = valid.split_at(valid.len() - 2);
            if !handshake_write(writer, head.as_bytes(), report) {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
            handshake_write(writer, tail.as_bytes(), report)
        }
        Handshake::EndlessHeaders => {
            if !handshake_write(writer, &valid.as_bytes()[..valid.len() - 2], report) {
                return false;
            }
            let filler = "X-Filler: aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\r\n";
            for _ in 0..2000 {
                if !handshake_write(writer, filler.as_bytes(), report) {
                    return false;
                }
            }
            true
        }
        Handshake::Silent => true,
    }
}

/// Write handshake bytes, reporting a failure instead of panicking.
fn handshake_write(
    writer: &mut TcpStream,
    bytes: &[u8],
    report: &mut impl FnMut(PeerReport),
) -> bool {
    match writer.write_all(bytes).and_then(|()| writer.flush()) {
        Ok(()) => true,
        Err(error) => {
            report(PeerReport::Failed(format!(
                "handshake write failed: {error}"
            )));
            false
        }
    }
}

/// One frame as the peer read it.
struct RawFrame {
    opcode: u8,
    fin: bool,
    masked: bool,
    payload: Vec<u8>,
}

/// Read one frame, unmasking it when the mask bit is set.
fn read_frame(reader: &mut BufReader<TcpStream>) -> std::io::Result<RawFrame> {
    let mut header = [0u8; 2];
    reader.read_exact(&mut header)?;
    let fin = header[0] & 0x80 != 0;
    let opcode = header[0] & 0x0f;
    let masked = header[1] & 0x80 != 0;
    let mut length = u64::from(header[1] & 0x7f);
    if length == 126 {
        let mut extended = [0u8; 2];
        reader.read_exact(&mut extended)?;
        length = u64::from(u16::from_be_bytes(extended));
    } else if length == 127 {
        let mut extended = [0u8; 8];
        reader.read_exact(&mut extended)?;
        length = u64::from_be_bytes(extended);
    }
    let mask = if masked {
        let mut mask = [0u8; 4];
        reader.read_exact(&mut mask)?;
        Some(mask)
    } else {
        None
    };
    let mut payload = vec![0u8; length as usize];
    reader.read_exact(&mut payload)?;
    if let Some(mask) = mask {
        for (index, byte) in payload.iter_mut().enumerate() {
            *byte ^= mask[index % 4];
        }
    }
    Ok(RawFrame {
        opcode,
        fin,
        masked,
        payload,
    })
}

/// Encode an unmasked server frame.
pub(crate) fn encode_frame(opcode: u8, payload: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(payload.len() + 10);
    frame.push(0x80 | opcode);
    if payload.len() < 126 {
        frame.push(payload.len() as u8);
    } else if payload.len() <= usize::from(u16::MAX) {
        frame.push(126);
        frame.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    } else {
        frame.push(127);
        frame.extend_from_slice(&(payload.len() as u64).to_be_bytes());
    }
    frame.extend_from_slice(payload);
    frame
}

/// Encode one fragment of a message (never FIN, never masked).
pub(crate) fn encode_fragment(opcode: u8, payload: &[u8], fin: bool) -> Vec<u8> {
    let mut frame = encode_frame(opcode, payload);
    if fin {
        frame[0] |= 0x80;
    } else {
        frame[0] &= 0x7f;
    }
    frame
}
