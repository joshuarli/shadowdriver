##! Exercise shadowdriver-tab against a disposable local Chromium and two origins.

const LINE_LIMIT = 41 * 1024 * 1024

error Failure = Failed

type TabInfo = {id: Str, url: Str}
type Server = {base: Str, handle: ProcessHandle, stop: Path}
type Chrome = {control: Str, handle: ProcessHandle}
type Driver = {handle: ProcessHandle}
type Check = {command: Any, error: Str}
type UsageCase = {args: List[Str], code: Int, stdout: Str, stderr: Str}

pure failure(message: Str) -> Error {
  Failure.Failed(message)
}

proc check(condition: Bool, message: Str) -> Result[Unit, Error] {
  if condition { Ok(()) } else { Err(failure(message)) }
}

proc read_head(conn: TcpConnection) -> Result[Str, Error] {
  var buffer = b""
  while b"\r\n\r\n" not in buffer {
    let chunk = conn.recv(65536, timeout: 10s)?
    if chunk == b"" { break }
    buffer = bytes.concat([buffer, chunk])
  }
  Ok(buffer.utf8() ?? "")
}

proc respond(conn: TcpConnection, status: Str, headers: Str, body: Bytes) -> Result[Unit, Error] {
  let head = f"HTTP/1.1 {status}\r\n{headers}Content-Length: {body.len()}\r\nConnection: close\r\n\r\n"
  let sent = conn.send(bytes.concat([bytes.from_text(head), body]), timeout: 30s)
  let _ = conn.close()
  match sent {
    Ok(_) => Ok(())
    Err(_) => Ok(())
  }
}

proc handle_request(conn: TcpConnection, stop: Path, target: Path) -> Result[Unit, Error] {
  let head = match read_head(conn) {
    Ok(found) => found
    Err(_) => {
      let _ = conn.close()
      return Ok(())
    }
  }
  let pieces = head.split("\r\n")[0].split(" ")
  let request_target = if pieces.len() >= 2 { pieces[1] } else { "/" }
  let path = request_target.split("?")[0]
  if path == "/abort" {
    let _ = conn.close()
    return Ok(())
  }
  if path == "/slow" {
    let deadline = time.monotonic()? + 20000000000
    while !stop.exists()? and time.monotonic()? < deadline {
      time.sleep(100ms)
    }
    let _ = conn.close()
    return Ok(())
  }
  if path == "/redirect" {
    let location = if target.exists()? { target.read_text()?.trim() } else { "" }
    return respond(conn, "302 Found", f"Location: {location}\r\n", b"")
  }
  let limited = path == "/probe" and request_target.ends_with("limited")
  let status = if limited { "429 Too Many Requests" } else { "200 OK" }
  let remaining = if limited { "0" } else { "7" }
  let headers = f"Content-Type: text/html\r\nX-Remaining: {remaining}\r\n"
  let body = if path == "/probe" {
    bytes.from_text(request_target)
  } else {
    bytes.from_text("<script>fetch('/probe?first',{headers:{'X-Test':'fixture'}}).then(r => r.text())</script>")
  }
  respond(conn, status, headers, body)
}

proc serve_worker(listener: TcpListener, stop: Path, target: Path) -> Result[Int, Error] {
  while !stop.exists()? {
    match listener.accept(timeout: 100ms) {
      Ok(conn) => {
        let _ = handle_request(conn, stop, target)
      }
      Err(e) => {
        continue when e is Timeout
        return Ok(0)
      }
    }
  }
  Ok(0)
}

proc serve_child(argv: List[Str]) -> Result[Unit, Error] {
  if argv.len() < 4 { return Err(failure("server needs port, stop and target paths")) }
  let port_file = fp"{argv[1]}"
  let stop = fp"{argv[2]}"
  let target = fp"{argv[3]}"
  let listener = net.listen("127.0.0.1", 0)?
  port_file.write_atomic(f"{listener.port}\n")?
  let _ = range(8) |> par-map(jobs: 8) { |_| serve_worker(listener, stop, target)? }
  Ok(())
}

