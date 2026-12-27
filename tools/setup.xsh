##! Provision the pinned Rust toolchain and bctl release for local development.

const RUSTUP_VERSION = "1.29.3"
const RUSTUP_HASHES: Map[Str] = {
  "aarch64-apple-darwin": "63752a1919a3a4793173ec70f8f212621a7ce38ba6a246095984482f4de20f9f",
}
const SHIM_TEMPLATE = r"""#!/bin/sh
if [ "${BCTL_HOME+x}" != x ]; then BCTL_HOME=@DEFAULT@; export BCTL_HOME; fi
exec @CURRENT@ "$@"
"""

error SetupError = Failed

## One target's manifest digest in the bctl release pin.
export type PinTarget = {manifest_sha256: Str}

## The pinned bctl release and its supported targets.
export type Pin = {release: Str, commit: Str, targets: Map[PinTarget]}

type ToolchainSection = {channel: Str}

type ToolchainFile = {toolchain: ToolchainSection}

pure project_root() -> Path {
  (module.path() ?? p"setup.xsh").parent().parent()
}

pure cache_path() -> Path {
  project_root() / ".work/setup"
}

pure fail_setup(message: Str) -> Error {
  SetupError.Failed(message)
}

proc current_env() -> Result[Map[Str], Error] {
  var found: Map[Str] = {}
  for item in env.list()? {
    found[item.name] = item.value
  }
  Ok(found)
}

pure bytes_env(values: Map[Str]) -> Map[Bytes] {
  var found: Map[Bytes] = {}
  for {key, value} in values {
    found[key] = bytes.from_text(value)
  }
  found
}

proc run_program(argv: List[Str], environment: Map[Str]) -> Result[Unit, Error] {
  let plan = process.command_argv(argv[0], argv, cwd: project_root(), env: bytes_env(environment), env_clear: true, accept: [0])
  let _ = process.run(plan)?
  Ok(())
}

pure expand_user(value: Str, home: Str) -> Str {
  if value == "~" { return home }
  if value.starts_with("~/") { return home + value[1..] }
  value
}

pure canonical_name(name: Str) -> Str {
  if name == "" { return "" }
  var parts: List[Str] = []
  for part in name.split("/") {
    if part == "" or part == "." { continue }
    parts += [part]
  }
  if parts.is_empty() { "." } else { parts.join("/") }
}

pure allowed_dirs(root_name: Str) -> List[Str] {
  [
    root_name,
    f"{root_name}/bin",
    f"{root_name}/runtime",
    f"{root_name}/runtime/nanos",
    f"{root_name}/runtime/nanos/lib",
  ]
}

pure allowed_files(root_name: Str) -> List[Str] {
  [
    f"{root_name}/bin/bctl",
    f"{root_name}/runtime/nanos/nanos-krun",
    f"{root_name}/runtime/nanos/firmware.fd",
    f"{root_name}/runtime/nanos/firmware-license.txt",
    f"{root_name}/runtime/nanos/lib/libkrun.dylib",
  ]
}

pure is_executable_member(name: Str) -> Bool {
  name.ends_with("/bin/bctl") or name.ends_with("/nanos-krun")
}

pure resolve_location(base: Str, location: Str) -> Result[Str, Error] {
  if location.starts_with("https://") or location.starts_with("http://") { return Ok(location) }
  let found = rx"^(https?://[^/?#]+)([^?#]*)".captures(base)
  if found.is_empty() { return Err(fail_setup(f"invalid download URL: {base}")) }
  let origin = found[1]
  let path = found[2]
  if location.starts_with("//") {
    let scheme = origin.split("://")[0]
    return Ok(scheme + ":" + location)
  }
  if location.starts_with("/") { return Ok(origin + location) }
  let parts = path.split("/")
  let directory = if parts.len() <= 1 { "/" } else { parts[..parts.len() - 1].join("/") + "/" }
  Ok(origin + directory + location)
}

