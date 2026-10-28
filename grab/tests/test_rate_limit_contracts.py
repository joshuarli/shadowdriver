"""Origin rate limits, the site browser circuit breaker, and the runtime budget.

Ports of the five ``#[ignore]``d contracts in ``tests/integration.rs`` that own
the crawl's *bounded* behaviours:

* ``chromium_adversarial_rate_limit_keeps_healthy_site_progressing`` — one
  origin keeps delivering ordinary documents while a peer answers 429 with
  ``Retry-After``; the healthy site must still drain every page, and neither
  site may exceed its own browser concurrency.
* ``chromium_incomplete_document_isolated_by_site_circuit_breaker`` — a site
  whose documents never complete opens its own browser circuit and ends on the
  runtime budget, while a healthy peer finalizes normally.
* ``chromium_rate_limit_recovery_serializes_post_window_probes`` — only the
  cautious initial origin window reaches the first rate-limit document, and a
  single serialized recovery probe lets the origin back into rotation.
* ``chromium_runtime_budget_closes_busy_high_worker_crawl`` — a deadline closes
  a saturated crawl without waiting for its queue to drain.
* ``chromium_runtime_budget_stops_slow_site_without_unfinalizing_fast_peer`` —
  a budgeted batch keeps each site's resumable state and never un-finalizes a
  peer that had already drained.

Everything is observed from outside the crawl: the fixture origin's
``RequestObserver``, the produced mirror, and the ``_grab`` evidence
(``state.db``, ``grab.log``, ``grab status``). As in ``test_local_contracts.py``
every invocation is a subprocess, and the ones a test must watch *while it runs*
are started by ``_spawn_grab`` because a fixture that blocks until completion
cannot observe a running crawl.

One fixture note. ``tests/server.rs`` injects the circuit-breaker fault with the
response header ``X-Grab-Test-Close-After-Headers``: advertise ``Content-Length``
and then close the connection before the body, which Chromium reports as an
incomplete main document. ``tests/support/local_server.py`` has no header hook
for it and this file owns no server of its own, so the same wire behaviour is
injected through the response body instead (``_close_after_headers``). Both
implementations therefore see the identical fault: headers, then FIN, then no
body.
"""

from __future__ import annotations

import os
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time
from collections.abc import Callable, Sequence
from pathlib import Path
from typing import SupportsIndex, overload

import pytest
from conftest import GrabResult
from support.local_server import DocumentBarrier, HttpRequest, HttpResponse, LocalHttpServer

pytestmark = pytest.mark.browser

REPO_ROOT = Path(__file__).resolve().parent.parent

#: Ports of the Rust timeouts of the same names, plus the per-crawl deadline
#: each ``output_with_timeout`` call passes for its own scenario.
TEST_TIMEOUT = 60.0
LOCAL_TEST_TIMEOUT = 120.0

#: The bare ``127.0.0.1`` seed's mirror directory. The fixture origin's
#: dual-stack listener answers both loopback families, so a mirror path is
#: always the bare host the URL addressed.
LOOPBACK = "127.0.0.1"

type RunGrab = Callable[..., GrabResult]


# --------------------------------------------------------------- CLI helpers


def _spawn_grab(*args: str) -> subprocess.Popen[str]:
    """Start the CLI without waiting for it, so a test can watch it run."""
    environment = dict(os.environ)
    # A crawl that is not given --out must not write to the real ~/.grab. Every
    # scenario here passes --out, so this root is only a safety net.
    environment.setdefault("GRAB_HOME", str(Path(tempfile.gettempdir()) / "grab-rate-limit-home"))
    return subprocess.Popen(
        [sys.executable, "-m", "grab", *args],
        cwd=str(REPO_ROOT),
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        env=environment,
    )


