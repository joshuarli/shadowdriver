from __future__ import annotations

from contextlib import asynccontextmanager

import pytest

import instagram.cli as cli
from instagram import profile_scan
from instagram.cli import update as update_cli
from instagram.db import init_db
from instagram.errors import InstagramHttpError, RateLimitError
from instagram.profile_timeline import ProfileTimelineUnavailableError


def test_run_reports_rate_limit_and_exits_nonzero(monkeypatch, capsys):
    def fail(main):
        main.close()
        raise RateLimitError("Db706nYIUZk", retry_after=120)

    monkeypatch.setattr(cli.uvloop, "run", fail)

    with pytest.raises(SystemExit) as exc_info:
        cli.run()

    assert exc_info.value.code == 1
    assert "rate-limited fetching Db706nYIUZk (retry after 2.0 minutes)" in capsys.readouterr().err


@pytest.mark.asyncio
async def test_scan_profiles_stops_after_http_429(monkeypatch):
    db = init_db(":memory:")
    scanned = []

    @asynccontextmanager
    async def browser_session(**_kwargs):
        yield object(), object()

    async def scan_one(_tab, username, _db, **_kwargs):
        scanned.append(username)
        raise InstagramHttpError(
            "profile feed HTTP 429",
            status=429,
            retry_after=120,
            url="https://www.instagram.com/api/v1/feed/user/alice/username/",
        )

    monkeypatch.setattr(profile_scan, "browser_session", browser_session)
    monkeypatch.setattr(profile_scan, "_scan_profile_in_tab", scan_one)

    with pytest.raises(RateLimitError) as exc_info:
        await profile_scan.scan_profiles(["alice", "bob"], db)

    assert exc_info.value.retry_after == 120
    assert scanned == ["alice"]
    db.close()


@pytest.mark.asyncio
async def test_profile_timeline_429_does_not_fall_back_to_grid(monkeypatch):
    db = init_db(":memory:")

    class Tab:
        async def activate(self):
            pass

    async def unavailable(*_args, **_kwargs):
        raise ProfileTimelineUnavailableError(
            "profile timeline HTTP 429",
            status=429,
            retry_after=120,
            url="https://www.instagram.com/api/v1/feed/user/alice/username/",
        )

    monkeypatch.setattr(profile_scan, "_scan_profile_timeline", unavailable)

    with pytest.raises(RateLimitError) as exc_info:
        await profile_scan._scan_profile_in_tab(
            Tab(),
            "alice",
            db,
            max_scrolls=None,
            stop_at_known=True,
            saved=False,
        )

    assert exc_info.value.retry_after == 120
    assert exc_info.value.url.endswith("alice/username/")
    db.close()


@pytest.mark.asyncio
async def test_update_does_not_start_downloads_after_scan_429(monkeypatch):
    calls = []

    async def scan(_urls, **kwargs):
        calls.append(("scan", kwargs["saved"]))
        raise InstagramHttpError("HTTP 429", status=429, retry_after=120)

    async def get(*_args, **_kwargs):
        calls.append(("get", None))

    monkeypatch.setattr(update_cli, "_scan", scan)
    monkeypatch.setattr(update_cli, "_get", get)

    with pytest.raises(RateLimitError):
        await update_cli._update()

    assert calls == [("scan", False)]