proc download(url: Str, destination: Path, digest: Str) -> Result[Unit, Error] {
  var current = url
  var redirects = 0
  while true {
    let current_secure = current.starts_with("https://")
    let response = net.open({
      method: "GET",
      url: current,
      redirects: 0,
      redirect_limit: "return",
      fail_status: true,
      connect_timeout: 60s,
      dns_timeout: 60s,
      tls_timeout: 60s,
      headers_timeout: 60s,
      body_idle_timeout: 60s,
    })?
    defer { response.close()? }
    if response.status >= 300 and response.status < 400 {
      var location = ""
      for header in response.headers {
        if header.name.lower() == "location" { location = header.value }
      }
      if location == "" { return Err(fail_setup(f"download redirected without a location: {current}")) }
      let next = resolve_location(current, location)?
      if current_secure and !next.starts_with("https://") {
        return Err(fail_setup("download redirected to an insecure connection"))
      }
      redirects += 1
      if redirects > 10 { return Err(fail_setup("download redirected too many times")) }
      current = next
      continue
    }
    if current_secure and !response.effective_url.starts_with("https://") {
      return Err(fail_setup("download redirected to an insecure connection"))
    }
    let out = fs.open_file(destination, create: true, exclusive: true)?
    defer { out.close()? }
    var offset = 0
    while true {
      let chunk = response.read(1024 * 1024, timeout: 60s)?
      if chunk == null { break }
      out.write_at(offset, chunk)?
      offset += chunk.len()
    }
    if hash.sha256(destination)?.hex() != digest {
      return Err(fail_setup(f"checksum mismatch for {destination.name()}"))
    }
    return Ok(())
  }
  Ok(())
}

## The target triple of the supported setup platform.
export proc target() -> Result[Str, Error] {
  let identity = system.uname()?
  if identity.sysname != "Darwin" or identity.machine != "arm64" {
    return Err(fail_setup("setup supports macOS on Apple silicon only"))
  }
  Ok("aarch64-apple-darwin")
}

## The setup data home: BCTL_HOME when set, otherwise the platform default.
export proc app_home(environment: Map[Str]) -> Result[Path, Error] {
  if "BCTL_HOME" in environment {
    let named = environment.get("BCTL_HOME") ?? ""
    if named == "" { return Err(fail_setup("BCTL_HOME must not be empty")) }
    let home_dir = environment.get("HOME") ?? ""
    return Ok(fp"{expand_user(named, home_dir)}")
  }
  let home_dir = environment.get("HOME") ?? ""
  if system.uname()?.sysname == "Darwin" {
    return Ok(fp"{home_dir}/Library/Application Support/shadowdriver/bctl")
  }
  let xdg = environment.get("XDG_DATA_HOME") ?? ""
  let base = if xdg != "" { xdg } else { home_dir + "/.local/share" }
  Ok(fp"{base}/shadowdriver/bctl")
}

proc tree_digest(root: Path) -> Result[Map[Str], Error] {
  var found: Map[Str] = {}
  if root.kind()? == "dir" {
    for entry in fs.walk(root, gitignore: false, hidden: true)? {
      if entry.kind == "symlink" or (entry.kind != "dir" and entry.kind != "file") {
        return Err(fail_setup("invalid cached release"))
      }
      if entry.kind == "file" {
        let relative = entry.path.relative_to(root).display()
        let digest = hash.sha256(entry.path)?.hex()
        found[relative] = f"{digest}:{entry.mode.bit_and(0o777)}"
      }
    }
  }
  Ok(found)
}

proc hardlink_tree(source: Path, destination: Path) -> Result[Unit, Error] {
  destination.mkdir()
  for entry in fs.children(source)? {
    let target = destination / entry.name
    if entry.kind == "dir" {
      hardlink_tree(entry.path, target)?
    } else if entry.kind == "symlink" {
      target.symlink(to: entry.path.readlink()?)?
    } else if entry.kind == "file" {
      fs.link(entry.path, target)?
    } else {
      return Err(fail_setup("invalid cached release"))
    }
  }
  Ok(())
}

## Extract a verified bctl release archive into destination, checking every member and its mode.
export proc extract_archive(archive_path: Path, destination: Path, root_name: Str) -> Result[Unit, Error] {
  let dirs = allowed_dirs(root_name)
  let files = allowed_files(root_name)
  let listed = archive.list(archive_path, .Tar, compression: .Xz)?.collect()
  var seen: List[Str] = []
  for entry in listed {
    var name = entry.path.display()
    while name.ends_with("/") { name = name[..name.byte_len() - 1] }
    let parts = name.split("/")
    if name in seen or name == "" or name.starts_with("/") or canonical_name(name) != name or ".." in parts {
      return Err(fail_setup("unsafe or duplicate archive member"))
    }
    seen += [name]
    if entry.kind is .Directory {
      if name not in dirs { return Err(fail_setup("unexpected archive member")) }
    } else if entry.kind is .File {
      if name not in files { return Err(fail_setup("unexpected archive member")) }
      let executable = is_executable_member(name)
      let mode = entry.mode ?? 0
      if (mode.bit_and(0o111) != 0) != executable {
        return Err(fail_setup("unexpected executable permissions in archive"))
      }
    } else {
      return Err(fail_setup("unexpected archive member"))
    }
  }
  for needed in files {
    if needed not in seen { return Err(fail_setup("release archive is incomplete")) }
  }
  archive.extract(archive_path, destination, .Tar, compression: .Xz, links: .Refuse, special: .Refuse, collision: .Refuse, modes: .Plain)?
  for needed in files {
    let path = destination / fp"{needed}"
    path.chmod(if is_executable_member(needed) { 0o755 } else { 0o644 })?
  }
  Ok(())
}

