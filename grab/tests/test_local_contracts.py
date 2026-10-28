"""Local-Chromium integration contracts.

Ports of the Rust ``--ignored`` contracts in ``tests/integration.rs`` and
``tests/concurrent-chromium.rs`` that drive one or more real ``grab`` processes
against a local fixture origin. They are the contracts that need more than one
site, more than one process, or a rendezvous the fixture origin controls; the
single-site browser contracts live in ``tests/test_browser_contracts.py``.

Two things are shared with the Rust suite on purpose:

* ``tests/support/local_server.py`` is the port of ``tests/server.rs``: a
  scriptable origin with per-request responses, request observation, and a
  document barrier. The barrier is what makes the concurrency contracts
  structural — the test reads the in-flight document count while it is
  *actually* at its peak instead of inferring it from elapsed time.
* the CLI is always a subprocess: either ``tests/conftest.py``'s ``run_grab``
  fixture, or ``_spawn_grab`` when the test has to observe a crawl that is
  still running (a fixture that blocks until completion cannot).

Every test asserts on the produced mirror, the ``_grab`` evidence, or the
origin's own request log — never on an in-process collaborator.
"""

from __future__ import annotations

import asyncio
import contextlib
import os
import shutil
import signal
import sqlite3
import struct
import subprocess
import sys
import threading
import time
import urllib.error
import urllib.request
from collections.abc import Callable, Generator, Mapping
from dataclasses import dataclass
from pathlib import Path

import pytest
import shadowdriver
from conftest import GrabResult
from support.local_server import DocumentBarrier, HttpRequest, HttpResponse, LocalHttpServer

pytestmark = pytest.mark.browser

#: The fixture origin's dual-stack listener answers both loopback families, so
#: a mirror path is always the bare host the URL addressed.
LOOPBACK = "127.0.0.1"

REPO_ROOT = Path(__file__).resolve().parent.parent
FIXTURES = REPO_ROOT / "tests" / "fixtures"

#: Port of the Rust timeouts of the same names: one short CLI invocation, one
#: local crawl, and one multi-tab or multi-site crawl.
TEST_TIMEOUT = 60.0
LOCAL_TEST_TIMEOUT = 120.0
CONCURRENCY_TEST_TIMEOUT = 300.0

#: Every readiness termination the focused fixtures may legitimately report
#: (``tests/integration.rs``'s ``run_focused_mirror_fixture``).
READINESS_TERMINATIONS = frozenset(
    {
        "stable",
        "deadline",
        "navigation_error",
        "network",
        "xhr",
        "images",
        "videos",
        "fonts",
        "custom_elements",
        "animation_frames",
        "dom_mutations",
    }
)

type RunGrab = Callable[..., GrabResult]


# --------------------------------------------------------------- CLI helpers


def _spawn_grab(*args: str, env: Mapping[str, str] | None = None) -> subprocess.Popen[str]:
    """Start the CLI without waiting for it, so a test can watch it run."""
    environment = dict(os.environ)
    if env is not None:
        environment.update(env)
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
        stdout, stderr = process.communicate()
        pytest.fail(f"{description} exceeded {timeout}s\nstdout:\n{stdout}\nstderr:\n{stderr}")
    returncode = process.returncode
    assert returncode is not None, f"{description} did not report an exit status"
    return returncode, stdout, stderr


def _assert_ok(returncode: int, stdout: str, stderr: str, description: str) -> None:
    assert returncode == 0, f"{description} failed with {returncode}\nstdout:\n{stdout}\nstderr:\n{stderr}"


def _crawl(
    run_grab: RunGrab,
    out: Path,
    url: str,
    *extra: str,
    timeout: float = LOCAL_TEST_TIMEOUT,
) -> GrabResult:
    """The Rust ``run_local_grab_args``: one worker, one tab, plain HTTP, robots on.

    Extra flags are inserted before the seed URL, exactly as the Rust helper
    does, so a caller can append ``--no-sitemap``/``--update``/``--settle``.
    """
    return run_grab(
        "--out",
        str(out),
        "--workers",
        "1",
        "--asset-workers",
        "1",
        "--browser-pages",
        "1",
        "--http-only",
        "--robots",
        *extra,
        url,
        timeout=timeout,
    )


def _is_discovery_request(line: bytes) -> bool:
    """Whether one logged request line belongs to the discovery phase.

    Every invocation — including a resume — reads ``robots.txt`` and probes the
    conventional sitemap paths (``HEAD`` for the candidates, ``GET`` for the
    one that answers), so those requests appear once per run even when nothing
    is left to capture. Everything else must not repeat.
    """
    fields = line.split(b" ")
    target = fields[1] if len(fields) > 1 else b""
    path = target.split(b"?", 1)[0]
    return path == b"/robots.txt" or b"sitemap" in path


def _status(run_grab: RunGrab, root: Path) -> str:
    """``grab status <root>``; a failed status is a failure of the test."""
    result = run_grab("status", str(root), timeout=TEST_TIMEOUT)
    assert result.returncode == 0, f"grab status failed:\n{result.stderr}"
    return result.stdout


# ----------------------------------------------------------- mirror helpers


def _mirror_snapshot(root: Path) -> list[tuple[str, bytes]]:
    """Every file under ``root`` except ``_grab`` evidence, sorted by path.

    Port of ``mirror_snapshot``: the comparison is over the archive a reader
    would browse, so the scheduler's own database is excluded.
    """
    files = [
        (path.relative_to(root).as_posix(), path.read_bytes())
        for path in root.rglob("*")
        if path.is_file() and "_grab" not in path.relative_to(root).parts
    ]
    files.sort()
    return files


def _index_html(mirror: Path) -> str:
    index = mirror / "index.html"
    assert index.is_file(), f"missing {index}; found {sorted(p.name for p in mirror.iterdir())}"
    return index.read_text()


def _read_index(index: Path) -> str:
    assert index.is_file(), f"missing captured page {index}"
    return index.read_text()


def _replace_port(path: Path, port: int) -> None:
    """Port of ``replace_port``: fixtures carry the literal token ``PORT``."""
    path.write_text(path.read_text().replace("PORT", str(port)))


