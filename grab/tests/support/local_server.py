"""A scriptable loopback HTTP origin for the browser-marked contracts.

Port of ``tests/server.rs``'s ``LocalHttpServer``. The browser contracts need
three things the other fixture servers do not provide:

* **per-request responses** — a handler that decides the body from the request
  (``bind_dynamic``/``bind_observed``), which is how the tests make one URL
  behave differently on the second run or make a page block on a barrier;
* **request observation** — the number of *documents* in flight, in total and
  per ``Host``, which is the witness for "browser capacity is per site and the
  aggregate is their sum" (``RequestObserver``);
* **a document barrier** — a rendezvous that holds every child document open
  until the test has read the concurrency snapshot, so the assertion is
  structural rather than an elapsed-time guess (``DocumentBarrier``).

It is deliberately close to ``tests/server.rs`` line for line: a request is
served from a file tree or a handler, the response body is written in four
chunks with an optional per-chunk delay (``bind_slow`` — this is what makes
captures overlap), the connection stays alive for the next request, every
request line is appended to a log file, and document activity is recorded from
the moment the request head is parsed until the last body byte is written.

The listener binds the IPv6 wildcard with dual-stack enabled, so the same port
answers ``127.0.0.1`` *and* the ``*.localhost`` names the multi-site fixtures
use — on this platform ``.localhost`` resolves to ``::1`` first, and the Rust
tests address the same origin through both.
"""

from __future__ import annotations

import contextlib
import http.server
import socket
import threading
import time
from collections.abc import Callable, Generator, Mapping
from dataclasses import dataclass, field
from pathlib import Path
from typing import Self, cast

__all__ = [
    "DocumentBarrier",
    "HostRequestSnapshot",
    "HttpRequest",
    "HttpResponse",
    "LocalHttpServer",
    "RequestObserver",
    "RequestSnapshot",
]

#: Longest request head accepted before the fixture treats the connection as
#: unusable; mirrors the Rust server's 16 KiB cap.
MAX_REQUEST_BYTES = 16 * 1024


@dataclass(frozen=True, slots=True)
class HttpRequest:
    """One parsed request head, as the Rust fixture's ``HttpRequest``."""

    host: str
    method: str
    target: str

    @property
    def path(self) -> str:
        """The target without its query string."""
        return self.target.split("?", 1)[0]

    @property
    def is_document(self) -> bool:
        """Whether this request is a page navigation rather than an asset.

        The Rust rule: a ``GET`` whose path is ``/``, ends in ``/``, or whose
        last segment carries no extension. Assets are excluded so the
        document-in-flight count measures browser tabs, not subresources.
        """
        if self.method != "GET":
            return False
        path = self.path
        return path == "/" or path.endswith("/") or "." not in path.rsplit("/", 1)[-1]


@dataclass(frozen=True, slots=True)
class HttpResponse:
    """What a route replies with. ``status`` is a full status line."""

    status: str = "200 OK"
    content_type: str = "text/html; charset=utf-8"
    headers: tuple[tuple[str, str], ...] = ()
    body: bytes = b""


@dataclass(frozen=True, slots=True)
class HostRequestSnapshot:
    """Document concurrency for one ``Host`` header value."""

    active_documents: int = 0
    peak_documents: int = 0


@dataclass(frozen=True, slots=True)
class RequestSnapshot:
    """Everything the observer has seen so far, in one immutable record."""

    requests: tuple[HttpRequest, ...] = ()
    active_documents: int = 0
    peak_documents: int = 0
    by_host: Mapping[str, HostRequestSnapshot] = field(default_factory=dict)


