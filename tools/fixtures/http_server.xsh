##! Serve fixture files for native tests over loopback.

proc read_head(conn: TcpConnection) -> Result[Str, Error] {
  var buffer = b""
  while b"\r\n\r\n" not in buffer {
    let chunk = conn.recv(65536, timeout: 10s)?
    if chunk == b"" { break }
    buffer = bytes.concat([buffer, chunk])
  }
  Ok(buffer.utf8() ?? "")
}

proc respond(conn: TcpConnection, status: Str, body: Bytes) -> Result[Unit, Error] {
  let head = f"HTTP/1.1 {status}\r\nContent-Length: {body.len()}\r\nConnection: close\r\n\r\n"
  let sent = conn.send(bytes.concat([bytes.from_text(head), body]), timeout: 30s)
  let _ = conn.close()
  match sent {
    Ok(_) => Ok(())
    Err(_) => Ok(())
  }
}

let assets = fp"{args[0]}"
let port_file = fp"{args[1]}"
let stop_file = fp"{args[2]}"
let hold_file = if args.len() >= 4 { fp"{args[3]}" } else { fp"" }
let listener = net.listen("127.0.0.1", 0)?
port_file.write_atomic(f"{listener.port}\n")?
while !stop_file.exists()? {
  match listener.accept(timeout: 100ms) {
    Ok(conn) => {
      let head = read_head(conn)?
      let pieces = head.split("\r\n")[0].split(" ")
      let target = if pieces.len() >= 2 { pieces[1] } else { "/" }
      let raw = target.split("?")[0]
      let name = if raw.starts_with("/") { raw[1..] } else { raw }
      if hold_file != "" and hold_file.exists()? {
        let _ = fp"{hold_file.display()}.held".write_atomic(target)
        let deadline = time.monotonic()? + 30000000000
        while !stop_file.exists()? and time.monotonic()? < deadline {
          time.sleep(50ms)
        }
        let _ = conn.close()
      } else if name != "" and !name.starts_with("/") and !(".." in name.split("/")) and (assets / name).exists()? and !(assets / name).is_dir()? {
        let file = assets / name
        respond(conn, "200 OK", file.read_bytes()?)?
      } else {
        respond(conn, "404 Not Found", b"")?
      }
    }
    Err(e) => {
      continue when e is Timeout
      break
    }
  }
}
