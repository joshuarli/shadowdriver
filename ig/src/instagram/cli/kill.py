from __future__ import annotations

from instagram import bctl
from instagram.browser import _kill as _shadowdriver_kill


async def _kill() -> None:
    if bctl.backend.get() == bctl.Backend.BCTL:
        await bctl.command("down", bctl.SESSION, "--json")
        print(f"browser stopped ({bctl.SESSION})")
    else:
        await _shadowdriver_kill()
