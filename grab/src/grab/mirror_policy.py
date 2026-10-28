"""Generic JavaScript-free mirror policy.

Port of ``src/mirror_policy.rs``. These transformations are deliberately owned
by grab: their purpose is to keep a saved document useful after the HTML
rewrite removes page scripts. They run through shadowdriver's typed hook
mechanism, but are neither browser-capture behaviour nor site-specific policy.

The hook source lives in ``grab/data/offline_reveal.js`` so the Python package
stays self-contained once the Rust sources are removed.
"""

from __future__ import annotations

from pathlib import Path

HOOK_ID = "grab.offline-reveal-static-components"

_REVEAL_JS = Path(__file__).parent / "data" / "offline_reveal.js"

_source_cache: str | None = None


def offline_reveal_source() -> str:
    """The JavaScript body of the offline-reveal hook."""
    global _source_cache
    if _source_cache is None:
        _source_cache = _REVEAL_JS.read_text(encoding="utf-8")
    return _source_cache


def offline_reveal_hook():
    """The deterministic hook that exposes content-bearing reveal states and
    staticizes recognized runtime carousels for JavaScript-free output.

    Returns a ``shadowdriver.ScriptHook``: phase ``BEFORE_CAPTURE``, and
    ``FAIL_RENDER`` because a document that still hides its content is not a
    usable offline capture.
    """
    from shadowdriver import HookFailurePolicy, HookPhase, ScriptHook

    return ScriptHook(
        id=HOOK_ID,
        phase=HookPhase.BEFORE_CAPTURE,
        source=offline_reveal_source(),
        failure_policy=HookFailurePolicy.FAIL_RENDER,
    )
