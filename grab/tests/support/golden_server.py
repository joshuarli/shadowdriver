"""A frozen virtual-host fixture origin for the golden snapshot tests.

Port of ``tests/support/golden_server.rs``. It is deliberately a tiny policy
layer over a plain HTTP/1.1 file server: fixture files live beneath
``hosts/<virtual-host>/``, the handler only resolves safe relative paths inside
that tree, and a request for anything else gets a **stable local 404** so
sitemap and ``robots.txt`` probes never leave the fixture.

Three behaviours make a captured mirror reproducible, and all three are the
reason this server exists rather than reusing ``tools/fixture_site.py``:

* the origin is addressed by **virtual host** (``example.golden.localhost``),
  not by loopback address, which is what the fixtures' absolute URLs and the
  crawler's per-host scope rules expect;
* every served document gets a **frozen clock prelude** injected after
  ``<head>``, so JavaScript that renders a date produces the same bytes the
  committed ``expected/`` snapshots hold (see :data:`FROZEN_EPOCH_MILLIS`);
* ``{{ORIGIN}}`` and caller-supplied ``{{NAME}}`` templates are substituted
  with the live ``host:port`` at serve time, which is what lets a checked-in
  fixture contain cross-subdomain URLs while the port stays ephemeral.

Port selection mirrors the Rust server: it binds ``[::1]`` because ``.localhost``
resolves to the IPv6 loopback first on this platform, so serving that address
avoids a client-specific IPv4 fallback and keeps HTTP sitemap/fallback traffic
on the same isolated local origin.
"""

from __future__ import annotations

import http.server
import socket
import socketserver
import threading
import time
from collections.abc import Sequence
from dataclasses import dataclass
from pathlib import Path
from typing import Any

__all__ = [
    "FROZEN_EPOCH_MILLIS",
    "GoldenSiteServer",
    "RecordedRequest",
]

#: 2026-01-01T00:00:00Z, the epoch every golden fixture is frozen at. The
#: injected prelude bakes this same value into the served document.
FROZEN_EPOCH_MILLIS = 1_767_225_600_000

#: The virtual host that owns the fixture-only CDP stress routes.
CDP_STRESS_HOST = "cdp-stress.golden.localhost"

#: The fixture-only parser-blocking resource the stress pages request.
CDP_STRESS_HOLD_PATH = "/_grab/stress-hold.js"

_STRESS_HOLD_BODY = b"/* deterministic CDP stress hold */\n"

_NOT_FOUND = (404, "text/plain; charset=utf-8", b"not found\n", None)
_METHOD_NOT_ALLOWED = (405, "text/plain; charset=utf-8", b"method not allowed\n", "GET, HEAD")

#: Injected before a fixture document's own scripts so that JavaScript which
#: reads the clock renders a fixed instant. It replaces ``window.Date`` with a
#: subclass whose implicit ``new Date()`` and ``Date.now()`` return the frozen
#: epoch while explicit arguments, ``parse`` and ``UTC`` stay native — the
#: fixtures only need the implicit case to be deterministic.
_DETERMINISM_PRELUDE = (
    "<script data-golden-determinism>(function(){const NativeDate=Date;const epoch="
    + str(FROZEN_EPOCH_MILLIS)
    + ";function FrozenDate(...args){if(!new.target){return NativeDate();}"
    + "return new NativeDate(...(args.length?args:[epoch]));}"
    + "FrozenDate.prototype=NativeDate.prototype;Object.setPrototypeOf(FrozenDate,NativeDate);"
    + "FrozenDate.now=()=>epoch;FrozenDate.parse=NativeDate.parse;FrozenDate.UTC=NativeDate.UTC;"
    + "window.Date=FrozenDate;})();</script>"
)

_CONTENT_TYPES = {
    "html": "text/html; charset=utf-8",
    "htm": "text/html; charset=utf-8",
    "css": "text/css; charset=utf-8",
    "js": "application/javascript; charset=utf-8",
    "mjs": "application/javascript; charset=utf-8",
    "xml": "application/xml; charset=utf-8",
    "txt": "text/plain; charset=utf-8",
    "jpg": "image/jpeg",
    "jpeg": "image/jpeg",
    "svg": "image/svg+xml",
    "json": "application/json; charset=utf-8",
}

_TEXTUAL = frozenset(
    {
        "application/javascript; charset=utf-8",
        "application/xml; charset=utf-8",
        "application/json; charset=utf-8",
    }
)


@dataclass(frozen=True, slots=True)
class RecordedRequest:
    """One request the fixture origin handled.

    ``host`` is the lowercased virtual host without its port, or the empty
    string when the request arrived for a host the fixture does not serve.
    """

    method: str
    host: str
    target: str
    status: int