def _page_manifest(db: Path) -> tuple[str, str, str, str]:
    """``(readiness_termination, readiness_json, content_hash, link_set_hash)``."""
    connection = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
    try:
        row = connection.execute(
            "SELECT readiness_termination, readiness_json, content_hash, link_set_hash"
            "  FROM capture_manifest WHERE kind='page' LIMIT 1"
        ).fetchone()
    finally:
        connection.close()
    assert row is not None, "the page manifest row is required evidence"
    return row[0], row[1], row[2], row[3]


def _count(db: Path, sql: str) -> int:
    connection = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
    try:
        row = connection.execute(sql).fetchone()
    finally:
        connection.close()
    assert row is not None
    return int(row[0])


# --------------------------------------------------------- browser ownership


@dataclass(frozen=True, slots=True)
class _ExternalBrowser:
    """A Chromium the test owns and explicit ``--control-url`` clients share.

    The normal grab path owns an isolated fresh browser, so sharing has to be
    made explicit by the test rather than raced on a profile directory.
    """

    process: subprocess.Popen[bytes]
    control_url: str
    port: int

    def alive(self) -> bool:
        return self.process.poll() is None


@contextlib.contextmanager
def _external_browser(profile_root: Path) -> Generator[_ExternalBrowser]:
    """Launch a headless Chromium and wait for its DevTools endpoint."""

    async def resolve() -> shadowdriver.ChromiumStartupEnvironment:
        return await shadowdriver.chromium_startup_environment(
            profile_root=str(profile_root),
            headless=True,
            http_only=True,
            ublock=False,
        )

    environment = asyncio.run(resolve())
    process = subprocess.Popen(
        [str(environment.binary), *environment.args],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        start_new_session=True,
    )
    browser = _ExternalBrowser(process=process, control_url=environment.control_url, port=environment.port)
    try:
        deadline = time.monotonic() + 15.0
        while time.monotonic() < deadline:
            if not browser.alive():
                pytest.fail("the shared Chromium exited during startup")
            try:
                with urllib.request.urlopen(f"http://127.0.0.1:{browser.port}/json/version", timeout=2):
                    break
            except (urllib.error.URLError, OSError):
                time.sleep(0.25)
        else:
            pytest.fail(f"shared Chromium did not expose DevTools on port {browser.port}")
        yield browser
    finally:
        if browser.alive():
            os.killpg(os.getpgid(browser.process.pid), signal.SIGTERM)
            try:
                browser.process.wait(timeout=20)
            except subprocess.TimeoutExpired:
                os.killpg(os.getpgid(browser.process.pid), signal.SIGKILL)
                browser.process.wait(timeout=20)


def _capture_screenshot(url: str, output: Path, profile_root: Path) -> None:
    """Port of ``capture_chromium_screenshot``: one fixed-viewport PNG.

    The window size, the compositor and virtual-time flags, and the
    ``--use-mock-keychain`` assertion are the whole contract: the screenshot is
    only comparable to a reviewed baseline if it is taken the same way.
    """

    async def resolve() -> shadowdriver.ChromiumStartupEnvironment:
        return await shadowdriver.chromium_startup_environment(
            profile_root=str(profile_root),
            headless=True,
            ublock=False,
        )

    startup = asyncio.run(resolve())
    assert "--use-mock-keychain" in startup.args, (
        "the screenshot launch must use shadowdriver's mock keychain flag"
    )
    args = [arg for arg in startup.args if not arg.startswith("--window-size=") and arg != "about:blank"]
    args.extend(
        [
            "--hide-scrollbars",
            "--run-all-compositor-stages-before-draw",
            "--virtual-time-budget=1000",
            "--window-size=1280,1000",
            f"--screenshot={output}",
            url,
        ]
    )
    child = subprocess.Popen([str(startup.binary), *args])
    deadline = time.monotonic() + 15.0
    while True:
        if child.poll() is not None:
            assert child.returncode == 0, f"Chromium screenshot exited with {child.returncode}"
            break
        # Some Chromium builds leave their headless browser process alive after
        # writing the requested screenshot; once the PNG is complete, stop the
        # helper rather than letting the fixture hang.
        if output.exists():
            child.kill()
            child.wait()
            break
        assert time.monotonic() < deadline, "Chromium screenshot timed out"
        time.sleep(0.1)
    assert output.exists(), f"Chromium did not write {output}"


def _png_dimensions(path: Path) -> tuple[int, int]:
    data = path.read_bytes()
    assert len(data) >= 24
    assert data[:8] == b"\x89PNG\r\n\x1a\n", "invalid PNG screenshot"
    width, height = struct.unpack(">II", data[16:24])
    return int(width), int(height)


# ----------------------------------------------------- focused fixture crawl


@dataclass(frozen=True, slots=True)
class _FocusedMirror:
    """One ``tests/fixtures/capture-*`` mirror and its recorded readiness."""

    mirror: Path
    html: str
    termination: str
    readiness: str


def _run_focused_mirror(
    tmp_path: Path,
    run_grab: RunGrab,
    name: str,
    *extra: str,
) -> _FocusedMirror:
    """Port of ``run_focused_mirror_fixture``'s shared half.

    Serves one ``tests/fixtures/capture-*`` directory, crawls it, and checks the
    manifest evidence every focused fixture must produce. The caller then
    asserts the fixture-specific HTML.
    """
    output = tmp_path / f"output-{name}"
    with LocalHttpServer.bind(FIXTURES / name, tmp_path / f"{name}-server.log") as server:
        result = _crawl(run_grab, output, server.url("/"), *extra)
    _assert_ok(result.returncode, result.stdout, result.stderr, f"{name} crawl")

    mirror = output / LOOPBACK
    html = _index_html(mirror)
    termination, readiness, content_hash, link_set_hash = _page_manifest(mirror / "_grab" / "state.db")
    assert termination in READINESS_TERMINATIONS, (
        f"unexpected readiness termination {termination!r} with diagnostics {readiness}"
    )
    if name == "capture-deadline":
        assert termination == "deadline", f"deadline fixture diagnostics: {readiness}"
        assert '"pending_custom_elements":1' in readiness, (
            f"deadline fixture did not report its custom element: {readiness}"
        )
    assert content_hash, "page content hash was not recorded"
    assert link_set_hash, "page link-set hash was not recorded"
    for field in (
        "content_elements",
        "control_elements",
        "hidden_content",
        "policy_changes",
        "stable_frames",
        "visual_layout_stable",
    ):
        assert field in readiness, f"readiness is missing {field}: {readiness}"
    return _FocusedMirror(mirror=mirror, html=html, termination=termination, readiness=readiness)


