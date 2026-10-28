"""Golden-capture contracts: a mirror must match a committed expectation.

Port of ``tests/golden.rs``. Each fixture under ``tests/fixtures/golden/<name>``
holds an ``origin/`` tree — the deterministic site served by
:class:`~support.golden_server.GoldenSiteServer` under its documented virtual
host and frozen epoch — and an ``expected/`` snapshot that the crawl must
reproduce byte for byte.

The expectation is deliberately independent of the code under test: it was
captured once and checked in, so a passing test is evidence that the port still
produces the same mirror, not that the mirror matches whatever the port now
does. Two captures are made and compared with each other *and* with
``expected/``, so a nondeterministic crawl fails as loudly as a wrong one.

Everything that drives a crawl is marked ``browser``: the fixtures are rendered
by a real Chromium, which puts them far outside the fast offline default run.
The two contracts that only exercise the fixture origin and ``grab diff`` are
left unmarked so they run everywhere.
"""

from __future__ import annotations

import os
import socket
import sqlite3
import subprocess
from collections.abc import Callable, Sequence
from dataclasses import dataclass
from pathlib import Path

import pytest
from conftest import GrabResult
from support.golden_server import GoldenSiteServer
from support.golden_snapshot import (
    FinalizationExpectation,
    GoldenSnapshotError,
    ManifestExpectation,
    Snapshot,
    assert_finalization,
    assert_fixture_egress,
    assert_manifest,
    assert_no_live_origin_references,
    compare_snapshots,
    normalize_grab_banner,
    snapshot_user_mirror,
    update_expected,
)

#: The fixture origin enforces its deterministic virtual hosts and frozen
#: epoch through its injected clock prelude.
CDP_STRESS_FIXTURE = "cdp-stress"
CDP_STRESS_HOST = "cdp-stress.golden.localhost"

#: A fixed UA keeps the fixture origin's logs and any server-side variance out
#: of the capture; it is not a claim about the shipped default.
GOLDEN_USER_AGENT = "grab-golden/1.0"

GOLDEN_COMMAND_TIMEOUT = 300.0
# Per-capture command budget for the CDP stress rungs.
#
# The 240 s per-page hold is not the binding cost: the pages of the stress
# fixture share ONE origin, so the per-origin admission ramp applies
# (`INITIAL_PAGE_ORIGIN_CONCURRENCY` 1, growing by one per two successful
# documents). The window therefore grows by one per completion, and a capture
# lasts roughly as many 240 s holds as it takes the ramp to reach the rung's
# tabs — about 11 holds (44 minutes) for the 512-page, 256-tab rung, per
# capture, and the rung captures twice.
#
# This constant was carried over from the original suite, where the rung is
# `#[ignore]`d and so was never exercised; 20 minutes cannot accommodate the
# arithmetic above for any implementation with the same ramp and hold. It is
# raised here to fit the design rather than because a run was observed to be
# slow, and the assertions themselves are unchanged.
GOLDEN_STRESS_COMMAND_TIMEOUT = 100 * 60.0

GOLDEN_FIXTURES = Path(__file__).resolve().parent / "fixtures" / "golden"

type RunGrab = Callable[..., GrabResult]


@dataclass(frozen=True, slots=True)
class GoldenConcurrency:
    """Worker counts for one golden capture.

    The default is fully serial: a golden snapshot is about the *bytes*, and
    running one worker at a time keeps a failure reproducible rather than
    racing. ``GRAB_GOLDEN_JOBS`` raises all three counts together for the runs
    that deliberately exercise concurrency.
    """

    page_workers: int
    asset_workers: int
    browser_pages: int


SERIAL_GOLDEN = GoldenConcurrency(page_workers=1, asset_workers=1, browser_pages=1)


def fixture_root(name: str) -> Path:
    """The fixture directory for ``name`` (``origin/`` plus ``expected/``)."""
    return GOLDEN_FIXTURES / name


def mirror_root(capture: Path, host: str) -> Path:
    """The mirror root the CLI writes below ``--out`` for one seed host."""
    return capture / host


def golden_concurrency() -> GoldenConcurrency:
    """The configured concurrency, defaulting to fully serial."""
    value = os.environ.get("GRAB_GOLDEN_JOBS")
    if value is None:
        return SERIAL_GOLDEN
    try:
        jobs = int(value)
    except ValueError:
        jobs = 0
    if jobs <= 0:
        raise ValueError("GRAB_GOLDEN_JOBS must be a positive integer")
    return GoldenConcurrency(page_workers=jobs, asset_workers=jobs, browser_pages=jobs)