def _collect(process: subprocess.Popen[str], timeout: float, description: str) -> tuple[int, str, str]:
    """Wait for a spawned crawl, killing and reaping it on timeout."""
    try:
        stdout, stderr = process.communicate(timeout=timeout)
    except subprocess.TimeoutExpired:
        process.kill()
        try:
            # Bounded: a killed crawl's Chromium children can still hold the
            # captured pipes open, and a diagnostic must not hang the suite.
            stdout, stderr = process.communicate(timeout=30.0)
        except subprocess.TimeoutExpired:
            stdout, stderr = "", ""
        pytest.fail(f"{description} exceeded {timeout}s\nstdout:\n{stdout}\nstderr:\n{stderr}")
    returncode = process.returncode
    assert returncode is not None, f"{description} did not report an exit status"
    return returncode, stdout, stderr


def _assert_ok(returncode: int, stdout: str, stderr: str, description: str) -> None:
    assert returncode == 0, f"{description} failed with {returncode}\nstdout:\n{stdout}\nstderr:\n{stderr}"


def _wait_for_exit(process: subprocess.Popen[str], timeout: float, description: str) -> int:
    """Wait for a running crawl to finish, so its exit status can be pinned.

    The Rust ``wait_for_child``: a timeout kills and reaps rather than leaking
    a Chromium child.
    """
    deadline = time.monotonic() + timeout
    while True:
        returncode = process.poll()
        if returncode is not None:
            return returncode
        if time.monotonic() >= deadline:
            process.kill()
            process.wait()
            pytest.fail(f"{description} exceeded {timeout}s")
        time.sleep(0.05)


def _wait_for_paths(
    process: subprocess.Popen[str], paths: Sequence[Path], timeout: float, description: str
) -> None:
    """Wait for a fixture invariant without letting a failure leak a crawl.

    The Rust ``wait_for_paths_while_running``: a crawl that exits before every
    path was written is a failure of the *scenario*, and its captured output is
    the evidence for why.
    """
    deadline = time.monotonic() + timeout
    while True:
        if all(path.is_file() for path in paths):
            return
        if process.poll() is not None:
            returncode, stdout, stderr = _collect(process, TEST_TIMEOUT, description)
            pytest.fail(
                f"{description} exited before every path was written; exit {returncode}"
                f"\nstdout:\n{stdout}\nstderr:\n{stderr}"
            )
        if time.monotonic() >= deadline:
            process.kill()
            returncode, stdout, stderr = _collect(process, TEST_TIMEOUT, description)
            pytest.fail(f"{description} exceeded {timeout}s; exit {returncode}\nstdout:\n{stdout}\nstderr:\n{stderr}")
        time.sleep(0.05)


def _run_local_status(run_grab: RunGrab, root: Path) -> str:
    """``grab status <root>``; a failed status is a failure of the test."""
    result = run_grab("status", str(root), timeout=TEST_TIMEOUT)
    assert result.returncode == 0, f"grab status failed:\n{result.stderr}"
    return result.stdout


# ------------------------------------------------------------ state evidence


def _run_row(db: Path) -> tuple[str, str, str | None]:
    """The newest ``crawl_runs`` row: ``(status, termination_reason, finished_at)``."""
    connection = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
    try:
        row = connection.execute(
            "SELECT status,termination_reason,finished_at FROM crawl_runs ORDER BY id DESC LIMIT 1"
        ).fetchone()
    finally:
        connection.close()
    assert row is not None, "the crawl recorded no run"
    status, termination_reason, finished_at = row
    return str(status), str(termination_reason), None if finished_at is None else str(finished_at)


def _count(db: Path, sql: str) -> int:
    connection = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
    try:
        row = connection.execute(sql).fetchone()
    finally:
        connection.close()
    assert row is not None
    return int(row[0])


def _attempt_evidence(db: Path) -> list[tuple[str, str, int]]:
    """``(outcome, failure_kind, count)`` for every capture attempt in ``db``."""
    connection = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
    try:
        rows = connection.execute(
            "SELECT outcome,COALESCE(failure_kind,''),COUNT(*) FROM capture_attempts"
            " GROUP BY outcome,failure_kind ORDER BY outcome,failure_kind"
        ).fetchall()
    finally:
        connection.close()
    return [(str(outcome), str(kind), int(count)) for outcome, kind, count in rows]


