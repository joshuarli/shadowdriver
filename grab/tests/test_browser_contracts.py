"""End-to-end Chromium contracts.

These are the Python counterparts of the Rust `--ignored` integration and
golden tests: they drive the real CLI against a local fixture site through a
real Chromium and assert on the mirror that comes out. They are marked
``browser`` so the default `make test` stays offline and fast, mirroring the
Rust suite's separation between `cargo test` and `cargo test -- --ignored`.

Coverage:

* basic page capture .................. ``test_basic_page_capture_writes_a_mirror``
* concurrent captures ................. ``test_concurrent_workers_capture_every_page``
* deadlines ........................... ``test_render_timeout_bounds_a_deadline``
* asset capture ....................... ``test_assets_are_captured_and_rewritten``
* multi-site .......................... ``test_two_sites_share_one_browser``
* telemetry ........................... ``test_chromium_telemetry_is_written``
* state/evidence ...................... ``test_capture_evidence_is_persisted``
* idempotent resume ................... ``test_second_run_resumes_without_recapturing``

Each test starts its own fixture origin, so they are independent and can run
in any order.
"""

from __future__ import annotations

import json
import sqlite3
from pathlib import Path

import pytest

pytestmark = pytest.mark.browser


def mirror_root(out: Path, host: str) -> Path:
    return out / host


def crawl(
    run_grab,
    site,
    out: Path,
    *args: str,
    timeout: float = 300.0,
):
    return run_grab("-o", str(out), *args, site.url("/"), timeout=timeout)


def test_basic_page_capture_writes_a_mirror(tmp_path: Path, run_grab, rendering_site) -> None:
    result = crawl(run_grab, rendering_site, tmp_path / "mirrors", "-j1")

    assert result.returncode == 0, result.stderr
    mirror = mirror_root(tmp_path / "mirrors", "127.0.0.1")
    index = mirror / "index.html"
    assert index.is_file(), sorted(p.name for p in mirror.iterdir())

    html = index.read_text()
    # JavaScript runs during capture, so the settled DOM is what gets archived.
    assert "Rendered by fixture JavaScript" in html
    # ...and the JavaScript itself is removed from the offline mirror.
    assert "<script" not in html.lower()
    assert (mirror / "_grab" / "state.db").is_file()


def test_concurrent_workers_capture_every_page(tmp_path: Path, run_grab, fixtures_dir) -> None:
    from fixture_site import serve_fixture

    with serve_fixture(fixtures_dir / "capture-concurrency") as site:
        result = crawl(run_grab, site, tmp_path / "mirrors", "-j4", "--browser-pages", "4")

    assert result.returncode == 0, result.stderr
    mirror = mirror_root(tmp_path / "mirrors", "127.0.0.1")
    captured = {path.name for path in mirror.rglob("*.html")}
    assert {"index.html", "alpha.html", "beta.html", "gamma.html"} <= captured


def test_assets_are_captured_and_rewritten(tmp_path: Path, run_grab, capture_resources_site) -> None:
    result = crawl(run_grab, capture_resources_site, tmp_path / "mirrors", "-j2")

    assert result.returncode == 0, result.stderr
    mirror = mirror_root(tmp_path / "mirrors", "127.0.0.1")

    # Assets live under a host directory mirroring the fixture tree.
    assets = {path.name for path in (mirror / "_grab" / "127.0.0.1").iterdir()}
    assert "base.css" in assets

    # Every *resource reference* in the saved page is local: an offline mirror
    # must not depend on the origin to render. (The origin still appears once,
    # in grab's own "cloned by grab from ..." provenance comment, which is not
    # a reference the browser follows.)
    html = (mirror / "index.html").read_text()
    origin = capture_resources_site.origin
    for attribute in ("href", "src", "poster", "srcset"):
        assert f'{attribute}="{origin}' not in html, f"{attribute} still points at the live origin"
        assert f"{attribute}='{origin}" not in html, f"{attribute} still points at the live origin"
    assert "_grab/127.0.0.1/base.css" in html

    integrity = json.loads((mirror / "_grab" / "diagnostics" / "integrity.json").read_text())
    assert integrity["integrity_clean"] is True, integrity


