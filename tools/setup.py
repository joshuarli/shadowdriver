#!/usr/bin/env python3
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import platform
import shlex
import shutil
import subprocess
import sys
import tarfile
import tempfile
import tomllib
import urllib.request

ROOT = Path(__file__).resolve().parent.parent
CACHE = ROOT / ".work" / "setup"
RUSTUP_VERSION = "1.29.3"
RUSTUP_HASHES = {
    "aarch64-apple-darwin": "63752a1919a3a4793173ec70f8f212621a7ce38ba6a246095984482f4de20f9f",
    "x86_64-apple-darwin": "bc107f1fb0228de7fa32413c89c1b305cea9cd256e94d01150cd054128145429",
    "aarch64-unknown-linux-gnu": "9f608c142e0e38a78957d0661ba1dfaf0b6fb37184cfaa4b9a0aa57af6184282",
    "x86_64-unknown-linux-gnu": "b1c8cb14e30889e7e2999e6b69e62d9e9b9ffc0f4df8180564d306d9680e6c55",
}


class SetupError(Exception):
    pass


def target():
    arch = {"arm64": "aarch64", "aarch64": "aarch64", "x86_64": "x86_64"}.get(platform.machine())
    system = {"Darwin": "apple-darwin", "Linux": "unknown-linux-gnu"}.get(platform.system())
    if not arch or not system:
        raise SetupError("unsupported operating system or architecture")
    return f"{arch}-{system}"


class SecureRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, request, fp, code, msg, headers, newurl):
        if request.full_url.startswith("https://") and not newurl.startswith("https://"):
            raise SetupError("download redirected to an insecure connection")
        return super().redirect_request(request, fp, code, msg, headers, newurl)


def download(url, destination, digest):
    h = hashlib.sha256()
    with urllib.request.build_opener(SecureRedirect).open(url, timeout=60) as response, destination.open("xb") as out:
        if url.startswith("https://") and not response.geturl().startswith("https://"):
            raise SetupError("download redirected to an insecure connection")
        while chunk := response.read(1024 * 1024):
            h.update(chunk)
            out.write(chunk)
    if h.hexdigest() != digest:
        raise SetupError(f"checksum mismatch for {destination.name}")


def run(args, env):
    subprocess.run(args, cwd=ROOT, env=env, check=True)


def rust_environment(env, triple):
    with (ROOT / "rust-toolchain.toml").open("rb") as f:
        channel = tomllib.load(f)["toolchain"]["channel"]
    rustup = shutil.which("rustup", path=env.get("PATH"))
    if rustup:
        result = subprocess.run([rustup, "toolchain", "list"], env=env, text=True, capture_output=True, check=True)
        if any(line.split()[0].startswith(channel + "-") for line in result.stdout.splitlines() if line.strip()):
            return env
    if triple not in RUSTUP_HASHES:
        raise SetupError(f"no Rust bootstrap for {triple}")
    if platform.system() == "Darwin" and subprocess.run(["xcrun", "--find", "clang"], capture_output=True).returncode:
        raise SetupError("install the macOS Command Line Tools before setup")
    local = CACHE / "rust"
    local.mkdir(parents=True, exist_ok=True)
    env = env.copy()
    env["CARGO_HOME"] = str(local / "cargo")
    env["RUSTUP_HOME"] = str(local / "rustup")
    env["PATH"] = str(local / "cargo" / "bin") + os.pathsep + env.get("PATH", "")
    rustup = local / "cargo" / "bin" / "rustup"
    if not rustup.exists():
        with tempfile.TemporaryDirectory(dir=local) as temp:
            installer = Path(temp) / "rustup-init"
            url = f"https://static.rust-lang.org/rustup/archive/{RUSTUP_VERSION}/{triple}/rustup-init"
            download(url, installer, RUSTUP_HASHES[triple])
            installer.chmod(0o755)
            run([str(installer), "-y", "--no-modify-path", "--default-toolchain", "none"], env)
    run([str(rustup), "toolchain", "install", channel, "--profile", "minimal", "--no-self-update", "--component", "rust-src", "--component", "llvm-tools", "--component", "clippy"], env)
    return env


def extract_archive(archive, destination, root_name):
    allowed_dirs = {root_name, f"{root_name}/bin", f"{root_name}/runtime", f"{root_name}/runtime/nanos", f"{root_name}/runtime/nanos/lib"}
    allowed_files = {f"{root_name}/bin/bctl", f"{root_name}/runtime/nanos/nanos-krun", f"{root_name}/runtime/nanos/firmware.fd", f"{root_name}/runtime/nanos/firmware-license.txt", f"{root_name}/runtime/nanos/lib/libkrun.dylib"}
    seen = set()
    with tarfile.open(archive, "r:xz") as tar:
        for member in tar:
            name = member.name.rstrip("/")
            if name in seen or str(PurePosixPath(name)) != name or name.startswith("/") or ".." in PurePosixPath(name).parts:
                raise SetupError("unsafe or duplicate archive member")
            seen.add(name)
            if member.isdir() and name in allowed_dirs:
                (destination / name).mkdir(parents=True, exist_ok=True)
            elif member.isfile() and name in allowed_files:
                executable = name.endswith("/bin/bctl") or name.endswith("/nanos-krun")
                if bool(member.mode & 0o111) != executable:
                    raise SetupError("unexpected executable permissions in archive")
                path = destination / name
                path.parent.mkdir(parents=True, exist_ok=True)
                with tar.extractfile(member) as src, path.open("xb") as out:
                    shutil.copyfileobj(src, out)
                path.chmod(0o755 if executable else 0o644)
            else:
                raise SetupError("unexpected archive member")
    if not allowed_files.issubset(seen):
        raise SetupError("release archive is incomplete")