class _GoldenHandler(http.server.BaseHTTPRequestHandler):
    """The fixture origin's request handler.

    Only GET and HEAD reach the fixture files; every other method is answered
    with ``405`` and an ``Allow`` header, exactly as the Rust service is.
    """

    protocol_version = "HTTP/1.1"

    #: Set by :class:`_GoldenHTTPServer`; the owning server holds the fixture
    #: state (tree, templates, request log, stress knobs).
    server: Any

    def log_message(self, format: str, *args: object) -> None:  # noqa: A002
        """Silence per-request logging; the harness owns all output."""

    def do_GET(self) -> None:
        self._serve()

    def do_HEAD(self) -> None:
        self._serve()

    def __getattr__(self, name: str) -> object:
        """Answer any other method with 405, the way the Rust service does.

        ``BaseHTTPRequestHandler`` looks up ``do_<METHOD>`` by name and answers
        ``501`` when it is missing, so the only way to reach this server's own
        405 policy is to supply the attribute.
        """
        if name.startswith("do_"):
            return self._serve
        raise AttributeError(name)

    def _serve(self) -> None:
        owner = self.server.owner
        method = self.command
        target = self.path
        host = _host_without_port(self.headers.get("Host", "")) or ""
        path = target.partition("?")[0]
        is_hold = _is_cdp_stress_hold(host, path)
        if is_hold:
            status, content_type, body, allow = 200, _CONTENT_TYPES["js"], _STRESS_HOLD_BODY, None
        else:
            status, content_type, body, allow = owner.response_for(method, host, path)
        owner.record(method=method, host=host, target=target, status=status)
        if is_hold:
            owner.hold()
        self._write_response(status, content_type, body, method == "HEAD", allow)

    def _write_response(
        self,
        status: int,
        content_type: str,
        body: bytes,
        head: bool,
        allow: str | None,
    ) -> None:
        """Write the exact header set the Rust fixture server writes.

        ``send_response_only`` is used rather than ``send_response`` so no
        ``Server``/``Date`` header is added: a fixture origin must not answer
        differently on every run.
        """
        self.send_response_only(status)
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(len(body)))
        if allow is not None:
            self.send_header("Allow", allow)
        self.end_headers()
        if not head:
            self.wfile.write(body)


class _GoldenHTTPServer(http.server.ThreadingHTTPServer):
    """A threaded HTTP/1.1 server on the IPv6 loopback.

    Threading matters for the stress fixture: a per-page hold must not
    serialize the other tabs' requests.
    """

    address_family = socket.AF_INET6
    daemon_threads = True
    allow_reuse_address = True
    block_on_close = False

    def __init__(self, owner: GoldenSiteServer) -> None:
        self.owner = owner
        super().__init__(("::1", 0), _GoldenHandler)

    def server_bind(self) -> None:
        # ``HTTPServer.server_bind`` resolves its own address with ``getfqdn``,
        # turning a loopback bind into a reverse-DNS round trip. The fixture
        # only needs the address it bound.
        socketserver.TCPServer.server_bind(self)
        self.server_name = "localhost"
        self.server_port = self.server_address[1]