def test_render_timeout_bounds_a_deadline(tmp_path: Path, run_grab, rendering_site) -> None:
    result = crawl(
        run_grab,
        rendering_site,
        tmp_path / "mirrors",
        "--render-timeout",
        "1",
        "--settle",
        "0.2",
    )

    # A successful bounded crawl, or a clean non-zero exit — either way the
    # invocation must terminate and leave resumable state, never hang.
    assert result.returncode in {0, 1}
    state = mirror_root(tmp_path / "mirrors", "127.0.0.1") / "_grab" / "state.db"
    assert state.is_file(), "an interrupted crawl must still persist state"


def test_two_sites_share_one_browser(tmp_path: Path, run_grab, fixtures_dir) -> None:
    from fixture_site import serve_fixture

    with (
        serve_fixture(fixtures_dir / "capture-concurrency") as alpha,
        serve_fixture(fixtures_dir / "capture-reveal") as beta,
    ):
        # Two seeds that resolve to the same host directory are rejected before
        # Chromium starts, so the second site is addressed as `localhost` even
        # though it is the same loopback server.
        process = run_grab(
            "-o",
            str(tmp_path / "mirrors"),
            "-j1",
            alpha.url("/index.html"),
            f"http://localhost:{beta.port}/",
            timeout=300.0,
        )

    assert process.returncode == 0, process.stderr
    # Both sites were crawled in one invocation, sharing one Chromium.
    assert "Crawling 2 website(s)" in process.stderr
    assert (tmp_path / "mirrors" / "127.0.0.1" / "index.html").is_file()
    assert (tmp_path / "mirrors" / "localhost" / "index.html").is_file()


def test_chromium_telemetry_is_written(tmp_path: Path, run_grab, rendering_site) -> None:
    result = crawl(run_grab, rendering_site, tmp_path / "mirrors", "-j1")
    assert result.returncode == 0, result.stderr

    grab_dir = mirror_root(tmp_path / "mirrors", "127.0.0.1") / "_grab"
    log = grab_dir / "chromium.log"
    assert log.is_file()

    lines = log.read_text().splitlines()
    assert lines, "telemetry log is empty"
    # The header literal is a contract that status.py parses by index.
    header = lines[0].split()
    assert "kind" in header
    assert "cdp_command_timeouts" in header
    assert any(line.split()[1] == "snapshot" for line in lines[1:] if len(line.split()) > 1)

    mode = (grab_dir / "chromium-telemetry.meta").read_text()
    assert "mode=" in mode


def test_capture_evidence_is_persisted(tmp_path: Path, run_grab, rendering_site) -> None:
    result = crawl(run_grab, rendering_site, tmp_path / "mirrors", "-j1")
    assert result.returncode == 0, result.stderr

    db = mirror_root(tmp_path / "mirrors", "127.0.0.1") / "_grab" / "state.db"
    connection = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
    try:
        manifest = connection.execute("SELECT COUNT(*) FROM capture_manifest").fetchone()[0]
        attempts = connection.execute("SELECT COUNT(*) FROM capture_attempts").fetchone()[0]
        runs = connection.execute("SELECT COUNT(*) FROM crawl_runs").fetchone()[0]
        # A browser generation is recorded once, keyed by (run_id, generation).
        sessions = connection.execute("SELECT COUNT(*) FROM browser_sessions").fetchone()[0]

        readiness = connection.execute(
            "SELECT readiness_json FROM capture_manifest WHERE readiness_json <> '' LIMIT 1"
        ).fetchone()
    finally:
        connection.close()

    assert manifest >= 1
    assert attempts >= 1
    assert runs == 1
    assert sessions == 1
    assert readiness is not None, "the readiness snapshot is part of the evidence"
    document = json.loads(readiness[0])
    assert document["termination"] in {"stable", "deadline", "timeout"}