class RequestObserver:
    """Counts requests and the document concurrency they reach.

    A document is *active* from the moment its request head is parsed until its
    last body byte is written. ``peak_documents`` is the high-water mark across
    the whole server; ``by_host`` keeps the same numbers per ``Host``, which is
    what makes the multi-site contracts structural: the aggregate must be the
    sum of the per-site limits, and neither site may exceed its own.
    """

    def __init__(self) -> None:
        self._condition = threading.Condition()
        self._requests: list[HttpRequest] = []
        self._active_documents = 0
        self._peak_documents = 0
        self._by_host: dict[str, HostRequestSnapshot] = {}

    def snapshot(self) -> RequestSnapshot:
        """A consistent copy of the observed state."""
        with self._condition:
            return RequestSnapshot(
                requests=tuple(self._requests),
                active_documents=self._active_documents,
                peak_documents=self._peak_documents,
                by_host=dict(self._by_host),
            )

    def wait_for_document_peak(self, documents: int, timeout: float) -> bool:
        """Block until ``documents`` were concurrent, or ``timeout`` expires."""
        deadline = time.monotonic() + timeout
        with self._condition:
            while self._peak_documents < documents:
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    return False
                self._condition.wait(remaining)
            return True

    def started(self, request: HttpRequest) -> None:
        """Record a request head; called before the response is produced."""
        with self._condition:
            self._requests.append(request)
            if request.is_document:
                self._active_documents += 1
                self._peak_documents = max(self._peak_documents, self._active_documents)
                host = self._by_host.get(request.host, HostRequestSnapshot())
                active = host.active_documents + 1
                self._by_host[request.host] = HostRequestSnapshot(
                    active_documents=active,
                    peak_documents=max(host.peak_documents, active),
                )
            self._condition.notify_all()

    def finished(self, request: HttpRequest) -> None:
        """Record that a response body has been fully written."""
        if not request.is_document:
            return
        with self._condition:
            self._active_documents = max(0, self._active_documents - 1)
            host = self._by_host.get(request.host)
            if host is not None:
                self._by_host[request.host] = HostRequestSnapshot(
                    active_documents=max(0, host.active_documents - 1),
                    peak_documents=host.peak_documents,
                )
            self._condition.notify_all()


class DocumentBarrier:
    """A rendezvous for document requests, released explicitly by the test.

    Every waiter blocks until :meth:`release`; the test uses
    :meth:`wait_until_arrived` to learn that the expected number of documents
    are simultaneously in flight, asserts on the observer's snapshot, and only
    then lets the crawl proceed.
    """

    def __init__(self, target: int) -> None:
        self._target = target
        self._condition = threading.Condition()
        self._arrived = 0
        self._released = False

    @property
    def target(self) -> int:
        return self._target

    def wait(self) -> None:
        """Arrive and block until the barrier is released."""
        with self._condition:
            self._arrived += 1
            self._condition.notify_all()
            while not self._released:
                self._condition.wait()

    def wait_until_arrived(self, timeout: float) -> bool:
        """Block until every expected waiter has arrived, or ``timeout``."""
        deadline = time.monotonic() + timeout
        with self._condition:
            while self._arrived < self._target:
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    return False
                self._condition.wait(remaining)
            return True

    def release(self) -> None:
        """Let every current and future waiter through."""
        with self._condition:
            self._released = True
            self._condition.notify_all()


type Handler = Callable[[HttpRequest], HttpResponse]

#: Content types the file-serving form of the fixture answers with, keyed by
#: suffix; anything else is a document.
_CONTENT_TYPES = {
    ".png": "image/png",
    ".gif": "image/gif",
    ".xml": "application/xml",
}


def _file_response(site: Path, request: HttpRequest) -> HttpResponse:
    """Serve ``request`` from ``site``; a miss is a stable local 404."""
    relative = request.path.lstrip("/") or "index.html"
    file_path = site / relative
    if file_path.is_dir():
        file_path = file_path / "index.html"
    body: bytes | None = None
    if ".." not in relative.split("/"):
        try:
            body = file_path.read_bytes()
        except OSError:
            body = None
    if body is None:
        return HttpResponse(status="404 Not Found", content_type="text/html; charset=utf-8", body=b"not found\n")
    suffix = file_path.suffix
    return HttpResponse(
        status="200 OK",
        content_type=_CONTENT_TYPES.get(suffix, "text/html; charset=utf-8"),
        body=body,
    )


class _LocalHTTPServer(http.server.ThreadingHTTPServer):
    """Threading HTTP/1.1 server on the dual-stack IPv6 wildcard."""

    daemon_threads = True
    address_family = socket.AF_INET6
    allow_reuse_address = True

    def __init__(self, owner: LocalHttpServer) -> None:
        super().__init__(("::", 0), _LocalHandler)
        self.owner = owner