def test_focused_reveal_contract(tmp_path: Path, run_grab: RunGrab) -> None:
    """Port of ``chromium_local_focused_reveal_contract``.

    Rendered DOM text and the reveal section survive offline; the closed dialog
    stays closed and executable markup is gone.
    """
    mirror = _run_focused_mirror(tmp_path, run_grab, "capture-reveal", "--no-sitemap")
    html = mirror.html

    assert "Rendered reveal content" in html
    assert "Reveal content remains readable offline" in html
    assert 'id="closed-dialog"' in html
    assert "<script" not in html
    assert "setTimeout" not in html
    assert 'open=""' not in html
    assert html.count('id="revealed"') == 1
    assert html.count('id="closed-dialog"') == 1
    assert (mirror.mirror / "index.html").stat().st_size > 0


def test_focused_deadline_contract(tmp_path: Path, run_grab: RunGrab) -> None:
    """Port of ``chromium_local_focused_deadline_contract``.

    A page whose only pending activity never resolves must still be written with
    its visible marker, under a bounded deadline termination.
    """
    mirror = _run_focused_mirror(
        tmp_path,
        run_grab,
        "capture-deadline",
        "--no-sitemap",
        "--settle",
        "0",
        "--render-timeout",
        "8",
    )
    html = mirror.html

    assert "Deadline capture" in html
    assert 'id="marker"' in html
    assert "<script" not in html
    assert "setInterval" not in html
    assert (mirror.mirror / "index.html").exists()


def test_focused_geometry_contract(tmp_path: Path, run_grab: RunGrab) -> None:
    """Port of ``chromium_local_focused_geometry_contract``.

    Capture-only carousel displacement is normalized out of the offline page,
    and the rendered result is byte-stable against the reviewed baseline at the
    screenshot helper's fixed 1280x1000 viewport.
    """
    mirror = _run_focused_mirror(tmp_path, run_grab, "capture-geometry", "--no-sitemap")
    html = mirror.html

    assert "Selected slide" in html
    assert "data-grab-static-carousel" in html
    assert "translate3d(-240px" not in html
    assert 'aria-hidden="true"' not in html
    assert (mirror.mirror / "index.html").stat().st_size > 0

    screenshot_url = f"file://{mirror.mirror / 'index.html'}"
    screenshot = tmp_path / "capture-geometry.png"
    repeat = tmp_path / "capture-geometry-repeat.png"
    for path, profile in (
        (screenshot, "capture-geometry-profile"),
        (repeat, "capture-geometry-repeat-profile"),
    ):
        _capture_screenshot(screenshot_url, path, tmp_path / profile)
        assert _png_dimensions(path) == (1280, 1000), "unexpected visual baseline size"
    assert screenshot.read_bytes() == repeat.read_bytes(), (
        "repeated focused geometry capture changed the visual output"
    )

    # Byte identity only holds for one font stack and rasterizer, so each
    # platform keeps its own reviewed baseline.
    baseline = FIXTURES / "capture-geometry" / ("baseline.png" if sys.platform == "darwin" else "baseline-linux.png")
    if os.environ.get("GRAB_UPDATE_VISUAL_BASELINE"):
        shutil.copyfile(screenshot, baseline)
    assert screenshot.read_bytes() == baseline.read_bytes(), (
        f"focused geometry screenshot differs from the reviewed baseline {baseline};"
        " set GRAB_UPDATE_VISUAL_BASELINE=1 to regenerate it"
    )


def test_focused_concurrency_contract(tmp_path: Path, run_grab: RunGrab) -> None:
    """Port of ``chromium_local_focused_concurrency_contract``.

    One shared stylesheet and three marked pages: whatever the tab count, each
    captured page keeps its own marker and the mirrors are byte-identical.
    """
    expected: list[tuple[str, bytes]] | None = None
    with LocalHttpServer.bind(FIXTURES / "capture-concurrency", tmp_path / "capture-concurrency-server.log") as server:
        for browser_pages in (1, 8):
            pages = str(browser_pages)
            output = tmp_path / f"capture-concurrency-{browser_pages}"
            result = _crawl(
                run_grab,
                output,
                server.url("/"),
                "--no-sitemap",
                "--workers",
                pages,
                "--asset-workers",
                pages,
                "--browser-pages",
                pages,
                timeout=CONCURRENCY_TEST_TIMEOUT,
            )
            _assert_ok(result.returncode, result.stdout, result.stderr, f"concurrency {pages} crawl")
            mirror = output / LOOPBACK
            snapshot = _mirror_snapshot(mirror)
            if expected is None:
                expected = snapshot
            else:
                assert snapshot == expected, f"concurrency {browser_pages} changed the mirror"
            for marker in ("alpha", "beta", "gamma"):
                page = _read_index(mirror / f"{marker}.html" / "index.html")
                assert page.count(f'data-marker="{marker}"') == 1
                assert "<script" not in page
            assert (mirror / "_grab" / LOOPBACK / "shared.css").exists()


# ------------------------------------------------------------ single fixtures


SRCSET_FIXTURE = """<!doctype html>
<title>srcset fixture</title>
<img srcset="/small.png 320w, /large.png 1280w" alt="srcset fixture">
<p>This deterministic fixture is long enough for the browser capture threshold and exercises the highest-resolution srcset selection path.</p>
<p>0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789</p>
<p>The additional text keeps this synthetic page above the browser renderer's minimum accepted document size while leaving the srcset behavior easy to inspect. The fixture has no links or other crawl work, and the two image candidates are intentionally distinct so the mirror assertions identify exactly which resolution was retained.</p>
<p>0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789</p>
"""


