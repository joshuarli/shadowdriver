##! Type-check the embedded browser programs, or compile them into ts/browser/generated.
##!
##! Runs TypeScript's native compiler from its pinned npm package, which needs no Node.

use setup

type Package = {sha256: Str}
type Pin = {version: Str, packages: Map[Package]}

error CompilerError = Unsupported(message: Str)

proc platform() -> Result[Str, Error] {
  let identity = system.uname()?
  let kind = f"{identity.sysname} {identity.machine}"
  let names: Map[Str] = {"Darwin arm64": "darwin-arm64", "Darwin x86_64": "darwin-x64", "Linux aarch64": "linux-arm64", "Linux x86_64": "linux-x64"}
  guard let name = names.get(kind) ?? null else { return Err(CompilerError.Unsupported(f"no pinned TypeScript compiler for {kind}")) }
  name
}

proc compiler(root: Path) -> Result[Path, Error] {
  let pin = json.read(root / "tools/tsc-release.json")?.require(Pin)?
  let name = "typescript-" + platform()?
  let release = pin.packages[platform()?]
  let cache = root / ".work/setup/tsc"
  let installed = cache / f"{name}-{pin.version}-{release.sha256[..12]}"
  let binary = installed / "package/lib/tsc"
  return binary if binary.exists()?
  cache.mkdir(parents: true)?
  let stage_root = fs.tempdir_in(cache)?
  defer { stage_root.close()? }
  let stage = stage_root.host_path()?
  let package = stage / "package.tgz"
  setup.download(f"https://registry.npmjs.org/@typescript/{name}/-/{name}-{pin.version}.tgz", package, release.sha256)?
  let unpacked = stage / "unpacked"
  archive.extract(package, unpacked, .Tar, compression: .Gzip, links: .Refuse, special: .Refuse, collision: .Refuse, modes: .Plain)?
  (unpacked / "package/lib/tsc").chmod(0o755)?
  if let Err(e) = unpacked.rename(to: installed) {
    return Err(e) if !binary.exists()?
  }
  binary
}

cli main(action: Str) {
  if action not in ["check", "build"] {
    eprint "usage: tsc.xsh check|build"
    exit 2
  }
  let root = process.script_path()?.resolve()?.parent().parent()
  let tsc = compiler(root)?
  let project = root / "ts/browser"
  if action == "check" {
    run $tsc --noEmit --project $project
  } else {
    (project / "generated").remove(missing_ok: true)?
    run $tsc --project $project
  }
}
