"""Session-level test teardown — ensures no browser processes leak.

After all tests finish, walks the cache directories for tracking files
written by shadowdriver-managed browsers and terminates each one.  This
is deterministic: every browser shadowdriver launches writes a tracking
file.  No heuristic `ps` scanning needed.

Tests create a temporary SHADOWDRIVER_CACHE_DIR when one is not supplied,
so cleanup never touches the user's real cache.
"""

import os
import subprocess
import tempfile
from pathlib import Path

import pytest

requires_staged_chromium = pytest.mark.skipif(
    "SHADOWDRIVER_CHROMIUM_BINARY" not in os.environ,
    reason="requires SHADOWDRIVER_CHROMIUM_BINARY pointing to a staged Chromium executable",
)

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