proc rust_environment(environment: Map[Str], triple: Str) -> Result[Map[Str], Error] {
  let config = toml.read(project_root() / "rust-toolchain.toml")?
  let channel = config.require(ToolchainFile)?.toolchain.channel
  if let Ok(rustup) = process.which("rustup") {
    let plan = process.command_argv(rustup, [rustup.display(), "toolchain", "list"], cwd: project_root(), env: bytes_env(environment), env_clear: true)
    let captured = process.capture(plan)?
    if !captured.status.ok {
      let code = captured.status.exit_code() ?? 1
      return Err(fail_setup(f"Command 'rustup toolchain list' returned non-zero exit status {code}."))
    }
    let listing = captured.stdout.utf8()?
    for line in listing.split("\n") {
      let fields = line.trim().fields()
      if !fields.is_empty() and fields[0].starts_with(channel + "-") { return Ok(environment) }
    }
  }
  if triple not in RUSTUP_HASHES { return Err(fail_setup(f"no Rust bootstrap for {triple}")) }
  let xcrun = process.capture(process.command_argv("xcrun", ["xcrun", "--find", "clang"]))?
  if !xcrun.status.ok { return Err(fail_setup("install the macOS Command Line Tools before setup")) }
  let local = cache_path() / "rust"
  local.mkdir()
  var next = environment
  next["CARGO_HOME"] = (local / "cargo").display()
  next["RUSTUP_HOME"] = (local / "rustup").display()
  next["PATH"] = (local / "cargo/bin").display() + ":" + (environment.get("PATH") ?? "")
  let rustup = local / "cargo/bin/rustup"
  if !rustup.exists()? {
    let temp_root = fs.tempdir_in(local)?
    defer { temp_root.close()? }
    let installer = temp_root.host_path()? / "rustup-init"
    let url = f"https://static.rust-lang.org/rustup/archive/{RUSTUP_VERSION}/{triple}/rustup-init"
    let expected = RUSTUP_HASHES.get(triple) ?? ""
    download(url, installer, expected)?
    installer.chmod(0o755)?
    run_program([installer.display(), "-y", "--no-modify-path", "--default-toolchain", "none"], next)?
  }
  run_program([rustup.display(), "toolchain", "install", channel, "--profile", "minimal", "--no-self-update", "--component", "rust-src", "--component", "llvm-tools"], next)?
  Ok(next)
}