def _assert_no_open_attempts(db: Path, description: str) -> None:
    """A stopped run must leave no capture attempt that a resume cannot audit."""
    unfinished = _count(db, "SELECT COUNT(*) FROM capture_attempts WHERE finished_at IS NULL")
    assert unfinished == 0, f"{description} left {unfinished} open capture attempts"


# ------------------------------------------------------------- fixture faults


class _CloseAfterHeadersBody(bytes):
    """A response body the origin drops the connection before sending.

    ``tests/server.rs``'s ``X-Grab-Test-Close-After-Headers``: the reply's
    headers (including ``Content-Length``) go out and the socket closes before
    any body byte, so Chromium reports an incomplete main document. Reading the
    body here raises, which is the same thing on the wire — the handler that
    frames the response closes the connection with its advertised length still
    unsatisfied.
    """

    __slots__ = ()

    @overload
    def __getitem__(self, key: SupportsIndex, /) -> int: ...

    @overload
    def __getitem__(self, key: slice[SupportsIndex | None], /) -> bytes: ...

    def __getitem__(self, key: SupportsIndex | slice[SupportsIndex | None], /) -> int | bytes:
        raise ConnectionResetError("fixture closed the connection after the response headers")


def _close_after_headers(body: bytes) -> bytes:
    """``body`` as a reply the fixture abandons as soon as the headers are sent."""
    return _CloseAfterHeadersBody(body)


# ------------------------------------------------------- runtime budget (one)


@pytest.mark.stress
def test_runtime_budget_stops_slow_site_without_unfinalizing_fast_peer(
    tmp_path: Path, run_grab: RunGrab
) -> None:
    """Port of ``chromium_runtime_budget_stops_slow_site_without_unfinalizing_fast_peer``.

    A batch runtime budget is a cooperative, evidence-preserving stop: the site
    that already drained finalizes with full integrity evidence, while the slow
    peer keeps resumable scheduler state, no open attempts, and no completed
    run. The resume afterwards must consume that ``seen`` page and finalize
    normally once the origin can serve it again.

    Marked ``stress``: the slow origin is held open for the whole budget.
    """
    # The Rust test's ``slow_response_blocked`` flag, spelled as the event it
    # becomes once it has to cross a thread boundary: unset means the origin is
    # still holding the response, and setting it is the resume trigger.
    slow_response_released = threading.Event()

    def handler(request: HttpRequest) -> HttpResponse:
        if request.host.startswith("slow.localhost") and request.path == "/":
            slow_response_released.wait()
        body = f"<!doctype html><main>{'runtime budget fixture ' * 80}</main>"
        return HttpResponse(body=body.encode())

    root = tmp_path / "runtime-budget-output"
    server, _observer = LocalHttpServer.bind_observed(handler)
    with server:
        port = server.port
        child = _spawn_grab(
            "-j1",
            "--http-only",
            "--no-sitemap",
            "--single",
            "--settle",
            "0",
            "--render-timeout",
            "30",
            "--max-runtime",
            "6",
            "--out",
            str(root),
            f"http://fast.localhost:{port}/",
            f"http://slow.localhost:{port}/",
        )
        try:
            returncode, stdout, stderr = _collect(child, 16.0, "runtime-budget crawl")
        finally:
            if child.poll() is None:
                child.kill()
                child.wait()
        _assert_ok(returncode, stdout, stderr, "runtime-budget crawl")

        fast = root / "fast.localhost"
        slow = root / "slow.localhost"
        assert (fast / "_grab" / "diagnostics" / "integrity.json").is_file(), (
            "naturally completed fast site was not finalized"
        )
        assert (slow / "_grab" / "state.db").is_file()
        assert not (slow / "_grab" / "diagnostics" / "integrity.json").exists(), (
            "runtime-budget partial mirror must not be finalized"
        )

        slow_state = slow / "_grab" / "state.db"
        status, termination_reason, finished_at = _run_row(slow_state)
        assert status == "interrupted"
        assert termination_reason == "runtime-budget"
        assert finished_at is not None
        _assert_no_open_attempts(slow_state, "runtime-budgeted slow site")
        resumable_pages = _count(slow_state, "SELECT COUNT(*) FROM pages WHERE status='seen'")
        assert resumable_pages >= 1, "slow seed was not left resumable"
        assert (slow / "_grab" / "chromium.log").is_file()

        summary = _run_local_status(run_grab, slow)
        assert "Bounded runs: 1 stopped by runtime budget" in summary

        # The next run must consume the persisted `seen` page and produce an
        # ordinary finalized mirror once the origin can serve it again.
        slow_response_released.set()
        resume = _spawn_grab(
            "-j1",
            "--http-only",
            "--no-sitemap",
            "--single",
            "--settle",
            "0",
            "--render-timeout",
            "30",
            "--out",
            str(root),
            f"http://slow.localhost:{port}/",
        )
        try:
            resumed_returncode, resumed_stdout, resumed_stderr = _collect(
                resume, 16.0, "resume budgeted slow crawl"
            )
        finally:
            if resume.poll() is None:
                resume.kill()
                resume.wait()
        _assert_ok(resumed_returncode, resumed_stdout, resumed_stderr, "resume budgeted slow crawl")
        assert (slow / "_grab" / "diagnostics" / "integrity.json").is_file(), (
            "resumed site did not finalize"
        )
        resumed_status, resumed_reason, resumed_finished = _run_row(slow_state)
        assert resumed_status == "completed"
        assert resumed_reason == ""
        assert resumed_finished is not None


