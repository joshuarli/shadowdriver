"""Batch planning and preflight, ported from ``coordinator::tests``.

These are the only coordinator behaviours that can be asserted without a
browser: the checked aggregate totals, the output-directory collision rule, and
the ordering guarantee that preflight validates every site *before* ``--force``
removes anything.
"""

from __future__ import annotations

import dataclasses
from pathlib import Path

import pytest

from grab import urlx
from grab.cli import BrowserFlags
from grab.config import Config
from grab.coordinator import (
    AggregateConcurrency,
    BatchPlan,
    CoordinatorError,
    is_helium_binary,
    preserve_native_extensions,
)


def cfg(**overrides: object) -> Config:
    return dataclasses.replace(Config(), **overrides)


def seeds(values: list[str]) -> list[urlx.Url]:
    return [urlx.parse_seed(value, True, True, False) for value in values]


def test_helium_binary_uses_browser_owned_extensions() -> None:
    assert is_helium_binary(Path("/Applications/Helium.app/Contents/MacOS/Helium"))
    assert is_helium_binary(Path("/tmp/helium"))
    assert not is_helium_binary(Path("/Applications/Chromium.app/Contents/MacOS/Chromium"))
    assert not is_helium_binary(None)

    assert preserve_native_extensions(
        BrowserFlags(binary=Path("/Applications/Helium.app/Contents/MacOS/Helium"))
    )
    assert not preserve_native_extensions(
        BrowserFlags(
            binary=Path("/Applications/Helium.app/Contents/MacOS/Helium"),
            ublock=False,
        )
    )
    assert not preserve_native_extensions(
        BrowserFlags(preserve_native_extensions=True, ublock=False)
    )
    assert not preserve_native_extensions(BrowserFlags(binary=Path("/tmp/chromium")))
    assert preserve_native_extensions(BrowserFlags(preserve_native_extensions=True))


def test_plans_checked_per_website_totals_in_input_order() -> None:
    plan = BatchPlan.build(
        seeds(["a.example", "b.example", "c.example"]),
        cfg(workers=7, browser_pages=7, asset_workers=28),
    )

    assert plan.totals == AggregateConcurrency(page_workers=21, browser_pages=21, asset_workers=84)
    assert [site.seed.host for site in plan.sites] == ["a.example", "b.example", "c.example"]
    assert all(
        site.cfg.workers == 7 and site.cfg.browser_pages == 7 and site.cfg.asset_workers == 28
        for site in plan.sites
    )
    assert [site.input_index for site in plan.sites] == [0, 1, 2]


def test_explicit_worker_overrides_remain_per_website() -> None:
    plan = BatchPlan.build(
        seeds(["a.example", "b.example"]),
        cfg(workers=16, browser_pages=4, asset_workers=9),
    )

    assert plan.totals == AggregateConcurrency(page_workers=32, browser_pages=8, asset_workers=18)
    assert all(
        site.cfg.workers == 16 and site.cfg.browser_pages == 4 and site.cfg.asset_workers == 9
        for site in plan.sites
    )


def test_rejects_an_empty_seed_list() -> None:
    with pytest.raises(CoordinatorError, match="at least one WEBSITE is required"):
        BatchPlan.build([], cfg())


def test_rejects_overflow_and_output_collisions() -> None:
    with pytest.raises(CoordinatorError, match="overflow"):
        BatchPlan.build(seeds(["a.example", "b.example"]), cfg(workers=2**64 - 1))

    # Two seeds that canonicalize to the same host directory cannot run
    # together: www collapse plus a different path still lands in one mirror.
    with pytest.raises(CoordinatorError, match="same output directory"):
        BatchPlan.build(seeds(["https://example.com/a", "http://www.example.com/b"]), cfg())


def test_update_preflight_lists_every_missing_state_database(tmp_path: Path) -> None:
    plan = BatchPlan.build(
        seeds(["a.example", "b.example"]),
        cfg(update=True, out_dir=tmp_path / "mirrors"),
    )

    with pytest.raises(CoordinatorError) as raised:
        plan.preflight()

    message = str(raised.value)
    assert "a.example" in message
    assert "b.example" in message
    assert "state.db" in message


def test_force_preflight_removes_only_noncolliding_planned_roots(tmp_path: Path) -> None:
    marker = tmp_path / "mirrors" / "example.com" / "sentinel"
    marker.parent.mkdir(parents=True)
    marker.write_text("stale")

    plan = BatchPlan.build(seeds(["example.com"]), cfg(out_dir=tmp_path / "mirrors", force=True))
    plan.preflight()

    assert not marker.exists()


def test_collision_prevents_force_preflight_from_touching_output(tmp_path: Path) -> None:
    marker = tmp_path / "mirrors" / "example.com" / "sentinel"
    marker.parent.mkdir(parents=True)
    marker.write_text("keep")

    # The collision is detected during build, so preflight never runs and the
    # existing tree survives a --force invocation.
    with pytest.raises(CoordinatorError, match="same output directory"):
        BatchPlan.build(
            seeds(["https://example.com/a", "http://www.example.com/b"]),
            cfg(out_dir=tmp_path / "mirrors", force=True),
        )

    assert marker.exists()


