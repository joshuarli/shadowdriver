import { NodeChildProcess, NodeCommand, type NodeCommandOutput, node_make_temp_dir, node_read_file_info, node_remove } from "../support.ts";
import { chromium_startup_environment } from "shadowdriver";
import { assert, repository_work_dir, serve } from "../support.ts";

const decoder = new TextDecoder();
const grabRoot = new URL("../../", import.meta.url);

interface ExternalBrowser {
  readonly child: NodeChildProcess;
  readonly controlUrl: string;
}

async function stopBrowser(child: NodeChildProcess): Promise<void> {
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

async function startExternalBrowser(profileRoot: string): Promise<ExternalBrowser> {
  const environment = await chromium_startup_environment({ profile_root: profileRoot, headless: true, ublock: false });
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
        if (response.ok) return { child, controlUrl: environment.control_url };
      } catch {
        await new Promise((resolve) => setTimeout(resolve, 250));
      }
    }
    throw new Error(`external Chromium did not expose DevTools at ${versionUrl}`);
  } catch (error) {
    await stopBrowser(child);
    throw error;
  }
}

function startGrab(outputRoot: string, controlUrl: string, url: string): Promise<NodeCommandOutput> {
  return new NodeCommand(process.execPath, {
    cwd: grabRoot,
    args: [
      "dist/main.js", "--out", outputRoot, "--single", "--http-only", "--no-sitemap", "--control-url", controlUrl, url,
    ],
    stdout: "piped",
    stderr: "piped",
  }).output();
}

test("three grab processes share an external Chromium without shutting it down", async () => {
    const root = await node_make_temp_dir({ dir: repository_work_dir(), prefix: "grab-shared-browser-processes-" });
    const body = `<!doctype html><title>shared browser</title><p>${"0123456789".repeat(60)}</p>`;
    const server = await serve(async (request) => {
      await new Promise((resolve) => setTimeout(resolve, 500));
      return new Response(body, { headers: { "content-type": "text/html; charset=utf-8" } });
    });
    let browser: ExternalBrowser | undefined;
    try {
      browser = await startExternalBrowser(`${root}/browser-profile`);
      const grabs: Array<{ readonly path: string; readonly outputRoot: string; readonly result: Promise<NodeCommandOutput> }> = [];
      for (const path of ["a", "b", "c"]) {
        if (grabs.length > 0) await new Promise((resolve) => setTimeout(resolve, 1_000));
        const outputRoot = `${root}/output-${path}`;
        grabs.push({ path, outputRoot, result: startGrab(outputRoot, browser.controlUrl, `${server.origin}/${path}`) });
      }
      for (const grab of grabs) {
        const result = await grab.result;
        const output = `${decoder.decode(result.stdout)}\n${decoder.decode(result.stderr)}`;
        assert(result.code === 0, `grab for /${grab.path} failed (${result.code})\n${output}`);
        const page = `${grab.outputRoot}/127.0.0.1/${grab.path}/index.html`;
        assert(await node_read_file_info(page).then((info) => info.isFile()).catch(() => false), `missing captured /${grab.path} page\n${output}`);
      }
      const response = await fetch(`${browser.controlUrl}/json/version`, { signal: AbortSignal.timeout(2_000) });
      assert(response.ok, "a grab process terminated the externally owned Chromium");
    } finally {
      if (browser !== undefined) await stopBrowser(browser.child);
      await server.close();
      await node_remove(root, { recursive: true });
    }
  }, 360_000);