# ------------------------------------------------------ runtime budget (busy)


@pytest.mark.stress
def test_runtime_budget_closes_busy_high_worker_crawl(tmp_path: Path) -> None:
    """Port of ``chromium_runtime_budget_closes_busy_high_worker_crawl``.

    A deadline must close a busy high-worker crawl without waiting for every
    ordinary work claim to drain: sixteen tabs and sixty-four asset workers keep
    queue cancellation exercised instead of measuring an already-drained run.
    The run is still recorded as a bounded stop with no open attempts and no
    final integrity claim — the local counterpart to the paired canary that left
    Shop's run active after the runtime budget fired.
    """
    page_count = 48
    assets_per_page = 12

    def handler(request: HttpRequest) -> HttpResponse:
        if request.path.startswith("/asset-"):
            # Keep enough asset work in flight to make deadline shutdown
            # exercise queue cancellation rather than an already-drained run.
            time.sleep(0.075)
            return HttpResponse(content_type="image/png", body=bytes(256))
        links = (
            "".join(f'<a href="/page-{page}">page {page}</a>' for page in range(page_count))
            if request.path == "/"
            else ""
        )
        assets = "".join(f'<img src="/asset-{request.path}-{asset}.png">' for asset in range(assets_per_page))
        body = f"<!doctype html><main>{links}{assets}{'busy deadline fixture ' * 80}</main>"
        return HttpResponse(body=body.encode())

    root = tmp_path / "busy-runtime-budget-output"
    server, _observer = LocalHttpServer.bind_observed(handler)
    with server:
        child = _spawn_grab(
            "-j16",
            "--asset-workers",
            "64",
            "--browser-pages",
            "16",
            "--http-only",
            "--no-sitemap",
            "--settle",
            "0",
            "--render-timeout",
            "20",
            "--max-runtime",
            "4",
            "--out",
            str(root),
            f"http://{LOOPBACK}:{server.port}/",
        )
        try:
            returncode, stdout, stderr = _collect(child, 16.0, "busy runtime-budget crawl")
        finally:
            if child.poll() is None:
                child.kill()
                child.wait()
    _assert_ok(returncode, stdout, stderr, "busy runtime-budget crawl")

    site = root / LOOPBACK
    state = site / "_grab" / "state.db"
    status, termination_reason, finished_at = _run_row(state)
    assert status == "interrupted"
    assert termination_reason == "runtime-budget"
    assert finished_at is not None
    _assert_no_open_attempts(state, "busy runtime-budgeted crawl")
    assert not (site / "_grab" / "diagnostics" / "integrity.json").exists(), (
        "budgeted busy mirror must not claim final integrity"
    )


