"""Exercise observe against a disposable local Chromium and two origins."""

from collections.abc import Iterator
from contextlib import contextmanager
import http.server
import json
import os
from pathlib import Path
import subprocess
import tempfile
import threading
import time
import urllib.request


class Handler(http.server.BaseHTTPRequestHandler):
    timeout = 2

    def do_GET(self) -> None:
        if self.path == "/abort":
            self.close_connection = True
            return
        if self.path == "/redirect":
            self.send_response(302)
            self.send_header("Location", other)
            self.end_headers()
            return
        self.send_response(200)
        self.send_header("Content-Type", "text/html")
        self.end_headers()
        self.wfile.write(b"<script>fetch('/probe',{headers:{'X-Test':'fixture'}})</script>")

    def log_message(self, format: str, *args: object) -> None:
        pass


@contextmanager
def serve() -> Iterator[str]:
    with http.server.HTTPServer(("127.0.0.1", 0), Handler) as server:
        thread = threading.Thread(target=server.serve_forever)
        thread.start()
        try:
            yield f"http://127.0.0.1:{server.server_port}"
        finally:
            server.shutdown()
            thread.join()


def tabs() -> dict[str, str]:
    with urllib.request.urlopen(control + "/json/list", timeout=5) as response:
        return {tab["id"]: tab["url"] for tab in json.load(response) if tab["type"] == "page"}


if __name__ == "__main__":
    with serve() as origin, serve() as other, tempfile.TemporaryDirectory() as profile:
        chrome = subprocess.Popen([
            os.environ["SHADOWDRIVER_CHROMIUM_BINARY"], "--headless", "--no-first-run",
            "--remote-debugging-port=0", f"--user-data-dir={profile}", "about:blank",
        ], stderr=subprocess.DEVNULL)
        try:
            port = Path(profile) / "DevToolsActivePort"
            for _ in range(200):
                if port.exists():
                    break
                time.sleep(0.05)
            control = "http://127.0.0.1:" + port.read_text().splitlines()[0]
            before = tabs()
            assert before
            for path, mode in [("/", "x-test"), ("/", "--response"), ("/abort", "x-test"), ("/redirect", "x-test"), ("/redirect", "--response")]:
                result = subprocess.run([
                    "target/debug/examples/observe", control, origin, origin + path, "/probe", mode,
                ], input=json.dumps("r => r.headers['x-test']") + "\n", text=True,
                    capture_output=True, timeout=40)
                if path == "/redirect" or path == "/abort":
                    assert result.returncode and not result.stdout, result
                    assert "timed out" not in result.stderr, result
                elif mode == "--response":
                    assert result.returncode == 0, result
                    response = json.loads(result.stdout)
                    assert response["url"] == origin + "/probe" and "fetch" in response["body"]
                else:
                    assert result.returncode == 0 and result.stdout == '"fixture"\n', result
                assert tabs() == before
        finally:
            chrome.terminate()
            try:
                chrome.wait(timeout=10)
            except subprocess.TimeoutExpired:
                chrome.kill()
                chrome.wait()
                raise
