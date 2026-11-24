"""Contracts for ``--events`` and ``--control``.

The event schema is exercised through the coordinator with a scripted cloner, so
the default lane proves the JSONL shape without a browser. The crawl-side pause
and cancel behaviour lives in ``test_cloner.py`` next to the render fixtures.
"""

from __future__ import annotations

import asyncio
import contextlib
import dataclasses
import json
from pathlib import Path

import pytest
import shadowdriver

from grab import coordinator, urlx
from grab.admission import RuntimeBudget
from grab.cli import BrowserFlags, ParseEnvironment, Run, parse_config_from_with_env
from grab.config import Config
from grab.control import ControlReader, InteractionGate
from grab.events import EventWriter
from grab.stats import Progress, RunResult, Stats


def read_records(path: Path) -> list[dict[str, object]]:
    return [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines()]


def test_cli_parses_the_events_and_control_paths() -> None:
    parsed = parse_config_from_with_env(
        [
            "--events",
            "/tmp/grab-events.jsonl",
            "--control",
            "/tmp/grab-control",
            "https://example.com",
        ],
        ParseEnvironment(grab_home=None, home="/tmp/grab-home"),
    )

    assert isinstance(parsed, Run)
    assert parsed.browser.events == Path("/tmp/grab-events.jsonl")
    assert parsed.browser.control == Path("/tmp/grab-control")


def test_event_writer_emits_the_documented_jsonl_schema(tmp_path: Path) -> None:
    path = tmp_path / "events.jsonl"
    writer = EventWriter.open(path)
    try:
        writer.started(["https://example.com/"], tmp_path / "mirrors")
        writer.progress(pages_done=2, pages_queued=3, assets_done=4, browser_failures=5, rate_limit_waits=1)
        writer.needs_interaction("challenge", "https://example.com/login")
        writer.resumed()
        writer.finished("succeeded", "crawl completed")
    finally:
        writer.close()

    assert read_records(path) == [
        {
            "type": "started",
            "version": 1,
            "urls": ["https://example.com/"],
            "out": str(tmp_path / "mirrors"),
        },
        {
            "type": "progress",
            "pages_done": 2,
            "pages_queued": 3,
            "assets_done": 4,
            "browser_failures": 5,
            "rate_limit_waits": 1,
        },
        {
            "type": "needs_interaction",
            "reason": "challenge",
            "url": "https://example.com/login",
        },
        {"type": "resumed"},
        {"type": "finished", "outcome": "succeeded", "detail": "crawl completed"},
    ]


async def test_control_reader_reads_appended_commands_without_blocking(tmp_path: Path) -> None:
    path = tmp_path / "control"
    path.write_text("", encoding="utf-8")
    reader = ControlReader(path)
    reader.start()
    try:
        with path.open("a", encoding="utf-8") as handle:
            handle.write("resume\n")
            handle.flush()
        assert await asyncio.wait_for(reader.next_command(), 3) == "resume"

        with path.open("a", encoding="utf-8") as handle:
            handle.write("cancel\n")
            handle.flush()
        assert await asyncio.wait_for(reader.next_command(), 3) == "cancel"
    finally:
        reader.stop()


async def test_interaction_gate_announces_once_then_resumes(tmp_path: Path) -> None:
    path = tmp_path / "events.jsonl"
    writer = EventWriter.open(path)
    gate = InteractionGate(writer)
    try:
        gate.request("challenge", "https://example.com/a")
        assert gate.paused
        # A second worker hitting the same episode must not duplicate the event.
        gate.request("challenge", "https://example.com/b")

        assert gate.resume() is True
        assert not gate.paused
        assert gate.resume() is False, "a second resume is not honored"
        await asyncio.wait_for(gate.wait_if_paused(), 1)
    finally:
        writer.close()

    assert read_records(path) == [
        {
            "type": "needs_interaction",
            "reason": "challenge",
            "url": "https://example.com/a",
        },
        {"type": "resumed"},
    ]


async def test_control_dispatch_warns_and_ignores_unknown_commands(
    tmp_path: Path, caplog: pytest.LogCaptureFixture
) -> None:
    path = tmp_path / "control"
    path.write_text("dance\ncancel\n", encoding="utf-8")
    reader = ControlReader(path)
    reader.start()
    budget = RuntimeBudget()
    task = asyncio.create_task(coordinator._dispatch_control(reader, budget, [None]))
    try:
        await asyncio.wait_for(budget.cancelled(), 3)
    finally:
        task.cancel()
        await asyncio.gather(task, return_exceptions=True)
        reader.stop()

    assert "unknown command 'dance'" in caplog.text
    assert budget.termination_reason == "cancelled"


class _FakePool:
    async def set_cookies_file(self, path: str) -> None:
        pass

    async def terminate(self) -> None:
        pass

    def force_terminate(self) -> None:
        pass


class _FakeTelemetry:
    async def complete_site(self, site_index: int) -> None:
        pass

    async def shutdown(self) -> None:
        pass