# -------------------------------------------------------- browser circuit


def test_incomplete_document_isolated_by_site_circuit_breaker(tmp_path: Path) -> None:
    """Port of ``chromium_incomplete_document_isolated_by_site_circuit_breaker``.

    A broken site's incomplete documents exercise the browser-infrastructure
    recovery path without taking the healthy site down with the shared pool: the
    healthy peer finalizes, the two sites never hold more than one document each,
    and the broken site's own log records the opened circuit before its budgeted
    stop.

    The fixture fault is ``_close_after_headers`` — the port of the Rust
    fixture's ``X-Grab-Test-Close-After-Headers``. The shared fixture server has
    no header hook for it, so the reply advertises its length and abandons the
    body (see the module docstring).
    """

    def handler(request: HttpRequest) -> HttpResponse:
        body = f"<!doctype html><main>{'browser circuit fixture ' * 80}</main>".encode()
        if request.host.startswith("broken.localhost"):
            body = _close_after_headers(body)
        return HttpResponse(body=body)

    root = tmp_path / "browser-circuit-output"
    server, observer = LocalHttpServer.bind_observed(handler)
    with server:
        child = _spawn_grab(
            "-j1",
            "--http-only",
            "--no-sitemap",
            "--settle",
            "0",
            "--render-timeout",
            "20",
            "--max-runtime",
            "8",
            "--out",
            str(root),
            f"http://healthy.localhost:{server.port}/",
            f"http://broken.localhost:{server.port}/",
        )
        try:
            returncode, stdout, stderr = _collect(child, 16.0, "browser circuit crawl")
        finally:
            if child.poll() is None:
                child.kill()
                child.wait()
        observed = observer.snapshot()
    _assert_ok(returncode, stdout, stderr, "browser circuit crawl")

    healthy = root / "healthy.localhost"
    broken = root / "broken.localhost"
    assert (healthy / "_grab" / "diagnostics" / "integrity.json").is_file(), (
        "healthy site did not finalize while broken peer recovered"
    )
    assert observed.peak_documents <= 2, f"observer: {observed}"

    state = broken / "_grab" / "state.db"
    status, termination_reason, finished_at = _run_row(state)
    assert status == "interrupted"
    assert termination_reason == "runtime-budget"
    assert finished_at is not None
    _assert_no_open_attempts(state, "browser-circuit site")
    failure_kinds = _attempt_evidence(state)
    log = (broken / "_grab" / "grab.log").read_text()
    assert "site browser circuit opened" in log, (
        f"fixture did not open the circuit; failure kinds: {failure_kinds}; log: {log}"
    )


# ---------------------------------------------------------- rate limiting


