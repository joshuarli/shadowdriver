import functools
import hashlib
import http.server
import importlib.util
import io
import json
import os
from pathlib import Path
import subprocess
import tarfile
import tempfile
import threading
import unittest
from unittest import mock

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("setup", ROOT / "tools" / "setup.py")
setup = importlib.util.module_from_spec(spec)
spec.loader.exec_module(setup)


class SetupTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(dir=ROOT / ".work" / "tmp", prefix="setup test ")
        self.root = Path(self.tmp.name)
        self.assets = self.root / "assets"
        self.assets.mkdir()
        self.home = self.root / "private home"
        self.env = os.environ.copy()
        self.env["BCTL_HOME"] = str(self.home)
        self.env["SETUP_CALLS"] = str(self.root / "calls")
        self.env["SETUP_STATUS_HOME"] = str(self.root / "status-home")
        handler = functools.partial(http.server.SimpleHTTPRequestHandler, directory=str(self.assets))
        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
        self.thread = threading.Thread(target=self.server.serve_forever)
        self.thread.start()
        self.url = f"http://127.0.0.1:{self.server.server_port}"
        self.commit = "a" * 40
        self.release = "release-" + self.commit
        self.triple = "aarch64-apple-darwin"
        self.name = f"bctl-0.1.0-{self.commit[:12]}-{self.triple}"
        self.cache = self.root / "cache"
        self.bin = self.root / "venv bin"

    def tearDown(self):
        self.server.shutdown()
        self.server.server_close()
        self.thread.join()
        self.tmp.cleanup()

    def assets_for(self, extra=None):
        script = b'#!/bin/sh\nmkdir -p "$BCTL_HOME/images"\nprintf "%s\\n" "$*" >> "$SETUP_CALLS"\nif [ "$1" = status ]; then printf "%s" "$BCTL_HOME" > "$SETUP_STATUS_HOME"; fi\nif [ "$1" = image ]; then rm -f "$BCTL_HOME/images/sample.img"; printf candidate > "$BCTL_HOME/images/sample.img"; fi\n[ "$1" != doctor ] || [ "${FAIL_DOCTOR:-0}" != 1 ]\n'
        files = {
            "bin/bctl": (script, 0o755),
            "runtime/nanos/nanos-krun": (b"runtime", 0o755),
            "runtime/nanos/firmware.fd": (b"firmware", 0o644),
            "runtime/nanos/firmware-license.txt": (b"license", 0o644),
            "runtime/nanos/lib/libkrun.dylib": (b"library", 0o644),
        }
        if extra:
            files.update(extra)
        path = self.assets / (self.name + ".tar.xz")
        with tarfile.open(path, "w:xz") as tar:
            for name, (data, mode) in files.items():
                info = tarfile.TarInfo(self.name + "/" + name)
                info.mode = mode
                info.size = len(data)
                tar.addfile(info, io.BytesIO(data))
        digest = hashlib.sha256(path.read_bytes()).hexdigest()
        manifest = {"schema": 1, "target": self.triple, "commit": self.commit, "release": self.release, "version": "0.1.0-" + self.commit[:12], "archive": {"name": path.name, "sha256": digest}}
        manifest_path = self.assets / f"bctl-{self.triple}.manifest.json"
        manifest_path.write_text(json.dumps(manifest))
        return {"release": self.release, "commit": self.commit, "targets": {self.triple: {"manifest_sha256": hashlib.sha256(manifest_path.read_bytes()).hexdigest()}}}

    def install(self, pin):
        setup.install_bctl(pin, self.triple, self.cache, self.bin, self.env, self.url)

    def test_success_idempotence_and_home_override(self):
        pin = self.assets_for()
        self.install(pin)
        first = (self.cache / "current").readlink()
        self.install(pin)
        self.assertEqual(first, (self.cache / "current").readlink())
        subprocess.run([str(self.bin / "bctl"), "status"], env=self.env, check=True)
        self.assertEqual((self.root / "status-home").read_text(), str(self.home))
        self.assertEqual((self.root / "calls").read_text().splitlines(), ["image pull", "doctor", "image pull", "doctor", "status"])

    def test_default_home_is_shared_by_setup_and_shim(self):
        pin = self.assets_for()
        self.env.pop("BCTL_HOME")
        self.env.pop("XDG_DATA_HOME", None)
        self.env["HOME"] = str(self.root)
        with mock.patch.dict(os.environ, {"HOME": str(self.root)}):
            self.install(pin)
            expected = setup.app_home(self.env)
        subprocess.run([str(self.bin / "bctl"), "status"], env=self.env, check=True)
        self.assertEqual((self.root / "status-home").read_text(), str(expected))
        self.assertEqual((self.root / "calls").read_text().splitlines(), ["image pull", "doctor", "status"])

    def test_bad_digest_and_unsafe_member_preserve_current(self):
        pin = self.assets_for()
        self.install(pin)
        first = (self.cache / "current").readlink()
        (self.assets / (self.name + ".tar.xz")).write_bytes(b"corrupt")
        with self.assertRaisesRegex(setup.SetupError, "checksum mismatch"):
            self.install(pin)
        self.assertEqual(first, (self.cache / "current").readlink())
        pin = self.assets_for({"../../escape": (b"bad", 0o755)})
        with self.assertRaisesRegex(setup.SetupError, "unsafe"):
            self.install(pin)
        self.assertFalse((self.root / "escape").exists())
        self.assertEqual(first, (self.cache / "current").readlink())

    def test_rejects_extra_executable_and_symlink(self):
        pin = self.assets_for({"bin/extra": (b"bad", 0o755)})
        with self.assertRaisesRegex(setup.SetupError, "unexpected archive member"):
            self.install(pin)
        archive = self.root / "link.tar.xz"
        with tarfile.open(archive, "w:xz") as tar:
            info = tarfile.TarInfo(self.name + "/bin/bctl")
            info.type = tarfile.SYMTYPE
            info.linkname = "../../outside"
            tar.addfile(info)
        destination = self.root / "extracted"
        destination.mkdir()
        with self.assertRaisesRegex(setup.SetupError, "unexpected archive member"):
            setup.extract_archive(archive, destination, self.name)

    def test_doctor_failure_does_not_switch(self):
        pin = self.assets_for()
        self.install(pin)
        first = (self.cache / "current").readlink()
        self.commit = "b" * 40
        self.release = "release-" + self.commit
        self.name = f"bctl-0.1.0-{self.commit[:12]}-{self.triple}"
        pin = self.assets_for()
        image = self.home / "images" / "sample.img"
        image.write_text("previous")
        self.env["FAIL_DOCTOR"] = "1"
        with self.assertRaises(subprocess.CalledProcessError):
            self.install(pin)
        self.assertEqual(first, (self.cache / "current").readlink())
        self.assertEqual(image.read_text(), "previous")


if __name__ == "__main__":
    unittest.main()
