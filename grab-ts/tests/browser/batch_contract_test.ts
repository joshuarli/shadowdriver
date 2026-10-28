import { NodeCommand, node_make_temp_dir, node_mkdir, node_read_file_info, node_remove, node_write_text_file } from "../support.ts";
import { DatabaseSync } from "node:sqlite";
import { default_chromium_binary } from "shadowdriver";
import { assert, repository_work_dir, serve } from "../support.ts";

test("four-site batch uses GRAB_HOME and clears each prior mirror", async () => {
  const root = await node_make_temp_dir({ dir: repository_work_dir(), prefix: "grab-batch-home-" });
  const home = `${root}/home`;
  const mirrorParent = `${home}/.grab`;
  const hosts = ["batch-a.localhost", "batch-b.localhost", "batch-c.localhost", "batch-d.localhost"];
  for (const host of hosts) {
    const stale = `${mirrorParent}/${host}/sentinel`;
    await node_mkdir(`${mirrorParent}/${host}`, { recursive: true });
    await node_write_text_file(stale, "stale output");
  }
  const server = await serve((request) => new Response(
    `<!doctype html><title>batch fixture</title><main data-request="${request.url}">${"four-site batch fixture ".repeat(40)}</main>`,
    { headers: { "content-type": "text/html" } },
  ));
  try {
    const port = new URL(server.origin).port;
    const seeds = hosts.map((host) => `http://${host}:${port}/`);
    const binary = await default_chromium_binary();
    const result = await new NodeCommand(process.execPath, {
      cwd: new URL("../../", import.meta.url),
      env: { GRAB_HOME: home },
      args: [
        "dist/main.js",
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
      assert(await node_read_file_info(`${mirror}/index.html`).then((info) => info.isFile()), `missing ${host} page`);
      assert(await node_read_file_info(`${mirror}/_grab/state.db`).then((info) => info.isFile()), `missing ${host} state`);
      assert(await node_read_file_info(`${mirror}/_grab/grab.log`).then((info) => info.isFile()), `missing ${host} log`);
      assert(await node_read_file_info(`${mirror}/_grab/diagnostics/integrity.json`).then((info) => info.isFile()), `missing ${host} integrity report`);
      assert(!(await node_read_file_info(`${mirror}/sentinel`).then(() => true).catch(() => false)), `stale ${host} output remains`);
      const database = new DatabaseSync(`${mirror}/_grab/state.db`, { readOnly: true });
      try {
        assert(Number(database.prepare("SELECT COUNT(*) AS count FROM capture_manifest WHERE kind='page' AND status='visited'").get()?.count) > 0, `${host} has no completed page manifest`);
      } finally { database.close(); }
    }
  } finally {
    await server.close();
    await node_remove(root, { recursive: true });
  }
}, 300_000);
