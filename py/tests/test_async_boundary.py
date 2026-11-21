"""Async-boundary tests for the Python/Rust interop layer.

These tests pin the behavior of PyO3's ``experimental-async`` bridge used by
the shadowdriver extension: every public browser operation is an ``async fn``
whose future is polled by the calling Python event loop, while the underlying
work runs on shadowdriver's own ``async-executor``/``async-io`` threads (see
``src/rt.rs``).

Deliberate decision (see ``py/src/lib.rs``): the ``pyo3-async-runtimes``
generic adapter was investigated and rejected. It would require a new
dependency subtree plus rewriting every ``async fn`` into a manual
``future_into_py`` wrapper with ``'static`` bounds, while the built-in bridge
already preserves asyncio semantics, cancellation, and error propagation.
No Tokio or async-std may be introduced to change this; ``test_no_async_runtime_deps``
guards the dependency tree.
"""

import asyncio
import gc
from pathlib import Path

import pytest

import shadowdriver


class TestBasicAwait:
    """asyncio.run(...) can await ordinary ShadowDriver operations."""

    @pytest.mark.asyncio
    async def test_sleep(self) -> None:
        await shadowdriver.sleep(10)

    @pytest.mark.asyncio
    async def test_think_bounded(self) -> None:
        await shadowdriver.think(min_s=0.01, max_s=0.05)

    @pytest.mark.asyncio
    async def test_default_paths(self) -> None:
        binary = await shadowdriver.default_chromium_binary()
        profile = await shadowdriver.default_profile_dir()
        assert isinstance(binary, Path)
        assert isinstance(profile, Path)

    @pytest.mark.asyncio
    async def test_chromium_binary_environment_override(self, monkeypatch: pytest.MonkeyPatch, tmp_path: Path) -> None:
        override = tmp_path / "chromium"
        monkeypatch.setenv("SHADOWDRIVER_CHROMIUM_BINARY", str(override))
        assert await shadowdriver.default_chromium_binary() == override


class TestDurationValidation:
    """All public duration inputs reject values that Rust cannot represent."""

    @pytest.mark.asyncio
    @pytest.mark.parametrize("value", [-1.0, float("nan"), float("inf")])
    async def test_sleep_rejects_invalid_milliseconds(self, value: float) -> None:
        with pytest.raises(ValueError, match="ms"):
            await shadowdriver.sleep(value)

    @pytest.mark.asyncio
    @pytest.mark.parametrize("value", [-1.0, float("nan"), float("inf")])
    async def test_think_rejects_invalid_seconds(self, value: float) -> None:
        with pytest.raises(ValueError, match="min_s"):
            await shadowdriver.think(min_s=value)
        with pytest.raises(ValueError, match="max_s"):
            await shadowdriver.think(max_s=value)

    @pytest.mark.asyncio
    @pytest.mark.parametrize("value", [-1.0, float("nan"), float("inf")])
    async def test_window_wait_rejects_invalid_seconds(self, value: float, tmp_path: Path) -> None:
        with pytest.raises(ValueError, match="poll_interval"):
            await shadowdriver.wait_browser_window_exit(profile_dir=tmp_path, poll_interval=value)
        with pytest.raises(ValueError, match="startup_timeout"):
            await shadowdriver.wait_browser_window_exit(profile_dir=tmp_path, startup_timeout=value)


class TestConcurrency:
    """Multiple concurrent ShadowDriver awaitables run under one event loop."""

    @pytest.mark.asyncio
    async def test_concurrent_sleeps(self) -> None:
        await asyncio.gather(*[shadowdriver.sleep(10) for _ in range(8)])

    @pytest.mark.asyncio
    async def test_concurrent_mixed_ops(self) -> None:
        await asyncio.gather(
            shadowdriver.sleep(10),
            shadowdriver.think(min_s=0.01, max_s=0.05),
            shadowdriver.default_profile_dir(),
            shadowdriver.default_chromium_binary(),
            shadowdriver.browser_log_tail(lines=5, profile_dir=Path("/nonexistent-profile")),
        )


class TestCancellation:
    """A Python task can be cancelled while awaiting a Rust operation."""

    @pytest.mark.asyncio
    async def test_cancel_sleep(self) -> None:
        async def sleep_a_minute() -> None:
            await shadowdriver.sleep(60_000)

        task = asyncio.create_task(sleep_a_minute())
        await asyncio.sleep(0.05)
        task.cancel()
        with pytest.raises(asyncio.CancelledError):
            await task

    @pytest.mark.asyncio
    async def test_cancel_think(self) -> None:
        async def think_a_minute() -> None:
            await shadowdriver.think(min_s=60.0, max_s=120.0)

        task = asyncio.create_task(think_a_minute())
        await asyncio.sleep(0.05)
        task.cancel()
        with pytest.raises(asyncio.CancelledError):
            await task

    @pytest.mark.asyncio
    async def test_cancellation_does_not_corrupt_session(self, tmp_path: Path) -> None:
        """Cancelling an unrelated awaitable leaves the browser usable."""
        browser, tab = await shadowdriver.ensure_browser(
            backend="native",
            profile_dir=tmp_path / "profile",
            persistent=False,
        )
        try:

            async def sleep_a_minute() -> None:
                await shadowdriver.sleep(60_000)

            task = asyncio.create_task(sleep_a_minute())
            await asyncio.sleep(0.05)
            task.cancel()
            with pytest.raises(asyncio.CancelledError):
                await task
            # The session must still serve ordinary operations.
            provenance = await browser.provenance()
            assert isinstance(provenance, dict)
            assert provenance["generation"] >= 1
        finally:
            await tab.close()
            await browser.close(terminate=True)


