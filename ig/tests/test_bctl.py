import asyncio
import json
import os
import sys
from pathlib import Path
from unittest.mock import AsyncMock, MagicMock

import pytest

from instagram import bctl, browser
from instagram.cli import _build_parser
from instagram.cli.doctor import _doctor
from instagram.cli.kill import _kill
from instagram.cli.login import _login


@pytest.fixture
def fake_bctl(tmp_path, monkeypatch):
    log = tmp_path / "calls"
    executable = tmp_path / "bctl"
    executable.write_text('''#!/usr/bin/env python3
import json, os, signal, sys, time
args = sys.argv[1:]
with open(os.environ["BCTL_TEST_LOG"], "a") as f:
    f.write(json.dumps(args) + "\\n")
if args[:2] == ["profile", "login"] and os.environ.get("BCTL_TEST_WAIT"):
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(0))
    print("ready", flush=True)
    while True: time.sleep(1)
elif args[:2] == ["profile", "login"] and os.environ.get("BCTL_TEST_READ"):
    line = sys.stdin.readline()
    with open(os.environ["BCTL_TEST_LOG"], "a") as f:
        f.write(json.dumps(["input", line]) + "\\n")
elif args[0] == "cdp-url":
    print(json.dumps({"url": "ws://secret.localhost/capability"}))
elif args[0] == "inspect":
    print("guest session")
''')
    executable.chmod(0o755)
    monkeypatch.setenv("PATH", str(tmp_path) + os.pathsep + os.environ["PATH"])
    monkeypatch.setenv("BCTL_TEST_LOG", str(log))
    token = bctl.backend.set(bctl.Backend.BCTL)
    yield log
    bctl.backend.reset(token)


def calls(path):
    return [json.loads(line) for line in path.read_text().splitlines()]


@pytest.mark.asyncio
async def test_attaches_and_revokes_only_its_capability(fake_bctl, monkeypatch):
    tab = MagicMock(context="guest")
    tab.close = AsyncMock()
    tab.clear_handlers = AsyncMock()
    tab.clear_viewport = AsyncMock()
    sdk_browser = MagicMock()
    sdk_browser.close = AsyncMock()
    connect = AsyncMock(return_value=(sdk_browser, tab))
    monkeypatch.setattr(browser.shadowdriver, "connect_browser", connect)
    monkeypatch.setattr(browser, "_setup_tab", AsyncMock())
    monkeypatch.setattr(browser.shadowdriver, "ensure_ublock_origin", AsyncMock(side_effect=AssertionError))
    async with browser.browser_session(headless=False) as (attached, _):
        assert attached is not sdk_browser
    connect.assert_awaited_once_with(
        "ws://secret.localhost/capability", stealth=False,
        instrumentation=browser.shadowdriver.BrowserInstrumentation.PASSIVE,
    )
    tab.clear_viewport.assert_awaited_once()
    tab.close.assert_awaited_once()
    sdk_browser.close.assert_awaited_once_with()
    assert calls(fake_bctl) == [
        ["up", "shadowdriver-ig", "--profile", "shadowdriver-ig", "--headed", "--json"],
        ["serve", "--open", "--json"],
        ["cdp-url", "shadowdriver-ig", "--json"],
        ["cdp-revoke", "shadowdriver-ig", "--url", "ws://secret.localhost/capability", "--json"],
    ]


@pytest.mark.asyncio
async def test_attach_failure_revokes_without_stopping_session(fake_bctl, monkeypatch):
    monkeypatch.setattr(browser.shadowdriver, "connect_browser", AsyncMock(side_effect=RuntimeError("attach failed")))
    with pytest.raises(RuntimeError, match="attach failed"):
        await browser.ensure_browser()
    assert [c[0] for c in calls(fake_bctl)] == ["up", "cdp-url", "cdp-revoke"]


@pytest.mark.asyncio
async def test_login_doctor_and_kill_use_guest(fake_bctl, monkeypatch, capsys):
    monkeypatch.setattr(browser.shadowdriver, "default_profile_dir", AsyncMock(side_effect=AssertionError))
    await _login()
    await _doctor()
    await _kill()
    assert calls(fake_bctl) == [
        ["profile", "login", "shadowdriver-ig", "--url", "https://www.instagram.com/", "--wait"],
        ["inspect", "shadowdriver-ig"], ["down", "shadowdriver-ig", "--json"],
    ]
    assert "guest profile: shadowdriver-ig" in capsys.readouterr().out


