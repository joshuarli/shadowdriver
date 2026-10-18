import { DatabaseSync } from "node:sqlite";
import { default_chromium_binary } from "shadowdriver";
import { assert, repository_work_dir, serve } from "../support.ts";

Deno.test({ name: "four-site batch uses GRAB_HOME and clears each prior mirror", timeout: 300_000, fn: async () => {
  const root = await Deno.makeTempDir({ dir: repository_work_dir(), prefix: "grab-batch-home-" });
  const home = `${root}/home`;
  const mirrorParent = `${home}/.grab`;
  const hosts = ["batch-a.localhost", "batch-b.localhost", "batch-c.localhost", "batch-d.localhost"];
  for (const host of hosts) {
    const stale = `${mirrorParent}/${host}/sentinel`;
    await Deno.mkdir(`${mirrorParent}/${host}`, { recursive: true });
    await Deno.writeTextFile(stale, "stale output");
  }
  const server = serve((request) => new Response(
    `<!doctype html><title>batch fixture</title><main data-request="${request.url}">${"four-site batch fixture ".repeat(40)}</main>`,
    { headers: { "content-type": "text/html" } },
  ));
  try {
    const port = new URL(server.origin).port;
    const seeds = hosts.map((host) => `http://${host}:${port}/`);
    const binary = await default_chromium_binary();
    const result = await new Deno.Command(Deno.execPath(), {
      cwd: new URL("../../", import.meta.url),
      env: { GRAB_HOME: home },
      args: [
        "run", "--allow-read", "--allow-write", "--allow-net", "--allow-env", "--allow-run", "--allow-sys", "src/main.ts",
        "--force", "--single", "--no-sitemap", "--http-only", "--workers", "2", "--asset-workers", "1", "--browser-pages", "2",
        "--binary", binary, "--profile-root", `${root}/profile`, ...seeds,
      ],
      stdout: "piped", stderr: "piped",
    }).output();
    const stdout = new TextDecoder().decode(result.stdout);
    const stderr = new TextDecoder().decode(result.stderr);
    assert(result.code === 0, `four-site crawl failed (${result.code})\n${stdout}\n${stderr}`);

    for (const host of hosts) {
      const mirror = `${mirrorParent}/${host}`;
      assert(await Deno.stat(`${mirror}/index.html`).then((info) => info.isFile), `missing ${host} page`);
      assert(await Deno.stat(`${mirror}/_grab/state.db`).then((info) => info.isFile), `missing ${host} state`);
      assert(await Deno.stat(`${mirror}/_grab/grab.log`).then((info) => info.isFile), `missing ${host} log`);
      assert(await Deno.stat(`${mirror}/_grab/diagnostics/integrity.json`).then((info) => info.isFile), `missing ${host} integrity report`);
      assert(!(await Deno.stat(`${mirror}/sentinel`).then(() => true).catch(() => false)), `stale ${host} output remains`);
      const database = new DatabaseSync(`${mirror}/_grab/state.db`, { readOnly: true });
      try {
        assert(Number(database.prepare("SELECT COUNT(*) AS count FROM capture_manifest WHERE kind='page' AND status='visited'").get()?.count) > 0, `${host} has no completed page manifest`);
      } finally { database.close(); }
    }
  } finally {
    await server.close();
    await Deno.remove(root, { recursive: true });
  }
} });
