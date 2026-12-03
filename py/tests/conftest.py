"""Session-level test teardown — ensures no browser processes leak.

After all tests finish, walks the cache directories for tracking files
written by shadowdriver-managed browsers and terminates each one.  This
is deterministic: every browser shadowdriver launches writes a tracking
file.  No heuristic `ps` scanning needed.

Tests create a temporary SHADOWDRIVER_CACHE_DIR when one is not supplied,
so cleanup never touches the user's real cache.
"""

import asyncio
import os
import subprocess
import tempfile
from pathlib import Path

import pytest

requires_staged_chromium = pytest.mark.skipif(
    "SHADOWDRIVER_CHROMIUM_BINARY" not in os.environ,
    reason="requires SHADOWDRIVER_CHROMIUM_BINARY pointing to a staged Chromium executable",
)


@pytest.hookimpl(hookwrapper=True)
def pytest_runtest_makereport(item, call):
    outcome = yield
    report = outcome.get_result()
    if report.when != "call" or not report.failed:
        return
    tmp_path = item.funcargs.get("tmp_path")
    if tmp_path is None:
        return
    logs = list(tmp_path.rglob("chromium.log"))
    if not logs:
        return

    async def binary_path():
        import shadowdriver

        return await shadowdriver.default_chromium_binary()

    try:
        binary = asyncio.run(binary_path())
    except Exception as error:
        binary = f"unavailable: {error}"
    details = [f"resolved Chromium binary: {binary}"]
    for log in logs:
        pid_path = log.parent / "browser-pid"
        try:
            pid = int(pid_path.read_text().strip())
            status = subprocess.run(
                ["ps", "-p", str(pid), "-o", "pid=,stat=,args="],
                capture_output=True,
                text=True,
                timeout=2,
                check=False,
            )
            process_status = status.stdout.strip() or f"pid {pid} is no longer present"
        except (OSError, ValueError, subprocess.TimeoutExpired) as error:
            process_status = f"unavailable: {error}"
        try:
            with log.open("rb") as stream:
                stderr = stream.read(8192).decode("utf-8", errors="replace")
        except OSError as error:
            stderr = f"unavailable: {error}"
        details.append(f"profile: {log.parent}\nprocess: {process_status}\nchromium.log (first 8192 bytes):\n{stderr}")
    report.sections.append(("Chromium startup diagnostics", "\n".join(details)))


_test_cache = None
if "SHADOWDRIVER_CACHE_DIR" not in os.environ:
    _test_cache = tempfile.TemporaryDirectory(prefix="shadowdriver-pytest-")
    os.environ["SHADOWDRIVER_CACHE_DIR"] = _test_cache.name


def _managed_profile_dirs() -> list[Path]:
    import os as _os

    dirs: list[Path] = []
    env = _os.environ.get("SHADOWDRIVER_CACHE_DIR")
    if env:
        _walk(Path(env), depth=3, out=dirs)
        return dirs
    home = Path.home()
    for root in [
        home / ".cache" / "shadowdriver",
        home / ".cache" / "grab",
    ]:
        _walk(root, depth=3, out=dirs)
    return dirs


def _walk(root: Path, depth: int, out: list[Path]) -> None:
    if depth <= 0 or not root.is_dir():
        return
    if (root / "browser-pid").exists() or (root / "devtools-port").exists():
        out.append(root)
        return
    try:
        for entry in root.iterdir():
            if entry.is_dir():
                _walk(entry, depth - 1, out)
    except OSError:
        pass


def _pid_alive(pid: int) -> bool:
    """Check whether a PID is still alive (signal 0 probe)."""
    try:
        os.kill(pid, 0)
        return True
    except ProcessLookupError:
        return False
    except Exception:
        return True  # assume alive on unexpected error


def _kill_process_group(leader_pid: int) -> None:
    try:
        subprocess.run(["/bin/kill", "-TERM", "--", f"-{leader_pid}"], timeout=2)
    except Exception:
        pass
    try:
        subprocess.run(["/bin/kill", "-KILL", "--", f"-{leader_pid}"], timeout=2)
    except Exception:
        pass


def _kill_profile_stragglers(profile_dir: Path) -> None:
    """Kill any processes whose command line references profile_dir."""
    data_dir = str(profile_dir.resolve())
    try:
        result = subprocess.run(
            ["ps", "ax", "-o", "pid=,command="],
            capture_output=True,
            text=True,
            timeout=5,
        )
        for line in result.stdout.splitlines():
            if data_dir not in line:
                continue
            parts = line.strip().split(None, 1)
            if not parts:
                continue
            try:
                pid = int(parts[0])
                os.kill(pid, 9)
            except (ValueError, ProcessLookupError):
                continue
    except Exception:
        pass


def _terminate_profile(profile_dir: Path) -> None:
    """Kill the browser for this profile, mirroring Rust terminate_profile_processes."""
    pid_file = profile_dir / "browser-pid"
    pid: int | None = None
    try:
        pid = int(pid_file.read_text().strip())
    except Exception:
        pass

    if pid is not None:
        _kill_process_group(pid)

    _kill_profile_stragglers(profile_dir)

    # Don't clear tracking files if the process survived.
    if pid is not None and _pid_alive(pid):
        return

    pid_file.unlink(missing_ok=True)
    (profile_dir / "devtools-port").unlink(missing_ok=True)


def pytest_sessionfinish(session: pytest.Session, exitstatus: int) -> None:
    for d in _managed_profile_dirs():
        _terminate_profile(d)
    if _test_cache is not None:
        _test_cache.cleanup()