proc start_server(dir: Path, role: Str, target_file: Path) -> Result[Server, Error] {
  let port_file = dir / f"{role}-port"
  let stop = dir / f"{role}-stop"
  let out = dir / f"{role}-out"
  let err = dir / f"{role}-err"
  let script = path.absolute(process.script_path()?)?
  let exe = applet.current_exe()?
  let handle = spawn process.command_argv(
    exe,
    [exe.display(), script.display(), "serve", port_file.display(), stop.display(), target_file.display()],
    stdin: p"/dev/null",
    stdout: out,
    stderr: err,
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
    let detail = if err.exists()? { err.read_text()? } else { "" }
    let _ = handle.cancel(signal: "KILL", kill_after: 0s)
    return Err(failure(f"tab server did not start: {detail}"))
  }
  let base = f"http://127.0.0.1:{port_file.read_text()?.trim()}"
  Ok(Server(base: base, handle: handle, stop: stop))
}

pure handle_gone(error: Error) -> Bool {
  "process handle" in error.message and "is no longer live" in error.message
}

proc stop_server(server: Server) -> Result[Unit, Error] {
  let _ = server.stop.write("")
  let done = match process.wait_timeout([server.handle], 5s) {
    Ok(value) => value
    Err(e) => {
      if handle_gone(e) { return Ok(()) }
      return Err(e)
    }
  }
  if done == null {
    let _ = server.handle.cancel(signal: "KILL", kill_after: 0s)
    return Err(failure("tab server did not stop"))
  }
  Ok(())
}

proc resolve_executable(name: Str) -> Result[Path, Error] {
  if "/" in name { return Ok(fp"{name}") }
  match process.which(name) {
    Ok(found) => Ok(found)
    Err(_) => Err(failure(f"executable not found: {name}"))
  }
}

proc resolve_driver() -> Result[Path, Error] {
  let named = env.get("SHADOWDRIVER_TAB") ?? ""
  if named != "" { return resolve_executable(named) }
  let local = p"target/debug/shadowdriver-tab"
  if local.exists()? { return Ok(local) }
  match process.which("shadowdriver-tab") {
    Ok(found) => Ok(found)
    Err(_) => Ok(local)
  }
}

proc tabs(control_url: Str) -> Result[Map[Str], Error] {
  var listed: Map[Str] = {}
  for query in ["?for_tab", ""] {
    let response = net.request({method: "GET", url: control_url + "/json/list" + query, timeout: 5s, fail_status: true})?
    let targets = json.decode(response.body.utf8()?)?.require(List[TabInfo])?
    for tab in targets {
      listed[tab.id] = tab.url
    }
  }
  var filtered: Map[Str] = {}
  for {key, value} in listed {
    if !value.starts_with("chrome-extension://") {
      filtered[key] = value
    }
  }
  Ok(filtered)
}

proc write_stdin(handle: ProcessHandle, text: Str) -> Result[Unit, Error] {
  let data = bytes.from_text(text)
  var sent = 0
  while sent < data.len() {
    match handle.write_stdin(data[sent..], timeout: 5s) {
      Ok(count) => sent += count
      Err(e) => return Err(failure(f"driver stdin failed: {e.message}"))
    }
  }
  Ok(())
}

proc read_reply(handle: ProcessHandle, limit_ms: Int) -> Result[Any, Error] {
  match handle.read_stdout_line(LINE_LIMIT, timeout: time.millis(limit_ms)) {
    Ok(found) => {
      if found == null { return Err(failure("driver closed its output")) }
      let raw = found ?? b""
      json.decode(raw.utf8()?)
    }
    Err(e) => Err(failure(f"driver reply failed: {e.message}"))
  }
}

proc driver_open(control_url: Str, origin: Str, driver: Path) -> Result[Driver, Error] {
  let handle = process.spawn_duplex(process.command_argv(driver, [driver.display(), "-", origin]), 120s)?
  write_stdin(handle, control_url + "\n")?
  let first = read_reply(handle, 30000)?
  let fields = first.require(Map[Any])?
  let ok_value = json.get(first, ["ok"])?.require(Bool)?
  let value = json.get(first, ["value"])?
  check(fields.len() == 2 and ok_value and value == null, f"driver did not open a tab: {json.encode(first)?}")?
  Ok(Driver(handle: handle))
}

proc driver_send(d: Driver, command: Any) -> Result[Unit, Error] {
  write_stdin(d.handle, json.encode(command)? + "\n")
}

proc driver_call(d: Driver, command: Any) -> Result[Any, Error] {
  driver_send(d, command)?
  read_reply(d.handle, 60000)
}