def test_events_jsonl_records_a_fixture_crawl(tmp_path: Path, run_grab, rendering_site) -> None:
    """A real fixture crawl writes the documented ``--events`` schema."""
    events = tmp_path / "events.jsonl"
    result = crawl(
        run_grab, rendering_site, tmp_path / "mirrors", "-j1", "--events", str(events)
    )

    assert result.returncode == 0, result.stderr
    records = [json.loads(line) for line in events.read_text().splitlines()]

    assert records[0]["type"] == "started"
    assert records[0]["version"] == 1
    assert records[0]["urls"] == [rendering_site.url("/")]
    assert records[0]["out"] == str(tmp_path / "mirrors")

    progress = [record for record in records if record["type"] == "progress"]
    assert progress, "a crawl that captures a page must report progress"
    assert progress[-1]["pages_done"] >= 1
    assert isinstance(progress[-1]["pages_queued"], int)
    assert isinstance(progress[-1]["assets_done"], int)

    assert records[-1]["type"] == "finished"
    assert records[-1]["outcome"] == "succeeded"
    assert sum(record["type"] == "finished" for record in records) == 1


def test_challenge_pauses_until_resume_on_the_control_channel(tmp_path: Path) -> None:
    """A WAF challenge emits needs_interaction and only continues after a
    ``resume`` command arrives on ``--control``.

    The external browser is required because grab must stay attached to a
    browser it does not own while the crawl is paused.
    """
    import asyncio
    import os
    import signal
    import subprocess
    import sys
    import time
    import urllib.error
    import urllib.request

    import shadowdriver
    from support.local_server import HttpResponse, LocalHttpServer

    solved = False

    def handler(request) -> HttpResponse:
        if request.path != "/":
            return HttpResponse(status="404 Not Found", body=b"not found")
        if solved:
            body = (
                "<!doctype html><html><head><title>captured</title></head><body>"
                "<h1>after resume</h1>" + "x" * 700 + "</body></html>"
            )
            return HttpResponse(body=body.encode())
        body = (
            "<!doctype html><html><head><title>Just a moment...</title></head><body>"
            + "x" * 700
            + "</body></html>"
        )
        return HttpResponse(body=body.encode())

    async def resolve() -> shadowdriver.ChromiumStartupEnvironment:
        return await shadowdriver.chromium_startup_environment(
            profile_root=str(tmp_path / "external-profile"),
            headless=True,
            http_only=True,
            ublock=False,
        )

    environment = asyncio.run(resolve())
    browser = subprocess.Popen(
        [str(environment.binary), *environment.args],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        start_new_session=True,
    )
    process: subprocess.Popen[str] | None = None
    try:
        deadline = time.monotonic() + 60
        while time.monotonic() < deadline:
            if browser.poll() is not None:
                pytest.fail("the external Chromium exited during startup")
            try:
                with urllib.request.urlopen(
                    f"http://127.0.0.1:{environment.port}/json/version", timeout=2
                ):
                    break
            except (urllib.error.URLError, OSError):
                time.sleep(0.5)
        else:
            pytest.fail("the external Chromium never exposed its DevTools endpoint")

        control_path = tmp_path / "control"
        os.mkfifo(control_path)
        events_path = tmp_path / "events.jsonl"
        out = tmp_path / "mirrors"

        with LocalHttpServer.bind_dynamic(handler) as server:
            env = dict(os.environ)
            env.setdefault("GRAB_HOME", str(tmp_path / "home"))
            process = subprocess.Popen(
                [
                    sys.executable,
                    "-m",
                    "grab",
                    "-o",
                    str(out),
                    "-j1",
                    "--http-only",
                    "--control-url",
                    environment.control_url,
                    "--events",
                    str(events_path),
                    "--control",
                    str(control_path),
                    server.url("/"),
                ],
                cwd=str(Path(__file__).resolve().parent.parent),
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                text=True,
                env=env,
                start_new_session=True,
            )

            def event_of_type(kind: str) -> dict[str, object] | None:
                if not events_path.is_file():
                    return None
                for line in events_path.read_text(encoding="utf-8").splitlines():
                    try:
                        record = json.loads(line)
                    except json.JSONDecodeError:
                        continue
                    if record.get("type") == kind:
                        return record
                return None

            pause_deadline = time.monotonic() + 120
            while event_of_type("needs_interaction") is None:
                if process.poll() is not None:
                    _stdout, stderr = process.communicate()
                    pytest.fail(f"grab exited before pausing:\n{stderr[-2000:]}")
                if time.monotonic() >= pause_deadline:
                    pytest.fail("grab never emitted needs_interaction")
                time.sleep(0.2)

            served = out / "127.0.0.1" / "index.html"
            assert not served.exists(), "the challenged page was captured while paused"

            solved = True
            with control_path.open("w", encoding="utf-8") as handle:
                handle.write("resume\n")
                handle.flush()

            _stdout, stderr = process.communicate(timeout=180)
    finally:
        if process is not None and process.poll() is None:
            os.killpg(os.getpgid(process.pid), signal.SIGKILL)
            process.communicate()
        if browser.poll() is None:
            os.killpg(os.getpgid(browser.pid), signal.SIGTERM)
            try:
                browser.wait(timeout=20)
            except subprocess.TimeoutExpired:
                os.killpg(os.getpgid(browser.pid), signal.SIGKILL)
                browser.wait(timeout=20)

    assert process is not None
    assert process.returncode == 0, stderr[-3000:]
    served = out / "127.0.0.1" / "index.html"
    assert served.is_file()
    assert "after resume" in served.read_text()

    records = [json.loads(line) for line in events_path.read_text().splitlines()]
    assert [record["type"] for record in records if record["type"] != "progress"] == [
        "started",
        "needs_interaction",
        "resumed",
        "finished",
    ]
    assert records[-1]["outcome"] == "succeeded"