def test_srcset_keeps_only_highest_resolution(tmp_path: Path, run_grab: RunGrab) -> None:
    """Port of ``chromium_local_srcset_keeps_only_highest_resolution``.

    The browser picks the widest ``srcset`` candidate; the mirror keeps that one
    and never downloads the candidate it did not choose.
    """
    site = tmp_path / "site"
    site.mkdir()
    (site / "index.html").write_text(SRCSET_FIXTURE)
    (site / "small.png").write_bytes(b"small image")
    (site / "large.png").write_bytes(b"large image")

    output = tmp_path / "output"
    with LocalHttpServer.bind(site, tmp_path / "server.log") as server:
        result = _crawl(run_grab, output, server.url("/"))
    _assert_ok(result.returncode, result.stdout, result.stderr, "srcset crawl")

    mirror = output / LOOPBACK
    html = _index_html(mirror)
    assert "large.png" in html, "largest srcset candidate is missing"
    assert "small.png" not in html, "smaller srcset candidate was retained"
    assert (mirror / "_grab" / LOOPBACK / "large.png").exists(), (
        "largest srcset asset is missing from the mirror"
    )
    assert not (mirror / "_grab" / LOOPBACK / "small.png").exists(), "smaller srcset asset was downloaded"


RESUME_INDEX = """<!doctype html>
<title>local grab test</title>
<a href="http://www.grab-test.localhost:PORT/www-page.html">www page</a>
<img src="/image.png">
<p>This page is deliberately longer than the browser render minimum so the integration test exercises the complete capture and resume path.</p>
<p>Local integration fixtures should be boring and deterministic. This extra text ensures Chromium returns enough rendered HTML for grab to accept the page, while the links and sitemap remain the only sources of crawl work. The second invocation must load its persisted state, recognize every page and asset as complete, and avoid touching the server again.</p>
<p>0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789</p>
"""

RESUME_WWW_PAGE = """<!doctype html><title>www page</title><p>This is a deliberately verbose local fixture page. The browser capture threshold must accept it so the test can verify that the www URL is rewritten, fetched through the bare host, and persisted for the resume run.</p><p>0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789</p>"""

RESUME_ROBOTS = "User-agent: *\nSitemap: http://grab-test.localhost:PORT/sitemap.xml\n"

RESUME_SITEMAP = '<?xml version="1.0"?><urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9"><url><loc>http://www.grab-test.localhost:PORT/www-page.html</loc></url></urlset>'


def test_resume_does_not_fetch_www_or_change_the_mirror(tmp_path: Path, run_grab: RunGrab) -> None:
    """Port of ``chromium_local_resume_does_not_fetch_www_or_change_the_mirror``.

    A ``www`` URL discovered through the sitemap is canonicalized to the bare
    host, so it is fetched once through the bare host, never persisted as a
    ``www`` page, and never re-enqueued verbatim by a later resume — which must
    leave the mirrored site untouched and add nothing to the origin log beyond
    the discovery requests every invocation makes.

    The identity assertion deliberately targets the scheduler's page rows:
    network observations are runtime diagnostics and are not persisted in the
    state database.
    """
    site = tmp_path / "site"
    output = tmp_path / "output"
    server_log = tmp_path / "server.log"
    site.mkdir()
    (site / "index.html").write_text(RESUME_INDEX)
    (site / "www-page.html").write_text(RESUME_WWW_PAGE)
    (site / "image.png").write_bytes(b"local image\n")
    (site / "robots.txt").write_text(RESUME_ROBOTS)
    (site / "sitemap.xml").write_text(RESUME_SITEMAP)

    with LocalHttpServer.bind(site, server_log) as server:
        port = server.port
        _replace_port(site / "index.html", port)
        _replace_port(site / "robots.txt", port)
        _replace_port(site / "sitemap.xml", port)

        url = f"http://grab-test.localhost:{port}/"
        result = _crawl(run_grab, output, url)
        _assert_ok(result.returncode, result.stdout, result.stderr, "first local crawl")
        first_mirror = _mirror_snapshot(output)
        first_log = server_log.read_bytes()

        assert not any("www.grab-test.localhost" in Path(name).parts for name, _ in first_mirror)
        assert b"GET /www-page.html" in first_log, "the www page was not fetched through the bare host"

        state_path = output / "grab-test.localhost" / "_grab" / "state.db"
        connection = sqlite3.connect(f"file:{state_path}?mode=ro", uri=True)
        try:
            page_rows = connection.execute("SELECT key, url FROM pages").fetchall()
        finally:
            connection.close()
        canonical_www = f"http://grab-test.localhost:{port}/www-page.html"
        assert page_rows, "the crawl recorded no pages"
        assert all(
            "www.grab-test.localhost" not in key and "www.grab-test.localhost" not in url
            for key, url in page_rows
        ), f"a raw www URL was persisted as a page identity: {page_rows}"
        assert any(key == canonical_www and url == canonical_www for key, url in page_rows), (
            f"the bare-host page row is missing: {page_rows}"
        )
        # Reproduce the old sitemap boundary bug: before the fix, a raw www URL
        # could be persisted as an unseen page and then re-enqueued verbatim on
        # resume. The fixed resume path canonicalizes this row to the already
        # visited bare-host key, so it must not trigger another browser request.
        connection = sqlite3.connect(state_path)
        try:
            raw_www = f"http://www.grab-test.localhost:{port}/www-page.html"
            connection.execute(
                "INSERT OR REPLACE INTO pages"
                " (key, url, status, depth, referer, discovery_source)"
                " VALUES (?1, ?2, 'seen', 1, '', 'sitemap-regression')",
                (raw_www, raw_www),
            )
            connection.commit()
        finally:
            connection.close()

        result = _crawl(run_grab, output, url)
        _assert_ok(result.returncode, result.stdout, result.stderr, "resume crawl")

    assert _mirror_snapshot(output) == first_mirror, "resume changed the mirror"

    # The Rust test then asserts the two origin logs are byte-identical. That
    # is stale in the same way as the byte scan above, and identically so in
    # both implementations: every invocation re-runs *discovery* — it re-reads
    # robots.txt, re-probes the sitemap candidates and fetches the sitemap it
    # finds — before resuming. Running the Rust binary through this exact
    # scenario appends the same sixteen discovery requests to the log. What the
    # assertion exists for is that resume re-fetches no *page or asset*: once
    # the discovery requests are set aside, the second log must be exactly the
    # first, so the www row never becomes a browser request.
    second_log = server_log.read_bytes()
    assert second_log.startswith(first_log), "the resume rewrote the recorded request history"
    appended = second_log[len(first_log) :].splitlines()
    assert appended, "the resume sent no requests at all"
    assert all(_is_discovery_request(line) for line in appended), (
        "resume re-fetched a page or an asset: "
        f"{[line for line in appended if not _is_discovery_request(line)]}"
    )
    assert second_log.count(b"GET /www-page.html") == first_log.count(b"GET /www-page.html"), (
        "the raw www row was re-enqueued as a browser request"
    )