class _LocalHandler(http.server.BaseHTTPRequestHandler):
    """One connection's requests, served with keep-alive."""

    protocol_version = "HTTP/1.1"
    server_version = "grab-local-fixture"
    sys_version = ""

    def log_message(self, format: str, *args: object) -> None:  # noqa: A002
        """Silence per-request logging; the harness owns all output."""

    def do_GET(self) -> None:
        self._serve()

    def do_HEAD(self) -> None:
        self._serve()

    def _serve(self) -> None:
        owner = cast(_LocalHTTPServer, self.server).owner
        request = HttpRequest(host=self.headers.get("Host", ""), method=self.command, target=self.path)
        owner._record(request)
        try:
            with owner._document_activity(request):
                response = owner._respond(request)
                self._write(response)
        except (BrokenPipeError, ConnectionResetError, OSError):
            # A client that hangs up mid-body is normal here: the barrier
            # tests kill crawls, and Chromium abandons requests on shutdown.
            self.close_connection = True

    def _write(self, response: HttpResponse) -> None:
        status, _, reason = response.status.partition(" ")
        owner = cast(_LocalHTTPServer, self.server).owner
        self.send_response_only(int(status), reason)
        for name, value in response.headers:
            self.send_header(name, value)
        self.send_header("Content-Type", response.content_type)
        self.send_header("Content-Length", str(len(response.body)))
        self.end_headers()
        body = response.body
        if self.command == "HEAD" or not body:
            return
        # Four chunks, as in the Rust server: a delay is per chunk, so a slow
        # fixture holds the document open for four delays rather than one.
        chunk = max(1, -(-len(body) // 4))
        for start in range(0, len(body), chunk):
            if owner.delay:
                time.sleep(owner.delay)
            self.wfile.write(body[start : start + chunk])
            self.wfile.flush()


class LocalHttpServer:
    """A running fixture origin. Use one of the ``bind*`` constructors."""

    def __init__(
        self,
        handler: Handler,
        *,
        log_path: Path | None = None,
        delay: float = 0.0,
        observer: RequestObserver | None = None,
    ) -> None:
        self.handler = handler
        self.delay = delay
        self._log_path = log_path
        self._log_lock = threading.Lock()
        self._observer = observer
        self._httpd = _LocalHTTPServer(self)

    # ------------------------------------------------------------- factories

    @classmethod
    def bind(cls, site: str | Path, log_path: str | Path | None = None) -> Self:
        """Serve the file tree at ``site``."""
        return cls._for_directory(site, log_path, 0.0)

    @classmethod
    def bind_slow(cls, site: str | Path, log_path: str | Path | None, delay: float) -> Self:
        """Serve ``site``, stalling ``delay`` seconds before every body chunk."""
        return cls._for_directory(site, log_path, delay)

    @classmethod
    def _for_directory(cls, site: str | Path, log_path: str | Path | None, delay: float) -> Self:
        root = Path(site).resolve()
        return cls(lambda request: _file_response(root, request), log_path=_optional_path(log_path), delay=delay)

    @classmethod
    def bind_dynamic(cls, handler: Handler) -> Self:
        """Answer every request with ``handler``'s response."""
        return cls(handler)

    @classmethod
    def bind_observed(cls, handler: Handler) -> tuple[Self, RequestObserver]:
        """Answer with ``handler`` and record document concurrency."""
        observer = RequestObserver()
        return cls(handler, observer=observer), observer

    # ------------------------------------------------------------- lifecycle

    def start(self) -> Self:
        """Begin accepting connections."""
        thread = threading.Thread(target=self._httpd.serve_forever, name="grab-local-server", daemon=True)
        self._thread = thread
        thread.start()
        return self

    @property
    def port(self) -> int:
        """The ephemeral port every address form of this origin shares."""
        return int(self._httpd.server_address[1])

    def url(self, path: str = "/", host: str = "127.0.0.1") -> str:
        """An absolute URL for ``path`` on this server."""
        if not path.startswith("/"):
            path = "/" + path
        return f"http://{host}:{self.port}{path}"

    def stop(self) -> None:
        """Stop accepting and drop the listening socket."""
        self._httpd.shutdown()
        self._httpd.server_close()

    def __enter__(self) -> Self:
        return self.start()

    def __exit__(self, *exc_info: object) -> None:
        self.stop()

    # -------------------------------------------------------------- plumbing

    def _record(self, request: HttpRequest) -> None:
        if self._log_path is not None:
            with self._log_lock, self._log_path.open("a", encoding="utf-8") as handle:
                handle.write(f"{request.method} {request.target} HTTP/1.1\n")

    def _respond(self, request: HttpRequest) -> HttpResponse:
        return self.handler(request)

    @contextlib.contextmanager
    def _document_activity(self, request: HttpRequest) -> Generator[None]:
        observer = self._observer
        if observer is not None:
            observer.started(request)
        try:
            yield
        finally:
            if observer is not None:
                observer.finished(request)


def _optional_path(value: str | Path | None) -> Path | None:
    return None if value is None else Path(value)
