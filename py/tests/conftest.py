"""Session-level test teardown — ensures no browser processes leak.

After all tests finish, walks the cache directories for tracking files
written by shadowdriver-managed browsers and terminates each one.  This
is deterministic: every browser shadowdriver launches writes a tracking
file.  No heuristic `ps` scanning needed.

When SHADOWDRIVER_CACHE_DIR is set, only that directory is scanned so
tests never touch the user's real cache.
"""

import os
import subprocess
from pathlib import Path


def _managed_profile_dirs():
    import os as _os
    dirs = []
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


def _walk(root, depth, out):
    if depth <= 0 or not root.is_dir():
        return
    if (
        (root / "browser-pid").exists()
        or (root / "bidi-port").exists()
        or (root / "devtools-port").exists()
    ):
        out.append(root)
        return
    try:
        for entry in root.iterdir():
            if entry.is_dir():
                _walk(entry, depth - 1, out)
    except OSError:
        pass


def _pid_alive(pid):
    """Check whether a PID is still alive (signal 0 probe)."""
    try:
        os.kill(pid, 0)
        return True
    except ProcessLookupError:
        return False
    except Exception:
        return True  # assume alive on unexpected error


def _kill_process_group(leader_pid):
    try:
        subprocess.run(["/bin/kill", "-TERM", "--", "-{}".format(leader_pid)], timeout=2)
    except Exception:
        pass
    try:
        subprocess.run(["/bin/kill", "-KILL", "--", "-{}".format(leader_pid)], timeout=2)
    except Exception:
        pass


def _kill_profile_stragglers(profile_dir):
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


def _terminate_profile(profile_dir):
    """Kill the browser for this profile, mirroring Rust terminate_profile_processes."""
    pid_file = profile_dir / "browser-pid"
    pid = None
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
    (profile_dir / "bidi-port").unlink(missing_ok=True)
    (profile_dir / "WebDriverBiDiServer.json").unlink(missing_ok=True)
    (profile_dir / "devtools-port").unlink(missing_ok=True)


def pytest_sessionfinish(session, exitstatus):
    for d in _managed_profile_dirs():
        _terminate_profile(d)
