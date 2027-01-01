##! Tests for the setup installer, using a local HTTP fixture and a fake bctl binary.

use setup

const TRIPLE = "aarch64-apple-darwin"
const COMMIT_A = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
const COMMIT_B = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
const FAKE_BCTL = r"""#!/bin/sh
mkdir -p "$BCTL_HOME/images"
printf "%s\n" "$*" >> "$SETUP_CALLS"
if [ "$1" = status ]; then printf "%s" "$BCTL_HOME" > "$SETUP_STATUS_HOME"; fi
if [ "$1" = image ]; then rm -f "$BCTL_HOME/images/sample.img"; printf candidate > "$BCTL_HOME/images/sample.img"; fi
[ "$1" != doctor ] || [ "${FAIL_DOCTOR:-0}" != 1 ]
"""

error Expectation = Failed

type Extra = {data: Bytes, mode: Int}

type Member = {name: Str, data: Bytes, mode: Int, kind: Str, link: Str}

type ManifestArchive = {name: Str, sha256: Str}

type Manifest = {schema: Int, target: Str, commit: Str, release: Str, version: Str, archive: ManifestArchive}

type Case = {root: Path, assets: Path, home: Path, cache: Path, bin: Path, env: Map[Str], base: Str, server: ProcessHandle, stop: Path}

pure failure(message: Str) -> Error {
  Expectation.Failed(message)
}

pure ascii(text: Str) -> List[Int] {
  var out: List[Int] = []
  for index in range(text.byte_len()) { out += [text.byte_at(index) ?? 0] }
  out
}

pure padded(values: List[Int], width: Int, fill: Int) -> List[Int] {
  var out = values
  while out.len() < width { out += [fill] }
  out[..width]
}

pure octal(value: Int, digits: Int) -> List[Int] {
  var out: List[Int] = []
  var rest = value
  for _ in range(digits) {
    out = [48 + rest % 8] + out
    rest = rest / 8
  }
  out
}

pure tar_header(name: Str, size: Int, mode: Int, kind: Str, link: Str) -> List[Int] {
  var out: List[Int] = []
  out += padded(ascii(name), 100, 0)
  out += padded(octal(mode, 7), 8, 0)
  out += padded(octal(0, 7), 8, 0)
  out += padded(octal(0, 7), 8, 0)
  out += padded(octal(size, 11), 12, 0)
  out += padded(octal(0, 11), 12, 0)
  out += [32, 32, 32, 32, 32, 32, 32, 32]
  out += ascii(kind)
  out += padded(ascii(link), 100, 0)
  out += ascii("ustar") + [0] + ascii("00")
  out += padded([], 32, 0)
  out += padded([], 32, 0)
  out += padded(octal(0, 7), 8, 0)
  out += padded(octal(0, 7), 8, 0)
  out += padded([], 155, 0)
  out += padded([], 12, 0)
  var total = 0
  for value in out { total += value }
  let check = padded(octal(total, 6), 8, 0)
  for index in range(6) { out[148 + index] = check[index] }
  out[154] = 0
  out[155] = 32
  out
}

pure tar_bytes(members: List[Member]) -> Result[Bytes, Error] {
  var out: List[Int] = []
  for member in members {
    out += tar_header(member.name, member.data.len(), member.mode, member.kind, member.link)
    for index in range(member.data.len()) { out += [member.data.byte_at(index) ?? 0] }
    let remainder = member.data.len() % 512
    if remainder != 0 { out += padded([], 512 - remainder, 0) }
  }
  out += padded([], 1024, 0)
  bytes.from_ints(out)
}