class GoldenSiteServer:
    """A frozen virtual-host origin backed by checked-in fixture files.

    ``origin`` is a fixture directory containing ``hosts/<virtual-host>/...``.
    ``templates`` names extra ``{{NAME}}`` placeholders to substitute with
    ``http://<host>:<port>``; ``{{ORIGIN}}`` always resolves to the host the
    request was addressed to.
    """

    def __init__(self, origin: str | Path, templates: Sequence[tuple[str, str]] = ()) -> None:
        self.origin_root = Path(origin)
        self.templates: dict[str, str] = dict(templates)
        self._requests: list[RecordedRequest] = []
        self.port = 0
        self._hold_seconds = 0.0
        self._page_count = 128
        self._lock = threading.Lock()
        self._server: _GoldenHTTPServer | None = None
        self._thread: threading.Thread | None = None

    # ------------------------------------------------------------- lifecycle

    @classmethod
    def start(
        cls,
        origin: str | Path,
        templates: Sequence[tuple[str, str]] = (),
    ) -> GoldenSiteServer:
        """Bind an ephemeral loopback port and start serving ``origin``."""
        server = cls(origin, templates)
        server._server = _GoldenHTTPServer(server)
        server.port = server._server.server_port
        server._thread = threading.Thread(
            target=server._server.serve_forever,
            name="grab-golden-server",
            daemon=True,
        )
        server._thread.start()
        return server

    def stop(self) -> None:
        """Stop accepting and release the port. Idempotent."""
        server, self._server = self._server, None
        if server is not None:
            server.shutdown()
            server.server_close()
        thread, self._thread = self._thread, None
        if thread is not None:
            thread.join(timeout=5)

    def __enter__(self) -> GoldenSiteServer:
        return self

    def __exit__(self, *exc_info: object) -> None:
        self.stop()

    # ------------------------------------------------------------- addresses

    def origin(self, host: str) -> str:
        """The ``http://<host>:<port>`` origin this server answers on."""
        return f"http://{host}:{self.port}"

    def requests(self) -> list[RecordedRequest]:
        """Every request the fixture origin handled, in arrival order."""
        with self._lock:
            return list(self._requests)

    def record(self, *, method: str, host: str, target: str, status: int) -> None:
        """Append one handled request to the fixture log."""
        with self._lock:
            self._requests.append(RecordedRequest(method=method, host=host, target=target, status=status))

    # ---------------------------------------------------------- stress knobs

    # Fixture-only knobs for the CDP stress pages. Normal golden sites leave
    # them at their defaults and never enter the matching routes.

    def set_cdp_stress_hold(self, seconds: float) -> None:
        """Delay ``/_grab/stress-hold.js`` on ``hold-*`` subdomains."""
        self._hold_seconds = seconds

    def set_cdp_stress_page_count(self, count: int) -> None:
        """Set the page cardinality ``{{CDP_STRESS_PAGE_COUNT}}`` expands to."""
        if count <= 0:
            raise ValueError("CDP stress page count must be positive")
        self._page_count = count

    def hold(self) -> None:
        """Sleep for the configured stress hold, if any."""
        if self._hold_seconds:
            time.sleep(self._hold_seconds)

    # -------------------------------------------------------------- routing

    def response_for(self, method: str, host: str, path: str) -> tuple[int, str, bytes, str | None]:
        """Resolve one request to ``(status, content_type, body, allow)``."""
        if method not in ("GET", "HEAD"):
            return _METHOD_NOT_ALLOWED
        file = _resolve_file(self.origin_root, host, path)
        if file is None:
            return _NOT_FOUND
        content_type = _content_type(file)
        try:
            body = file.read_bytes()
        except OSError:
            return _NOT_FOUND
        body = self._resolve_templates(body, content_type, host)
        # Keep the checked-in CDP stress fixture small while making each
        # query-distinct SVG response substantial enough to exercise browser
        # body extraction at 32/64 tabs. Fixture-server policy, not a
        # production response transformation.
        if host == CDP_STRESS_HOST and path == "/assets/payload.svg":
            body = body * 64
        return 200, content_type, body, None

    def _resolve_templates(self, body: bytes, content_type: str, host: str) -> bytes:
        if not _is_textual(content_type):
            return body
        try:
            text = body.decode("utf-8")
        except UnicodeDecodeError:
            # Not textual after all; serve the bytes unchanged.
            return body
        text = text.replace("{{ORIGIN}}", f"http://{host}:{self.port}")
        for name, template_host in self.templates.items():
            text = text.replace("{{" + name + "}}", f"http://{template_host}:{self.port}")
        if host == CDP_STRESS_HOST:
            text = text.replace("{{CDP_STRESS_PAGE_COUNT}}", str(self._page_count))
        if content_type.startswith("text/html"):
            text = _inject_determinism_prelude(text)
        return text.encode("utf-8")


def _host_without_port(value: str) -> str | None:
    """The virtual host of a ``Host`` header, or ``None`` when not a fixture host."""
    host = value.partition(":")[0].lower()
    if host.endswith(".golden.localhost"):
        return host
    return None


def _is_cdp_stress_hold(host: str, path: str) -> bool:
    return (
        host.startswith("hold-")
        and host.endswith(".cdp-stress.golden.localhost")
        and path == CDP_STRESS_HOLD_PATH
    )


def _is_contained(host: str) -> bool:
    """Whether ``host`` is one safe path component inside ``hosts/``.

    The Rust resolver guards the request path but joins the ``Host`` header
    straight into the tree; enforcing the module's stated containment property
    ("never reaches outside that tree") on both halves costs nothing and cannot
    change the behaviour of a real virtual host.
    """
    return bool(host) and "/" not in host and "\\" not in host and ".." not in host


def _resolve_file(origin: Path, host: str, request_path: str) -> Path | None:
    """Map a virtual host and request path to a fixture file.

    Returns ``None`` when the request is not a safe path inside the fixture
    tree; a path that simply does not exist is returned as-is and read as a
    404 by the caller, which is what makes sitemap probes stable.
    """
    if not _is_contained(host) or ".." in request_path.split("/"):
        return None
    host_root = origin / "hosts" / host
    requested = request_path.lstrip("/")
    if not requested:
        return host_root / "index.html"
    candidate = host_root / requested
    if candidate.is_dir() or request_path.endswith("/"):
        return candidate / "index.html"
    return candidate


def _content_type(path: Path) -> str:
    return _CONTENT_TYPES.get(path.suffix.lstrip(".").lower(), "application/octet-stream")


def _is_textual(content_type: str) -> bool:
    return content_type.startswith("text/") or content_type in _TEXTUAL


def _inject_determinism_prelude(html: str) -> str:
    """Insert the frozen-clock prelude right after the opening ``<head>`` tag."""
    lower = html.lower()
    index = lower.find("<head")
    if index != -1:
        end = lower.find(">", index)
        if end != -1:
            offset = end + 1
            return html[:offset] + _DETERMINISM_PRELUDE + html[offset:]
    return _DETERMINISM_PRELUDE + html