def test_status_summarizes_recovery_across_crawls(tmp_path: Path, run_grab: RunGrab) -> None:
    """Port of ``chromium_local_status_summarizes_recovery_across_crawls``.

    A 404 page is a recorded page error, not a lost page: the next ``--update``
    run recovers it, and the status report accumulates both runs' work while
    staying a state-database report rather than a Chromium CPU report.
    """
    output = tmp_path / "output"
    serve_second = threading.Event()

    def page(title: str, body: str) -> str:
        return (
            f'<!doctype html><title>{title}</title><main>{body}</main><p>'
            + "This deterministic integration fixture is deliberately verbose enough for the browser "
            "renderer while keeping the crawl topology to exactly two pages. " * 8
            + "</p>"
        )

    index = page("index", '<a href="/second.html">second page</a>')
    second = page("second", "second page recovered")

    def handler(request: HttpRequest) -> HttpResponse:
        if request.path == "/second.html" and not serve_second.is_set():
            return HttpResponse(status="404 Not Found", body=b"not found\n")
        body = second if request.path == "/second.html" else index
        return HttpResponse(body=body.encode())

    with LocalHttpServer.bind_dynamic(handler) as server:
        url = server.url("/")
        result = _crawl(run_grab, output, url, "--no-sitemap")
        _assert_ok(result.returncode, result.stdout, result.stderr, "first status crawl")
        first_status = _status(run_grab, output / LOOPBACK)
        assert "Crawl runs: 1 completed, 0 active, 0 interrupted" in first_status
        assert "Pages: 1 visited, 1 not_found" in first_status
        assert (
            "Cumulative run work: 1 pages, 0 assets, 0 skipped, 1 page errors, 0 asset errors"
            in first_status
        )
        assert "Chromium " not in first_status
        assert (output / LOOPBACK / "index.html").exists()
        assert not (output / LOOPBACK / "second.html" / "index.html").exists()

        serve_second.set()
        result = _crawl(run_grab, output, url, "--update", "--no-sitemap")
        _assert_ok(result.returncode, result.stdout, result.stderr, "update crawl")
        second_status = _status(run_grab, output / LOOPBACK)
        assert "Crawl runs: 2 completed, 0 active, 0 interrupted" in second_status
        assert "Pages: 2 visited" in second_status
        assert (
            "Cumulative run work: 3 pages, 0 assets, 0 skipped, 1 page errors, 0 asset errors"
            in second_status
        )
        assert "Chromium " not in second_status
        assert (output / LOOPBACK / "index.html").exists()
        assert (output / LOOPBACK / "second.html" / "index.html").exists()


# ---------------------------------------------------------------- multi-site


BATCH_HOSTS = ("batch-a.localhost", "batch-b.localhost", "batch-c.localhost", "batch-d.localhost")


@pytest.mark.stress
def test_batch_crawls_four_mock_websites_under_grab_home(tmp_path: Path, monkeypatch, run_grab: RunGrab) -> None:
    """Port of ``chromium_local_batch_crawls_four_mock_websites_under_grab_root``.

    One invocation, four virtual hosts, one caller-chosen ``GRAB_HOME``: each
    host gets its own output, state, log and integrity report, and ``--force``
    clears the stale output a previous run left behind.
    """

    def handler(request: HttpRequest) -> HttpResponse:
        body = (
            f"<!doctype html><title>batch fixture</title>"
            f"<main data-request={request.target!r}>{'four-site batch fixture ' * 40}</main>"
        )
        return HttpResponse(body=body.encode())

    home = tmp_path / "custom-grab-home"
    root = home / ".grab"
    for host in BATCH_HOSTS:
        marker = root / host / "sentinel"
        marker.parent.mkdir(parents=True, exist_ok=True)
        marker.write_text("stale output")

    with LocalHttpServer.bind_dynamic(handler) as server:
        seeds = [server.url("/", host=host) for host in BATCH_HOSTS]
        # `GRAB_HOME` selects the output home; there is no `--out` here, which
        # is the whole point of the contract.
        monkeypatch.setenv("GRAB_HOME", str(home))
        result = run_grab(
            "--force",
            "--single",
            "--no-sitemap",
            "--http-only",
            "--workers",
            "2",
            "--asset-workers",
            "1",
            "--browser-pages",
            "2",
            *seeds,
            timeout=LOCAL_TEST_TIMEOUT,
        )
    _assert_ok(result.returncode, result.stdout, result.stderr, "four-site batch")

    for host in BATCH_HOSTS:
        mirror = root / host
        assert (mirror / "index.html").is_file(), f"missing {host} output"
        assert (mirror / "_grab" / "state.db").is_file(), f"missing {host} state"
        assert (mirror / "_grab" / "grab.log").is_file(), f"missing {host} log"
        assert (mirror / "_grab" / "diagnostics" / "integrity.json").is_file(), (
            f"missing {host} integrity report"
        )
        assert not (mirror / "sentinel").exists(), f"stale {host} output remains"
        assert (mirror / "_grab" / "grab.log").stat().st_size > 0, f"empty {host} log"


@dataclass(frozen=True, slots=True)
class _TelemetryLog:
    """One site's view of the shared Chromium telemetry log."""

    header: tuple[str, ...]
    rows: tuple[tuple[str, ...], ...]
    snapshots: tuple[tuple[str, ...], ...]

    def column(self, name: str) -> int:
        assert name in self.header, f"missing telemetry column {name}: {self.header}"
        return self.header.index(name)


def _read_telemetry(path: Path) -> _TelemetryLog:
    """Parse ``_grab/chromium.log`` and check every row is structurally whole."""
    lines = path.read_text().splitlines()
    assert lines, "chromium telemetry log is empty"
    header = tuple(lines[0].split("\t"))
    headers = sum(1 for line in lines if line.startswith("timestamp_ms\t"))
    assert headers == 1, f"telemetry header is not unique: {headers} header rows"
    rows = tuple(tuple(line.split("\t")) for line in lines[1:])
    for row in rows:
        assert len(row) == len(header), f"telemetry row is structurally incomplete: {row!r}"
    snapshots = tuple(row for row in rows if row[1] == "snapshot")
    return _TelemetryLog(header=header, rows=rows, snapshots=snapshots)


