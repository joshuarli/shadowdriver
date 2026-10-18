import { assert } from "./support.ts";

const root = Deno.cwd();

Deno.test({
  name: "check subcommand reports broken and remote references with Python defaults",
  permissions: { read: true, write: true, run: [Deno.execPath()] },
  fn: async () => {
    const parent = await Deno.makeTempDir({ prefix: "grab-check-parity-" });
    const mirror = `${parent}/mirror`;
    try {
      await Deno.mkdir(`${mirror}/_grab/example.com`, { recursive: true });
      await Deno.writeTextFile(`${mirror}/index.html`, [
        '<link rel="stylesheet" href="_grab/example.com/base.css">',
        '<img src="_grab/example.com/logo.svg">',
        '<img src="_grab/example.com/missing.png">',
        '<img src="https://cdn.example.test/remote.png">',
        '<a href="https://other.example.test/">remote navigation</a>',
      ].join("\n"));
      await Deno.writeTextFile(`${mirror}/_grab/example.com/base.css`, "body { color: black; }");
      await Deno.writeTextFile(`${mirror}/_grab/example.com/logo.svg`, "<svg/>");

      const quiet = await run_cli(["check", mirror]);
      assert(quiet.code === 1, `expected broken local reference failure: ${quiet.stdout}\n${quiet.stderr}`);
      assert(quiet.stdout.includes("1 broken local reference"), quiet.stdout);
      assert(!quiet.stdout.includes("missing.png"), quiet.stdout);

      const verbose = await run_cli(["check", "--verbose", mirror]);
      assert(verbose.code === 1);
      assert(verbose.stdout.includes("missing.png"), verbose.stdout);

      const remoteDefault = await run_cli(["check", mirror]);
      assert(!remoteDefault.stdout.includes("remote resource dependency"), remoteDefault.stdout);

      await Deno.remove(`${mirror}/_grab/example.com/missing.png`).catch(() => undefined);
      await Deno.writeTextFile(`${mirror}/index.html`, [
        '<img src="_grab/example.com/logo.svg">',
        '<img src="https://cdn.example.test/remote.png">',
        '<a href="https://other.example.test/">remote navigation</a>',
      ].join("\n"));
      const remoteIncluded = await run_cli(["check", "--include-remote-links", mirror]);
      const cleanRemote = await run_cli(["check", mirror]);
      assert(cleanRemote.code === 0, `${cleanRemote.stdout}\n${cleanRemote.stderr}`);
      assert(remoteIncluded.code === 1);
      assert(remoteIncluded.stdout.includes("1 remote resource dependency"), remoteIncluded.stdout);
      assert(remoteIncluded.stdout.includes("0 remote navigation links"), remoteIncluded.stdout);
    } finally { await Deno.remove(parent, { recursive: true }); }
  },
});

Deno.test({
  name: "CLI help and argument errors cover every crawl inspection subcommand",
  permissions: { read: true, write: true, run: [Deno.execPath()] },
  fn: async () => {
    const help = await run_cli(["--help"]);
    assert(help.code === 0, help.stderr);
    for (const command of ["diff", "status", "check", "explain", "verify"]) assert(help.stdout.includes(command));
    for (const command of ["diff", "status", "check", "explain", "verify"]) {
      const missing = await run_cli([command]);
      assert(missing.code === 1, `${command}: ${missing.stdout}\n${missing.stderr}`);
      assert(missing.stderr.includes("grab"), `${command}: ${missing.stderr}`);
    }
    const parent = await Deno.makeTempDir({ prefix: "grab-cli-missing-state-" });
    try {
      const status = await run_cli(["status", parent]);
      assert(status.code === 1, `${status.stdout}\n${status.stderr}`);
      assert(status.stderr.trim().length > 0, "status without crawl state must fail loudly");
    } finally { await Deno.remove(parent, { recursive: true }); }
  },
});

Deno.test({
  name: "run preflight lists every missing update database before startup and preserves colliding forced output",
  permissions: { read: true, write: true, run: [Deno.execPath()] },
  fn: async () => {
    const parent = await Deno.makeTempDir({ prefix: "grab-run-preflight-" });
    try {
      const update = await run_cli(["--out", `${parent}/mirrors`, "--update", "a.example", "b.example"]);
      assert(update.code === 1, `${update.stdout}\n${update.stderr}`);
      assert(update.stderr.includes("a.example"), update.stderr);
      assert(update.stderr.includes("b.example"), update.stderr);
      assert(update.stderr.includes("state.db"), update.stderr);

      const collidingRoot = `${parent}/collision`;
      const sentinel = `${collidingRoot}/example.com/sentinel`;
      await Deno.mkdir(`${collidingRoot}/example.com`, { recursive: true });
      await Deno.writeTextFile(sentinel, "keep");
      const collision = await run_cli([
        "--out", collidingRoot, "--force", "https://example.com/a", "http://www.example.com/b",
      ]);
      assert(collision.code === 1, `${collision.stdout}\n${collision.stderr}`);
      assert((await Deno.readTextFile(sentinel)) === "keep", "collision preflight removed existing output");
    } finally { await Deno.remove(parent, { recursive: true }); }
  },
});

async function run_cli(args: readonly string[]): Promise<{ code: number; stdout: string; stderr: string }> {
  const output = await new Deno.Command(Deno.execPath(), {
    args: ["run", "--allow-read", "--allow-write", "--allow-env", "--allow-net", "--allow-sys", "src/main.ts", ...args],
    cwd: root,
    stdout: "piped",
    stderr: "piped",
  }).output();
  return {
    code: output.code,
    stdout: new TextDecoder().decode(output.stdout),
    stderr: new TextDecoder().decode(output.stderr),
  };
}