@pytest.mark.asyncio
async def test_login_cancellation_reaps_child(fake_bctl, monkeypatch, capfd):
    monkeypatch.setenv("BCTL_TEST_WAIT", "1")
    task = asyncio.create_task(_login())
    for _ in range(100):
        if fake_bctl.exists():
            await asyncio.sleep(0.05)
            break
        await asyncio.sleep(0.01)
    task.cancel()
    with pytest.raises(asyncio.CancelledError):
        await task
    assert calls(fake_bctl)[0][:2] == ["profile", "login"]


def test_backend_parser_and_extension_policy():
    parser = _build_parser()
    assert parser.parse_args(["login"]).backend == bctl.Backend.BCTL
    assert parser.parse_args(["--backend", "native", "login"]).backend == bctl.Backend.NATIVE
    for extensions, ublock in [([Path("ext")], True), (None, False)]:
        with pytest.raises(bctl.BctlError, match="backend native"):
            bctl.validate_extensions(extensions, ublock)


@pytest.mark.asyncio
async def test_two_contexts_revoke_independently(fake_bctl, monkeypatch):
    tab = MagicMock(context="guest")
    tab.close = AsyncMock()
    tab.clear_handlers = AsyncMock()
    tab.clear_viewport = AsyncMock()
    sdk_browser = MagicMock(close=AsyncMock())
    monkeypatch.setattr(browser.shadowdriver, "connect_browser", AsyncMock(return_value=(sdk_browser, tab)))
    monkeypatch.setattr(browser, "_setup_tab", AsyncMock())
    async with browser.browser_session():
        async with browser.browser_session():
            pass
        assert [c[0] for c in calls(fake_bctl)].count("cdp-revoke") == 1
    assert [c[0] for c in calls(fake_bctl)] == ["up", "cdp-url", "up", "cdp-url", "cdp-revoke", "cdp-revoke"]


@pytest.mark.asyncio
async def test_native_library_selection_uses_host_profile(fake_bctl, monkeypatch):
    tab, sdk_browser = MagicMock(), MagicMock()
    native = AsyncMock(return_value=(sdk_browser, tab))
    monkeypatch.setattr(browser, "_ensure_native_browser", native)
    monkeypatch.setattr(browser, "_setup_tab", AsyncMock())
    assert await browser.ensure_browser(ublock=False, backend="native") == (sdk_browser, tab)
    native.assert_awaited_once_with(True, None, False)
    assert not fake_bctl.exists()


@pytest.mark.asyncio
async def test_missing_bctl_has_setup_guidance(fake_bctl, monkeypatch):
    monkeypatch.setenv("PATH", str(fake_bctl.parent / "missing"))
    with pytest.raises(bctl.BctlError, match="make setup"):
        await bctl.command("status")


@pytest.mark.asyncio
async def test_cli_routes_selected_backend(fake_bctl, monkeypatch):
    import instagram.cli as cli

    observed = []
    async def login(**kwargs):
        observed.append(bctl.backend.get())
    monkeypatch.setattr(cli, "_login", login)
    monkeypatch.setattr("sys.argv", ["ig", "login"])
    await cli.main()
    monkeypatch.setattr("sys.argv", ["ig", "--backend", "native", "login"])
    await cli.main()
    assert observed == [bctl.Backend.BCTL, bctl.Backend.NATIVE]


@pytest.mark.asyncio
@pytest.mark.parametrize("input_data", [b"\n", b""])
async def test_login_passes_enter_and_eof_to_bctl(fake_bctl, monkeypatch, input_data):
    monkeypatch.setenv("BCTL_TEST_READ", "1")
    process = await asyncio.create_subprocess_exec(
        sys.executable, "-c", "import asyncio; from instagram.cli.login import _login; asyncio.run(_login())",
        stdin=asyncio.subprocess.PIPE, stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.PIPE,
    )
    _, stderr = await asyncio.wait_for(process.communicate(input_data), 5)
    assert process.returncode == 0, stderr.decode()
    assert calls(fake_bctl)[1] == ["input", input_data.decode()]


@pytest.mark.asyncio
async def test_bctl_new_tab_restores_native_viewport(monkeypatch):
    tab = MagicMock(context="guest", clear_viewport=AsyncMock())
    sdk_browser = MagicMock(new_tab=AsyncMock(return_value=tab))
    attached = bctl.AttachedBrowser(sdk_browser, "capability")
    monkeypatch.setattr(browser, "_setup_tab", AsyncMock())
    assert await browser.new_tab(attached) is tab
    tab.clear_viewport.assert_awaited_once()
