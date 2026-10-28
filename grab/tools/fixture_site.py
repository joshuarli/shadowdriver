"""A deterministic local HTTP fixture site for differential testing.

Serves a directory over loopback so the Rust oracle and the Python port can be
driven against byte-identical input. Deliberately tiny: it is a file server,
not a test framework, and it has no dependency beyond the standard library.

Used by ``tools/compare_rust_python.py`` and by browser-marked tests.
"""

from __future__ import annotations

import contextlib
import functools
import http.server
import threading
from collections.abc import Generator
from dataclasses import dataclass
from pathlib import Path

__all__ = ["FixtureSite", "serve_fixture"]


class _Handler(http.server.SimpleHTTPRequestHandler):
    """File server that logs nothing and reports a stable ``Server`` header."""

    server_version = "grab-fixture"
    sys_version = ""

    def log_message(self, format: str, *args: object) -> None:  # noqa: A002
        """Silence per-request logging; the harness owns all output."""

    def end_headers(self) -> None:
        # A deterministic Date/last-modified would change the captured bytes
        # between runs; suppress caching hints the crawler might honour.
        self.send_header("Cache-Control", "no-store")
        super().end_headers()


@dataclass(slots=True)
class FixtureSite:
    """A running fixture server."""

    root: Path
    port: int
    _server: http.server.ThreadingHTTPServer
    _thread: threading.Thread

    @property
    def origin(self) -> str:
        return f"http://127.0.0.1:{self.port}"

    def url(self, path: str = "/") -> str:
        if not path.startswith("/"):
            path = "/" + path
        return self.origin + path

    def stop(self) -> None:
        self._server.shutdown()
        self._server.server_close()
        self._thread.join(timeout=5)


@contextlib.contextmanager
def serve_fixture(root: str | Path) -> Generator[FixtureSite]:
    """Serve ``root`` on an ephemeral loopback port for the duration of a block."""
    directory = Path(root).resolve()
    if not directory.is_dir():
        raise NotADirectoryError(f"fixture root is not a directory: {directory}")

    handler = functools.partial(_Handler, directory=str(directory))
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
    server.daemon_threads = True

    thread = threading.Thread(target=server.serve_forever, name="grab-fixture", daemon=True)
    thread.start()
    site = FixtureSite(root=directory, port=server.server_address[1], _server=server, _thread=thread)
    try:
        yield site
    finally:
        site.stop()



if __name__ == "__main__":
    import argparse

    parser = argparse.ArgumentParser(description="Serve a directory as a fixture site.")
    parser.add_argument("root", type=Path)
    args = parser.parse_args()

    with serve_fixture(args.root) as site:
        print(f"serving {site.root} at {site.origin}")
        try:
            threading.Event().wait()
        except KeyboardInterrupt:
            pass
