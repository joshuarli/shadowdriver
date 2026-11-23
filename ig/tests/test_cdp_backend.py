from unittest.mock import AsyncMock, MagicMock

import pytest

from instagram import bctl, browser
from instagram.cli import _build_parser


def test_cdp_url_parser():
    parser = _build_parser()
    args = parser.parse_args(["--backend", "cdp", "get-post", "abc"])
    assert args.cdp_url == "http://127.0.0.1:9222"
    args = parser.parse_args(["--backend", "cdp", "--cdp-url", "ws://localhost:9222/devtools/browser/id", "get-post", "abc"])
    assert args.cdp_url == "ws://localhost:9222/devtools/browser/id"
    for url in ("foo", "file:///tmp/x", "http://", "http://user:pass@localhost"):
        with pytest.raises(SystemExit):
            parser.parse_args(["--backend", "cdp", "--cdp-url", url, "get-post", "abc"])


@pytest.mark.asyncio
async def test_cdp_session_only_closes_its_tabs(monkeypatch):
    initial = MagicMock(context="initial", close=AsyncMock(), clear_handlers=AsyncMock())
    second = MagicMock(context="second", close=AsyncMock(), clear_handlers=AsyncMock())
    sdk = MagicMock(close=AsyncMock(), new_tab=AsyncMock(return_value=second))
    connect = AsyncMock(return_value=(sdk, initial))
    monkeypatch.setattr(browser.shadowdriver, "connect_browser", connect)
    monkeypatch.setattr(browser.shadowdriver, "ensure_browser", AsyncMock(side_effect=AssertionError("launch")))
    monkeypatch.setattr(browser.shadowdriver, "kill", AsyncMock(side_effect=AssertionError("kill")))
    monkeypatch.setattr(browser, "_setup_tab", AsyncMock())
    token = bctl.cdp_url.set("http://localhost:9999")
    try:
        async with browser.browser_session(backend="cdp") as (attached, tab):
            assert tab is initial
            other = await browser.new_tab(attached)
            await browser.close_tab(other)
        connect.assert_awaited_once_with("http://localhost:9999", stealth=False)
        sdk.new_tab.assert_awaited_once_with(apply_stealth=False)
        initial.close.assert_awaited_once()
        second.close.assert_awaited_once()
        sdk.close.assert_awaited_once_with(terminate=False)
    finally:
        bctl.cdp_url.reset(token)