def tree_digest(path):
    result = {}
    for item in path.rglob("*"):
        if item.is_symlink() or not (item.is_dir() or item.is_file()):
            raise SetupError("invalid cached release")
        if item.is_file():
            with item.open("rb") as f:
                digest = hashlib.file_digest(f, "sha256").hexdigest()
            result[str(item.relative_to(path))] = (digest, item.stat().st_mode & 0o777)
    return result


def app_home(env):
    if "BCTL_HOME" in env:
        if not env["BCTL_HOME"]:
            raise SetupError("BCTL_HOME must not be empty")
        return Path(env["BCTL_HOME"]).expanduser()
    if platform.system() == "Darwin":
        return Path.home() / "Library" / "Application Support" / "shadowdriver" / "bctl"
    return Path(env.get("XDG_DATA_HOME") or Path.home() / ".local" / "share") / "shadowdriver" / "bctl"


def install_bctl(pin, triple, cache, venv_bin, env, base_url=None):
    if triple not in pin["targets"]:
        raise SetupError(f"no bctl release for {triple}")
    release = pin["release"]
    commit = pin["commit"]
    if release != "release-" + commit or len(commit) != 40 or any(c not in "0123456789abcdef" for c in commit):
        raise SetupError("invalid bctl release pin")
    base_url = base_url or f"https://github.com/joshuarli/bctl/releases/download/{release}"
    cache.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="stage-", dir=cache) as temp:
        stage = Path(temp)
        manifest_path = stage / "manifest.json"
        download(f"{base_url}/bctl-{triple}.manifest.json", manifest_path, pin["targets"][triple]["manifest_sha256"])
        manifest = json.loads(manifest_path.read_text())
        if manifest.get("schema") != 1 or manifest.get("target") != triple or manifest.get("commit") != commit or manifest.get("release") != release:
            raise SetupError("bctl release metadata does not match the pin")
        archive = manifest["archive"]
        name = archive["name"]
        expected_name = f"bctl-{manifest['version']}-{triple}.tar.xz"
        if name != expected_name or Path(name).name != name or commit[:12] not in manifest["version"]:
            raise SetupError("invalid bctl archive name")
        package = stage / name
        download(f"{base_url}/{name}", package, archive["sha256"])
        root_name = name.removesuffix(".tar.xz")
        extract_archive(package, stage, root_name)
        extracted = stage / root_name
        version = cache / root_name
        if version.exists():
            if version.is_symlink() or tree_digest(version) != tree_digest(extracted):
                raise SetupError("cached bctl release differs from the verified archive")
        else:
            os.rename(extracted, version)
        home = app_home(env)
        home.mkdir(parents=True, exist_ok=True, mode=0o700)
        installed_images = home / "images"
        if installed_images.is_symlink() or (installed_images.exists() and not installed_images.is_dir()):
            raise SetupError("the managed image location must be a directory")
        venv_bin.mkdir(parents=True, exist_ok=True)
        shim = stage / "bctl-shim"
        default_env = env.copy()
        default_env.pop("BCTL_HOME", None)
        default_home = shlex.quote(str(app_home(default_env)))
        current_binary = shlex.quote(str(cache / "current" / "bin" / "bctl"))
        shim.write_text(f'#!/bin/sh\nif [ "${{BCTL_HOME+x}}" != x ]; then BCTL_HOME={default_home}; export BCTL_HOME; fi\nexec {current_binary} "$@"\n')
        shim.chmod(0o755)
        link = stage / "current"
        link.symlink_to(version.name)
        with tempfile.TemporaryDirectory(prefix=".setup-", dir=home) as candidate_home:
            candidate = Path(candidate_home)
            images = candidate / "images"
            if installed_images.exists():
                shutil.copytree(installed_images, images, copy_function=os.link, symlinks=True)
            bctl_env = env.copy()
            bctl_env["BCTL_HOME"] = str(candidate)
            binary = version / "bin" / "bctl"
            run([str(binary), "image", "pull"], bctl_env)
            run([str(binary), "doctor"], bctl_env)
            if not images.is_dir() or images.is_symlink():
                raise SetupError("bctl did not provide an image directory")
            previous = candidate / "previous-images"
            had_images = installed_images.exists()
            if had_images:
                os.rename(installed_images, previous)
            try:
                os.rename(images, installed_images)
                os.replace(shim, venv_bin / "bctl")
                os.replace(link, cache / "current")
            except BaseException:
                if installed_images.exists():
                    os.rename(installed_images, images)
                if had_images:
                    os.rename(previous, installed_images)
                raise


def main():
    env = os.environ.copy()
    CACHE.mkdir(parents=True, exist_ok=True)
    tmp = ROOT / ".work" / "tmp"
    tmp.mkdir(parents=True, exist_ok=True)
    env["TMPDIR"] = str(tmp)
    env["CARGO_BUILD_JOBS"] = "2"
    triple = target()
    pin = json.loads((ROOT / "tools" / "bctl-release.json").read_text())
    if triple not in pin["targets"]:
        raise SetupError(f"no bctl release for {triple}")
    env = rust_environment(env, triple)
    run(["uv", "sync", "--locked", "--managed-python"], env)
    install_bctl(pin, triple, CACHE / "bctl", ROOT / ".venv" / "bin", env)
    print("Setup complete. Run uv run ig login from the repository root.")


if __name__ == "__main__":
    try:
        main()
    except (SetupError, OSError, ValueError, KeyError, tarfile.TarError, subprocess.CalledProcessError) as error:
        print(f"setup: {error}", file=sys.stderr)
        sys.exit(1)
