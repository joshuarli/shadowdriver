"""Exercise shadowdriver-tab against a disposable local Chromium and two origins."""

from collections.abc import Iterator
from contextlib import contextmanager
import http.server
import json
import os
from pathlib import Path
import signal
import subprocess
import tempfile
import threading
import time
import urllib.request

DRIVER = os.environ.get("SHADOWDRIVER_TAB", "target/debug/shadowdriver-tab")
release = threading.Event()


class Handler(http.server.BaseHTTPRequestHandler):
    timeout = 2

    def do_GET(self) -> None:
        path = self.path.split("?")[0]
        if path == "/abort":
            self.close_connection = True
            return
        if path == "/slow":
            release.wait(20)
            self.close_connection = True
            return
        if path == "/redirect":
            self.send_response(302)
            self.send_header("Location", other)
            self.end_headers()
            return
        limited = path == "/probe" and self.path.endswith("limited")
        self.send_response(429 if limited else 200)
        self.send_header("Content-Type", "text/html")
        self.send_header("X-Remaining", "0" if limited else "7")
        self.end_headers()
        if path == "/probe":
            self.wfile.write(self.path.encode())
        else:
            self.wfile.write(b"<script>fetch('/probe?first',{headers:{'X-Test':'fixture'}}).then(r => r.text())</script>")

    def log_message(self, format: str, *args: object) -> None:
        pass


@contextmanager
def serve() -> Iterator[str]:
    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
        thread = threading.Thread(target=server.serve_forever)
        thread.start()
        try:
            yield f"http://127.0.0.1:{server.server_port}"
        finally:
            release.set()
            server.shutdown()
            thread.join()


def tabs() -> dict[str, str]:
    listed = {}
    for query in ["?for_tab", ""]:
        with urllib.request.urlopen(control + "/json/list" + query, timeout=5) as response:
            listed |= {tab["id"]: tab["url"] for tab in json.load(response)}
    # Chrome starts and stops its built-in extensions' workers at any time.
    return {key: url for key, url in listed.items() if not url.startswith("chrome-extension://")}


