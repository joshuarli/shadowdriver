from __future__ import annotations

import asyncio
import json
import logging
from contextvars import ContextVar
from enum import StrEnum


class Backend(StrEnum):
    BCTL = "bctl"
    NATIVE = "native"
    CDP = "cdp"


backend: ContextVar[Backend] = ContextVar("ig_backend", default=Backend.BCTL)
cdp_url: ContextVar[str] = ContextVar("ig_cdp_url", default="http://127.0.0.1:9222")
SESSION = "shadowdriver-ig"
_logger = logging.getLogger(__name__)


class BctlError(RuntimeError):
    pass


async def command(*args: str, interactive: bool = False, timeout: float = 180) -> str:
    try:
        process = await asyncio.create_subprocess_exec(
            "bctl", *args,
            stdin=None if interactive else asyncio.subprocess.DEVNULL,
            stdout=None if interactive else asyncio.subprocess.PIPE,
            stderr=None if interactive else asyncio.subprocess.PIPE,
        )
    except FileNotFoundError:
        raise BctlError("bctl is unavailable; run make setup from the repository root") from None
    try:
        stdout, _ = await asyncio.wait_for(process.communicate(), timeout)
    except BaseException as exc:
        if process.returncode is None:
            process.terminate()
            try:
                await asyncio.wait_for(process.wait(), 5)
            except TimeoutError:
                process.kill()
                await asyncio.wait_for(process.wait(), 5)
        if isinstance(exc, TimeoutError):
            raise BctlError(f"bctl {args[0]} timed out") from None
        raise
    if process.returncode:
        raise BctlError(
            f"bctl {args[0]} failed (exit {process.returncode}); check bctl status and profile locks. "
            "Stop the session holding the shadowdriver-ig profile before retrying."
        )
    return stdout.decode() if stdout else ""


def validate_extensions(extensions, ublock: bool) -> None:
    if extensions or not ublock:
        raise BctlError(
            "bctl uses the guest profile's extension settings; --extension and --no-ublock "
            "require --backend native. Manage guest extensions in its profile instead."
        )


async def start(*, live: bool) -> str:
    await command("up", SESSION, "--profile", SESSION, "--headed", "--json")
    if live:
        await command("serve", "--open", "--json")
    output = await command("cdp-url", SESSION, "--json")
    try:
        url = json.loads(output)["url"]
        if not isinstance(url, str) or not url:
            raise ValueError
    except (ValueError, KeyError, TypeError):
        raise BctlError("bctl cdp-url returned an invalid response") from None
    return url


async def revoke(url: str) -> None:
    await command("cdp-revoke", SESSION, "--url", url, "--json")


class AttachedBrowser:
    def __init__(self, browser, url: str):
        self._browser = browser
        self._url = url

    def __getattr__(self, name):
        return getattr(self._browser, name)

    async def close(self, *, terminate: bool = False) -> None:
        try:
            await self._browser.close()
        except BaseException:
            try:
                await revoke(self._url)
            except Exception:
                _logger.exception("failed to revoke bctl capability")
            raise
        await revoke(self._url)