# --------------------------------------------------------------------- crawl


def run_capture(
    run_grab: RunGrab,
    monkeypatch: pytest.MonkeyPatch,
    outputs_root: Path,
    *,
    name: str,
    label: str,
    seed: str,
    concurrency: GoldenConcurrency,
    settle: float | None = None,
    render_timeout: float | None = None,
    timeout: float = GOLDEN_COMMAND_TIMEOUT,
) -> Path:
    """Run one capture and return its ``--out`` directory.

    ``HOME`` is redirected to a per-capture directory so the browser profile
    and cache are isolated (and thrown away) per run, and ``TZ``/``LANG`` are
    pinned so nothing about the mirror depends on the machine.
    """
    out = outputs_root / label
    out.mkdir(parents=True, exist_ok=True)
    home = outputs_root / f"{label}-home"
    home.mkdir(parents=True, exist_ok=True)
    args = [
        "--out",
        str(out),
        "--workers",
        str(concurrency.page_workers),
        "--asset-workers",
        str(concurrency.asset_workers),
        "--browser-pages",
        str(concurrency.browser_pages),
        "--traversal",
        "bfs",
        "--http-only",
        "--no-ublock",
        "--user-agent",
        GOLDEN_USER_AGENT,
        "--locale",
        "en-US",
        "--timezone",
        "UTC",
        "--robots",
        seed,
    ]
    if settle is not None:
        args += ["--settle", f"{settle:g}"]
    if render_timeout is not None:
        args += ["--render-timeout", f"{render_timeout:g}"]
    monkeypatch.setenv("HOME", str(home))
    monkeypatch.setenv("TZ", "UTC")
    monkeypatch.setenv("LANG", "en_US.UTF-8")
    if name == CDP_STRESS_FIXTURE:
        monkeypatch.setenv("SHADOWDRIVER_RENDERER_PROCESS_LIMIT", "512")
    try:
        result = run_grab(*args, timeout=timeout)
    except subprocess.TimeoutExpired as error:
        raise AssertionError(
            f"{name} {label} exceeded {timeout:g}s; outputs preserved at {outputs_root}"
            f"\nstdout:\n{error.stdout or ''}\nstderr:\n{error.stderr or ''}"
        ) from error
    assert result.returncode == 0, (
        f"{name} {label} failed with {result.returncode}\n"
        f"stdout:\n{result.stdout}\nstderr:\n{result.stderr}\n"
        f"outputs preserved at {outputs_root}"
    )
    return out


def require_diff_check(run_grab: RunGrab, name: str, first: Path, second: Path) -> None:
    """Two captures of the same fixture must not differ."""
    result = run_grab("diff", "--check", str(first), str(second))
    assert result.returncode == 0, (
        f"{name} capture A/B grab diff --check failed with {result.returncode}\n"
        f"stdout:\n{result.stdout}\nstderr:\n{result.stderr}"
    )


def require_offline_verification(
    run_grab: RunGrab,
    *,
    name: str,
    root: Path,
    page: str | None = None,
) -> None:
    """Replay a freshly captured mirror through ``grab verify``.

    The binary's exit status is part of the contract: external egress, local
    resource failures, and gross content loss must make verification fail
    rather than merely print a warning. The persisted run is checked too, so a
    CLI that reports success without recording it fails here.
    """
    args = ["verify", str(root)]
    if page is not None:
        args += ["--page", page]
    result = run_grab(*args, timeout=GOLDEN_COMMAND_TIMEOUT)
    scope = f" for {page}" if page is not None else ""
    assert result.returncode == 0, (
        f"{name}: offline verification{scope} failed with {result.returncode}\n"
        f"stdout:\n{result.stdout}\nstderr:\n{result.stderr}"
    )
    assert "Verification:" in result.stdout, f"{name}: verification did not report a summary:\n{result.stdout}"
    assert "0 failed" in result.stdout, f"{name}: verification reported failures:\n{result.stdout}"

    connection = _open_state(root)
    try:
        row = _fetch_one(
            connection,
            "SELECT status,pages_checked,pages_passed,pages_failed,browser_session_id"
            " FROM verification_runs ORDER BY id DESC LIMIT 1",
        )
    finally:
        connection.close()
    assert row is not None, f"{name}: verification recorded no run"
    status, checked, passed, failed, browser_session_id = row
    assert status == "completed", f"{name}: verification run was not finalized"
    assert failed == 0, f"{name}: persisted verification failures differ from CLI result"
    assert checked == passed, f"{name}: persisted verification pass count is incomplete"
    assert browser_session_id is not None, f"{name}: verification did not retain browser provenance"
    if page is not None:
        assert checked == 1, f"{name}: focused verification checked more than one page"