class Driver:
    def __init__(self) -> None:
        self.process = subprocess.Popen([DRIVER, "-", origin], text=True,
            stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        self.process.stdin.write(control + "\n")
        self.process.stdin.flush()
        assert self.read() == {"ok": True, "value": None}

    def read(self) -> dict:
        return json.loads(self.process.stdout.readline())

    def send(self, op: str, **fields: object) -> None:
        self.process.stdin.write(json.dumps({"op": op, **fields}) + "\n")
        self.process.stdin.flush()

    def call(self, op: str, **fields: object) -> dict:
        self.send(op, **fields)
        return self.read()

    def finish(self) -> None:
        self.process.stdin.close()
        assert self.process.wait(timeout=10) == 0
        assert self.process.stdout.read() == ""


def usage() -> None:
    for args, code, stdout, stderr in [
        ([], 0, "Usage: shadowdriver-tab CONTROL ORIGIN", ""),
        ([control, "--help"], 0, "Maintained by Joshua Li: https://github.com/joshuarli/shadowdriver", ""),
        ([control], 2, "", "shadowdriver-tab -h"),
        (["http://127.0.0.1:1", origin], 1, "", "attach failed"),
        (["-", origin], 1, "", "expected an endpoint"),
    ]:
        done = subprocess.run([DRIVER, *args], text=True, stdin=subprocess.DEVNULL, capture_output=True, timeout=20)
        assert done.returncode == code and stdout in done.stdout and stderr in done.stderr, (args, done)
        assert bool(done.stdout) == (code == 0) and bool(done.stderr) == (code != 0), (args, done)


def exercise() -> None:
    before = tabs()
    assert before
    driver = Driver()
    assert len(tabs()) > len(before)
    watch = {"paths": ["/probe"], "headers": ["x-test"]}

    page = driver.call("navigate", url=origin + "/", **watch)
    assert page == {"ok": True, "value": origin + "/"}, page
    held = driver.call("evaluate", path="/probe", function="r => [r.url, r.headers['x-test']]")
    assert held["value"] == [origin + "/probe?first", "fixture"], held
    first = driver.call("response", path="/probe", headers=["x-remaining", "absent"])["value"]
    assert first == {"url": origin + "/probe?first", "status": 200,
        "headers": {"x-remaining": "7"}, "body": "/probe?first"}, first

    fetches = "async () => { for (const q of ['a', 'limited']) await (await fetch('/probe?' + q)).text(); return 2 }"
    assert driver.call("evaluate", function=fetches)["value"] == 2
    assert driver.call("response", path="/probe")["value"]["body"] == "/probe?a"
    limited = driver.call("response", path="/probe", headers=["x-remaining"])["value"]
    assert (limited["status"], limited["headers"]) == (429, {"x-remaining": "0"}), limited

    for op, fields, error in [
        ("response", {"path": "/probe", "timeout_ms": 200}, "timed out"),
        ("evaluate", {"path": "/other", "function": "r => r", "timeout_ms": 200}, "timed out"),
        ("evaluate", {"function": "() => { throw new Error('page failure') }"}, "page failure"),
        ("evaluate", {"function": "() => 'x'.repeat(41 * 1024 * 1024)"}, "result too large"),
        ("evaluate", {}, "expected a string"),
        ("other", {}, "unknown op"),
        ("navigate", {"url": other + "/"}, "unexpected origin"),
        ("navigate", {"url": origin + "/abort"}, "navigate failed"),
    ]:
        result = driver.call(op, **fields)
        assert not result["ok"] and error in result["error"], (op, fields, result)
        assert result["timed_out"] == (error == "timed out"), (op, fields, result)
    redirected = driver.call("navigate", url=origin + "/redirect")
    assert not redirected["ok"] and not redirected["timed_out"], redirected
    driver.call("evaluate", function="() => { location.href = '" + other + "' }")
    for _ in range(100):
        away = driver.call("evaluate", function="() => 1")
        if not away["ok"] and "unexpected origin" in away["error"]:
            break
        time.sleep(0.05)
    else:
        raise AssertionError(away)
    driver.process.stdin.write("[]\n")
    driver.process.stdin.flush()
    assert not driver.read()["ok"]
    assert driver.call("navigate", url=origin + "/", **watch)["ok"]
    driver.finish()
    assert tabs() == before

    driver = Driver()
    driver.send("navigate", url=origin + "/slow")
    time.sleep(0.5)
    started = time.monotonic()
    driver.finish()
    assert time.monotonic() - started < 5
    assert tabs() == before

    killed = Driver()
    killed.send("navigate", url=origin + "/slow")
    time.sleep(0.5)
    killed.process.send_signal(signal.SIGKILL)
    killed.process.wait()
    for _ in range(100):
        if tabs() == before:
            break
        time.sleep(0.05)
    assert tabs() == before


if __name__ == "__main__":
    with serve() as origin, serve() as other, tempfile.TemporaryDirectory() as profile:
        chrome = subprocess.Popen([
            os.environ["SHADOWDRIVER_CHROMIUM_BINARY"], "--headless", "--no-first-run",
            "--remote-debugging-port=0", f"--user-data-dir={profile}", "about:blank",
        ], stderr=subprocess.DEVNULL)
        try:
            port = Path(profile) / "DevToolsActivePort"
            for _ in range(200):
                if port.exists() and port.read_text():
                    break
                time.sleep(0.05)
            control = "http://127.0.0.1:" + port.read_text().splitlines()[0]
            usage()
            exercise()
        finally:
            chrome.terminate()
            try:
                chrome.wait(timeout=10)
            except subprocess.TimeoutExpired:
                chrome.kill()
                chrome.wait()
                raise