proc driver_finish(d: Driver) -> Result[Unit, Error] {
  d.handle.close_stdin()?
  let deadline = time.monotonic()? + 10000000000
  var drained = b""
  while true {
    match d.handle.read_stdout(65536, timeout: 100ms) {
      Ok(chunk) => {
        if chunk == null { break }
        drained = bytes.concat([drained, chunk ?? b""])
      }
      Err(e) => {
        if e is ProcessError.Timeout {
          if time.monotonic()? > deadline {
            return Err(failure("driver stdout did not close within 10s"))
          }
          continue
        }
        return Err(failure(f"driver stdout failed: {e.message}"))
      }
    }
  }
  if !drained.is_empty() {
    return Err(failure(f"unexpected driver output: {drained.decode_lossy()}"))
  }
  let status = wait d.handle?
  if !status.ok { return Err(failure("driver did not exit cleanly")) }
  Ok(())
}

proc usage(driver: Path, control_url: Str, origin: Str) -> Result[Unit, Error] {
  let cases: List[UsageCase] = [
    UsageCase(args: [], code: 0, stdout: "Usage: shadowdriver-tab CONTROL ORIGIN", stderr: ""),
    UsageCase(args: [control_url, "--help"], code: 0, stdout: "Maintained by Joshua Li: https://github.com/joshuarli/shadowdriver", stderr: ""),
    UsageCase(args: [control_url], code: 2, stdout: "", stderr: "shadowdriver-tab -h"),
    UsageCase(args: ["http://127.0.0.1:1", origin], code: 1, stdout: "", stderr: "attach failed"),
    UsageCase(args: ["-", origin], code: 1, stdout: "", stderr: "expected an endpoint"),
  ]
  for item in cases {
    let argv = [driver.display()] + item.args
    let plan = process.command_argv(driver, argv, stdin: p"/dev/null", timeout: 20s)
    let done = process.capture(plan)?
    let code = done.status.exit_code() ?? -1
    let stdout_text = done.stdout.decode_lossy()
    let stderr_text = done.stderr.decode_lossy()
    check(code == item.code and item.stdout in stdout_text and item.stderr in stderr_text,
      f"usage {json.encode(item.args)?}: code={code} stdout={json.encode(stdout_text)?} stderr={json.encode(stderr_text)?}")?
    check((stdout_text != "") == (code == 0) and (stderr_text != "") == (code != 0),
      f"usage streams {json.encode(item.args)?}: code={code} stdout={json.encode(stdout_text)?} stderr={json.encode(stderr_text)?}")?
  }
  Ok(())
}

proc start_chrome(dir: Path, chrome_bin: Path) -> Result[Chrome, Error] {
  let profile = dir / "profile"
  profile.mkdir()
  let plan = process.command_argv(
    chrome_bin,
    [
      chrome_bin.display(), "--headless", "--no-first-run", "--no-default-browser-check",
      "--disable-background-networking", "--disable-component-update", "--disable-default-apps",
      "--disable-sync", "--disable-client-side-phishing-detection", "--use-mock-keychain",
      "--password-store=basic", "--remote-debugging-port=0", f"--user-data-dir={profile.display()}",
      "about:blank",
    ],
    stdin: p"/dev/null",
    stdout: p"/dev/null",
    stderr: p"/dev/null",
  )
  let handle = spawn plan?
  let port_file = profile / "DevToolsActivePort"
  var ready = false
  for _ in range(200) {
    if port_file.exists()? and port_file.read_text()?.trim() != "" {
      ready = true
      break
    }
    time.sleep(50ms)
  }
  if !ready {
    let _ = handle.cancel(signal: "KILL", kill_after: 0s)
    return Err(failure("Chromium did not expose a debugging port"))
  }
  let lines = port_file.read_text()?.trim_end().split("\n")
  let control_url = f"http://127.0.0.1:{lines[0].trim()}"
  Ok(Chrome(control: control_url, handle: handle))
}

proc stop_chrome(chrome: Chrome) -> Result[Unit, Error] {
  let _ = process.kill(chrome.handle.pid, signal: "TERM")
  let done = match process.wait_timeout([chrome.handle], 10s) {
    Ok(value) => value
    Err(e) => {
      if handle_gone(e) { return Ok(()) }
      return Err(e)
    }
  }
  if done == null {
    let _ = chrome.handle.cancel(signal: "KILL", kill_after: 0s)
    return Err(failure("Chromium did not exit after SIGTERM"))
  }
  Ok(())
}