def test_second_run_resumes_without_recapturing(tmp_path: Path, run_grab, rendering_site) -> None:
    out = tmp_path / "mirrors"
    first = crawl(run_grab, rendering_site, out, "-j1")
    assert first.returncode == 0, first.stderr

    second = crawl(run_grab, rendering_site, out, "-j1")
    assert second.returncode == 0, second.stderr

    # Resume state exists and the second run reports no new page errors.
    db = mirror_root(out, "127.0.0.1") / "_grab" / "state.db"
    connection = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
    try:
        statuses = dict(
            connection.execute("SELECT status, COUNT(*) FROM capture_manifest GROUP BY status").fetchall()
        )
    finally:
        connection.close()

    assert statuses.get("done", 0) >= 1
    assert statuses.get("failed", 0) == 0


def _write_slow_site(root: Path, pages: int = 24) -> Path:
    """A site large enough that a crawl is still running when interrupted."""
    root.mkdir(parents=True, exist_ok=True)
    for i in range(pages):
        links = "".join(f'<a href="p{j}.html">p{j}</a>' for j in range(pages) if j != i)
        (root / f"p{i}.html").write_text(
            f"<!doctype html><html lang='en'><head><meta charset='utf-8'>"
            f"<title>p{i}</title></head><body><h1>p{i}</h1><nav>{links}</nav></body></html>"
        )
    (root / "index.html").write_text(
        "<!doctype html><html lang='en'><head><meta charset='utf-8'><title>root</title></head>"
        "<body><nav>" + "".join(f'<a href="p{i}.html">p{i}</a>' for i in range(pages)) + "</nav></body></html>"
    )
    return root


