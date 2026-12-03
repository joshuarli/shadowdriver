import subprocess
from pathlib import Path

chromium = Path("/usr/bin/chromium").resolve(strict=True)
expected = Path("/usr/local/share/chromium/chrome-linux/chrome")
if chromium != expected:
    raise SystemExit(f"unexpected Chromium executable: {chromium}; expected {expected}")
subprocess.run(["sudo", "apparmor_parser", "-r", ".github/chromium.apparmor"], check=True)