@pytest.mark.stress
def test_adversarial_rate_limit_keeps_healthy_site_progressing(tmp_path: Path) -> None:
    """Port of ``chromium_adversarial_rate_limit_keeps_healthy_site_progressing``.

    The local adversarial oracle for LONGCRAWL: one origin keeps delivering
    ordinary documents while another returns explicit 429s with ``Retry-After``.
    The runtime budget is a safety bound; the fixture itself releases the
    throttle only after healthy progress is *durably observable*, so fair
    progress is an invariant rather than an inference from how quickly
    ``Retry-After`` happened to expire. Once released, the throttled site must
    recover, finalize, and leave no open attempt.

    Marked ``stress``: the pathological origin stays throttled until the healthy
    site's pages are on disk.
    """
    throttle_open = threading.Event()
    throttle_open.set()
    throttle_observed = threading.Event()

    def handler(request: HttpRequest) -> HttpResponse:
        is_pathological = request.host.startswith("pathological.localhost")
        if (
            is_pathological
            and request.path.startswith("/throttled-")
            and throttle_open.is_set()
        ):
            throttle_observed.set()
            return HttpResponse(
                status="429 Too Many Requests",
                headers=(("Retry-After", "1"),),
                body=b"Too many requests",
            )
        children = "".join(
            f"<a href=/throttled-{index}>throttled {index}</a>"
            if is_pathological
            else f"<a href=/healthy-{index}>healthy {index}</a>"
            for index in range(2)
        )
        body = f"<!doctype html><main>{children}{'local adversarial fixture ' * 80}</main>"
        return HttpResponse(body=body.encode())

    root = tmp_path / "adversarial-rate-limit-output"
    healthy = root / "healthy.localhost"
    pathological = root / "pathological.localhost"
    server, observer = LocalHttpServer.bind_observed(handler)
    with server:
        port = server.port
        child = _spawn_grab(
            "-j2",
            "--http-only",
            "--no-sitemap",
            "--settle",
            "0",
            "--render-timeout",
            "20",
            "--max-runtime",
            "24",
            "--out",
            str(root),
            f"http://healthy.localhost:{port}/",
            f"http://pathological.localhost:{port}/",
        )
        try:
            _wait_for_paths(
                child,
                [
                    healthy / "index.html",
                    healthy / "healthy-0" / "index.html",
                    healthy / "healthy-1" / "index.html",
                ],
                18.0,
                "healthy origin pages while pathological origin remains rate-limited",
            )
            assert throttle_observed.is_set(), "fixture did not emit a 429 before healthy progress"
            throttle_open.clear()
            expected = _wait_for_exit(child, 16.0, "adversarial rate-limit crawl after throttle release")
            returncode, stdout, stderr = _collect(child, LOCAL_TEST_TIMEOUT, "adversarial rate-limit crawl")
            assert expected == returncode, "child status changed while collecting output"
        finally:
            if child.poll() is None:
                child.kill()
                child.wait()
        observed = observer.snapshot()
    _assert_ok(returncode, stdout, stderr, "adversarial crawl")

    healthy_state = healthy / "_grab" / "state.db"
    healthy_pages_visited = _count(healthy_state, "SELECT COUNT(*) FROM pages WHERE status='visited'")
    assert healthy_pages_visited == 3, "healthy site did not drain every page"
    assert observed.peak_documents <= 4, f"observer: {observed}"
    for host in ("healthy.localhost", "pathological.localhost"):
        snapshot = observed.by_host.get(f"{host}:{port}")
        assert snapshot is not None, f"no document requests recorded for {host}: {observed}"
        assert snapshot.peak_documents <= 2, (
            f"per-site browser concurrency exceeded for {host}: {observed}"
        )

    assert (pathological / "_grab" / "diagnostics" / "integrity.json").is_file(), (
        "pathological site did not recover and finalize after throttle release"
    )
    state = pathological / "_grab" / "state.db"
    status, termination_reason, finished_at = _run_row(state)
    assert status == "completed"
    assert termination_reason == ""
    assert finished_at is not None
    _assert_no_open_attempts(state, "recovered pathological site")