def test_ctrl_c_interrupts_cleanly_and_leaves_resumable_state(tmp_path: Path, fixtures_dir) -> None:
    """Port of the Rust coordinator's interrupt contract.

    A normal Ctrl-C must not leave a zombie browser, a detached task, or corrupt
    state: the coordinator publishes cancellation before closing Chromium so
    every site can finish its capture attempt and persist resumable state, then
    exits 130 with a durable record.
    """
    import os
    import signal
    import subprocess
    import sys
    import time

    from fixture_site import serve_fixture

    site_root = _write_slow_site(tmp_path / "site")
    out = tmp_path / "mirrors"

    with serve_fixture(site_root) as site:
        env = dict(os.environ)
        env.setdefault("GRAB_HOME", str(tmp_path / "home"))
        process = subprocess.Popen(
            [sys.executable, "-m", "grab", "-o", str(out), "-j2", site.url("/")],
            cwd=str(Path(__file__).resolve().parent.parent),
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            env=env,
            start_new_session=True,
        )

        state_db = out / "127.0.0.1" / "_grab" / "state.db"

        def captured_pages() -> int:
            """Rows already durable in the manifest, or 0 while the file is new."""
            try:
                connection = sqlite3.connect(f"file:{state_db}?mode=ro", uri=True)
            except sqlite3.Error:
                return 0
            try:
                return connection.execute("SELECT COUNT(*) FROM capture_manifest").fetchone()[0]
            except sqlite3.Error:
                return 0
            finally:
                connection.close()

        # Interrupt once the crawl is genuinely mid-flight with work already
        # durable, which is the scenario the contract is about.
        deadline = time.monotonic() + 150
        while time.monotonic() < deadline:
            if captured_pages() >= 1:
                break
            if process.poll() is not None:
                break
            time.sleep(1.0)
        assert state_db.is_file(), "the crawl must persist state before it is interrupted"
        assert captured_pages() >= 1, "expected at least one captured page before interrupting"

        process.send_signal(signal.SIGINT)
        try:
            _stdout, stderr = process.communicate(timeout=90)
        except subprocess.TimeoutExpired:
            os.killpg(os.getpgid(process.pid), signal.SIGKILL)
            process.communicate()
            pytest.fail("the crawl did not shut down within 90s of SIGINT")

    assert process.returncode == 130, f"expected exit 130, got {process.returncode}\n{stderr[-2000:]}"

    # State must be durable and reopenable: that is what makes the interruption
    # resumable rather than a lost crawl.
    connection = sqlite3.connect(f"file:{state_db}?mode=ro", uri=True)
    try:
        runs = connection.execute("SELECT COUNT(*) FROM crawl_runs").fetchone()[0]
        manifest = connection.execute("SELECT COUNT(*) FROM capture_manifest").fetchone()[0]
        open_attempts = connection.execute(
            "SELECT COUNT(*) FROM capture_attempts WHERE finished_at IS NULL"
        ).fetchone()[0]
    finally:
        connection.close()

    assert runs == 1, "the interrupted run must be recorded"
    assert manifest >= 1, "pages captured before the interrupt must survive"
    assert open_attempts == 0, "open capture attempts must be closed on shutdown"