## Install the pinned bctl release under cache and write the bctl shim into venv_bin.
export proc install_bctl(pin: Pin, triple: Str, cache: Path, venv_bin: Path, environment: Map[Str], base_url: Str? = null) -> Result[Unit, Error] {
  if triple not in pin.targets { return Err(fail_setup(f"no bctl release for {triple}")) }
  let release = pin.release
  let commit = pin.commit
  if release != "release-" + commit or commit.byte_len() != 40 or !rx"^[0-9a-f]{40}$".matches(commit) {
    return Err(fail_setup("invalid bctl release pin"))
  }
  let origin = base_url ?? f"https://github.com/joshuarli/bctl/releases/download/{release}"
  cache.mkdir()
  let stage_root = fs.tempdir_in(cache)?
  defer { stage_root.close()? }
  let stage = stage_root.host_path()?
  let manifest_path = stage / "manifest.json"
  let target = pin.targets.get(triple)?
  download(f"{origin}/bctl-{triple}.manifest.json", manifest_path, target.manifest_sha256)?
  let manifest = json.read(manifest_path)?
  if json.get(manifest, ["schema"], null) != 1 or json.get(manifest, ["target"], null) != triple or json.get(manifest, ["commit"], null) != commit or json.get(manifest, ["release"], null) != release {
    return Err(fail_setup("bctl release metadata does not match the pin"))
  }
  let version = json.get(manifest, ["version"])?.require(Str)?
  let archive_name = json.get(manifest, ["archive", "name"])?.require(Str)?
  let archive_sha = json.get(manifest, ["archive", "sha256"])?.require(Str)?
  let expected_name = f"bctl-{version}-{triple}.tar.xz"
  if archive_name != expected_name or fp"{archive_name}".name() != archive_name or !(commit[..12] in version) {
    return Err(fail_setup("invalid bctl archive name"))
  }
  let package = stage / archive_name
  download(f"{origin}/{archive_name}", package, archive_sha)?
  let root_name = archive_name[..archive_name.byte_len() - 7]
  extract_archive(package, stage, root_name)?
  let extracted = stage / root_name
  let version_dir = cache / root_name
  if version_dir.exists()? {
    if version_dir.kind()? == "symlink" or tree_digest(version_dir)? != tree_digest(extracted)? {
      return Err(fail_setup("cached bctl release differs from the verified archive"))
    }
  } else {
    extracted.rename(to: version_dir, overwrite: true)?
  }
  let home = app_home(environment)?
  let existed = home.exists()?
  home.mkdir()
  if !existed { home.chmod(0o700)? }
  let installed_images = home / "images"
  let installed_kind = installed_images.kind()?
  if installed_kind == "symlink" or (installed_kind != null and installed_kind != "dir") {
    return Err(fail_setup("the managed image location must be a directory"))
  }
  venv_bin.mkdir()
  let shim = stage / "bctl-shim"
  let default_env = environment.remove("BCTL_HOME")
  let default_home = shlex.quote(app_home(default_env)?.display())
  let current_binary = shlex.quote((cache / "current/bin/bctl").display())
  let shim_text = SHIM_TEMPLATE.replace("@DEFAULT@", with: default_home).replace("@CURRENT@", with: current_binary)
  shim.write(shim_text, mode: 0o755)?
  let link = stage / "current"
  link.symlink(to: fp"{version_dir.name()}")?
  let candidate_root = fs.tempdir_in(home)?
  defer { candidate_root.close()? }
  let candidate = candidate_root.host_path()?
  let images = candidate / "images"
  if installed_images.exists()? { hardlink_tree(installed_images, images)? }
  var bctl_env = environment
  bctl_env["BCTL_HOME"] = candidate.display()
  let binary = version_dir / "bin/bctl"
  run_program([binary.display(), "image", "pull"], bctl_env)?
  run_program([binary.display(), "doctor"], bctl_env)?
  if images.kind()? != "dir" {
    return Err(fail_setup("bctl did not provide an image directory"))
  }
  let previous = candidate / "previous-images"
  let had_images = installed_images.exists()?
  if had_images { installed_images.rename(to: previous, overwrite: true)? }
  let published = try {
    images.rename(to: installed_images)?
    shim.rename(to: venv_bin / "bctl", overwrite: true)?
    link.rename(to: cache / "current", overwrite: true)?
    ()
  }
  match published {
    Ok(_) => {}
    Err(e) => {
      match installed_images.exists() {
        Ok(true) => {
          match installed_images.rename(to: images, overwrite: true) {
            Ok(_) => {}
            Err(restore) => { eprint f"setup: rollback failed: {restore.message}" }
          }
        }
        Ok(false) => {}
        Err(check) => { eprint f"setup: rollback failed: {check.message}" }
      }
      if had_images {
        match previous.rename(to: installed_images, overwrite: true) {
          Ok(_) => {}
          Err(restore) => { eprint f"setup: rollback failed: {restore.message}" }
        }
      }
      return Err(e)
    }
  }
  Ok(())
}

## Run setup: provision the pinned Rust toolchain, sync dependencies, and install bctl.
export proc start() -> Result[Unit, Error] {
  var environment = current_env()?
  let cache = cache_path()
  cache.mkdir()
  let tmp = project_root() / ".work/tmp"
  tmp.mkdir()
  environment["TMPDIR"] = tmp.display()
  environment["CARGO_BUILD_JOBS"] = "2"
  let triple = target()?
  let raw_pin = json.read(project_root() / "tools/bctl-release.json")?
  let pin = raw_pin.require(Pin)?
  if triple not in pin.targets { return Err(fail_setup(f"no bctl release for {triple}")) }
  let next = rust_environment(environment, triple)?
  run_program(["uv", "sync", "--locked", "--managed-python"], next)?
  install_bctl(pin, triple, cache / "bctl", project_root() / ".venv/bin", next, null)?
  Ok(())
}