def assert_platform_policy_evidence(name: str, root: Path) -> None:
    """Assert the persisted platform-detection evidence a fixture must produce.

    Frozen fixtures are the concrete platform-detection corpus. The captured
    evidence is asserted instead of treating a unit test containing a hand-made
    attribute as proof that the browser-to-policy handoff works.
    """
    expected = {
        "semianalysis": ("substack", "platform.substack"),
        "storied-objects": ("shopify", "platform.shopify"),
    }.get(name)

    connection = _open_state(root)
    try:
        if expected is None:
            detections = _scalar(connection, "SELECT COUNT(*) FROM platform_detections")
            assert detections == 0, f"{name}: generic fixture matched a platform"
            return
        platform, contributor = expected
        detections = _scalar(
            connection,
            "SELECT COUNT(*) FROM platform_detections WHERE platform=?",
            (platform,),
        )
        assert detections > 0, f"{name}: did not persist {platform} detection evidence"
        policy_attempts = _scalar(
            connection,
            "SELECT COUNT(*) FROM capture_attempts"
            " WHERE kind='page' AND policy_contributors_json LIKE '%' || ? || '%'",
            (contributor,),
        )
        assert policy_attempts > 0, f"{name}: no page attempt records the {contributor} policy contributor"
    finally:
        connection.close()


def run_golden(
    run_grab: RunGrab,
    monkeypatch: pytest.MonkeyPatch,
    tmp_path: Path,
    *,
    name: str,
    seed_host: str,
    manifest: ManifestExpectation,
    allowed_external_urls: Sequence[str] = (),
    template_hosts: Sequence[tuple[str, str]] = (),
    finalization: FinalizationExpectation | None = None,
) -> Snapshot:
    """Capture a fixture twice and assert it against the committed expectation.

    Returns capture A's snapshot for the extra assertions a fixture adds on top
    of the byte comparison.
    """
    origin = fixture_root(name) / "origin"
    assert_fixture_egress(origin, allowed_external_urls)

    with GoldenSiteServer.start(origin, template_hosts) as server:
        outputs_root = tmp_path / "golden"
        print(f"golden fixture '{name}' actual captures: {outputs_root}")
        concurrency = golden_concurrency()
        seed = server.origin(seed_host)
        capture_a = run_capture(
            run_grab,
            monkeypatch,
            outputs_root,
            name=name,
            label="capture-a",
            seed=seed,
            concurrency=concurrency,
        )
        capture_b = run_capture(
            run_grab,
            monkeypatch,
            outputs_root,
            name=name,
            label="capture-b",
            seed=seed,
            concurrency=concurrency,
        )
        actual_a = mirror_root(capture_a, seed_host)
        actual_b = mirror_root(capture_b, seed_host)
        require_diff_check(run_grab, name, actual_a, actual_b)

        snapshot_a = normalize_grab_banner(snapshot_user_mirror(actual_a))
        snapshot_b = normalize_grab_banner(snapshot_user_mirror(actual_b))
        try:
            compare_snapshots(name, snapshot_a, snapshot_b)
        except GoldenSnapshotError as error:
            raise GoldenSnapshotError(f"{error}\n{_diagnostics(outputs_root, server)}") from error

        expected_root = fixture_root(name) / "expected"
        if os.environ.get("GRAB_UPDATE_GOLDENS"):
            # Regenerating an expectation is an explicit operator action, never
            # a way for a failing test to pass itself.
            update_expected(expected_root, snapshot_a)
        else:
            expected = snapshot_user_mirror(expected_root)
            try:
                compare_snapshots(name, expected, snapshot_a)
            except GoldenSnapshotError as error:
                raise GoldenSnapshotError(f"{error}\n{_diagnostics(outputs_root, server)}") from error

        assert_no_live_origin_references(snapshot_a, seed)
        assert_no_live_origin_references(snapshot_b, seed)
        assert_manifest(actual_a, manifest)
        assert_manifest(actual_b, manifest)
        if finalization is not None:
            assert_finalization(actual_a, finalization)
            assert_finalization(actual_b, finalization)
        assert_platform_policy_evidence(name, actual_a)
        if name in {"example", "sitemap-small", "semianalysis", "storied-objects"}:
            require_offline_verification(run_grab, name=name, root=actual_a)
        if name == "sitemap-small":
            require_offline_verification(
                run_grab,
                name=name,
                root=actual_a,
                page="sitemap-only/index.html",
            )
        requests = server.requests()
        assert all(request.host.endswith(".golden.localhost") for request in requests), (
            f"{name}: fixture server received a request for a non-fixture host: {requests}"
        )
        return snapshot_a