def test_control_url_keeps_the_externally_owned_browser_alive(tmp_path: Path, run_grab, fixtures_dir) -> None:
    """Port of ``multi_site_control_url_keeps_the_externally_owned_browser_alive``.

    With ``--control-url`` grab attaches to a Chromium it does not own, so
    shutdown must release its targets without killing the process. A fast site
    finishing must not close a browser another site is still using.
    """
    import asyncio
    import os
    import signal
    import subprocess
    import time
    import urllib.error
    import urllib.request

    import shadowdriver
    from fixture_site import serve_fixture

    async def environment():
        return await shadowdriver.chromium_startup_environment(
            profile_root=str(tmp_path / "external-profile"),
            headless=True,
            ublock=False,
        )

    env = asyncio.run(environment())
    control_url = env.control_url

    browser = subprocess.Popen(
        [str(env.binary), *env.args],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        start_new_session=True,
    )
    try:
        deadline = time.monotonic() + 60
        ready = False
        while time.monotonic() < deadline:
            if browser.poll() is not None:
                pytest.fail("the external Chromium exited during startup")
            try:
                with urllib.request.urlopen(f"http://127.0.0.1:{env.port}/json/version", timeout=2):
                    ready = True
                    break
            except (urllib.error.URLError, OSError):
                time.sleep(0.5)
        assert ready, f"external Chromium did not expose devtools on port {env.port}"

        with (
            serve_fixture(fixtures_dir / "capture-concurrency") as alpha,
            serve_fixture(fixtures_dir / "capture-reveal") as beta,
        ):
            process = run_grab(
                "-o",
                str(tmp_path / "mirrors"),
                "-j1",
                "--control-url",
                control_url,
                alpha.url("/index.html"),
                f"http://localhost:{beta.port}/",
                timeout=300.0,
            )

        assert process.returncode == 0, process.stderr
        assert (tmp_path / "mirrors" / "127.0.0.1" / "index.html").is_file()
        assert (tmp_path / "mirrors" / "localhost" / "index.html").is_file()

        # grab exited; the browser it did not own must still be running.
        time.sleep(2)
        assert browser.poll() is None, "grab terminated a browser it did not own"
    finally:
        if browser.poll() is None:
            os.killpg(os.getpgid(browser.pid), signal.SIGTERM)
            try:
                browser.wait(timeout=20)
            except subprocess.TimeoutExpired:
                os.killpg(os.getpgid(browser.pid), signal.SIGKILL)


def test_capture_attempt_evidence_is_append_only_and_generation_linked(tmp_path: Path, run_grab) -> None:
    """Port of ``chromium_local_capture_attempt_evidence_is_append_only_and_generation_linked``.

    The scheduler database is the archive's evidence: every capture attempt is
    an immutable row carrying the policy hashes it ran under, the browser
    generation it belongs to, its stage timings and page fingerprint, and the
    network observations made during it. One startup generation is persisted
    once, however many renders reuse it.
    """
    from fixture_site import serve_fixture

    site = tmp_path / "site"
    site.mkdir()
    (site / "app.css").write_text("body { color: #123; }")
    (site / "index.html").write_text(
        '<!doctype html><title>evidence</title><link rel="stylesheet" href="/app.css">'
        f"<main>{'forensic capture evidence fixture ' * 40}</main>"
    )

    with serve_fixture(site) as origin:
        result = run_grab("-o", str(tmp_path / "output"), origin.url("/"), timeout=300.0)
    assert result.returncode == 0, result.stderr

    db = tmp_path / "output" / "127.0.0.1" / "_grab" / "state.db"
    connection = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
    try:
        page_attempt = connection.execute(
            "SELECT outcome, capture_policy_hash, site_policy_hash, policy_contributors_json,"
            "       browser_session_id, stage_timings_json, fingerprint_json"
            "  FROM capture_attempts WHERE kind='page' ORDER BY id DESC LIMIT 1"
        ).fetchone()
        session_count = connection.execute("SELECT COUNT(*) FROM browser_sessions").fetchone()[0]
        asset_attempts = connection.execute(
            "SELECT COUNT(*) FROM capture_attempts WHERE kind='asset' AND outcome='success'"
        ).fetchone()[0]
    finally:
        connection.close()

    assert page_attempt is not None, "no page capture attempt was recorded"
    outcome, capture_policy_hash, site_policy_hash, contributors, session_id, stages, fingerprint = page_attempt
    assert outcome == "success"
    assert capture_policy_hash, "the render-policy hash is evidence"
    assert site_policy_hash, "the site-policy hash is evidence"
    assert "generic.grab-defaults" in contributors
    assert session_id is not None, "the attempt must name its browser generation"
    assert "serialization" in stages
    assert "visible_text_sha256" in fingerprint

    assert session_count == 1, "one startup generation should be persisted once"
    assert asset_attempts >= 1, "the stylesheet should have its own attempt row"