proc cleanup_running(chrome: Chrome?, origin: Server?, other: Server?) -> List[Str] {
  var problems: List[Str] = []
  if let active = chrome {
    match stop_chrome(active) {
      Ok(_) => {}
      Err(e) => problems += [f"Chromium: {e.message}"]
    }
  }
  if let active = origin {
    match stop_server(active) {
      Ok(_) => {}
      Err(e) => problems += [f"origin server: {e.message}"]
    }
  }
  if let active = other {
    match stop_server(active) {
      Ok(_) => {}
      Err(e) => problems += [f"other server: {e.message}"]
    }
  }
  problems
}

proc report_problems(problems: List[Str]) {
  for problem in problems {
    eprint f"shadowdriver-tab test: cleanup failed: {problem}"
  }
}

# Chrome acknowledges a close before the tab leaves its list.
proc settles(control_url: Str, wanted: Map[Str]) -> Result[Bool, Error] {
  for _ in range(100) {
    return true when tabs(control_url)? == wanted
    time.sleep(50ms)
  }
  false
}

proc exercise(control_url: Str, origin: Str, other: Str, driver_path: Path) -> Result[Unit, Error] {
  let before = tabs(control_url)?
  check(!before.is_empty(), "Chrome reported no tabs")?
  let driver = driver_open(control_url, origin, driver_path)?
  let opened = tabs(control_url)?
  check(opened.len() > before.len(), "driver did not open a tab")?

  let page = driver_call(driver, {op: "navigate", url: origin + "/", paths: ["/probe"], headers: ["x-test"]})?
  check(json.encode(page)? == json.encode({ok: true, value: origin + "/"})?,
    f"navigate reply: {json.encode(page)?}")?

  let held = driver_call(driver, {op: "evaluate", path: "/probe", function: "r => [r.url, r.headers['x-test']]"})?
  let held_value = json.get(held, ["value"])?.require(List[Str])?
  check(held_value == [origin + "/probe?first", "fixture"], f"held request: {json.encode(held)?}")?

  let first = driver_call(driver, {op: "response", path: "/probe", headers: ["x-remaining", "absent"]})?
  let first_value = json.get(first, ["value"])?
  let want_first = {url: origin + "/probe?first", status: 200, headers: {"x-remaining": "7"}, body: "/probe?first"}
  check(json.encode(first_value)? == json.encode(want_first)?, f"first response: {json.encode(first)?}")?

  let fetches = "async () => { for (const q of ['a', 'limited']) await (await fetch('/probe?' + q)).text(); return 2 }"
  let fetched = driver_call(driver, {op: "evaluate", function: fetches})?
  check(json.get(fetched, ["value"])?.require(Int)? == 2, f"fetch result: {json.encode(fetched)?}")?

  let second = driver_call(driver, {op: "response", path: "/probe"})?
  let second_value = json.get(second, ["value"])?
  check(json.get(second_value, ["body"])? == "/probe?a", f"ordered response body: {json.encode(second)?}")?

  let limited_reply = driver_call(driver, {op: "response", path: "/probe", headers: ["x-remaining"]})?
  let limited = json.get(limited_reply, ["value"])?
  let limited_status = json.get(limited, ["status"])?
  let limited_headers = json.get(limited, ["headers"])?
  check(limited_status == 429 and json.encode(limited_headers)? == json.encode({"x-remaining": "0"})?,
    f"limited response: {json.encode(limited_reply)?}")?

  let posts = "async () => { for (const q of ['b', 'c']) await (await fetch('/probe?' + q, {method: 'POST', body: 'sent=' + q})).text(); return (await fetch('/probe?d')).text() }"
  let _ = driver_call(driver, {op: "evaluate", function: posts})?
  let sent = driver_call(driver, {op: "response", path: "/probe", request_body: true})?
  check(json.get(sent, ["value", "request_body"])? == "sent=b", f"request body: {json.encode(sent)?}")?
  let unasked = driver_call(driver, {op: "response", path: "/probe"})?
  check(!("request_body" in json.get(unasked, ["value"])?.require(Map[Any])?), f"request body was not asked for: {json.encode(unasked)?}")?
  let bodiless = driver_call(driver, {op: "response", path: "/probe", request_body: true})?
  check(json.get(bodiless, ["value", "request_body"])? == null, f"absent request body: {json.encode(bodiless)?}")?

  let narrow = {width: 390, height: 844, deviceScaleFactor: 1, mobile: false}
  let resized = driver_call(driver, {op: "command", method: "Emulation.setDeviceMetricsOverride", params: narrow})?
  check(json.encode(resized)? == json.encode({ok: true, value: {}})?, f"command reply: {json.encode(resized)?}")?
  let width = driver_call(driver, {op: "evaluate", function: "() => innerWidth"})?
  check(json.get(width, ["value"])? == 390, f"width after the command: {json.encode(width)?}")?

  let checks: List[Check] = [
    Check(command: {op: "response", path: "/probe", timeout_ms: 200}, error: "timed out"),
    Check(command: {op: "evaluate", path: "/other", function: "r => r", timeout_ms: 200}, error: "timed out"),
    Check(command: {op: "evaluate", function: "() => { throw new Error('page failure') }"}, error: "page failure"),
    Check(command: {op: "evaluate", function: "() => 'x'.repeat(41 * 1024 * 1024)"}, error: "result too large"),
    Check(command: {op: "evaluate"}, error: "expected a string"),
    Check(command: {op: "response", path: "/probe", request_body: "yes"}, error: "expected a boolean"),
    Check(command: {op: "other"}, error: "unknown op"),
    Check(command: {op: "command", method: "Page.nothing"}, error: "Page.nothing"),
    Check(command: {op: "command", method: "Runtime.evaluate", params: {expression: "new Promise(() => {})", awaitPromise: true}, timeout_ms: 200}, error: "timed out"),
    Check(command: {op: "command", method: "Page.reload", params: []}, error: "expected an object"),
    Check(command: {op: "navigate", url: other + "/"}, error: "unexpected origin"),
    Check(command: {op: "show", url: other + "/"}, error: "unexpected origin"),
    Check(command: {op: "navigate", url: origin + "/abort"}, error: "navigate failed"),
  ]
  for item in checks {
    let result = driver_call(driver, item.command)?
    let ok_value = json.get(result, ["ok"])?.require(Bool)?
    let message = json.get(result, ["error"])?.require(Str)?
    let timed = json.get(result, ["timed_out"])?.require(Bool)?
    check(!ok_value and item.error in message and timed == (item.error == "timed out"),
      f"error case {item.error}: {json.encode(result)?}")?
  }

  let redirected = driver_call(driver, {op: "navigate", url: origin + "/redirect"})?
  let redirected_ok = json.get(redirected, ["ok"])?.require(Bool)?
  let redirected_timed = json.get(redirected, ["timed_out"])?.require(Bool)?
  check(!redirected_ok and !redirected_timed, f"redirect reply: {json.encode(redirected)?}")?

  let _ = driver_call(driver, {op: "evaluate", function: "() => { location.href = '" + other + "' }"})?
  var reached = false
  var away: Any = null
  for _ in range(100) {
    away = driver_call(driver, {op: "evaluate", function: "() => 1"})?
    let away_ok = json.get(away, ["ok"])?.require(Bool)?
    if !away_ok {
      let message = json.get(away, ["error"])?.require(Str)?
      if "unexpected origin" in message {
        reached = true
        break
      }
    }
    time.sleep(50ms)
  }
  check(reached, f"evaluate did not reject the foreign origin: {json.encode(away)?}")?

  write_stdin(driver.handle, "[]\n")?
  let invalid = read_reply(driver.handle, 60000)?
  check(json.get(invalid, ["ok"])?.require(Bool)? == false, f"invalid command reply: {json.encode(invalid)?}")?

  let back = driver_call(driver, {op: "navigate", url: origin + "/", paths: ["/probe"], headers: ["x-test"]})?
  check(json.get(back, ["ok"])?.require(Bool)?, f"navigate back reply: {json.encode(back)?}")?
  let hidden = tabs(control_url)?
  let shown_url = origin + "/?shown"
  check(json.get(driver_call(driver, {op: "show", url: shown_url})?, ["ok"])? == true, "show failed")?
  check(shown_url in tabs(control_url)?.values(), "show did not open the page")?
  check(json.get(driver_call(driver, {op: "hide"})?, ["ok"])? == true, "hide failed")?
  check(settles(control_url, hidden)?, "hide did not close the page")?
  check(json.get(driver_call(driver, {op: "show", url: shown_url})?, ["ok"])? == true, "second show failed")?
  driver_finish(driver)?
  check(settles(control_url, before)?, "tabs changed after end of input")?

  let slow = driver_open(control_url, origin, driver_path)?
  driver_send(slow, {op: "navigate", url: origin + "/slow"})?
  time.sleep(500ms)
  let began = time.monotonic()?
  driver_finish(slow)?
  check(time.monotonic()? - began < 5000000000, "closing stdin while navigating took too long")?
  check(tabs(control_url)? == before, "tabs changed after slow navigation")?

  let killed = driver_open(control_url, origin, driver_path)?
  driver_send(killed, {op: "navigate", url: origin + "/slow"})?
  time.sleep(500ms)
  process.kill(killed.handle.pid, signal: "KILL")?
  let _ = wait killed.handle?
  check(settles(control_url, before)?, "tabs remained after SIGKILL")?
  Ok(())
}