def run_cdp_stress_golden(
    run_grab: RunGrab,
    monkeypatch: pytest.MonkeyPatch,
    tmp_path: Path,
    tabs: int,
) -> None:
    """Capture the CDP stress fixture twice at ``tabs`` concurrent browser tabs.

    The fixture is deterministic by construction and has no committed
    expectation, so both captures are compared with each other: the contract is
    that a crawl wide enough to saturate tab admission still produces one
    mirror, with every page browser-rendered and no dropped CDP traffic.
    """
    origin = fixture_root(CDP_STRESS_FIXTURE) / "origin"
    assert_fixture_egress(origin)

    with GoldenSiteServer.start(origin) as server:
        # The per-origin ramp adds one slot per completed document, so with N
        # pages at most about N/2 can ever be in flight at once: saturating
        # `tabs` needs twice as many pages as tabs.
        pages = max(2 * tabs, 128)
        server.set_cdp_stress_page_count(pages)
        server.set_cdp_stress_hold(_stress_hold_seconds(tabs))
        outputs_root = tmp_path / "golden"
        print(f"golden fixture '{CDP_STRESS_FIXTURE}' actual captures: {outputs_root}")
        concurrency = GoldenConcurrency(page_workers=tabs, asset_workers=tabs, browser_pages=tabs)
        seed = server.origin(CDP_STRESS_HOST)
        capture_a = run_capture(
            run_grab,
            monkeypatch,
            outputs_root,
            name=CDP_STRESS_FIXTURE,
            label="capture-a",
            seed=seed,
            concurrency=concurrency,
            settle=0,
            render_timeout=480,
            timeout=GOLDEN_STRESS_COMMAND_TIMEOUT,
        )
        capture_b = run_capture(
            run_grab,
            monkeypatch,
            outputs_root,
            name=CDP_STRESS_FIXTURE,
            label="capture-b",
            seed=seed,
            concurrency=concurrency,
            settle=0,
            render_timeout=480,
            timeout=GOLDEN_STRESS_COMMAND_TIMEOUT,
        )
        root_a = mirror_root(capture_a, CDP_STRESS_HOST)
        root_b = mirror_root(capture_b, CDP_STRESS_HOST)
        require_diff_check(run_grab, CDP_STRESS_FIXTURE, root_a, root_b)

        snapshot_a = normalize_grab_banner(snapshot_user_mirror(root_a))
        snapshot_b = normalize_grab_banner(snapshot_user_mirror(root_b))
        compare_snapshots(CDP_STRESS_FIXTURE, snapshot_a, snapshot_b)

        manifest = ManifestExpectation(
            pages=pages + 1,
            assets=pages * 2,
            sitemap_pages=0,
            link_only_pages=pages,
        )
        assert_manifest(root_a, manifest)
        assert_manifest(root_b, manifest)
        assert_no_live_origin_references(snapshot_a, seed)
        assert_no_live_origin_references(snapshot_b, seed)

        markers = sum(1 for _, bytes_ in snapshot_a if "Rendered stress page " in _decode(bytes_))
        assert markers == pages, "every page marker must be browser-rendered"
        for label, snapshot in (("A", snapshot_a), ("B", snapshot_b)):
            assert all("<script" not in _decode(bytes_) for _, bytes_ in snapshot), (
                f"capture {label} retained a fixture script"
            )

        for label, root in (("A", root_a), ("B", root_b)):
            _assert_integrity_clean(label, root)
            peak, final_snapshot = chromium_log_fields(root)
            assert peak.get("active_tabs_high_water") == tabs, f"capture {label} peak tabs"
            assert peak.get("cdp_tab_connections_created", 0) >= tabs, f"capture {label} tab connections"
            assert final_snapshot.get("cdp_pending") == 0, f"capture {label} left CDP pending"
            for field in (
                "cdp_command_timeouts",
                "cdp_dropped_responses",
                "cdp_dropped_events",
                "cdp_late_responses",
            ):
                assert peak.get(field) == 0, f"capture {label}: {field} was nonzero"


