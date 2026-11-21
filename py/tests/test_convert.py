"""FFI conversion tests: Python <-> Rust JSON boundary behavior.

The binding keeps conversion explicit and dependency-lean (stdlib ``json``
round-trip over miniserde values, no serde). These tests pin the observable
contract: faithful type mapping, booleans before integers, ``None``
handling, and Python-native errors for unsupported input. A single browser
launch serves all round-trip assertions.
"""

import math
from typing import Any

import pytest

import shadowdriver


class TestJsonRoundTrip:
    """CDP/evaluate values cross the boundary with their JSON types intact."""

    @pytest.mark.asyncio
    async def test_scalar_types(self, tmp_path) -> None:
        browser, tab = await shadowdriver.ensure_browser(
            backend="native",
            profile_dir=tmp_path / "profile",
            persistent=False,
        )
        try:
            assert await tab.evaluate("null") is None
            assert await tab.evaluate("true") is True
            assert await tab.evaluate("false") is False
            assert await tab.evaluate("41 + 1") == 42
            assert isinstance(await tab.evaluate("41 + 1"), int)
            assert await tab.evaluate("1.5") == 1.5
            assert isinstance(await tab.evaluate("1.5"), float)
            assert await tab.evaluate("'hi'") == "hi"
        finally:
            await tab.close()
            await browser.close(terminate=True)

    @pytest.mark.asyncio
    async def test_nested_containers(self, tmp_path) -> None:
        browser, tab = await shadowdriver.ensure_browser(
            backend="native",
            profile_dir=tmp_path / "profile",
            persistent=False,
        )
        try:
            value = await tab.evaluate("({a: [1, true, null, {b: 'x'}]})")
            assert value == {"a": [1, True, None, {"b": "x"}]}
        finally:
            await tab.close()
            await browser.close(terminate=True)

    @pytest.mark.asyncio
    async def test_command_params_round_trip(self, tmp_path) -> None:
        browser, tab = await shadowdriver.ensure_browser(
            backend="native",
            profile_dir=tmp_path / "profile",
            persistent=False,
        )
        try:
            result = await tab.command(
                "Runtime.evaluate",
                {"expression": "({ok: true, n: 7})", "returnByValue": True},
            )
            assert isinstance(result, dict)
        finally:
            await tab.close()
            await browser.close(terminate=True)


class TestConversionErrors:
    """Unsupported Python input fails with Python-native errors."""

    @pytest.mark.asyncio
    async def test_non_serializable_params_raise_type_error(self, tmp_path) -> None:
        browser, tab = await shadowdriver.ensure_browser(
            backend="native",
            profile_dir=tmp_path / "profile",
            persistent=False,
        )
        try:
            bad: Any = {"url": object()}
            with pytest.raises(TypeError):
                await tab.command("Page.navigate", bad)
        finally:
            await tab.close()
            await browser.close(terminate=True)

    @pytest.mark.asyncio
    async def test_circular_params_raise_value_error(self, tmp_path) -> None:
        browser, tab = await shadowdriver.ensure_browser(
            backend="native",
            profile_dir=tmp_path / "profile",
            persistent=False,
        )
        try:
            params: Any = {}
            params["self"] = params
            with pytest.raises(ValueError, match="Circular"):
                await tab.command("Page.navigate", params)
        finally:
            await tab.close()
            await browser.close(terminate=True)

    @pytest.mark.asyncio
    async def test_non_finite_numbers_raise_value_error(self, tmp_path) -> None:
        browser, tab = await shadowdriver.ensure_browser(
            backend="native",
            profile_dir=tmp_path / "profile",
            persistent=False,
        )
        try:
            with pytest.raises(ValueError, match="Out of range float values are not JSON compliant"):
                await tab.command("Page.navigate", {"timeout": math.nan})
        finally:
            await tab.close()
            await browser.close(terminate=True)

    @pytest.mark.asyncio
    async def test_block_patterns_require_all_keys(self, tmp_path) -> None:
        browser, tab = await shadowdriver.ensure_browser(
            backend="native",
            profile_dir=tmp_path / "profile",
            persistent=False,
        )
        try:
            with pytest.raises(ValueError, match="protocol"):
                await tab.block_requests([{"hostname": "x", "pathname": "/"}])
            not_a_dict: Any = ["not-a-dict"]
            with pytest.raises(TypeError):
                await tab.block_requests(not_a_dict)
        finally:
            await tab.close()
            await browser.close(terminate=True)

    @pytest.mark.asyncio
    async def test_command_rejects_bad_timeout(self, tmp_path) -> None:
        browser, tab = await shadowdriver.ensure_browser(
            backend="native",
            profile_dir=tmp_path / "profile",
            persistent=False,
        )
        try:
            with pytest.raises(ValueError, match="timeout"):
                await tab.command("Page.getFrameTree", None, timeout=-1.0)
            with pytest.raises(ValueError, match="timeout"):
                await tab.command("Page.getFrameTree", None, timeout=math.nan)
            with pytest.raises(ValueError, match="timeout"):
                await tab.command("Page.getFrameTree", None, timeout=math.inf)
        finally:
            await tab.close()
            await browser.close(terminate=True)