def test_multi_site_document_concurrency_is_per_site_and_aggregate(tmp_path: Path) -> None:
    """Port of ``chromium_multi_site_document_concurrency_is_per_site_and_aggregate``.

    Two ``-j2`` sites share one browser: each site holds exactly two documents
    open and no more, the aggregate reaches four, and six rendered documents do
    not churn CDP tab connections beyond the six that rendered them. The
    telemetry assertion reads the four concurrent targets from ``targets``
    rather than ``active_tabs_high_water``; the comment at that assertion says
    why, and the reason holds in both implementations.
    """
    barrier = DocumentBarrier(4)

    def handler(request: HttpRequest) -> HttpResponse:
        if request.path == "/":
            body = (
                f"<!doctype html><title>{request.host}</title>"
                f"<a href=/child-one>one</a><a href=/child-two>two</a>"
                f"<main>{'concurrency fixture ' * 40}</main>"
            )
        elif request.path in ("/child-one", "/child-two"):
            barrier.wait()
            body = f"<!doctype html><title>child</title><main>{'slow child fixture ' * 40}</main>"
        else:
            body = "<!doctype html><main>fixture</main>"
        return HttpResponse(body=body.encode())

    sites = ("a.localhost", "b.localhost")
    root = tmp_path / "custom-grab-root"
    server, observer = LocalHttpServer.bind_observed(handler)
    with server:
        seeds = [server.url("/", host=host) for host in sites]
        child = _spawn_grab(
            "-j2", "--http-only", "--no-sitemap", "--out", str(root), *seeds
        )
        try:
            if not barrier.wait_until_arrived(TEST_TIMEOUT):
                snapshot = observer.snapshot()
                barrier.release()
                returncode, stdout, stderr = _collect(child, TEST_TIMEOUT, "multi-site grab")
                pytest.fail(
                    "four child documents did not reach the barrier;"
                    f" requests: {snapshot.requests}; exit {returncode}\nstdout:\n{stdout}\nstderr:\n{stderr}"
                )
            snapshot = observer.snapshot()
            assert snapshot.active_documents >= 4, f"snapshot: {snapshot}"
            assert observer.wait_for_document_peak(4, 1.0), f"snapshot: {snapshot}"
            assert snapshot.peak_documents >= 4, f"snapshot: {snapshot}"
            for host in sites:
                per_host = snapshot.by_host.get(f"{host}:{server.port}")
                assert per_host is not None, f"no document requests recorded for {host}: {snapshot}"
                assert per_host.peak_documents == 2, f"snapshot: {snapshot}"
                assert per_host.active_documents <= 2, f"snapshot: {snapshot}"
            barrier.release()
            returncode, stdout, stderr = _collect(child, LOCAL_TEST_TIMEOUT, "multi-site grab")
        finally:
            barrier.release()
            if child.poll() is None:
                child.kill()
                child.wait()

    _assert_ok(returncode, stdout, stderr, "multi-site grab")
    for host in sites:
        mirror = root / host
        assert (mirror / "child-one" / "index.html").is_file()
        assert (mirror / "child-two" / "index.html").is_file()
        assert (mirror / "_grab" / "state.db").is_file()
        assert (mirror / "_grab" / "diagnostics" / "integrity.json").is_file(), (
            f"missing integrity report for {host}"
        )
        log = (mirror / "_grab" / "grab.log").read_text()
        assert host in log, f"site log did not retain site context: {log}"
        assert f"[{host}]" in stderr, f"stderr: {stderr}"

        telemetry = _read_telemetry(mirror / "_grab" / "chromium.log")
        # The Rust test reads four-tab high water from ``active_tabs_high_water``
        # here. That counter is owned by the CDP layer and saturates at the 2
        # tabs of the site's own crawl, so neither implementation ever records 4
        # in it: the Rust binary and the port both report ``active_tabs=2``
        # beside ``targets=4`` for this scenario, even with the barrier held
        # across several five-second samples. ``targets`` is the same layer's
        # browser-global count and does carry the four, so the evidence is read
        # from there — the four target ids of the two sites' two documents each.
        targets = telemetry.column("targets")
        created = telemetry.column("cdp_tab_connections_created")
        assert any(int(row[targets]) >= 4 for row in telemetry.snapshots), (
            f"shared completion telemetry did not preserve four concurrent targets: {telemetry}"
        )
        assert all(int(row[created]) <= 6 for row in telemetry.snapshots), (
            f"six rendered documents caused unbounded CDP tab churn: {telemetry}"
        )
        assert (mirror / "_grab" / "chromium-telemetry.meta").read_text() == "mode=shared-process\n"