def chromium_log_fields(capture: Path) -> tuple[dict[str, int], dict[str, int]]:
    """Peak and final values of every numeric ``snapshot`` column in the log.

    The TSV header is a contract (``src/status.rs`` reads it by index), so the
    columns are read positionally from the file's own header rather than from a
    hardcoded list.
    """
    text = (capture / "_grab" / "chromium.log").read_text(encoding="utf-8")
    lines = text.splitlines()
    assert lines, f"{capture} has an empty Chromium log"
    header = lines[0].split("\t")
    peak: dict[str, int] = {}
    final_snapshot: dict[str, int] = {}
    for row in lines[1:]:
        fields = row.split("\t")
        if len(fields) < 2 or fields[1] != "snapshot":
            continue
        for column, value in zip(header, fields, strict=False):
            if value.isdigit():
                peak[column] = max(peak.get(column, 0), int(value))
                final_snapshot[column] = int(value)
    return peak, final_snapshot


def _assert_integrity_clean(label: str, root: Path) -> None:
    report = (root / "_grab" / "diagnostics" / "integrity.json").read_text(encoding="utf-8")
    assert '"integrity_clean":true' in report, f"capture {label} integrity report: {report}"


def _stress_hold_seconds(tabs: int) -> float:
    if tabs <= 32:
        return 30.0
    if tabs <= 64:
        return 60.0
    return 240.0


def _diagnostics(outputs_root: Path, server: GoldenSiteServer) -> str:
    """The capture paths and fixture requests, appended to a snapshot failure."""
    return f"actual outputs preserved at {outputs_root}\nfixture requests: {server.requests()}"


def _open_state(root: Path) -> sqlite3.Connection:
    state = root / "_grab" / "state.db"
    assert state.is_file(), f"{root}: no capture state at {state}"
    return sqlite3.connect(state)


def _fetch_one(
    connection: sqlite3.Connection,
    query: str,
    parameters: tuple[str, ...] = (),
) -> tuple[object, ...] | None:
    try:
        return connection.execute(query, parameters).fetchone()
    except sqlite3.Error as error:
        raise AssertionError(f"evidence query failed: {error}\n{query}") from error


def _scalar(
    connection: sqlite3.Connection,
    query: str,
    parameters: tuple[str, ...] = (),
) -> int:
    """One ``COUNT(*)`` result, or zero when the query matched no row."""
    row = _fetch_one(connection, query, parameters)
    if row is None:
        return 0
    value = row[0]
    assert isinstance(value, int), f"expected an integer count from {query}, got {value!r}"
    return value


def _decode(bytes_: bytes) -> str:
    """A snapshot entry as text; undecodable bytes simply never match a marker."""
    return bytes_.decode("utf-8", "replace")


def _snapshot_text(snapshot: Snapshot, path: str) -> str:
    """The text of one snapshot entry, failing loudly when it is absent."""
    for entry_path, bytes_ in snapshot:
        if entry_path == path:
            return bytes_.decode("utf-8")
    raise AssertionError(f"snapshot has no {path}: {[entry_path for entry_path, _ in snapshot]}")


# ------------------------------------------------------------ fixture origin


def _write_request(sock: socket.socket, method: str, path: str, host: str, *, keep_alive: bool) -> None:
    connection = "keep-alive" if keep_alive else "close"
    sock.sendall(f"{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: {connection}\r\n\r\n".encode())