proc make_archive(path: Path, members: List[Member]) -> Result[Unit, Error] {
  let plain = path.parent() / (path.name() + ".tar")
  plain.write(tar_bytes(members)?)?
  archive.compress(plain, path, .Xz, collision: .Replace)?
  plain.remove()?
  Ok(())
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

proc setup_case(ctx: TestContext) -> Result[Case, Error] {
  let root = test.temp_dir(ctx, name: "setup test")?
  let assets = root / "assets"
  assets.mkdir()
  let home = root / "private home"
  let port_file = root / "port"
  let stop = root / "stop"
  var environment = current_env()?
  environment["BCTL_HOME"] = home.display()
  environment["SETUP_CALLS"] = (root / "calls").display()
  environment["SETUP_STATUS_HOME"] = (root / "status-home").display()
  let fixture = ctx.core_dir / "fixtures/http_server.xsh"
  let out_log = root / "server.out"
  let err_log = root / "server.err"
  let server = spawn process.command_argv(
    ctx.xsh_bin,
    [ctx.xsh_bin.display(), fixture.display(), assets.display(), port_file.display(), stop.display(), (root / "hold").display()],
    stdin: p"/dev/null",
    stdout: out_log,
    stderr: err_log,
  )?
  var ready = false
  for _ in range(200) {
    if port_file.exists()? and port_file.read_text()?.trim() != "" {
      ready = true
      break
    }
    time.sleep(50ms)
  }
  if !ready {
    let detail = if err_log.exists()? { err_log.read_text()? } else { "" }
    let _ = server.cancel(kill_after: 0s)
    return Err(failure(f"http fixture did not start: {detail}"))
  }
  let base = f"http://127.0.0.1:{port_file.read_text()?.trim()}"
  Case(
    root: root,
    assets: assets,
    home: home,
    cache: root / "cache",
    bin: root / "tool bin",
    env: environment,
    base: base,
    server: server,
    stop: stop,
  )
}

proc close_case(c: Case) -> Result[Unit, Error] {
  let _ = c.stop.write("")
  let _ = c.server.cancel(signal: "TERM", kill_after: 0s)
  Ok(())
}

proc assets_for(c: Case, commit: Str, extras: Map[Str, Extra] = {}) -> Result[setup.Pin, Error] {
  let release = "release-" + commit
  let version = f"0.1.0-{commit[..12]}"
  let root_name = f"bctl-{version}-{TRIPLE}"
  let name = root_name + ".tar.xz"
  var members: List[Member] = [
    Member(name: root_name + "/bin/bctl", data: bytes.from_text(FAKE_BCTL), mode: 0o755, kind: "0", link: ""),
    Member(name: root_name + "/runtime/nanos/nanos-krun", data: bytes.from_text("runtime"), mode: 0o755, kind: "0", link: ""),
    Member(name: root_name + "/runtime/nanos/firmware.fd", data: bytes.from_text("firmware"), mode: 0o644, kind: "0", link: ""),
    Member(name: root_name + "/runtime/nanos/firmware-license.txt", data: bytes.from_text("license"), mode: 0o644, kind: "0", link: ""),
    Member(name: root_name + "/runtime/nanos/lib/libkrun.dylib", data: bytes.from_text("library"), mode: 0o644, kind: "0", link: ""),
  ]
  for {key, value: extra} in extras {
    members += [Member(name: root_name + "/" + key, data: extra.data, mode: extra.mode, kind: "0", link: "")]
  }
  let archive_path = c.assets / name
  make_archive(archive_path, members)?
  let digest = hash.sha256(archive_path)?.hex()
  let manifest = Manifest(
    schema: 1,
    target: TRIPLE,
    commit: commit,
    release: release,
    version: version,
    archive: ManifestArchive(name: name, sha256: digest),
  )
  let manifest_path = c.assets / f"bctl-{TRIPLE}.manifest.json"
  manifest_path.write(json.encode(manifest)?)?
  let manifest_sha = hash.sha256(manifest_path)?.hex()
  var targets: Map[setup.PinTarget] = {}
  targets[TRIPLE] = setup.PinTarget(manifest_sha256: manifest_sha)
  Ok(setup.Pin(release: release, commit: commit, targets: targets))
}

proc install(c: Case, pin: setup.Pin, environment: Map[Str]? = null) -> Result[Unit, Error] {
  let active = environment ?? c.env
  setup.install_bctl(pin, TRIPLE, c.cache, c.bin, active, c.base)
}

proc bctl_status(c: Case, environment: Map[Str]) -> Result[Unit, Error] {
  let driver = c.bin / "bctl"
  let plan = process.command_argv(driver, [driver.display(), "status"], env: bytes_env(environment), env_clear: true, accept: [0])
  let _ = process.run(plan)?
  Ok(())
}

proc calls(c: Case) -> Result[List[Str], Error] {
  let file = c.root / "calls"
  if !file.exists()? { return Ok([]) }
  let text = file.read_text()?.trim_end()
  if text == "" { return Ok([]) }
  Ok(text.split("\n"))
}

proc expect_error(result: Result[Unit, Error], fragment: Str) -> Result[Unit, Error] {
  match result {
    Ok(_) => Err(failure(f"expected an error containing \"{fragment}\""))
    Err(e) => {
      if fragment in e.message { Ok(()) } else { Err(failure(f"expected \"{fragment}\" in \"{e.message}\"")) }
    }
  }
}

proc cache_entries(c: Case) -> Result[List[Str], Error] {
  var names: List[Str] = []
  for entry in fs.children(c.cache)? {
    names += [entry.name]
  }
  Ok(names)
}

pure same_names(before: List[Str], after: List[Str]) -> Bool {
  if before.len() != after.len() { return false }
  for name in before {
    if name not in after { return false }
  }
  for name in after {
    if name not in before { return false }
  }
  true
}

proc interrupt_install(c: Case, pin: setup.Pin, signal_name: Str, ctx: TestContext) -> Result[Unit, Error] {
  let hold = c.root / "hold"
  hold.write("")?
  let held = fp"{hold.display()}.held"
  let error_log = c.root / f"interrupt-{signal_name}.err"
  let helper = ctx.core_dir / "fixtures/setup_install.xsh"
  let before = cache_entries(c)?
  let first = (c.cache / "current").readlink()?
  let manifest_sha = pin.targets.get(TRIPLE)?.manifest_sha256
  let child = spawn process.command_argv(
    ctx.xsh_bin,
    [ctx.xsh_bin.display(), helper.display(), TRIPLE, pin.release, pin.commit, manifest_sha, c.cache.display(), c.bin.display(), c.base],
    env: bytes_env(c.env),
    env_clear: true,
    stdin: p"/dev/null",
    stdout: p"/dev/null",
    stderr: error_log,
  )?
  let outcome = try {
    var holding = false
    for _ in range(200) {
      if held.exists()? { holding = true; break }
      time.sleep(50ms)
    }
    let detail = if error_log.exists()? { error_log.read_text()? } else { "" }
    test.ok(holding, f"fixture server did not withhold the download for {signal_name}: {detail}")?
    process.kill(child.pid, signal_name)?
    let done = process.wait_timeout([child], 10s)?
    guard let finished = done else {
      return Err(failure(f"interrupted setup did not exit for {signal_name}"))
    }
    let status = finished.status
    test.ok(status.signaled(), f"setup did not end by {signal_name}")?
    test.eq(status.signal_number() ?? -1, if signal_name == "INT" { 2 } else { 15 }, f"signal for {signal_name}")?
    test.eq((c.cache / "current").readlink()?.display(), first.display(), f"current changed after {signal_name}")?
    let after = cache_entries(c)?
    let before_text = before.join(separator: ", ")
    let after_text = after.join(separator: ", ")
    test.ok(same_names(before, after), f"stage directory remained after {signal_name}: before={before_text} after={after_text}")?
    ()
  }
  let _ = child.cancel(signal: "KILL", kill_after: 0s)
  outcome
}

test success_idempotence_and_home_override { |ctx|
  let c = setup_case(ctx)?
  let outcome = try {
    let pin = assets_for(c, COMMIT_A)?
    install(c, pin)?
    let first = (c.cache / "current").readlink()?
    install(c, pin)?
    test.eq((c.cache / "current").readlink()?.display(), first.display(), "current link changed")?
    bctl_status(c, c.env)?
    test.eq((c.root / "status-home").read_text()?, c.home.display(), "shim home")?
    test.eq(calls(c)?, ["image pull", "doctor", "image pull", "doctor", "status"], "calls")?
    ()
  }
  close_case(c)?
  outcome?
}

test default_home_is_shared_by_setup_and_shim { |ctx|
  let c = setup_case(ctx)?
  let outcome = try {
    let pin = assets_for(c, COMMIT_A)?
    var environment = c.env.remove("BCTL_HOME").remove("XDG_DATA_HOME")
    environment["HOME"] = c.root.display()
    install(c, pin, environment)?
    let expected = setup.app_home(environment)?
    bctl_status(c, environment)?
    test.eq((c.root / "status-home").read_text()?, expected.display(), "default home")?
    test.eq(calls(c)?, ["image pull", "doctor", "status"], "calls")?
    ()
  }
  close_case(c)?
  outcome?
}

test bad_digest_and_unsafe_member_preserve_current { |ctx|
  let c = setup_case(ctx)?
  let outcome = try {
    let pin = assets_for(c, COMMIT_A)?
    install(c, pin)?
    let first = (c.cache / "current").readlink()?
    let archive = c.assets / f"bctl-0.1.0-{COMMIT_A[..12]}-{TRIPLE}.tar.xz"
    archive.write(b"corrupt")?
    expect_error(install(c, pin), "checksum mismatch")?
    test.eq((c.cache / "current").readlink()?.display(), first.display(), "current link changed after bad digest")?
    let pin_unsafe = assets_for(c, COMMIT_A, {"../../escape": Extra(data: b"bad", mode: 0o755)})?
    expect_error(install(c, pin_unsafe), "unsafe")?
    test.ok(!(c.root / "escape").exists()?, "escape exists")?
    test.eq((c.cache / "current").readlink()?.display(), first.display(), "current link changed after unsafe member")?
    ()
  }
  close_case(c)?
  outcome?
}

test rejects_extra_executable_and_symlink { |ctx|
  let c = setup_case(ctx)?
  let outcome = try {
    let pin = assets_for(c, COMMIT_A, {"bin/extra": Extra(data: b"bad", mode: 0o755)})?
    expect_error(install(c, pin), "unexpected archive member")?
    let name = f"bctl-0.1.0-{COMMIT_A[..12]}-{TRIPLE}"
    let archive = c.root / "link.tar.xz"
    make_archive(archive, [Member(name: name + "/bin/bctl", data: b"", mode: 0o777, kind: "2", link: "../../outside")])?
    let destination = c.root / "extracted"
    destination.mkdir()
    expect_error(setup.extract_archive(archive, destination, name), "unexpected archive member")?
    ()
  }
  close_case(c)?
  outcome?
}

test doctor_failure_does_not_switch { |ctx|
  let c = setup_case(ctx)?
  let outcome = try {
    let pin = assets_for(c, COMMIT_A)?
    install(c, pin)?
    let first = (c.cache / "current").readlink()?
    let pin_b = assets_for(c, COMMIT_B)?
    let image = c.home / "images" / "sample.img"
    image.write("previous")?
    var environment = c.env
    environment["FAIL_DOCTOR"] = "1"
    let failed = install(c, pin_b, environment)
    test.ok(failed is Err(_), "doctor failure expected")?
    test.eq((c.cache / "current").readlink()?.display(), first.display(), "current link switched")?
    test.eq(image.read_text()?, "previous", "installed image changed")?
    ()
  }
  close_case(c)?
  outcome?
}

test interruption_cleans_stage_and_preserves_current { |ctx|
  for signal_name in ["INT", "TERM"] {
    let c = setup_case(ctx)?
    let outcome = try {
      let pin_a = assets_for(c, COMMIT_A)?
      install(c, pin_a)?
      let pin_b = assets_for(c, COMMIT_B)?
      interrupt_install(c, pin_b, signal_name, ctx)?
      ()
    }
    close_case(c)?
    outcome?
  }
  Ok(())
}