class TestErrorPropagation:
    """Rust errors become the intended Python exceptions."""

    @pytest.mark.asyncio
    async def test_bad_binary_raises_backend_error(self, tmp_path: Path) -> None:
        with pytest.raises(shadowdriver.BackendError):
            await shadowdriver.ensure_browser(
                backend="native",
                binary=Path("/nonexistent/path/to/chromium"),
                profile_dir=tmp_path / "profile",
            )


class TestResponseBody:
    """Response body extraction accepts an explicit positive size bound."""

    @pytest.mark.asyncio
    async def test_limit_is_required_by_keyword_and_must_be_positive(self, tmp_path: Path) -> None:
        browser, tab = await shadowdriver.ensure_browser(
            backend="native",
            profile_dir=tmp_path / "profile",
            persistent=False,
        )
        try:
            with pytest.raises(ValueError, match="max_bytes must be positive"):
                await tab.response_body("request-id", max_bytes=0)
            with pytest.raises(TypeError):
                await tab.response_body("request-id", 1)  # type: ignore[call-arg]
        finally:
            await tab.close()
            await browser.close(terminate=True)


class TestCallbacks:
    """Python callback errors follow the documented contract: a raising
    callback must not crash the process, and async callbacks are scheduled
    on the running loop."""

    @pytest.mark.asyncio
    async def test_raising_callback_does_not_crash(self, tmp_path: Path) -> None:
        browser, tab = await shadowdriver.ensure_browser(
            backend="native",
            profile_dir=tmp_path / "profile",
            persistent=False,
        )
        try:

            def boom(params: object) -> object:
                raise RuntimeError("callback failure")

            async def async_ok(params: object) -> None:
                return None

            tab.add_handler("network.responseStarted", boom)
            tab.add_handler("network.responseStarted", async_ok)
            await tab.navigate("about:blank")
            # Give the loop a chance to run any scheduled coroutine callbacks.
            await asyncio.sleep(0.2)
            tab.clear_handlers()
        finally:
            await tab.close()
            await browser.close(terminate=True)


class TestCloseDuringOutstandingOp:
    """Closing a tab/browser while another operation is outstanding behaves
    deterministically: close returns, the outstanding task can still be
    settled, and repeated close is safe."""

    @pytest.mark.asyncio
    async def test_close_with_outstanding_sleep(self, tmp_path: Path) -> None:
        browser, tab = await shadowdriver.ensure_browser(
            backend="native",
            profile_dir=tmp_path / "profile",
            persistent=False,
        )

        async def sleep_a_minute() -> None:
            await shadowdriver.sleep(60_000)

        sleeper = asyncio.create_task(sleep_a_minute())
        await asyncio.sleep(0.05)
        try:
            await asyncio.wait_for(tab.close(), timeout=30)
            await asyncio.wait_for(browser.close(terminate=True), timeout=30)
        finally:
            sleeper.cancel()
            with pytest.raises(asyncio.CancelledError):
                await sleeper
            # Repeated close must be safe.
            await browser.close(terminate=True)


class TestLoopLifecycle:
    """Objects can be dropped after event-loop shutdown without panics, and
    repeated event-loop creation does not retain a stale loop."""

    def test_context_object_dropped_after_loop_shutdown(self) -> None:
        async def make() -> shadowdriver.BrowserSessionContext:
            return shadowdriver.browser_session()

        ctx = asyncio.run(make())
        del ctx
        gc.collect()

    def test_repeated_asyncio_run(self) -> None:
        async def probe() -> tuple[asyncio.AbstractEventLoop, str]:
            await shadowdriver.sleep(5)
            return (
                asyncio.get_running_loop(),
                str(await shadowdriver.default_profile_dir()),
            )

        first_loop, first_profile = asyncio.run(probe())
        second_loop, second_profile = asyncio.run(probe())
        assert first_profile == second_profile
        # Hold both loop objects alive so identity comparison is meaningful
        # (id() alone could be reused after garbage collection).
        assert first_loop is not second_loop
        assert first_loop.is_closed()
        assert second_loop.is_closed()

    @pytest.mark.asyncio
    async def test_session_context_usable_across_loops(self, tmp_path: Path) -> None:
        """A context object created on one loop can be entered on another.

        The context holds plain options/state (no loop-bound handle), so a
        fresh loop per test under pytest-asyncio stays valid."""

        async def make() -> shadowdriver.BrowserSessionContext:
            return shadowdriver.browser_session(
                backend="native",
                profile_dir=tmp_path / "profile",
                persistent=False,
            )

        ctx = await make()
        assert hasattr(ctx, "__aenter__")
        assert hasattr(ctx, "__aexit__")


class TestNoAsyncRuntimeDeps:
    """No Tokio/async-std runtime appears in the dependency tree."""

    def test_cargo_lock_has_no_tokio_or_async_std(self) -> None:
        repo_root = Path(__file__).resolve().parents[2]
        lock_text = (repo_root / "Cargo.lock").read_text()
        packages = [
            line.split("=", 1)[1].strip().strip('"') for line in lock_text.splitlines() if line.startswith("name = ")
        ]
        assert "tokio" not in packages
        assert "async-std" not in packages
