##! Compare two fingerprint.js JSON captures, including nested values.

pure kind_of(value: Any) -> Str {
  if value is Int { return "int" }
  if value is Float { return "float" }
  if value is Bool { return "bool" }
  if value is Str { return "str" }
  if value is List[Any] { return "list" }
  if value is Map[Any] { return "map" }
  if value == null { return "null" }
  "other"
}

pure differences(before: Any, after: Any, path: Str) -> Result[List[Any], Error] {
  if before is Map[Any] and after is Map[Any] {
    let left = before.require(Map[Any])?
    let right = after.require(Map[Any])?
    var keys: List[Str] = []
    for key in left.keys() { keys += [key] }
    for key in right.keys() {
      if key not in left { keys += [key] }
    }
    keys = keys |> unique-by . |> sort()
    var found: List[Any] = []
    for key in keys {
      let child = f"{path}.{key}"
      if key not in left {
        var item: Map[Any] = {}
        item["kind"] = "added"
        item["path"] = child
        item["after"] = right.get(key)?
        found += [item]
      } else if key not in right {
        var item: Map[Any] = {}
        item["kind"] = "removed"
        item["path"] = child
        item["before"] = left.get(key)?
        found += [item]
      } else {
        found += differences(left.get(key)?, right.get(key)?, child)?
      }
    }
    return Ok(found)
  }
  if kind_of(before) != kind_of(after) or before != after {
    var item: Map[Any] = {}
    item["kind"] = "changed"
    item["path"] = path
    item["before"] = before
    item["after"] = after
    return Ok([item])
  }
  Ok([])
}

cli main(before: Path, after: Path) {
  match try {
    let left = json.read(before)?
    let right = json.read(after)?
    let found = differences(left, right, "$")?
    json.encode(found, pretty: true, ensure_ascii: false)?
  } {
    Ok(text) => print $text
    Err(e) => {
      eprint f"{e.message}"
      exit 1
    }
  }
}
