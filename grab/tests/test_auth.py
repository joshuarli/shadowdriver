"""Offline contracts for the opt-in browser authentication bridge."""

from __future__ import annotations

import json
import time

from support.fixture_server import FixtureServer, Response

from grab.asset.download import Downloader
from grab.auth import BrowserCookieSource
from grab.cli import ParseEnvironment, Run, parse_config_from_with_env
from grab.urlx import Url


class FakeCookiePool:
    def __init__(self, cookies: list[dict[str, object]]) -> None:
        self.cookies = cookies
        self.reads = 0

    async def cookies_json(self) -> str:
        self.reads += 1
        return json.dumps(self.cookies)


def cookie(name: str, value: str, **extra: object) -> dict[str, object]:
    return {
        "name": name,
        "value": value,
        "domain": "example.test",
        "path": "/",
        "expires": -1,
        "secure": False,
        **extra,
    }


async def test_cookie_matching_and_no_cross_host_leaks() -> None:
    pool = FakeCookiePool([
        cookie("session", "ok", httpOnly=True),
        cookie("path", "deep", path="/private"),
        cookie("expired", "bad", expires=time.time() - 1),
        cookie("secure", "yes", secure=True),
        cookie("partitioned", "bad", partitionKey={"topLevelSite": "https://example.test"}),
        cookie("invalid", "new\nline"),
        cookie("other", "bad", domain="other.test"),
    ])
    auth = BrowserCookieSource(pool)

    assert await auth.header_for("https://elsewhere.test/private/file.css", "example.test") is None
    assert pool.reads == 0
    assert await auth.header_for("https://example.test/private/file.css", "example.test") == (
        "path=deep; session=ok; secure=yes"
    )
    assert await auth.header_for("http://example.test/private/file.css", "example.test") == (
        "path=deep; session=ok"
    )
    assert await auth.header_for("https://example.test/private-elsewhere", "example.test") == (
        "session=ok; secure=yes"
    )
    assert pool.reads == 1


async def test_cookie_snapshot_refreshes_when_requested() -> None:
    pool = FakeCookiePool([cookie("session", "first")])
    auth = BrowserCookieSource(pool, refresh_seconds=0)
    assert await auth.header_for("https://example.test/a", "example.test") == "session=first"
    pool.cookies = [cookie("session", "second")]
    assert await auth.header_for("https://example.test/a", "example.test") == "session=second"
    assert pool.reads == 2


async def test_downloader_http_fallback_uses_browser_cookie() -> None:
    server = await FixtureServer({"/asset.css": Response(body=b"body { color: red; }")}).start()
    try:
        pool = FakeCookiePool([cookie("session", "ok", domain="127.0.0.1")])
        auth = BrowserCookieSource(pool)
        async with Downloader(
            "grab-test",
            timeout=5,
            max_bytes=0,
            min_bytes=0,
            ban_threshold=0,
            max_per_host=2,
            http_only=True,
            auth_cookies=auth,
            auth_host="127.0.0.1",
        ) as downloader:
            await downloader.get(Url.parse(server.url("/asset.css")), server.url("/"))
        assert server.requests[0].header("cookie") == "session=ok"
    finally:
        await server.aclose()


def test_interactive_flag_forces_headed_browser() -> None:
    parsed = parse_config_from_with_env(
        ["--interactive", "--single", "https://example.test"],
        ParseEnvironment(grab_home="/tmp/grab-test", home="/tmp"),
    )
    assert isinstance(parsed, Run)
    assert parsed.browser.interactive is True
    assert parsed.cfg.headless is False
