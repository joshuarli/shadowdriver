from pathlib import Path

import pytest

import shadowdriver


@pytest.mark.asyncio
@pytest.mark.parametrize("options", [
    {"binary": Path("/host/chromium")},
    {"profile_dir": Path("/host/profile")},
    {"extensions": [Path("/host/extension")]},
    {"native_compatibility": shadowdriver.NativeCompatibilityMode.ENABLED},
])
async def test_bctl_rejects_host_launch_options(options):
    with pytest.raises(shadowdriver.BackendError, match="SHADOWDRIVER_CHROMIUM_BINARY"):
        await shadowdriver.ensure_browser(backend="bctl", **options)


@pytest.mark.asyncio
async def test_explicit_native_binary_is_selected():
    with pytest.raises(shadowdriver.BackendError):
        await shadowdriver.ensure_browser(binary="/missing/chromium", persistent=False)


@pytest.mark.asyncio
async def test_bctl_rejects_renderer_process_limit(monkeypatch):
    monkeypatch.setenv("SHADOWDRIVER_RENDERER_PROCESS_LIMIT", "2")
    with pytest.raises(shadowdriver.BackendError, match="SHADOWDRIVER_RENDERER_PROCESS_LIMIT"):
        await shadowdriver.ensure_browser(backend="bctl")


@pytest.mark.asyncio
async def test_missing_bctl_names_the_native_alternative(monkeypatch, tmp_path):
    monkeypatch.setenv("PATH", str(tmp_path))
    monkeypatch.delenv("SHADOWDRIVER_CHROMIUM_BINARY", raising=False)
    with pytest.raises(shadowdriver.BackendError, match="make setup.*SHADOWDRIVER_CHROMIUM_BINARY"):
        await shadowdriver.ensure_browser()


@pytest.mark.asyncio
async def test_unknown_backend_is_rejected():
    with pytest.raises(ValueError, match="backend must be"):
        await shadowdriver.ensure_browser(backend="docker")