def test_preflight_creates_the_output_root_when_absent(tmp_path: Path) -> None:
    root = tmp_path / "mirrors"
    plan = BatchPlan.build(seeds(["example.com"]), cfg(out_dir=root))

    plan.preflight()

    assert root.is_dir()


def test_preflight_rejects_an_output_root_that_is_a_file(tmp_path: Path) -> None:
    root = tmp_path / "mirrors"
    root.write_text("not a directory")
    plan = BatchPlan.build(seeds(["example.com"]), cfg(out_dir=root))

    with pytest.raises(CoordinatorError, match="exists but is not a directory"):
        plan.preflight()


def test_update_preflight_passes_when_every_state_database_exists(tmp_path: Path) -> None:
    root = tmp_path / "mirrors"
    for host in ("a.example", "b.example"):
        state = root / host / "_grab"
        state.mkdir(parents=True)
        (state / "state.db").write_bytes(b"")

    plan = BatchPlan.build(seeds(["a.example", "b.example"]), cfg(update=True, out_dir=root))
    plan.preflight()


def test_force_removal_is_skipped_without_the_flag(tmp_path: Path) -> None:
    marker = tmp_path / "mirrors" / "example.com" / "sentinel"
    marker.parent.mkdir(parents=True)
    marker.write_text("keep")

    plan = BatchPlan.build(seeds(["example.com"]), cfg(out_dir=tmp_path / "mirrors"))
    plan.preflight()

    assert marker.exists()


def test_collision_decisions_use_final_www_canonicalization_setting() -> None:
    """Port of ``main.rs:1089``.

    ``www.example.com`` and ``example.com`` collapse to one mirror directory
    only while ``strip_www`` is on. With ``--no-strip-www`` they are distinct
    hosts and must both be accepted, so the collision decision has to read the
    FINAL canonicalization setting rather than the flags as parsed.
    """
    with pytest.raises(CoordinatorError, match="same output directory"):
        BatchPlan.build(seeds(["https://example.com/a", "http://www.example.com/b"]), cfg())

    # Seeds are canonicalized with the FINAL setting, so parse them the same
    # way the CLI does once all options have been read.
    unstripped = [
        urlx.parse_seed(value, True, False, False)
        for value in ("https://example.com/a", "http://www.example.com/b")
    ]
    plan = BatchPlan.build(unstripped, cfg(strip_www=False))
    assert [site.out_root.name for site in plan.sites] == ["example.com", "www.example.com"]


@pytest.mark.asyncio
@pytest.mark.parametrize(("flags", "config", "option"), [
    (BrowserFlags(interactive=True), {}, "--interactive"),
    (BrowserFlags(extensions=[Path("/host/extension")]), {}, "--extension"),
    (BrowserFlags(profile_root=Path("/host/profile")), {}, "--profile-root"),
    (BrowserFlags(preserve_native_extensions=True), {}, "--preserve-native-extensions"),
    (BrowserFlags(ublock=False), {}, "--no-ublock"),
    (BrowserFlags(), {"http_only": True}, "--http-only"),
])
async def test_bctl_rejects_host_only_flags_before_start(monkeypatch, flags, config, option):
    from grab.coordinator import run

    monkeypatch.delenv("SHADOWDRIVER_CHROMIUM_BINARY", raising=False)
    plan = BatchPlan.build(seeds(["example.com"]), cfg(**config))
    with pytest.raises(CoordinatorError) as error:
        await run(plan, flags, quiet=True)
    assert option in str(error.value)
    assert "SHADOWDRIVER_CHROMIUM_BINARY" in str(error.value)


@pytest.mark.asyncio
async def test_bctl_rejects_renderer_process_limit(monkeypatch):
    from grab.coordinator import run

    monkeypatch.delenv("SHADOWDRIVER_CHROMIUM_BINARY", raising=False)
    monkeypatch.setenv("SHADOWDRIVER_RENDERER_PROCESS_LIMIT", "2")
    plan = BatchPlan.build(seeds(["example.com"]), cfg())
    with pytest.raises(CoordinatorError, match="SHADOWDRIVER_RENDERER_PROCESS_LIMIT"):
        await run(plan, BrowserFlags(), quiet=True)


@pytest.mark.asyncio
async def test_verification_options_select_the_backend(monkeypatch):
    from grab.verify import verification_browser_options

    monkeypatch.delenv("SHADOWDRIVER_CHROMIUM_BINARY", raising=False)
    bctl = await verification_browser_options(Path("/host/profile"))
    assert bctl.backend.backend == "bctl"
    assert str(bctl.backend.binary) in ("", ".")
    assert str(bctl.backend.profile_dir) in ("", ".")
    assert bctl.common.http_only is False

    monkeypatch.setenv("SHADOWDRIVER_CHROMIUM_BINARY", "/host/chromium")
    native = await verification_browser_options(Path("/host/profile"))
    assert native.backend.backend == "native"
    assert str(native.backend.binary) == "/host/chromium"
    assert str(native.backend.profile_dir) == "/host/profile"
    assert native.common.http_only is True
