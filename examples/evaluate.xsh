cli main(driver: Path, url: Str, expression: Path) {
  tempdir dir {
    let profile = dir / "chromium"
    let raw = run.text --timeout=60s $driver $profile $url < $expression
    print (json.encode(json.decode(raw)?)?)
  }
}
