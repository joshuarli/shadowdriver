##! Run one setup.install_bctl against fixture assets for interruption tests.
use setup

proc current_env() -> Result[Map[Str], Error] {
  var found: Map[Str] = {}
  for item in env.list()? {
    found[item.name] = item.value
  }
  Ok(found)
}

proc install_from_args() -> Result[Unit, Error] {
  if args.len() < 7 { fail "missing setup fixture arguments" }
  var targets: Map[setup.PinTarget] = {}
  targets[args[0]] = setup.PinTarget(manifest_sha256: args[3])
  let pin = setup.Pin(release: args[1], commit: args[2], targets: targets)
  setup.install_bctl(pin, args[0], fp"{args[4]}", fp"{args[5]}", current_env()?, args[6])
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

match install_from_args() {
  Ok(_) => {}
  Err(e) => {
    eprint f"setup: {e.message}"
    exit 1
  }
}
