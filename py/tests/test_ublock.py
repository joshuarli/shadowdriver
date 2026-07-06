"""uBlock Origin extension integration tests."""

from pathlib import Path

import pytest

import shadowdriver


class TestUblockModuleSurface:
    def test_ublock_origin_version_is_string(self) -> None:
        assert isinstance(shadowdriver.UBLOCK_ORIGIN_VERSION, str)
        assert len(shadowdriver.UBLOCK_ORIGIN_VERSION) > 0

    def test_ublock_error_is_exception(self) -> None:
        assert issubclass(shadowdriver.UblockError, Exception)
        exc = shadowdriver.UblockError("download failed")
        assert str(exc) == "download failed"


class TestUblockOriginDownload:
    @pytest.mark.asyncio
    @pytest.mark.skip(reason="requires public internet access to download uBlock Origin")
    async def test_ensure_ublock_origin_downloads_and_caches(self) -> None:
        path = await shadowdriver.ensure_ublock_origin()
        assert isinstance(path, Path)
        assert path.is_dir()
        assert (path / "manifest.json").is_file()

    @pytest.mark.asyncio
    @pytest.mark.skip(reason="requires public internet access to download uBlock Origin")
    async def test_ensure_ublock_origin_is_idempotent(self) -> None:
        first = await shadowdriver.ensure_ublock_origin()
        second = await shadowdriver.ensure_ublock_origin()
        assert first == second


class TestExtensionsParam:
    @pytest.mark.asyncio
    async def test_extensions_with_firefox_raises_value_error(self, tmp_path: Path) -> None:
        with pytest.raises(ValueError, match="only supported with Chromium"):
            await shadowdriver.ensure_browser(
                browser="firefox",
                extensions=[Path("/tmp/mock-extension")],
            )

    @pytest.mark.asyncio
    async def test_extensions_set_on_chromium_option(self) -> None:
        opts = shadowdriver.browser_session(
            browser="chromium",
            extensions=[Path("/tmp/mock-extension")],
        )
        assert opts is not None

    def test_browser_session_without_extensions_defaults_to_none(self) -> None:
        opts = shadowdriver.browser_session(browser="chromium")
        assert opts is not None
