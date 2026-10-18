import { default_chromium_binary } from "shadowdriver";
import { assert, repository_work_dir, serve } from "../support.ts";

const grabRoot = new URL("../../", import.meta.url);

Deno.test({
  name: "verify CLI checks only the selected page and fails for missing local assets",
  timeout: 240_000,
  permissions: { read: true, write: true, env: true, net: true, sys: true, run: [Deno.execPath()] },
  fn: async () => {
    const root = await Deno.makeTempDir({ dir: repository_work_dir(), prefix: "grab-verify-cli-" });
    const body = `<!doctype html><title>verify selection</title><link rel="stylesheet" href="/style.css"><h1>${"A selected page with stable text. ".repeat(30)}</h1>`;
    const server = serve((request) => new URL(request.url).pathname === "/style.css"
      ? new Response("body { color: rgb(1, 2, 3); }", { headers: { "content-type": "text/css" } })
      : new Response(body, { headers: { "content-type": "text/html; charset=utf-8" } }));
    const outputRoot = `${root}/mirror`;
    const binary = await default_chromium_binary();
    try {
      const crawl = await run_cli([
        "--out", outputRoot, "--profile-root", `${root}/profile`, "--binary", binary,
        "--single", "--http-only", "--no-ublock", "--no-sitemap", "--settle", "1.5", server.origin,
      ]);
      assert(crawl.code === 0, `crawl failed (${crawl.code})\n${crawl.stdout}\n${crawl.stderr}`);
      const mirror = `${outputRoot}/127.0.0.1`;
      await Deno.remove(`${mirror}/_grab/127.0.0.1/style.css`);

      const verification = await run_cli(["verify", mirror, "--page", "index.html"]);
      const output = `${verification.stdout}\n${verification.stderr}`;
      assert(verification.code === 1, `verify should fail for a missing local stylesheet\n${output}`);
      assert(verification.stdout.includes("index.html"), output);
      assert(verification.stdout.includes("failure              local_resource:"), output);
      assert(verification.stdout.includes("missing.css") || verification.stdout.includes("style.css"), output);
      assert(verification.stdout.includes("Verification: 1 checked, 0 passed, 1 failed"), output);
    } finally {
      await server.close();
      await Deno.remove(root, { recursive: true });
    }
  },
});

async function run_cli(args: readonly string[]): Promise<{ readonly code: number; readonly stdout: string; readonly stderr: string }> {
  const result = await new Deno.Command(Deno.execPath(), {
    cwd: grabRoot,
    args: ["run", "--allow-read", "--allow-write", "--allow-env", "--allow-net", "--allow-run", "--allow-sys", "src/main.ts", ...args],
    env: { TMPDIR: repository_work_dir() },
    stdout: "piped",
    stderr: "piped",
  }).output();
  const decoder = new TextDecoder();
  return { code: result.code, stdout: decoder.decode(result.stdout), stderr: decoder.decode(result.stderr) };
}
