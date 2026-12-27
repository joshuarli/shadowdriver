##! Provision the pinned Rust toolchain and bctl release for local development.
use setup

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

match setup.start() {
  Ok(_) => print "Setup complete. Run make install to place the grab command."
  Err(e) => {
    eprint f"setup: {e.message}"
    exit 1
  }
}
