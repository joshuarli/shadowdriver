import asyncio
import json
import urllib.request
from pathlib import Path

import pytest

import shadowdriver
from conftest import requires_staged_chromium


@requires_staged_chromium
@pytest.mark.asyncio
@pytest.mark.parametrize("endpoint_kind", ["http", "websocket"])
async def test_attach_owns_only_its_tab(endpoint_kind: str, tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    profile = tmp_path / "owner"
    owner, owner_tab = await shadowdriver.ensure_browser(backend="native", profile_dir=profile, persistent=False, stealth=False)
    try:
        port = (profile / "devtools-port").read_text().strip()
        endpoint = f"http://127.0.0.1:{port}"
        if endpoint_kind == "websocket":
            def discover() -> str:
                with urllib.request.urlopen(endpoint + "/json/version") as response:
                    return json.load(response)["webSocketDebuggerUrl"]
            endpoint = await asyncio.to_thread(discover)
        monkeypatch.setenv("SHADOWDRIVER_CHROMIUM_BINARY", str(tmp_path / "missing-chromium"))
        monkeypatch.setenv("SHADOWDRIVER_CACHE_DIR", str(tmp_path / "unused-cache"))
        browser, tab = await shadowdriver.connect_browser(endpoint, stealth=False)
        with pytest.raises(RuntimeError, match="no local profile"):
            _ = browser.profile_dir
        await tab.navigate("about:blank#attached")
        assert await tab.evaluate("location.hash") == "#attached"
        await browser.close(terminate=True)
        assert await owner_tab.evaluate("1 + 1") == 2
        assert not (tmp_path / "unused-cache").exists()
        again, second = await shadowdriver.connect_browser(endpoint, stealth=False)
        assert await second.evaluate("2 + 2") == 4
        await again.close()
    finally:
        await owner.close(terminate=True)


@pytest.mark.asyncio
@pytest.mark.parametrize("endpoint", [
    "http://user:password@token.localhost:1/path?secret=query",
    "ws://user:password@token.localhost:1/path?secret=query",
])
async def test_attach_failure_redacts_capability(endpoint: str, capfd: pytest.CaptureFixture[str]) -> None:
    with pytest.raises(shadowdriver.BackendError) as error:
        await shadowdriver.connect_browser(endpoint)
    captured = capfd.readouterr()
    for secret in ("user", "password", "token.localhost", "secret", "query"):
        assert secret not in str(error.value) + captured.out + captured.err


@pytest.mark.asyncio
async def test_cancel_during_discovery_releases_connection() -> None:
    accepted = asyncio.Event()
    release = asyncio.Event()
    disconnected = asyncio.Event()

    async def handle(reader: asyncio.StreamReader, writer: asyncio.StreamWriter) -> None:
        await reader.readuntil(b"\r\n\r\n")
        accepted.set()
        await release.wait()
        writer.close()
        await writer.wait_closed()
        disconnected.set()

    server = await asyncio.start_server(handle, "127.0.0.1", 0)
    port = server.sockets[0].getsockname()[1]
    try:
        task = asyncio.create_task(shadowdriver.connect_browser(f"http://127.0.0.1:{port}"))
        await asyncio.wait_for(accepted.wait(), 5)
        task.cancel()
        with pytest.raises(asyncio.CancelledError):
            await task
        release.set()
        await asyncio.wait_for(disconnected.wait(), 5)
    finally:
        release.set()
        server.close()
        await server.wait_closed()


@requires_staged_chromium
@pytest.mark.asyncio
async def test_cancel_after_target_creation_closes_owned_target(tmp_path: Path) -> None:
    profile = tmp_path / "owner"
    owner, owner_tab = await shadowdriver.ensure_browser(backend="native", profile_dir=profile, persistent=False, stealth=False)
    created = asyncio.Event()
    release = asyncio.Event()
    closed = asyncio.Event()
    handlers: set[asyncio.Task[None]] = set()
    try:
        port = int((profile / "devtools-port").read_text().strip())
        def discover() -> str:
            with urllib.request.urlopen(f"http://127.0.0.1:{port}/json/version") as response:
                return json.load(response)["webSocketDebuggerUrl"]
        ws_url = await asyncio.to_thread(discover)
        ws_path = "/" + ws_url.split("/", 3)[3]

        async def frame(reader: asyncio.StreamReader) -> tuple[bytes, dict | None]:
            header = await reader.readexactly(2)
            length = header[1] & 127
            if length == 126:
                extra = await reader.readexactly(2)
                length = int.from_bytes(extra, "big")
                header += extra
            elif length == 127:
                extra = await reader.readexactly(8)
                length = int.from_bytes(extra, "big")
                header += extra
            mask = await reader.readexactly(4) if header[1] & 128 else b""
            body = await reader.readexactly(length)
            payload = bytes(byte ^ mask[i % 4] for i, byte in enumerate(body)) if mask else body
            message = json.loads(payload) if header[0] & 15 == 1 else None
            return header + mask + body, message

        async def handle(client_reader: asyncio.StreamReader, client_writer: asyncio.StreamWriter) -> None:
            upstream_reader, upstream_writer = await asyncio.open_connection("127.0.0.1", port)
            create_id = None
            close_id = None
            try:
                upstream_writer.write(await client_reader.readuntil(b"\r\n\r\n"))
                await upstream_writer.drain()
                client_writer.write(await upstream_reader.readuntil(b"\r\n\r\n"))
                await client_writer.drain()

                async def to_browser() -> None:
                    nonlocal create_id, close_id
                    while True:
                        data, message = await frame(client_reader)
                        if message and message.get("method") == "Target.createTarget":
                            create_id = message["id"]
                        if message and message.get("method") == "Target.closeTarget":
                            close_id = message["id"]
                        upstream_writer.write(data)
                        await upstream_writer.drain()

                async def to_client() -> None:
                    while True:
                        data, message = await frame(upstream_reader)
                        if message and message.get("id") == create_id and create_id is not None:
                            created.set()
                            await release.wait()
                        client_writer.write(data)
                        await client_writer.drain()
                        if message and message.get("id") == close_id and close_id is not None:
                            closed.set()

                tasks = [asyncio.create_task(to_browser()), asyncio.create_task(to_client())]
                await asyncio.wait(tasks, return_when=asyncio.FIRST_COMPLETED)
                for task in tasks:
                    task.cancel()
                await asyncio.gather(*tasks, return_exceptions=True)
            finally:
                client_writer.close()
                upstream_writer.close()
                await client_writer.wait_closed()
                await upstream_writer.wait_closed()

        def start(reader: asyncio.StreamReader, writer: asyncio.StreamWriter) -> None:
            task = asyncio.create_task(handle(reader, writer))
            handlers.add(task)
            task.add_done_callback(handlers.discard)

        server = await asyncio.start_server(start, "127.0.0.1", 0)
        try:
            proxy_port = server.sockets[0].getsockname()[1]
            task = asyncio.create_task(shadowdriver.connect_browser(f"ws://127.0.0.1:{proxy_port}{ws_path}", stealth=False))
            await asyncio.wait_for(created.wait(), 10)
            task.cancel()
            with pytest.raises(asyncio.CancelledError):
                await task
            release.set()
            await asyncio.wait_for(closed.wait(), 10)
            assert await owner_tab.evaluate("6 * 7") == 42
        finally:
            release.set()
            server.close()
            await server.wait_closed()
            if handlers:
                await asyncio.wait_for(asyncio.gather(*handlers), 10)
    finally:
        await owner.close(terminate=True)