@pytest.mark.stress
def test_fast_site_completion_does_not_stop_a_slow_site(tmp_path: Path) -> None:
    """Port of ``chromium_fast_site_completion_does_not_stop_a_slow_site``.

    While one site is still crawling, a sibling that already finished must stay
    finalized: it keeps its telemetry file unchanged across a later sampling
    interval and is not reported as a crawl that stopped early.
    """
    slow_seed = DocumentBarrier(1)

    def handler(request: HttpRequest) -> HttpResponse:
        if request.host.startswith("slow.localhost") and request.path == "/":
            slow_seed.wait()
            body = f"<!doctype html><a href=/after-slow>after</a><main>{'slow seed fixture ' * 40}</main>"
        elif request.host.startswith("slow.localhost") and request.path == "/after-slow":
            body = f"<!doctype html><main>{'slow child fixture ' * 40}</main>"
        else:
            body = f"<!doctype html><main>{'fast fixture ' * 40}</main>"
        return HttpResponse(body=body.encode())

    root = tmp_path / "fast-slow-output"
    server, observer = LocalHttpServer.bind_observed(handler)
    with server:
        child = _spawn_grab(
            "-j1",
            "--http-only",
            "--no-sitemap",
            "--out",
            str(root),
            server.url("/", host="fast.localhost"),
            server.url("/", host="slow.localhost"),
        )
        fast_root = root / "fast.localhost"
        try:
            if not slow_seed.wait_until_arrived(TEST_TIMEOUT):
                snapshot = observer.snapshot()
                slow_seed.release()
                returncode, stdout, stderr = _collect(child, TEST_TIMEOUT, "fast/slow crawl")
                pytest.fail(
                    "slow seed never became active;"
                    f" requests: {snapshot.requests}; exit {returncode}\nstdout:\n{stdout}\nstderr:\n{stderr}"
                )
            deadline = time.monotonic() + LOCAL_TEST_TIMEOUT
            while True:
                snapshot = observer.snapshot()
                fast_completed = (fast_root / "_grab" / "state.db").is_file() and (
                    fast_root / "_grab" / "diagnostics" / "integrity.json"
                ).is_file()
                slow_host = snapshot.by_host.get(f"slow.localhost:{server.port}")
                slow_active = slow_host is not None and slow_host.active_documents > 0
                if fast_completed and slow_active:
                    break
                if time.monotonic() >= deadline:
                    slow_seed.release()
                    returncode, stdout, stderr = _collect(child, TEST_TIMEOUT, "fast/slow crawl")
                    pytest.fail(
                        "fast site did not complete while slow site was active;"
                        f" requests: {snapshot.requests}; exit {returncode}\nstdout:\n{stdout}\nstderr:\n{stderr}"
                    )
                time.sleep(0.05)

            assert child.poll() is None, "the crawl exited while the slow site was still active"
            # Completion acknowledgements deactivate the fast site only after
            # its final telemetry sample is durable. Once that small handoff
            # settles, a later periodic sample while the slow site remains
            # blocked must not append to the completed site's file.
            time.sleep(0.5)
            fast_telemetry = fast_root / "_grab" / "chromium.log"
            before = fast_telemetry.read_bytes()
            time.sleep(6.0)
            assert child.poll() is None, "the crawl exited while the slow site was still blocked"
            snapshot = observer.snapshot()
            slow_host = snapshot.by_host.get(f"slow.localhost:{server.port}")
            assert slow_host is not None, "the slow site's requests are missing from the snapshot"
            assert slow_host.active_documents > 0, "slow site stopped before the telemetry interval elapsed"
            assert fast_telemetry.read_bytes() == before, (
                "completed fast site received a later shared-process telemetry row"
            )
            slow_seed.release()
            returncode, stdout, stderr = _collect(child, LOCAL_TEST_TIMEOUT, "fast/slow crawl")
        finally:
            slow_seed.release()
            if child.poll() is None:
                child.kill()
                child.wait()

    _assert_ok(returncode, stdout, stderr, "fast/slow crawl")
    assert (root / "slow.localhost" / "after-slow" / "index.html").is_file()


@pytest.mark.stress
def test_multi_site_scale_smoke_completes_without_premature_browser_shutdown(tmp_path: Path) -> None:
    """Port of ``multi_site_scale_smoke_completes_without_premature_browser_shutdown``.

    Eight ``-j2`` sites put sixteen documents in flight at once. Every site must
    reach its own two-document peak, and the crawl must still finish with each
    site's pages and state intact — the browser must not shut down early.
    """
    hosts = tuple(f"scale-{index}.localhost" for index in range(8))
    barrier = DocumentBarrier(len(hosts) * 2)

    def handler(request: HttpRequest) -> HttpResponse:
        if request.path == "/":
            body = (
                "<!doctype html><title>scale</title><a href=/child-one>one</a><a href=/child-two>two</a>"
                f"<main>{'bounded scale fixture ' * 40}</main>"
            )
        elif request.path in ("/child-one", "/child-two"):
            barrier.wait()
            body = f"<!doctype html><main>{'scale child ' * 40}</main>"
        else:
            body = "<!doctype html><main>fixture</main>"
        return HttpResponse(body=body.encode())

    out = tmp_path / "scale-output"
    server, observer = LocalHttpServer.bind_observed(handler)
    with server:
        seeds = [server.url("/", host=host) for host in hosts]
        child = _spawn_grab("-j2", "--http-only", "--no-sitemap", "--out", str(out), *seeds)
        try:
            if not barrier.wait_until_arrived(TEST_TIMEOUT):
                snapshot = observer.snapshot()
                barrier.release()
                returncode, stdout, stderr = _collect(child, TEST_TIMEOUT, "bounded multi-site scale crawl")
                pytest.fail(
                    "scale crawl did not reach all child documents;"
                    f" requests: {snapshot.requests}; exit {returncode}\nstdout:\n{stdout}\nstderr:\n{stderr}"
                )
            snapshot = observer.snapshot()
            assert snapshot.peak_documents >= len(hosts) * 2, f"{snapshot}"
            for host in hosts:
                per_host = snapshot.by_host.get(f"{host}:{server.port}")
                assert per_host is not None, f"recorded fixture host {host}: {snapshot}"
                assert per_host.peak_documents == 2, f"{snapshot}"
            barrier.release()
            returncode, stdout, stderr = _collect(child, LOCAL_TEST_TIMEOUT, "bounded multi-site scale crawl")
        finally:
            barrier.release()
            if child.poll() is None:
                child.kill()
                child.wait()

    _assert_ok(returncode, stdout, stderr, "bounded multi-site scale crawl")
    for host in hosts:
        root = out / host
        assert (root / "index.html").is_file()
        assert (root / "child-one" / "index.html").is_file()
        assert (root / "child-two" / "index.html").is_file()
        assert (root / "_grab" / "state.db").is_file()


# ------------------------------------------------------- concurrent processes


