use setup

match setup.start() {
  Ok(_) => print "Setup complete. Run make install to place the grab command."
  Err(e) => {
    eprint f"setup: {e.message}"
    exit 1
  }
}
