from __future__ import annotations

from instagram.browser import _kill as _shadowdriver_kill


async def _kill() -> None:
    await _shadowdriver_kill()