class _FakeMux:
    async def register_site(self, path: Path) -> None:
        pass

    async def close_site(self, path: Path) -> None:
        pass

    async def shutdown(self) -> None:
        pass


def _patch_coordinator(
    monkeypatch: pytest.MonkeyPatch,
    *,
    make_cloner,
    factory_pool: _FakePool | None = None,
) -> None:
    pool = factory_pool or _FakePool()
    telemetry = _FakeTelemetry()
    mux = _FakeMux()

    async def create_pool(options: object) -> _FakePool:
        return pool

    monkeypatch.setattr(shadowdriver.Pool, "create", staticmethod(create_pool))
    monkeypatch.setattr(coordinator.grab_logging, "init_process", lambda cfg, quiet: None)
    monkeypatch.setattr(coordinator.grab_logging, "LogMultiplexer", lambda: mux)
    monkeypatch.setattr(
        coordinator.grab_logging,
        "site_dispatch",
        lambda *args, **kwargs: contextlib.nullcontext(),
    )
    monkeypatch.setattr(
        coordinator,
        "install_shutdown_with",
        lambda callback: asyncio.get_running_loop().create_future(),
    )
    monkeypatch.setattr(
        coordinator.ChromiumTelemetry,
        "start",
        staticmethod(lambda pool, destinations: telemetry),
    )
    monkeypatch.setattr(coordinator, "_make_cloner", make_cloner)


def _plan(tmp_path: Path) -> coordinator.BatchPlan:
    cfg = dataclasses.replace(Config(), out_dir=tmp_path)
    return coordinator.BatchPlan.build(
        [urlx.parse_seed("example.com", True, True, False)], cfg
    )


async def test_coordinator_writes_started_progress_and_finished(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    events_path = tmp_path / "events.jsonl"

    class _RecordingCloner:
        def __init__(self, events: EventWriter | None) -> None:
            self.events = events

        async def run(self) -> RunResult:
            assert self.events is not None
            self.events.progress(pages_done=1, pages_queued=0, assets_done=2, browser_failures=0, rate_limit_waits=0)
            return RunResult(
                progress=Progress(pages=1, assets=2), out_dir=str(tmp_path)
            )

    def make_cloner(
        seed: object,
        cfg: object,
        pool: object,
        budget: RuntimeBudget,
        admission: object,
        site_index: int,
        auth_cookies: object = None,
        events: EventWriter | None = None,
        interaction: object = None,
        attached: bool = False,
    ) -> _RecordingCloner:
        return _RecordingCloner(events)

    _patch_coordinator(monkeypatch, make_cloner=make_cloner)

    await coordinator.run(
        _plan(tmp_path),
        BrowserFlags(
            binary=Path("/fake/chromium"),
            control_url="http://127.0.0.1:9",
            events=events_path,
        ),
        quiet=True,
    )

    records = read_records(events_path)
    assert records[0] == {
        "type": "started",
        "version": 1,
        "urls": ["https://example.com/"],
        "out": str(tmp_path),
    }
    assert {
        "type": "progress",
        "pages_done": 1,
        "pages_queued": 0,
        "assets_done": 2,
        "browser_failures": 0,
        "rate_limit_waits": 0,
    } in records
    assert records[-1]["type"] == "finished"
    assert records[-1]["outcome"] == "succeeded"
    assert sum(record["type"] == "finished" for record in records) == 1


async def test_coordinator_reports_cancelled_after_control_command(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    events_path = tmp_path / "events.jsonl"
    control_path = tmp_path / "control"
    control_path.write_text("cancel\n", encoding="utf-8")

    class _WaitingCloner:
        def __init__(self, budget: RuntimeBudget) -> None:
            self.budget = budget

        async def run(self) -> RunResult:
            await self.budget.cancelled()
            return RunResult(progress=Progress(), out_dir=str(tmp_path))

    def make_cloner(
        seed: object,
        cfg: object,
        pool: object,
        budget: RuntimeBudget,
        admission: object,
        site_index: int,
        auth_cookies: object = None,
        events: EventWriter | None = None,
        interaction: object = None,
        attached: bool = False,
    ) -> _WaitingCloner:
        return _WaitingCloner(budget)

    _patch_coordinator(monkeypatch, make_cloner=make_cloner)

    await coordinator.run(
        _plan(tmp_path),
        BrowserFlags(
            binary=Path("/fake/chromium"),
            control_url="http://127.0.0.1:9",
            events=events_path,
            control=control_path,
        ),
        quiet=True,
    )

    records = read_records(events_path)
    assert records[-1]["type"] == "finished"
    assert records[-1]["outcome"] == "cancelled"
    assert sum(record["type"] == "finished" for record in records) == 1


def test_stats_count_browser_failures_and_rate_limit_waits_for_progress() -> None:
    stats = Stats()
    for _ in range(3):
        stats.record_browser_failure()
    stats.record_rate_limit_wait()
    snapshot = stats.snapshot()
    assert (snapshot.browser_failures, snapshot.rate_limit_waits) == (3, 1)