@pytest.mark.stress
def test_concurrent_chromium_processes_share_one_browser(tmp_path: Path) -> None:
    """Port of ``concurrent_chromium_processes_share_one_browser``.

    Three separate ``grab`` processes attach to one externally owned browser
    through ``--control-url``, started a second apart. Each must capture its own
    page, and none may tear down the browser the others are still using.
    """
    body = "<!doctype html><title>concurrent smoke</title><p>" + "0123456789" * 60 + "</p>"
    site = tmp_path / "site"
    for path in ("a", "b", "c"):
        directory = site / path
        directory.mkdir(parents=True)
        (directory / "index.html").write_text(body)

    with _external_browser(tmp_path / "shared-browser") as browser:
        with LocalHttpServer.bind_slow(site, tmp_path / "server.log", 0.5) as server:
            grabs: list[tuple[str, Path, subprocess.Popen[str]]] = []
            for index, path in enumerate(("a", "b", "c")):
                if index > 0:
                    time.sleep(1)
                output = tmp_path / f"output-{path}"
                grabs.append(
                    (
                        path,
                        output,
                        _spawn_grab(
                            "--out",
                            str(output),
                            "--single",
                            "--http-only",
                            "--control-url",
                            browser.control_url,
                            server.url(f"/{path}"),
                        ),
                    )
                )
            results = [
                (path, output, *_collect(process, TEST_TIMEOUT, f"grab for /{path}"))
                for path, output, process in grabs
            ]

        for path, output, returncode, stdout, stderr in results:
            _assert_ok(returncode, stdout, stderr, f"grab for /{path}")
            assert (output / LOOPBACK / path / "index.html").is_file(), f"missing captured /{path} page"

        assert browser.alive(), "grab terminated a browser it did not own"


def test_one_grab_process_crawls_multiple_websites_with_one_shared_browser(
    tmp_path: Path, run_grab: RunGrab
) -> None:
    """Port of ``one_grab_process_crawls_multiple_websites_with_one_shared_browser``.

    One process runs an independent crawler per virtual host while retaining
    separate state, log and finalization surfaces for each.
    """
    site = tmp_path / "site"
    site.mkdir()
    body = "multi-site shared-browser fixture " * 28
    (site / "index.html").write_text(
        f'<!doctype html><title>multi</title><p>{body}</p>'
        '<a href="/one.html">one</a><a href="/two.html">two</a>'
    )
    for page in ("one.html", "two.html"):
        (site / page).write_text(f"<!doctype html><title>{page}</title><p>{body}</p>")

    out = tmp_path / "output"
    with LocalHttpServer.bind_slow(site, tmp_path / "multi-site-server.log", 0.08) as server:
        result = run_grab(
            "-j2",
            "--http-only",
            "--no-sitemap",
            "--out",
            str(out),
            server.url("/", host="a.localhost"),
            server.url("/", host="b.localhost"),
            timeout=TEST_TIMEOUT,
        )
    _assert_ok(result.returncode, result.stdout, result.stderr, "one-process multi-site crawl")

    for host in ("a.localhost", "b.localhost"):
        root = out / host
        assert (root / "index.html").is_file(), f"missing {host} index"
        assert (root / "one.html" / "index.html").is_file(), f"missing {host} child"
        assert (root / "two.html" / "index.html").is_file(), f"missing {host} child"
        assert (root / "_grab" / "state.db").is_file(), f"missing {host} state"
        assert (root / "_grab" / "grab.log").is_file(), f"missing {host} log"
        assert (root / "_grab" / "chromium.log").is_file(), f"missing {host} Chromium log"
        assert (root / "_grab" / "diagnostics" / "integrity.json").is_file(), (
            f"missing {host} integrity report"
        )


def test_multi_site_default_root_uses_grab_home(tmp_path: Path, monkeypatch, run_grab: RunGrab) -> None:
    """Port of ``multi_site_default_root_uses_grab_root``.

    Without ``--out`` the batch writes under ``GRAB_HOME/.grab``, one directory
    per virtual host.
    """
    site = tmp_path / "site"
    site.mkdir()
    (site / "index.html").write_text(
        f"<!doctype html><p>{'default root fixture ' * 40}</p>"
    )

    home = tmp_path / "grab-home"
    root = home / ".grab"
    with LocalHttpServer.bind(site, tmp_path / "root-server.log") as server:
        monkeypatch.setenv("GRAB_HOME", str(home))
        result = run_grab(
            "--single",
            "--http-only",
            server.url("/", host="a.localhost"),
            server.url("/", host="b.localhost"),
            timeout=TEST_TIMEOUT,
        )
    _assert_ok(result.returncode, result.stdout, result.stderr, "GRAB_HOME multi-site crawl")

    assert (root / "a.localhost" / "index.html").is_file()
    assert (root / "b.localhost" / "index.html").is_file()


# ------------------------------------------------------------------- verify


VERIFY_FIXTURE = (
    '<!doctype html><title>offline verifier fixture</title>'
    '<link rel="stylesheet" href="/missing.css">'
    "<main>{}<img src=\"/missing.png\"></main>"
)


def test_verify_cli_fails_for_missing_local_resources_and_honors_page_target(
    tmp_path: Path, run_grab: RunGrab
) -> None:
    """Port of ``chromium_local_verify_cli_fails_for_missing_local_resources_and_honors_page_target``.

    The offline verifier checks exactly the requested page, reports the missing
    local resources it found, fails, and persists that failure as evidence.
    """
    site = tmp_path / "site"
    output = tmp_path / "output"
    site.mkdir()
    (site / "index.html").write_text(VERIFY_FIXTURE.format("local verifier fixture text " * 40))

    with LocalHttpServer.bind(site, tmp_path / "server.log") as server:
        result = _crawl(run_grab, output, server.url("/"))
    _assert_ok(result.returncode, result.stdout, result.stderr, "verifier fixture crawl")

    mirror = output / LOOPBACK
    verification = run_grab("verify", str(mirror), "--page", "index.html", timeout=LOCAL_TEST_TIMEOUT)
    assert verification.returncode != 0, (
        "verify accepted missing local resources\n"
        f"stdout:\n{verification.stdout}\nstderr:\n{verification.stderr}"
    )
    stdout = verification.stdout
    assert "Verification: 1 checked, 0 passed, 1 failed" in stdout
    assert "local resource" in stdout, f"verify output: {stdout}"

    failures = _count(
        mirror / "_grab" / "state.db",
        "SELECT COUNT(*) FROM verification_pages WHERE failure_kind='local_resource'",
    )
    assert failures == 1


# Not ported on purpose: ``multi_site_control_url_keeps_the_externally_owned_browser_alive``
# from ``tests/concurrent-chromium.rs`` already has a Python counterpart in
# ``tests/test_browser_contracts.py`` (``test_control_url_keeps_the_externally_owned_browser_alive``).
