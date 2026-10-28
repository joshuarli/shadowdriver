"""Loopback HTTP fixture servers for the transport and download tests.

Both servers are plain ``asyncio`` over ``asyncio.start_server`` and speak to
the code under test over a real socket, so the Rust tests' local servers
(``http.rs``'s ``TcpListener`` + hyper, ``download.rs``'s fixture endpoints)
have a like-for-like replacement: no mocking of the client's internals, no
monkeypatching of sockets, and the assertions are about bytes on the wire.

:class:`FixtureServer` speaks HTTP/1.1 with keep-alive and is parameterised by
routes; it records what it saw — requests, connections, concurrency — because
several contracts under test are about *how many* connections the client
opened and *how many* requests it made (pool reuse, per-host gating, HEAD
pre-flight caching, collected-cache preference).

:class:`Http2FixtureServer` speaks cleartext HTTP/2 with prior knowledge
(h2c). The Rust ``http2_*`` tests use hyper's h2 server and set
``force_http2`` for exactly this reason: macOS's Security Framework does not
expose server-side ALPN selection, so an h2c fixture is the portable way to
pin HTTP/2 behaviour. ``h2`` is the library ``httpx2[http2]`` installs and
already uses client-side; speaking it server-side here keeps the tests honest
about the wire protocol instead of stubbing it out.

Requests with bodies are not supported — every request in these tests is a GET
or a HEAD.
"""

from __future__ import annotations

import asyncio
import contextlib
from collections.abc import Callable, Mapping
from dataclasses import dataclass

import h2.config
import h2.connection
import h2.events
import h2.exceptions

__all__ = [
    "FixtureServer",
    "Http2FixtureServer",
    "Request",
    "Response",
    "Route",
]

HOST = "127.0.0.1"

#: How long a connection may sit idle (or mid-request) before the fixture
#: gives up on it. Tests that need a client-side timeout use a route delay
#: well under this, so the timeout under test is always the client's.
IDLE_TIMEOUT = 10.0

#: Longest request head accepted before the fixture calls it malformed.
MAX_REQUEST_BYTES = 64 * 1024

#: TLS record content types that start a handshake (0x16) — see
#: `FixtureServer.tls_handshakes`.
_TLS_HANDSHAKE = 0x16

_REASONS = {
    200: "OK",
    201: "Created",
    204: "No Content",
    301: "Moved Permanently",
    302: "Found",
    304: "Not Modified",
    307: "Temporary Redirect",
    308: "Permanent Redirect",
    400: "Bad Request",
    403: "Forbidden",
    404: "Not Found",
    408: "Request Timeout",
    410: "Gone",
    425: "Too Early",
    429: "Too Many Requests",
    500: "Internal Server Error",
    501: "Not Implemented",
    503: "Service Unavailable",
}


@dataclass(frozen=True, slots=True)
class Request:
    """One parsed request head."""

    method: str
    target: str
    version: str
    headers: tuple[tuple[str, str], ...] = ()

    @property
    def path(self) -> str:
        """The target without its query string."""
        return self.target.split("?", 1)[0]

    @property
    def query(self) -> str:
        """The query string, without the ``?``; empty when absent."""
        _, sep, query = self.target.partition("?")
        return query if sep else ""

    @property
    def request_line(self) -> str:
        """``METHOD target VERSION``, as it arrived."""
        return f"{self.method} {self.target} {self.version}"

    def header(self, name: str) -> str | None:
        """The first value for ``name``, case-insensitively, or ``None``."""
        wanted = name.lower()
        for key, value in self.headers:
            if key == wanted:
                return value
        return None


@dataclass(frozen=True, slots=True)
class Response:
    """What a route replies with.

    ``status``/``body``/``headers`` are the straightforward part. The rest
    exist to reproduce the failure shapes the downloader must classify:

    * ``delay`` stalls before the head, which is how a client-side timeout is
      provoked;
    * ``body_delay`` sends the head and then stalls, so a caller can observe
      that the head arrived (the Rust returns ``Response<Incoming>`` before the
      body does);
    * ``truncate`` declares a ``Content-Length``, writes half the body, and
      closes — a mid-body read failure;
    * ``chunked`` sends the body with ``Transfer-Encoding: chunked`` and so no
      ``Content-Length`` at all, which is the only way to exercise a size cap
      during streaming; ``chunk_size`` picks the chunk boundaries, which the
      downloader's size cap is sensitive to because it drops whole chunks;
    * ``close`` closes the connection after the response, defeating keep-alive;
    * ``raw`` writes exact bytes and skips all of the above.
    """

    status: int = 200
    body: bytes | str = b""
    headers: tuple[tuple[str, str], ...] = ()
    content_type: str | None = "text/plain"
    delay: float = 0.0
    body_delay: float = 0.0
    truncate: bool = False
    chunked: bool = False
    chunk_size: int = 512
    close: bool = False
    raw: bytes | None = None

    def __post_init__(self) -> None:
        if isinstance(self.body, str):
            object.__setattr__(self, "body", self.body.encode())

    def with_headers(self, **headers: str) -> Response:
        """A copy carrying extra headers, for concise route literals."""
        return Response(
            status=self.status,
            body=self.body,
            headers=(*self.headers, *headers.items()),
            content_type=self.content_type,
            delay=self.delay,
            body_delay=self.body_delay,
            truncate=self.truncate,
            chunked=self.chunked,
            chunk_size=self.chunk_size,
            close=self.close,
            raw=self.raw,
        )