def _read_response(sock: socket.socket, *, expect_body: bool) -> str:
    """Read one HTTP/1.1 response off an open connection.

    ``expect_body`` is false for HEAD, where the response is headers only and
    reading further would block until the server timed the connection out.
    """
    data = b""
    while True:
        chunk = sock.recv(1024)
        assert chunk, "golden server closed the persistent connection"
        data += chunk
        headers_end = data.find(b"\r\n\r\n")
        if headers_end == -1:
            continue
        header_text = data[: headers_end + 4].decode("utf-8")
        content_length = int(_header(header_text, "content-length") or 0)
        if not expect_body or len(data) >= headers_end + 4 + content_length:
            return data.decode("utf-8")


def _header(response: str, name: str) -> str | None:
    for line in response.splitlines():
        key, separator, value = line.partition(":")
        if separator and key.lower() == name.lower():
            return value.strip()
    return None


def _create_diff_state(root: Path, content_hash: str) -> None:
    """A minimal capture state: one visited page with a given content hash."""
    grab_dir = root / "_grab"
    grab_dir.mkdir(parents=True, exist_ok=True)
    connection = sqlite3.connect(grab_dir / "state.db")
    try:
        connection.execute(
            "CREATE TABLE capture_manifest ("
            " kind TEXT NOT NULL, key TEXT NOT NULL, status TEXT NOT NULL, content_hash TEXT NOT NULL"
            ");"
        )
        connection.execute(
            "INSERT INTO capture_manifest(kind, key, status, content_hash) VALUES(?, ?, ?, ?)",
            ("page", "http://example.golden.localhost/", "visited", content_hash),
        )
        connection.commit()
    finally:
        connection.close()


# ------------------------------------------------------------------- tests


def test_golden_server_keeps_h1_connections_and_honors_head() -> None:
    """The fixture origin is a keep-alive HTTP/1.1 server that honours HEAD.

    Both properties are load-bearing for the crawler: a HEAD pre-flight must
    report the same content length as the GET it precedes, and the connection
    must survive between them. It needs no browser, so it runs by default.
    """
    origin = fixture_root("example") / "origin"
    with GoldenSiteServer.start(origin) as server:
        host = "example.golden.localhost"
        with socket.create_connection(("::1", server.port), timeout=2.0) as sock:
            sock.settimeout(2.0)
            _write_request(sock, "GET", "/", host, keep_alive=True)
            get = _read_response(sock, expect_body=True)
            _write_request(sock, "HEAD", "/", host, keep_alive=True)
            head = _read_response(sock, expect_body=False)

        assert get.startswith("HTTP/1.1 200"), f"GET response: {get!r}"
        assert head.startswith("HTTP/1.1 200"), f"HEAD response: {head!r}"
        assert _header(get, "content-length") == _header(head, "content-length")
        assert any(request.method == "GET" and request.status == 200 for request in server.requests())
        assert any(request.method == "HEAD" and request.status == 200 for request in server.requests())


def test_grab_diff_check_rejects_different_captures(tmp_path: Path, run_grab: RunGrab) -> None:
    """``diff --check`` exits non-zero and still prints its normal report."""
    first = tmp_path / "first"
    second = tmp_path / "second"
    _create_diff_state(first, "first-hash")
    _create_diff_state(second, "second-hash")

    result = run_grab("diff", "--check", str(first), str(second))

    assert result.returncode != 0, (
        f"grab diff --check accepted different captures\nstdout:\n{result.stdout}\nstderr:\n{result.stderr}"
    )
    assert "Changed pages" in result.stdout, "grab diff --check did not print its normal diff output"


@pytest.mark.browser
def test_golden_example(run_grab: RunGrab, monkeypatch: pytest.MonkeyPatch, tmp_path: Path) -> None:
    """One page, one virtual host, no assets; the fixture has no sitemap.

    The frozen epoch and the IANA editorial link (inert, never fetched) are the
    fixture's whole point: the mirror must hold the frozen document with the
    external link left alone.
    """
    run_golden(
        run_grab,
        monkeypatch,
        tmp_path,
        name="example",
        seed_host="example.golden.localhost",
        allowed_external_urls=("https://www.iana.org/domains/example",),
        manifest=ManifestExpectation(pages=1, assets=0, sitemap_pages=0, link_only_pages=0),
    )


