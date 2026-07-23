"""Smoke tests for the shadowdriver Python client library.

Tests exercise the full public API surface and error-conversion paths
(to_py_err) so a regression in Rust→Python error translation is caught
immediately.
"""

from pathlib import Path
from typing import ClassVar

import pytest

import shadowdriver


class TestModule:
    """Import and symbol surface."""

    EXPECTED: ClassVar[set[str]] = {
        # Exception types
        "ProtocolError",
        "BrowserInUseError",
        "BackendError",
        "UblockError",
        # Classes
        "Browser",
        "Tab",
        "BrowserSessionContext",
        # Free functions
        "ensure_browser",
        "browser_session",
        "ensure_ublock_origin",
        "chromium_startup_environment",
        "UBLOCK_ORIGIN_VERSION",
        "navigate",
        "fetch_bytes",
        "human_click",
        "human_scroll",
        "think",
        "sleep",
        "default_firefox_binary",
        "default_chromium_binary",
        "default_browser_binary",
        "default_profile_dir",
        "profile_process_commands",
        "firefox_log_tail",
        "browser_log_tail",
        "kill",
    }

    def test_version_string(self) -> None:
        assert isinstance(shadowdriver.__version__, str)
        assert len(shadowdriver.__version__) > 0

    def test_all_public_symbols_present(self) -> None:
        missing = self.EXPECTED - set(dir(shadowdriver))
        assert not missing, f"Missing symbols: {missing}"


class TestExceptions:
    """Exception types are real Python exceptions with proper bases."""

    def test_protocol_error(self) -> None:
        assert issubclass(shadowdriver.ProtocolError, Exception)
        exc = shadowdriver.ProtocolError("test message")
        assert str(exc) == "test message"

    def test_browser_in_use_error(self) -> None:
        assert issubclass(shadowdriver.BrowserInUseError, Exception)
        exc = shadowdriver.BrowserInUseError("test message")
        assert str(exc) == "test message"

    def test_backend_error(self) -> None:
        assert issubclass(shadowdriver.BackendError, Exception)
        exc = shadowdriver.BackendError("test message")
        assert str(exc) == "test message"

    def test_ublock_error(self) -> None:
        assert issubclass(shadowdriver.UblockError, Exception)
        exc = shadowdriver.UblockError("test message")
        assert str(exc) == "test message"


class TestUtilityFunctions:
    """Pure utility functions that do not require a browser."""

    @pytest.mark.asyncio
    async def test_think_default(self) -> None:
        await shadowdriver.think()

    @pytest.mark.asyncio
    async def test_think_custom_range(self) -> None:
        await shadowdriver.think(min_s=0.1, max_s=0.3)

    @pytest.mark.asyncio
    async def test_sleep(self) -> None:
        await shadowdriver.sleep(10)

    @pytest.mark.asyncio
    async def test_default_firefox_binary_returns_path(self) -> None:
        path = await shadowdriver.default_firefox_binary()
        assert isinstance(path, Path)

    @pytest.mark.asyncio
    async def test_default_chromium_binary_returns_path(self) -> None:
        path = await shadowdriver.default_chromium_binary()
        assert isinstance(path, Path)

    @pytest.mark.asyncio
    async def test_default_browser_binary_firefox(self) -> None:
        path = await shadowdriver.default_browser_binary(browser="firefox")
        assert isinstance(path, Path)

    @pytest.mark.asyncio
    async def test_default_browser_binary_chromium(self) -> None:
        path = await shadowdriver.default_browser_binary(browser="chromium")
        assert isinstance(path, Path)

    @pytest.mark.asyncio
    async def test_default_browser_binary_invalid(self) -> None:
        with pytest.raises(ValueError, match=r"browser must be either"):
            await shadowdriver.default_browser_binary(browser="nonexistent")

    @pytest.mark.asyncio
    async def test_default_profile_dir(self) -> None:
        path = await shadowdriver.default_profile_dir(browser="firefox")
        assert isinstance(path, Path)

    @pytest.mark.asyncio
    async def test_default_profile_dir_invalid(self) -> None:
        with pytest.raises(ValueError, match=r"browser must be either"):
            await shadowdriver.default_profile_dir(browser="nonexistent")


class TestBrowserSessionContext:
    """browser_session() returns a usable async context manager."""

    def test_has_async_context_methods(self) -> None:
        ctx = shadowdriver.browser_session(browser="firefox")
        assert hasattr(ctx, "__aenter__")
        assert hasattr(ctx, "__aexit__")


class TestErrorPaths:
    """Exercise error-conversion paths through to_py_err.

    These are the core regression tests. The to_py_err function maps
    CrawlerError variants to Python exceptions. If the Rust-side enum
    destructuring is wrong (e.g. treating a struct variant as a tuple
    variant), these tests will either fail to build the .so entirely
    or produce garbled/missing exception messages.

    All tests use temporary profile directories so the managed profile
    cache is never touched.
    """

    @pytest.mark.asyncio
    async def test_nonexistent_browser_binary_raises_backend_error(self, tmp_path: Path) -> None:
        """ensure_browser with a bad binary must raise BackendError with
        a descriptive message — not a TypeError or empty str."""
        with pytest.raises(shadowdriver.BackendError) as exc_info:
            await shadowdriver.ensure_browser(
                browser="firefox",
                binary=Path("/nonexistent/path/to/firefox"),
                profile_dir=tmp_path / "profile",
            )
        msg = str(exc_info.value)
        # The message must be non-empty and descriptive. A missing or
        # garbled message would mean to_py_err is broken.
        assert len(msg) > 0, "BackendError message must not be empty"
        assert "nonexistent" in msg.lower() or "not found" in msg.lower() or "no such" in msg.lower(), (
            f"BackendError message should reference the problem: {msg!r}"
        )

    @pytest.mark.asyncio
    async def test_nonexistent_chromium_binary_raises_backend_error(self, tmp_path: Path) -> None:
        """Same as above but for chromium backend."""
        with pytest.raises(shadowdriver.BackendError) as exc_info:
            await shadowdriver.ensure_browser(
                browser="chromium",
                binary=Path("/nonexistent/path/to/chromium"),
                profile_dir=tmp_path / "profile",
            )
        msg = str(exc_info.value)
        assert len(msg) > 0, "BackendError message must not be empty"

    @pytest.mark.asyncio
    async def test_invalid_browser_backend_raises_value_error(self) -> None:
        """ensure_browser with an unknown backend name raises ValueError."""
        with pytest.raises(ValueError, match=r"browser must be either"):
            await shadowdriver.ensure_browser(browser="nonexistent_browser")


class TestBrowserSessionAsync:
    """End-to-end smoke test for browser_session context manager with
    an invalid binary — goes through the full ensure_browser_inner path
    which exercises to_py_err for BackendError.

    Uses a temporary profile directory so the managed profile cache
    is never touched."""

    @pytest.mark.asyncio
    async def test_context_manager_backend_error(self, tmp_path: Path) -> None:
        """Using browser_session with a bad binary raises BackendError on
        __aenter__, with a meaningful message."""
        ctx = shadowdriver.browser_session(
            browser="firefox",
            binary=Path("/nonexistent/path/to/firefox"),
            profile_dir=tmp_path / "profile",
        )
        with pytest.raises(shadowdriver.BackendError) as exc_info:
            async with ctx:
                pass  # should not reach here
        msg = str(exc_info.value)
        assert len(msg) > 0, "BackendError message must not be empty"
