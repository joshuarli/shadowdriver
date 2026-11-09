"""Coordinator shutdown contracts for process-owned resources."""

from __future__ import annotations

import asyncio
import contextlib
import dataclasses
from datetime import timedelta
from pathlib import Path

import pytest
import shadowdriver

from grab import coordinator, urlx
from grab.cli import BrowserFlags
from grab.config import Config


class _FakePool:
    def __init__(self) -> None:
        self.terminated = 0

    async def set_cookies_file(self, path: str) -> None:
        pass

    async def terminate(self) -> None:
        self.terminated += 1
        raise RuntimeError("pool cleanup failed")

    def force_terminate(self) -> None:
        pass


class _FakeTelemetry:
    def __init__(self) -> None:
        self.shutdowns = 0

    async def complete_site(self, site_index: int) -> None:
        pass

    async def shutdown(self) -> None:
        self.shutdowns += 1
        raise RuntimeError("telemetry cleanup failed")


class _FakeMux:
    def __init__(
        self,
        close_entered: asyncio.Event,
        finish_close: asyncio.Event,
        register_entered: asyncio.Event | None = None,
    ) -> None:
        self.closed: list[Path] = []
        self.shutdowns = 0
        self.close_entered = close_entered
        self.finish_close = finish_close
        self.register_entered = register_entered

    async def register_site(self, path: Path) -> None:
        if self.register_entered is not None:
            self.register_entered.set()
            await asyncio.Event().wait()

    async def close_site(self, path: Path) -> None:
        self.close_entered.set()
        await self.finish_close.wait()
        self.closed.append(path)
        raise RuntimeError("log cleanup failed")

    async def shutdown(self) -> None:
        self.shutdowns += 1
        raise RuntimeError("mux cleanup failed")


async def test_external_cancellation_closes_every_owned_resource_once(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    caplog: pytest.LogCaptureFixture,
) -> None:
    started = asyncio.Event()
    stopped = asyncio.Event()
    close_entered = asyncio.Event()
    finish_close = asyncio.Event()
    pool = _FakePool()
    telemetry = _FakeTelemetry()
    mux = _FakeMux(close_entered, finish_close)
    shutdown_future = asyncio.get_running_loop().create_future()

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
        lambda callback: shutdown_future,
    )
    monkeypatch.setattr(
        coordinator.ChromiumTelemetry,
        "start",
        staticmethod(lambda pool, destinations: telemetry),
    )

    class _BlockedCloner:
        async def run(self) -> object:
            started.set()
            try:
                await asyncio.Event().wait()
            finally:
                stopped.set()

    monkeypatch.setattr(coordinator, "_make_cloner", lambda *args, **kwargs: _BlockedCloner())

    cfg = dataclasses.replace(Config(), out_dir=tmp_path, max_runtime=timedelta(hours=1))
    plan = coordinator.BatchPlan.build([urlx.parse_seed("example.com", True, True, False)], cfg)
    task = asyncio.create_task(
        coordinator.run(
            plan,
            BrowserFlags(binary=Path("/fake/chromium"), profile_root=tmp_path / "profile"),
            quiet=True,
        )
    )

    await asyncio.wait_for(started.wait(), timeout=5)
    task.cancel()
    await asyncio.wait_for(close_entered.wait(), timeout=5)
    task.cancel()
    finish_close.set()
    with pytest.raises(asyncio.CancelledError):
        await task

    assert stopped.is_set()
    assert mux.closed == [tmp_path / "example.com" / "_grab" / "grab.log"]
    assert telemetry.shutdowns == 1
    assert pool.terminated == 1
    assert mux.shutdowns == 1
    assert shutdown_future.cancelled()
    assert not any(
        task.get_name() in {"crawl:example.com", "runtime-budget", "coordinator-shutdown"}
        for task in asyncio.all_tasks()
    )
    assert all(
        phrase in caplog.text
        for phrase in ("log cleanup failed", "telemetry cleanup failed", "pool cleanup failed", "mux cleanup failed")
    )


@pytest.mark.parametrize("stage", ["cookie installation", "log registration"])
async def test_cancellation_during_startup_unwinds_initialized_resources(
    stage: str,
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    caplog: pytest.LogCaptureFixture,
) -> None:
    setup_entered = asyncio.Event()
    pool = _FakePool()
    telemetry = _FakeTelemetry()
    mux = _FakeMux(asyncio.Event(), asyncio.Event(), setup_entered if stage == "log registration" else None)
    mux_creations = 0
    shutdown_future = asyncio.get_running_loop().create_future()

    async def create_pool(options: object) -> _FakePool:
        return pool

    async def install_cookies(path: str) -> None:
        setup_entered.set()
        await asyncio.Event().wait()

    def create_mux() -> _FakeMux:
        nonlocal mux_creations
        mux_creations += 1
        return mux

    monkeypatch.setattr(shadowdriver.Pool, "create", staticmethod(create_pool))
    monkeypatch.setattr(coordinator.grab_logging, "init_process", lambda cfg, quiet: None)
    monkeypatch.setattr(coordinator.grab_logging, "LogMultiplexer", create_mux)
    monkeypatch.setattr(pool, "set_cookies_file", install_cookies)
    monkeypatch.setattr(
        coordinator.ChromiumTelemetry,
        "start",
        staticmethod(lambda pool, destinations: telemetry),
    )
    monkeypatch.setattr(coordinator, "install_shutdown_with", lambda callback: shutdown_future)

    cfg = dataclasses.replace(
        Config(),
        out_dir=tmp_path,
        cookies=tmp_path / "cookies.json" if stage == "cookie installation" else None,
    )
    plan = coordinator.BatchPlan.build([urlx.parse_seed("example.com", True, True, False)], cfg)
    task = asyncio.create_task(
        coordinator.run(
            plan,
            BrowserFlags(binary=Path("/fake/chromium"), profile_root=tmp_path / "profile"),
            quiet=True,
        )
    )

    await asyncio.wait_for(setup_entered.wait(), timeout=5)
    task.cancel()
    with pytest.raises(asyncio.CancelledError):
        await task

    assert pool.terminated == 1
    assert mux_creations == (0 if stage == "cookie installation" else 1)
    assert mux.shutdowns == (0 if stage == "cookie installation" else 1)
    assert telemetry.shutdowns == 0
    assert not shutdown_future.done()
    assert "pool cleanup failed" in caplog.text
    if stage == "log registration":
        assert "mux cleanup failed" in caplog.text
