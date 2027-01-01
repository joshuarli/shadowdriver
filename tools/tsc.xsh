##! Type-check the embedded browser programs, or compile them into ts/browser/generated.
##!
##! Runs TypeScript's native compiler from its pinned npm package, which needs no Node.

use setup

type Release = {package: Str, sha256: Str}
type Pin = {version: Str, hosts: Map[Release]}

error CompilerError = Unsupported(message: Str)

proc compiler(root: Path) -> Result[Path, Error] {
  let pin = json.read(root / "tools/tsc-release.json")?.require(Pin)?
  let identity = system.uname()?
  let host = f"{identity.sysname} {identity.machine}"
  guard let release = pin.hosts.get(host) ?? null else { return Err(CompilerError.Unsupported(f"no pinned TypeScript compiler for {host}")) }
  let name = f"{release.package}-{pin.version}"
  let cache = root / ".work/setup/tsc"
  let installed = cache / f"{name}-{release.sha256[..12]}"
  let binary = installed / "package/lib/tsc"
  return binary if binary.exists()?
  cache.mkdir(parents: true)?
  let stage_root = fs.tempdir_in(cache)?
  defer { stage_root.close()? }
  let stage = stage_root.host_path()?
  let package = stage / "package.tgz"
  setup.download(f"https://registry.npmjs.org/@typescript/{release.package}/-/{name}.tgz", package, release.sha256)?
  let unpacked = stage / "unpacked"
  archive.extract(package, unpacked, .Tar, compression: .Gzip, links: .Refuse, special: .Refuse, collision: .Refuse, modes: .Plain)?
  (unpacked / "package/lib/tsc").chmod(0o755)?
  if let Err(e) = unpacked.rename(to: installed) {
    return Err(e) if !binary.exists()?
  }
  binary
}

cli main(action: Str) {
  let root = process.script_path()?.resolve()?.parent().parent()
  let project = root / "ts/browser"
  match action {
    "check" => {
      let tsc = compiler(root)?
      run $tsc --noEmit --project $project
    }
    "build" => {
      let tsc = compiler(root)?
      (project / "generated").remove(missing_ok: true)?
      run $tsc --project $project
    }
    else => {
      eprint "usage: tsc.xsh check|build"
      exit 2
    }
  }
}
