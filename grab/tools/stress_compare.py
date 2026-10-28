"""Compare crawl cost between the Rust oracle and the Python port.

The comparison checks whether Python orchestration adds a *material operational*
regression for a browser-bound crawler. It does not require Python to match Rust
instruction for instruction.

This runs both implementations over the same fixture site and reports wall-clock
time and peak RSS, so the numbers are reproducible rather than anecdotal.

Usage:
    uv run python tools/stress_compare.py --fixture /tmp/big-fixture -j4
"""

from __future__ import annotations

import argparse
import os
import shlex
import signal
import subprocess
import sys
import threading
import time
from dataclasses import dataclass
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from fixture_site import serve_fixture

REPO_ROOT = Path(__file__).resolve().parent.parent
DEFAULT_RUST_BIN = REPO_ROOT / "target" / "debug" / "grab"

#: Maximum Python/Rust runtime ratio for a browser-bound crawl. Larger overhead
#: is material because Chromium should dominate the total runtime.
OPERATIONAL_BUDGET = 1.5


@dataclass(slots=True)
class Measurement:
    label: str
    seconds: float
    peak_rss_bytes: int
    exit_code: int
    pages: int


def sample_rss(pid: int, stop: threading.Event, out: list[int]) -> None:
    """Poll ``ps`` for the process RSS until ``stop`` is set.

    Peak RSS is what matters for an operational comparison; `ps` is used rather
    than a library so the tool stays dependency-free.
    """
    while not stop.is_set():
        try:
            result = subprocess.run(
                ["ps", "-o", "rss=", "-p", str(pid)],
                capture_output=True,
                text=True,
                check=False,
            )
        except OSError:
            return
        text = result.stdout.strip()
        if text:
            try:
                out.append(int(text.split()[0]) * 1024)  # ps reports KiB
            except ValueError:
                pass
        stop.wait(0.05)


def run_measured(label: str, command: list[str], url: str, out_dir: Path) -> Measurement:
    out_dir.mkdir(parents=True, exist_ok=True)
    argv = [*command, "-o", str(out_dir), url]
    print(f"  $ {' '.join(shlex.quote(part) for part in argv)}")

    started = time.monotonic()
    # Own process group: `uv run` spawns the crawler as a grandchild, and
    # killing only the direct child would orphan a crawl still holding the
    # shared Chromium profile.
    process = subprocess.Popen(
        argv,
        cwd=REPO_ROOT,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        start_new_session=True,
    )

    samples: list[int] = []
    stop = threading.Event()
    sampler = threading.Thread(target=sample_rss, args=(process.pid, stop, samples), daemon=True)
    sampler.start()
    try:
        stdout, stderr = process.communicate(timeout=1800)
    except subprocess.TimeoutExpired:
        try:
            os.killpg(os.getpgid(process.pid), signal.SIGTERM)
        except (ProcessLookupError, PermissionError):
            process.kill()
        stdout, stderr = process.communicate()
    finally:
        stop.set()
        sampler.join(timeout=2)
    elapsed = time.monotonic() - started

    pages = 0
    if process.returncode == 0:
        pages = sum(1 for _ in out_dir.rglob("*.html"))
    else:
        print(f"    exited {process.returncode}: {(stderr or stdout)[-400:]}")

    return Measurement(
        label=label,
        seconds=elapsed,
        peak_rss_bytes=max(samples, default=0),
        exit_code=process.returncode,
        pages=pages,
    )


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--fixture", type=Path, required=True)
    parser.add_argument("--path", default="/")
    parser.add_argument("-j", "--jobs", default="4")
    parser.add_argument("--rust-bin", type=Path, default=DEFAULT_RUST_BIN)
    parser.add_argument("--workdir", type=Path, default=Path("/tmp/grab-stress"))
    parser.add_argument("--python-command", default="uv run python -m grab")
    args = parser.parse_args(argv)

    if not args.rust_bin.exists():
        print(f"rust binary not found: {args.rust_bin}\nbuild it with: cargo build", file=sys.stderr)
        return 2

    args.workdir.mkdir(parents=True, exist_ok=True)
    measurements: list[Measurement] = []

    with serve_fixture(args.fixture) as site:
        url = site.url(args.path)
        print(f"fixture: {site.root}\ncrawl:   {url}\n")
        for label, command, out_dir in (
            ("rust", [str(args.rust_bin), "-j", args.jobs], args.workdir / "rust"),
            ("python", [*shlex.split(args.python_command), "-j", args.jobs], args.workdir / "python"),
        ):
            if out_dir.exists():
                import shutil

                shutil.rmtree(out_dir, ignore_errors=True)
            measurements.append(run_measured(label, command, url, out_dir))

    print()
    header = f"{'impl':<8} {'exit':>5} {'pages':>6} {'seconds':>9} {'peak RSS':>10}"
    print(header)
    print("-" * len(header))
    for measurement in measurements:
        print(
            f"{measurement.label:<8} {measurement.exit_code:>5} {measurement.pages:>6} "
            f"{measurement.seconds:>9.1f} {measurement.peak_rss_bytes / (1 << 20):>9.1f}M"
        )

    rust, python = measurements

    # A comparison that did not happen must not read as a pass: with no pages on
    # either side the ratio below would be meaningless and the budget verdict
    # meaningless with it.
    if rust.pages <= 0 or python.pages <= 0:
        print(
            f"\nCANNOT COMPARE: no pages were crawled (rust={rust.pages}, python={python.pages}); "
            "check that both commands actually ran"
        )
        return 1
    if rust.pages != python.pages:
        print(f"\nWARNING: page counts differ (rust={rust.pages}, python={python.pages})")
        return 1
    if python.exit_code != 0:
        return 1
    if rust.seconds <= 0:
        print("\nCANNOT COMPARE: the reference run took no measurable time")
        return 1

    ratio = python.seconds / rust.seconds
    within_budget = ratio <= OPERATIONAL_BUDGET
    print(
        f"\nwall-clock ratio python/rust: {ratio:.2f}x "
        f"({'within' if within_budget else 'ABOVE'} the {OPERATIONAL_BUDGET:g}x operational budget)"
    )
    return 0 if within_budget else 1


if __name__ == "__main__":
    raise SystemExit(main())