type Running = {chrome: Chrome?, origin: Server?, other: Server?, cleaned: Bool}

proc run_test(dir: Path, driver: Path, chrome_bin: Path) -> Result[Unit, Error] {
  let target_file = dir / "redirect-target"
  var running = Running(chrome: null, origin: null, other: null, cleaned: false)
  defer {
    if !running.cleaned {
      report_problems(cleanup_running(running.chrome, running.origin, running.other))
    }
  }
  let origin = start_server(dir, "origin", target_file)?
  running.origin = origin
  let other = start_server(dir, "other", target_file)?
  running.other = other
  let chrome = start_chrome(dir, chrome_bin)?
  running.chrome = chrome
  let outcome = try {
    target_file.write_atomic(other.base + "\n")?
    usage(driver, chrome.control, origin.base)?
    exercise(chrome.control, origin.base, other.base, driver)?
    ()
  }
  let problems = cleanup_running(chrome, origin, other)
  running.cleaned = true
  match outcome {
    Err(e) => {
      report_problems(problems)
      Err(e)
    }
    Ok(_) => {
      if problems.is_empty() {
        Ok(())
      } else {
        report_problems(problems)
        Err(failure("cleanup failed: " + problems.join(separator: "; ")))
      }
    }
  }
}

proc run_all() -> Result[Unit, Error] {
  let chrome_value = env.get("SHADOWDRIVER_CHROMIUM_BINARY") ?? ""
  check(chrome_value != "", "SHADOWDRIVER_CHROMIUM_BINARY is required")?
  let chrome_bin = resolve_executable(chrome_value)?
  let driver = resolve_driver()?
  let root = fs.tempdir()?
  let dir = root.host_path()?
  var root_cleaned = false
  defer {
    if !root_cleaned {
      let _ = root.close()
    }
  }
  let outcome = try {
    run_test(dir, driver, chrome_bin)?
    ()
  }
  root_cleaned = true
  let closed = root.close()
  match outcome {
    Err(e) => Err(e)
    Ok(_) => closed
  }
}

if !args.is_empty() and args[0] == "serve" {
  match serve_child(args) {
    Ok(_) => exit 0
    Err(e) => {
      eprint f"tab server: {e.message}"
      exit 1
    }
  }
}

let signal_root = fs.tempdir()?
let signal_marker = fp"{signal_root.host_path()?}/signal"
defer {
  let caught = signal_marker.read_text() ?? ""
  let _ = signal_root.close()
  if caught != "" {
    let _ = try { io.flush_stdout() }
    let _ = try { io.flush_stderr() }
    let _ = try { process.set_signal_action(caught, "default") }
    let _ = try { unix.exec(process.command_argv("/bin/kill", ["kill", "-s", caught, f"{process.current_pid()?}"])) }
  }
}
on SIGINT [fs, process, io, error] {
  signal_marker.write("INT")?
}
on SIGTERM [fs, process, io, error] {
  signal_marker.write("TERM")?
}

match run_all() {
  Ok(_) => {}
  Err(e) => {
    eprint f"shadowdriver-tab test: {e.message}"
    exit 1
  }
}
