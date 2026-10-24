import { NodeChildProcess, NodeCommand, node_make_temp_dir, node_read_directory, node_read_file_info, node_read_text_file, node_remove, node_write_text_file } from "../support.ts";
import { chromium_startup_environment, default_chromium_binary } from "shadowdriver";
import { assert, repository_work_dir, serve } from "../support.ts";

const decoder = new TextDecoder();

async function run_grab(args: readonly string[]): Promise<{ code: number; output: string }> {
  const result = await new NodeCommand(process.execPath, {
    cwd: new URL("../../", import.meta.url),
    args: ["dist/main.js", ...args],
    stdout: "piped",
    stderr: "piped",
    signal: AbortSignal.timeout(300_000),
  }).output();
  return { code: result.code, output: `${decoder.decode(result.stdout)}\n${decoder.decode(result.stderr)}` };
}

async function stop_browser(child: NodeChildProcess): Promise<void> {
  child.kill("SIGTERM");
  const exited = await Promise.race([
    child.status.then(() => true),
    new Promise<boolean>((resolve) => setTimeout(() => resolve(false), 20_000)),
  ]);
  if (!exited) {
    child.kill("SIGKILL");
    await child.status;
  }
}

async function start_external_browser(profile: string): Promise<{ child: NodeChildProcess; control_url: string }> {
  const environment = await chromium_startup_environment({ profile_root: profile, headless: true, ublock: false });
  const child = new NodeCommand(environment.binary, {
    args: environment.args,
    stdin: "null",
    stdout: "null",
    stderr: "null",
  }).spawn();
  let exited = false;
  void child.status.then(() => exited = true);
  const versionUrl = `${environment.control_url}/json/version`;
  const deadline = Date.now() + 60_000;
  try {
    while (Date.now() < deadline) {
      assert(!exited, "external Chromium exited during startup");
      try {
        const response = await fetch(versionUrl, { signal: AbortSignal.timeout(2_000) });
        if (response.ok) return { child, control_url: environment.control_url };
      } catch {
        await new Promise((resolve) => setTimeout(resolve, 250));
      }
    }
    throw new Error(`external Chromium did not expose DevTools at ${versionUrl}`);
  } catch (error) {
    await stop_browser(child);
    throw error;
  }
}

test("control URL crawl leaves the externally owned browser running", async () => {
  const root = await node_make_temp_dir({ dir: repository_work_dir(), prefix: "grab-control-lifecycle-" });
  const server = await serve((request) => {
    const path = new URL(request.url).pathname;
    if (path === "/robots.txt") return new Response("User-agent: *\n");
    return new Response(`<html><head><title>${path}</title></head><body><main>${"Externally controlled browser capture fixture. ".repeat(24)}</main></body></html>`, {
      headers: { "content-type": "text/html" },
    });
  });
  let browser: Awaited<ReturnType<typeof start_external_browser>> | undefined;
  try {
    browser = await start_external_browser(`${root}/external-profile`);
    const port = new URL(server.origin).port;
    const seeds = [`${server.origin}/index.html`, `http://localhost:${port}/`];
    const result = await run_grab([
      "--out", `${root}/mirrors`, "--workers", "1", "--control-url", browser.control_url, ...seeds,
    ]);
    assert(result.code === 0, result.output);
    assert(await node_read_file_info(`${root}/mirrors/127.0.0.1/index.html`).then((info) => info.isFile()).catch(() => false), result.output);
    assert(await node_read_file_info(`${root}/mirrors/localhost/index.html`).then((info) => info.isFile()).catch(() => false), result.output);
    await new Promise((resolve) => setTimeout(resolve, 2_000));
    assert((await fetch(`${browser.control_url}/json/version`, { signal: AbortSignal.timeout(2_000) })).ok, "grab terminated its externally owned browser");
  } finally {
    if (browser !== undefined) await stop_browser(browser.child);
    await server.close();
    await node_remove(root, { recursive: true });
  }
}, 360_000);

test("cookies file installs a browser cookie before page navigation", async () => {
  const root = await node_make_temp_dir({ dir: repository_work_dir(), prefix: "grab-cookie-file-" });
  const requestCookies: Array<string | null> = [];
  const server = await serve((request) => {
    requestCookies.push(request.headers.get("cookie"));
    if (new URL(request.url).pathname === "/robots.txt") return new Response("User-agent: *\n");
    return new Response(`<!doctype html><title>unset</title><body><h1>Cookie fixture</h1><main>${"Cookie installation fixture content. ".repeat(24)}</main><script>document.title=document.cookie||"none"</script></body>`, {
      headers: { "content-type": "text/html" },
    });
  });
  try {
    const cookie = { name: "pool-probe", value: "1", url: `${server.origin}/`, path: "/" };
    await node_write_text_file(`${root}/cookies.json`, JSON.stringify({ cookies: [cookie] }));
    const binary = await default_chromium_binary();
    const result = await run_grab([
      "--out", `${root}/mirrors`, "--profile-root", `${root}/profile`, "--binary", binary,
      "--single", "--cookies", `${root}/cookies.json`, `${server.origin}/`,
    ]);
    assert(result.code === 0, result.output);
    assert(requestCookies.includes("pool-probe=1"), JSON.stringify(requestCookies));
    const mirrorDirectories: string[] = [];
    for await (const entry of node_read_directory(`${root}/mirrors`)) mirrorDirectories.push(entry.name);
    const mirror = `${root}/mirrors/127.0.0.1`;
    const files: string[] = [];
    if (await node_read_file_info(mirror).then(() => true).catch(() => false)) {
      for await (const entry of node_read_directory(mirror)) files.push(entry.name);
    }
    const page = `${mirror}/index.html`;
    assert(await node_read_file_info(page).then((info) => info.isFile()).catch(() => false), `missing ${page}; roots=${JSON.stringify(mirrorDirectories)} files=${JSON.stringify(files)} ${result.output}`);
    const html = await node_read_text_file(page);
    assert(html.includes("<title>pool-probe=1</title>"), html);
  } finally {
    await server.close();
    await node_remove(root, { recursive: true });
  }
}, 240_000);
