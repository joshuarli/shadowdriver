"""Transient browser-cookie bridge for explicitly authenticated grab crawls.

Chromium remains the authority for login state. Assets already collected through
CDP need no special handling; this bridge only supplies a browser-matched Cookie
header when the separate HTTP downloader has to fetch a same-host resource.
Never write cookie values into logs, crawl evidence, or the mirror.
"""

from __future__ import annotations

import asyncio
import json
import logging
import time
from collections.abc import Awaitable
from typing import Protocol
from urllib.parse import urlsplit

_log = logging.getLogger(__name__)


class CookiePool(Protocol):
    def cookies_json(self) -> Awaitable[str]: ...


class BrowserCookieSource:
    """Short-lived Chromium cookie snapshots, shared across one crawl batch."""

    __slots__ = ("_cookies", "_lock", "_pool", "_refresh_after", "_refresh_seconds")

    def __init__(self, pool: CookiePool, *, refresh_seconds: float = 60.0) -> None:
        self._pool = pool
        self._lock = asyncio.Lock()
        self._cookies: list[dict[str, object]] = []
        self._refresh_after = 0.0
        self._refresh_seconds = refresh_seconds

    async def _snapshot(self) -> list[dict[str, object]]:
        if time.monotonic() < self._refresh_after:
            return self._cookies
        async with self._lock:
            now = time.monotonic()
            if now >= self._refresh_after:
                try:
                    raw = json.loads(await self._pool.cookies_json())
                    if not isinstance(raw, list) or not all(isinstance(item, dict) for item in raw):
                        raise ValueError("unexpected Chromium cookie response")
                    self._cookies = raw
                    self._refresh_after = now + self._refresh_seconds
                except Exception as error:
                    # A failed CDP read must not prevent an otherwise public
                    # HTTP fallback. Retry soon, but do not log cookie data.
                    _log.debug("Chromium cookie snapshot unavailable (%s)", type(error).__name__)
                    self._refresh_after = now + min(self._refresh_seconds, 5.0)
        return self._cookies

    async def header_for(self, url: str, seed_host: str) -> str | None:
        """Return cookies only for the exact seed host, never third-party CDNs.

        Domain/path, Secure and expiration constraints are enforced locally.
        Partitioned cookies are deliberately excluded: replaying those from an
        HTTP client would not preserve their browser partition semantics.
        """
        parsed = urlsplit(url)
        host = parsed.hostname
        if parsed.scheme not in {"http", "https"} or host is None or host != seed_host.lower():
            return None
        path = parsed.path or "/"
        now = time.time()
        selected: list[tuple[int, str]] = []
        for item in await self._snapshot():
            name, value, domain = item.get("name"), item.get("value"), item.get("domain")
            if not isinstance(name, str) or not isinstance(value, str) or not isinstance(domain, str) or not name:
                continue
            if item.get("partitionKey") is not None or item.get("partitionKeyOpaque"):
                continue
            if item.get("secure") and parsed.scheme != "https":
                continue
            cookie_domain = domain.lower().lstrip(".")
            if domain.startswith("."):
                if host != cookie_domain and not host.endswith("." + cookie_domain):
                    continue
            elif host != cookie_domain:
                continue
            cookie_path = item.get("path", "/")
            if not isinstance(cookie_path, str) or not cookie_path.startswith("/"):
                continue
            if not path.startswith(cookie_path):
                continue
            if len(path) > len(cookie_path) and not cookie_path.endswith("/") and path[len(cookie_path)] != "/":
                continue
            expires = item.get("expires", -1)
            if isinstance(expires, (float, int)) and expires != -1 and expires <= now:
                continue
            if "=" in name or any(ord(char) <= 32 or ord(char) >= 127 or char == ";" for char in name):
                continue
            if any(ord(char) < 32 or ord(char) == 127 or char == ";" for char in value):
                continue
            selected.append((len(cookie_path), f"{name}={value}"))
        # More specific paths precede broader cookies with the same name.
        selected.sort(key=lambda entry: -entry[0])
        return "; ".join(value for _, value in selected) or None