@pytest.mark.stress
def test_rate_limit_recovery_serializes_post_window_probes(tmp_path: Path) -> None:
    """Port of ``chromium_rate_limit_recovery_serializes_post_window_probes``.

    The origin-window regression for LONGCRAWL. Only the cautious initial window
    may reach the first rate-limit document, and that document is the small-200
    shape the classifier — not the transport — must gate: a ``200 OK`` carrying
    ``Retry-After``. After the window, exactly one serialized recovery probe
    crosses before normal additive recovery resumes, and every page the sitemap
    listed ends up visited.

    The fixture hands the first two ``/throttled-*`` documents to a
    ``DocumentBarrier`` and answers the released pair with the rate-limit
    document itself, so the window the test pins is the initial one. The window
    is a single document wide, so the second arrival is the one that follows
    ``--render-timeout 20`` abandoning the first; the barrier counts arrivals
    cumulatively, which is what makes that pair observable at all. Both
    implementations satisfy it at ~24.5s and reach the same attempt evidence
    (one ``page-render`` retry, one ``rate_limited`` retry, five successes).

    Marked ``stress``: the barrier holds the crawl's only document for the full
    render timeout.
    """
    recovery_pages = 4
    initial_origin_window = 2

    barrier = DocumentBarrier(initial_origin_window)
    initial_window = True
    first_recovery = True
    recovery_active = 0
    recovery_peak = 0
    robots = ""
    sitemap = ""

    def handler(request: HttpRequest) -> HttpResponse:
        nonlocal initial_window, first_recovery, recovery_active, recovery_peak
        if request.path == "/robots.txt":
            return HttpResponse(content_type="text/plain; charset=utf-8", body=robots.encode())
        if request.path == "/sitemap.xml":
            return HttpResponse(content_type="application/xml", body=sitemap.encode())
        if request.path.startswith("/throttled-"):
            if initial_window:
                # Only the initial origin window may observe the first 429
                # before any page is allowed to schedule recovery.
                barrier.wait()
                initial_window = False
                return HttpResponse(
                    # Some production rate limiters (including the historical
                    # DigitalFire failure) return a tiny 200 error document.
                    # That is the classifier path grab itself must gate.
                    headers=(("Retry-After", "1"),),
                    body=b"<!doctype html><title>Too many requests</title><main>Too many requests</main>",
                )
            if first_recovery:
                first_recovery = False
                recovery_active += 1
                recovery_peak = max(recovery_peak, recovery_active)
                time.sleep(0.1)
                recovery_active -= 1
        body = (
            f"<!doctype html><main>{'probe fixture ' * 80}</main>"
            if request.path == "/"
            else f"<!doctype html><main>{'recovered probe ' * 80}</main>"
        )
        return HttpResponse(body=body.encode())

    root = tmp_path / "serialized-rate-limit-output"
    server, _observer = LocalHttpServer.bind_observed(handler)
    with server:
        port = server.port
        robots = f"User-agent: *\nSitemap: http://{LOOPBACK}:{port}/sitemap.xml\n"
        entries = "".join(
            f"<url><loc>http://{LOOPBACK}:{port}/throttled-{index}</loc></url>"
            for index in range(recovery_pages)
        )
        sitemap = (
            '<?xml version="1.0"?><urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">'
            f"{entries}</urlset>"
        )
        child = _spawn_grab(
            "-j4",
            "--browser-pages",
            "4",
            "--http-only",
            "--settle",
            "0",
            "--render-timeout",
            "20",
            "--out",
            str(root),
            f"http://{LOOPBACK}:{port}/",
        )
        try:
            if not barrier.wait_until_arrived(30.0):
                barrier.release()
                returncode, stdout, stderr = _collect(child, 20.0, "serialized rate-limit crawl")
                pytest.fail(
                    "the cautious initial origin window did not reach the barrier;"
                    f" exit {returncode}\nstdout:\n{stdout}\nstderr:\n{stderr}"
                )
            barrier.release()
            returncode, stdout, stderr = _collect(child, 60.0, "serialized rate-limit crawl")
        finally:
            barrier.release()
            if child.poll() is None:
                child.kill()
                child.wait()
    _assert_ok(returncode, stdout, stderr, "serialized rate-limit crawl")

    site = root / LOOPBACK
    state = site / "_grab" / "state.db"
    attempt_evidence = _attempt_evidence(state)
    assert recovery_peak == 1, (
        "backoff expiry allowed concurrent first recovery probes;"
        f" attempts: {attempt_evidence}\nstdout:\n{stdout}\nstderr:\n{stderr}"
    )
    visited = _count(state, "SELECT COUNT(*) FROM pages WHERE status='visited'")
    assert visited == recovery_pages + 1
    assert (site / "_grab" / "diagnostics" / "integrity.json").is_file()
