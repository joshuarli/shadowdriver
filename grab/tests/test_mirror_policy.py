"""The single built-in grab hook, ported from ``mirror_policy::tests``."""

from __future__ import annotations

from grab import mirror_policy


def test_reveal_source_is_packaged_and_nonempty() -> None:
    source = mirror_policy.offline_reveal_source()
    assert source.strip()
    assert "data-grab-reveal-finalized" in source
    assert "data-grab-static-carousel" in source


def test_offline_reveal_hook_is_named_and_capture_bound() -> None:
    from shadowdriver import HookFailurePolicy, HookPhase

    hook = mirror_policy.offline_reveal_hook()

    assert hook.id == "grab.offline-reveal-static-components"
    assert hook.phase is HookPhase.BEFORE_CAPTURE
    assert hook.failure_policy is HookFailurePolicy.FAIL_RENDER
    assert "data-grab-reveal-finalized" in hook.source
    assert "data-grab-static-carousel" in hook.source