@pytest.mark.browser
def test_golden_sitemap_small(run_grab: RunGrab, monkeypatch: pytest.MonkeyPatch, tmp_path: Path) -> None:
    """Sitemap discovery, browser rendering, and CSS/srcset asset rewriting."""
    snapshot = run_golden(
        run_grab,
        monkeypatch,
        tmp_path,
        name="sitemap-small",
        seed_host="sitemap.golden.localhost",
        manifest=ManifestExpectation(pages=4, assets=6, sitemap_pages=1, link_only_pages=2),
    )

    index = _snapshot_text(snapshot, "index.html")
    assert "Rendered by fixture JavaScript at 2026-01-01T00:00:00.000Z" in index, (
        "browser-rendered fixture content is missing from saved output"
    )
    assert "<script" not in index, "saved output retained the fixture script"
    assert "fixture.js" not in index, "saved output retained a reference to the fixture script"


@pytest.mark.browser
def test_golden_semianalysis(run_grab: RunGrab, monkeypatch: pytest.MonkeyPatch, tmp_path: Path) -> None:
    """A two-host Substack-shaped corpus: archive plus six article pages."""
    snapshot = run_golden(
        run_grab,
        monkeypatch,
        tmp_path,
        name="semianalysis",
        seed_host="semianalysis.golden.localhost",
        template_hosts=(("CDN_ORIGIN", "cdn.semianalysis.golden.localhost"),),
        manifest=ManifestExpectation(pages=8, assets=8, sitemap_pages=7, link_only_pages=0),
    )

    assert any(path == "archive/index.html" for path, _ in snapshot), "SemiAnalysis archive page was not saved"
    assert any(path.startswith("p/openai-jalapeno") for path, _ in snapshot), (
        "SemiAnalysis article path was not saved"
    )


@pytest.mark.browser
def test_golden_storied_objects(run_grab: RunGrab, monkeypatch: pytest.MonkeyPatch, tmp_path: Path) -> None:
    """A two-host Shopify-shaped corpus: collections, products, journal, policy."""
    snapshot = run_golden(
        run_grab,
        monkeypatch,
        tmp_path,
        name="storied-objects",
        seed_host="storied.golden.localhost",
        template_hosts=(("CDN_ORIGIN", "cdn.storied.golden.localhost"),),
        manifest=ManifestExpectation(pages=15, assets=13, sitemap_pages=14, link_only_pages=0),
    )

    assert any(path == "products/lilith-rockett-egg-tea-cup/index.html" for path, _ in snapshot), (
        "Storied Objects product page was not saved"
    )
    assert any(path == "blogs/journal/index.html" for path, _ in snapshot), (
        "Storied Objects journal index was not saved"
    )


@pytest.mark.browser
def test_golden_finalization(run_grab: RunGrab, monkeypatch: pytest.MonkeyPatch, tmp_path: Path) -> None:
    """The final mirror stage converts images and leaves unsafe sources intact."""
    snapshot = run_golden(
        run_grab,
        monkeypatch,
        tmp_path,
        name="finalization",
        seed_host="finalization.golden.localhost",
        manifest=ManifestExpectation(pages=2, assets=5, sitemap_pages=0, link_only_pages=1),
        finalization=FinalizationExpectation(
            minimum_webp_assets=2,
            retained_source="_grab/finalization.golden.localhost/unconvertible.jpg",
        ),
    )

    index = _snapshot_text(snapshot, "index.html")
    assert ".webp" in index, "finalization fixture retained image source URLs"
    assert "unconvertible.jpg" in index, "unsafe image reference was rewritten"


@pytest.mark.browser
@pytest.mark.stress
def test_golden_cdp_stress_32(run_grab: RunGrab, monkeypatch: pytest.MonkeyPatch, tmp_path: Path) -> None:
    """32 live tabs against a parser-blocking per-page resource."""
    run_cdp_stress_golden(run_grab, monkeypatch, tmp_path, 32)


@pytest.mark.browser
@pytest.mark.stress
def test_golden_cdp_stress_64(run_grab: RunGrab, monkeypatch: pytest.MonkeyPatch, tmp_path: Path) -> None:
    """64 live tabs against a parser-blocking per-page resource."""
    run_cdp_stress_golden(run_grab, monkeypatch, tmp_path, 64)


@pytest.mark.browser
@pytest.mark.stress
def test_golden_cdp_stress_256(run_grab: RunGrab, monkeypatch: pytest.MonkeyPatch, tmp_path: Path) -> None:
    """256 live tabs, which needs two complete tab waves."""
    run_cdp_stress_golden(run_grab, monkeypatch, tmp_path, 256)