#: A route is either a fixed response or a function of the request, which is
#: how tests make a URL behave differently on the second hit.
type Route = Response | Callable[[Request], Response]


class FixtureServer:
    """An HTTP/1.1 fixture server, started on an ephemeral loopback port."""

    def __init__(self, routes: Mapping[str, Route] | None = None, *, host: str = HOST) -> None:
        self.routes: dict[str, Route] = dict(routes or {})
        self.host = host
        self.port = 0
        #: Every request the server parsed, in arrival order.
        self.requests: list[Request] = []
        #: Accepted TCP connections — the pool-reuse witness.
        self.connections = 0
        #: Connections whose first bytes were a TLS ClientHello. The downloader
        #: probes ``https://`` for every ``http://`` asset, so a plain fixture
        #: sees one of these per probe; the client gets a closed socket and
        #: falls back to HTTP.
        self.tls_handshakes = 0
        #: Connections whose first bytes were not a parseable request head.
        self.malformed = 0
        #: Highest number of requests handled at the same time — the per-host
        #: gate's witness.
        self.max_in_flight = 0
        self._in_flight = 0
        self._server: asyncio.Server | None = None
        self._tasks: set[asyncio.Task[None]] = set()
        self._writers: set[asyncio.StreamWriter] = set()

    # ------------------------------------------------------------- lifecycle

    async def start(self) -> FixtureServer:
        """Bind an ephemeral port and start accepting."""
        self._server = await asyncio.start_server(self._on_connection, self.host, 0)
        self.port = self._server.sockets[0].getsockname()[1]
        return self

    async def aclose(self) -> None:
        """Stop accepting and tear down every connection.

        Handlers are cancelled before ``wait_closed``: since Python 3.12 that
        call waits for every connection to finish, so a fixture mid-``delay``
        would otherwise hold the teardown for the rest of the delay.
        """
        server, self._server = self._server, None
        if server is not None:
            server.close()
        tasks = list(self._tasks)
        for task in tasks:
            task.cancel()
        if tasks:
            await asyncio.gather(*tasks, return_exceptions=True)
        for writer in list(self._writers):
            writer.close()
        if server is not None:
            await server.wait_closed()
        self._writers.clear()
        self._tasks.clear()

    # ------------------------------------------------------------- addresses

    def url(self, path: str) -> str:
        """An absolute ``http://`` URL for ``path`` on this server."""
        return f"http://{self.host}:{self.port}{path}"

    def route(self, path: str, route: Route) -> None:
        """Add or replace a route."""
        self.routes[path] = route

    def hits(self, path: str) -> int:
        """How many requests this server saw for ``path``."""
        return sum(1 for request in self.requests if request.path == path)

    def methods(self, path: str) -> list[str]:
        """The methods seen for ``path``, in arrival order."""
        return [request.method for request in self.requests if request.path == path]

    # -------------------------------------------------------------- plumbing

    def _resolve(self, path: str) -> Route:
        route = self.routes.get(path)
        if route is None:
            return Response(status=404, body=b"not found")
        return route

    async def _on_connection(self, reader: asyncio.StreamReader, writer: asyncio.StreamWriter) -> None:
        self.connections += 1
        task = asyncio.current_task()
        if task is not None:
            self._tasks.add(task)
        self._writers.add(writer)
        try:
            while await self._serve_one(reader, writer):
                pass
        except (ConnectionResetError, BrokenPipeError, asyncio.IncompleteReadError, asyncio.LimitOverrunError):
            pass
        finally:
            self._writers.discard(writer)
            if task is not None:
                self._tasks.discard(task)
            writer.close()
            with contextlib.suppress(Exception):
                await writer.wait_closed()

    async def _serve_one(self, reader: asyncio.StreamReader, writer: asyncio.StreamWriter) -> bool:
        """Handle one request; return whether the connection stays open."""
        request = await self._read_request(reader)
        if request is None:
            return False
        self.requests.append(request)
        self._in_flight += 1
        self.max_in_flight = max(self.max_in_flight, self._in_flight)
        try:
            route = self._resolve(request.path)
            # `callable` only narrows to "some callable", so a `Route` test
            # keeps the handler's `Response` return type.
            response = route if isinstance(route, Response) else route(request)
            if response.delay:
                await asyncio.sleep(response.delay)
            await self._write_response(writer, request, response)
            return not (response.close or response.truncate)
        finally:
            self._in_flight -= 1

    async def _read_request(self, reader: asyncio.StreamReader) -> Request | None:
        """Read and parse one request head; ``None`` ends the connection."""
        try:
            data = await asyncio.wait_for(reader.read(MAX_REQUEST_BYTES), IDLE_TIMEOUT)
        except (TimeoutError, ConnectionResetError):
            return None
        if not data:
            return None
        if data[0] == _TLS_HANDSHAKE:
            # A TLS ClientHello: answer by closing, which is what makes the
            # downloader's https-first probe fail fast with a connect error.
            self.tls_handshakes += 1
            return None
        try:
            while b"\r\n\r\n" not in data:
                if len(data) > MAX_REQUEST_BYTES:
                    self.malformed += 1
                    return None
                data += await asyncio.wait_for(reader.read(MAX_REQUEST_BYTES), IDLE_TIMEOUT)
        except (TimeoutError, ConnectionResetError):
            return None
        if b"\r\n\r\n" not in data:
            self.malformed += 1
            return None
        head = data.partition(b"\r\n\r\n")[0]
        return self._parse_head(head)

    def _parse_head(self, head: bytes) -> Request | None:
        lines = head.decode("latin-1").split("\r\n")
        parts = lines[0].split(" ")
        if len(parts) != 3:
            self.malformed += 1
            return None
        method, target, version = parts
        headers: list[tuple[str, str]] = []
        for line in lines[1:]:
            if not line:
                continue
            name, sep, value = line.partition(":")
            if not sep:
                self.malformed += 1
                return None
            headers.append((name.strip().lower(), value.strip()))
        return Request(method=method, target=target, version=version, headers=tuple(headers))

    async def _write_response(
        self,
        writer: asyncio.StreamWriter,
        request: Request,
        response: Response,
    ) -> None:
        if response.raw is not None:
            writer.write(response.raw)
            await writer.drain()
            return
        # `Response.__post_init__` already encodes a `str` body, so this is the
        # same normalization stated for the type checker.
        body = response.body if isinstance(response.body, bytes) else response.body.encode()
        keep_alive = not (response.close or response.truncate)
        if response.chunked:
            payload = _chunk_encode(body, response.chunk_size)
            framing = [("Transfer-Encoding", "chunked")]
        else:
            payload = body
            framing = [("Content-Length", str(len(body)))]
        headers: list[tuple[str, str]] = list(framing)
        if response.content_type is not None:
            headers.append(("Content-Type", response.content_type))
        headers.extend(response.headers)
        headers.append(("Connection", "keep-alive" if keep_alive else "close"))
        reason = _REASONS.get(response.status, "Status")
        head = "".join(f"{name}: {value}\r\n" for name, value in headers)
        writer.write(f"HTTP/1.1 {response.status} {reason}\r\n{head}\r\n".encode())
        await writer.drain()
        if request.method == "HEAD" or not payload:
            return
        if response.body_delay:
            await asyncio.sleep(response.body_delay)
        if response.truncate:
            writer.write(payload[: max(1, len(payload) // 2)])
        else:
            writer.write(payload)
        await writer.drain()


def _header_text(header: bytes | str) -> str:
    """One HTTP/2 header name or value as text.

    ``H2Configuration(header_encoding="utf-8")`` makes h2 hand back decoded
    names and values, but ``h2.events.RequestReceived.headers`` is annotated
    ``list[Header]`` — the encoded ``bytes`` pair — so the fixture decodes the
    two forms h2 can spell the same header in.
    """
    return header if isinstance(header, str) else header.decode("utf-8")


class Http2FixtureServer:
    """A cleartext HTTP/2 (h2c, prior knowledge) fixture server.

    Routes map a path to a body; every response is ``200`` with
    ``content-type: text/plain``, which is all the ported ``http.rs`` HTTP/2
    tests need. Like the Rust server, each response is preceded by a ``103``
    informational response and followed by a trailer — httpcore2 ignores both
    (it only surfaces response headers, data and stream end), so they are
    exercised for interoperability rather than asserted on.
    """

    def __init__(
        self,
        routes: Mapping[str, bytes] | None = None,
        *,
        host: str = HOST,
        informational: bool = True,
        trailers: bool = True,
        close_after: frozenset[str] = frozenset(),
    ) -> None:
        self.routes: dict[str, bytes] = dict(routes or {})
        self.host = host
        self.port = 0
        self.informational = informational
        self.trailers = trailers
        #: Paths after which the server sends GOAWAY and closes, so the pool
        #: must open a fresh connection for the next request.
        self.close_after = close_after
        #: Accepted TCP connections.
        self.connections = 0
        #: Every request received, in arrival order.
        self.requests: list[Request] = []
        self._server: asyncio.Server | None = None
        self._tasks: set[asyncio.Task[None]] = set()

    async def start(self) -> Http2FixtureServer:
        """Bind an ephemeral port and start accepting."""
        self._server = await asyncio.start_server(self._on_connection, self.host, 0)
        self.port = self._server.sockets[0].getsockname()[1]
        return self

    async def aclose(self) -> None:
        """Stop accepting and tear down every connection."""
        server, self._server = self._server, None
        if server is not None:
            server.close()
            await server.wait_closed()
        tasks = list(self._tasks)
        for task in tasks:
            task.cancel()
        if tasks:
            await asyncio.gather(*tasks, return_exceptions=True)
        self._tasks.clear()

    def url(self, path: str) -> str:
        """An absolute ``http://`` URL for ``path`` on this server."""
        return f"http://{self.host}:{self.port}{path}"

    def hits(self, path: str) -> int:
        """How many requests were received for ``path``."""
        return sum(1 for request in self.requests if request.path == path)

    async def _on_connection(self, reader: asyncio.StreamReader, writer: asyncio.StreamWriter) -> None:
        self.connections += 1
        task = asyncio.current_task()
        if task is not None:
            self._tasks.add(task)
        config = h2.config.H2Configuration(client_side=False, header_encoding="utf-8")
        connection = h2.connection.H2Connection(config=config)
        try:
            connection.initiate_connection()
            writer.write(connection.data_to_send())
            await writer.drain()
            while True:
                try:
                    data = await asyncio.wait_for(reader.read(MAX_REQUEST_BYTES), IDLE_TIMEOUT)
                except TimeoutError:
                    return
                if not data:
                    return
                for event in connection.receive_data(data):
                    if isinstance(event, h2.events.RequestReceived):
                        self._respond(connection, event)
                out = connection.data_to_send()
                if out:
                    writer.write(out)
                    await writer.drain()
        except (ConnectionResetError, BrokenPipeError, h2.exceptions.ProtocolError):
            pass
        finally:
            if task is not None:
                self._tasks.discard(task)
            writer.close()
            with contextlib.suppress(Exception):
                await writer.wait_closed()

    def _respond(self, connection: h2.connection.H2Connection, event: h2.events.RequestReceived) -> None:
        pairs = [(_header_text(name), _header_text(value)) for name, value in event.headers]
        headers = dict(pairs)
        path = headers.get(":path", "")
        self.requests.append(
            Request(
                method=headers.get(":method", ""),
                target=path,
                version="HTTP/2",
                headers=tuple((name.lower(), value) for name, value in pairs),
            )
        )
        body = self.routes.get(path, b"")
        stream_id = event.stream_id
        if self.informational:
            connection.send_headers(stream_id, [(":status", "103"), ("x-h2-info", "yes")])
        connection.send_headers(
            stream_id,
            [(":status", "200"), ("content-type", "text/plain")],
        )
        if self.trailers:
            connection.send_data(stream_id, body, end_stream=False)
            connection.send_headers(stream_id, [("x-h2-trailer", "yes")], end_stream=True)
        else:
            connection.send_data(stream_id, body, end_stream=True)
        if path in self.close_after:
            connection.close_connection()


def _chunk_encode(body: bytes, size: int = 512) -> bytes:
    """Encode ``body`` as HTTP/1.1 chunked transfer coding, terminated."""
    if not body:
        return b"0\r\n\r\n"
    chunks = [body[index : index + size] for index in range(0, len(body), size)]
    return b"".join(f"{len(chunk):x}\r\n".encode() + chunk + b"\r\n" for chunk in chunks) + b"0\r\n\r\n"
