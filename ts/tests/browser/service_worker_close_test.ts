import { spawn } from "node:child_process";
import { once } from "node:events";
import { mkdir, readFile, rm, symlink, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { FinWithholdingRelay, assert, equal, node_serve, tempProfileDirectory } from "../support.ts";

const SCENARIO = `
import { pathToFileURL } from "node:url";
const { Browser, BrowserIdentityMode } = await import(pathToFileURL(process.env.SHADOWDRIVER_MODULE));
const browser = await Browser.connect({ control_url: process.env.CONTROL_URL, profile_dir: process.env.WORKFLOW_PROFILE, identity_mode: BrowserIdentityMode.BROWSER_NATIVE, stealth: false });
try {
  const tab = await browser.new_tab(undefined, false);
  try {
    await tab.navigate(process.env.SITE_URL, "complete");
    const shot = await tab.command("Page.captureScreenshot", { format: "png" });
    console.log(JSON.stringify({ screenshot_bytes: Buffer.from(shot.data, "base64").length }));
  } finally {
    await tab.close();
  }
} finally {
  await browser.close(false);
}
console.log(JSON.stringify({ closed: true }));
process.on("exit", () => console.log(JSON.stringify({ sockets_at_exit: process.getActiveResourcesInfo().filter((type) => type === "TCPSocketWrap").length })));
`;

async function wait_for<T>(probe: () => Promise<T | undefined>, timeoutMs: number, description: string): Promise<T> {
  const deadline = performance.now() + timeoutMs;
  for (;;) {
    try {
      const value = await probe();
      if (value !== undefined) return value;
    } catch {
      if (performance.now() >= deadline) throw new Error(`${description} timed out`);
    }
    if (performance.now() >= deadline) throw new Error(`${description} timed out`);
    await new Promise((resolve) => setTimeout(resolve, 50));
  }
}

test.skipIf(process.env.SHADOWDRIVER_CHROMIUM_BINARY === undefined)("connect and close against a browser with an extension service worker lets the process exit on its own", async () => {
  const binary = process.env.SHADOWDRIVER_CHROMIUM_BINARY!;
  const sdk = fileURLToPath(new URL("../../", import.meta.url));
  const root = await tempProfileDirectory("ts-service-worker-close-");
  const extension = join(root, "extension");
  await mkdir(extension);
  await writeFile(join(extension, "manifest.json"), JSON.stringify({ manifest_version: 3, name: "shadowdriver service worker", version: "1.0", background: { service_worker: "worker.js" } }));
  await writeFile(join(extension, "worker.js"), "self.addEventListener('install', () => {});\n");
  const profile = join(root, "profile");
  const chromium = spawn(binary, [
    "--headless", "--remote-debugging-port=0", `--user-data-dir=${profile}`, "--no-first-run", "--no-default-browser-check",
    "--use-mock-keychain", `--load-extension=${extension}`, `--disable-extensions-except=${extension}`, "about:blank",
  ], { stdio: "ignore" });
  const chromiumExited = once(chromium, "exit");
  const site = await node_serve(() => new Response("<!doctype html><title>close</title><p>close</p>", { headers: { "content-type": "text/html" } }));
  let relay: FinWithholdingRelay | undefined;
  try {
    const port = await wait_for(async () => (await readFile(join(profile, "DevToolsActivePort"), "utf8")).split("\n")[0] || undefined, 15_000, "DevToolsActivePort");
    const targets = await wait_for(async () => {
      const list = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json() as Array<{ type: string; url: string }>;
      return list.some((target) => target.type === "service_worker" && target.url.startsWith("chrome-extension://")) ? list : undefined;
    }, 15_000, "extension service_worker target");
    assert(targets.some((target) => target.type === "service_worker"));

    const build = join(root, "sdk");
    const compiler = spawn(join(sdk, "node_modules/.bin/tsc"), ["--project", join(sdk, "tsconfig.build.json"), "--outDir", build], { stdio: "inherit" });
    equal((await once(compiler, "exit"))[0], 0);
    await symlink(join(sdk, "node_modules"), join(build, "node_modules"));
    const scenario = join(root, "scenario.mjs");
    await writeFile(scenario, SCENARIO);

    relay = await FinWithholdingRelay.start(Number(port));
    const child = spawn(process.execPath, [scenario], {
      stdio: ["ignore", "pipe", "inherit"],
      env: { ...process.env, SHADOWDRIVER_MODULE: join(build, "mod.js"), CONTROL_URL: `http://127.0.0.1:${relay.port}`, WORKFLOW_PROFILE: join(root, "workflow"), SITE_URL: `${site.origin}/` },
    });
    let stdout = "";
    let closedAt: number | undefined;
    child.stdout.on("data", (chunk) => {
      stdout += String(chunk);
      if (closedAt === undefined && stdout.includes('{"closed":true}')) closedAt = performance.now();
    });
    const exited = once(child, "exit") as Promise<[number | null, NodeJS.Signals | null]>;
    const timer = setTimeout(() => child.kill("SIGKILL"), 15_000);
    const [code, signal] = await exited;
    const exitedAt = performance.now();
    clearTimeout(timer);
    equal({ code, signal }, { code: 0, signal: null });
    assert(closedAt !== undefined && exitedAt - closedAt < 3000, `process exited ${closedAt === undefined ? "before close" : `${Math.round(exitedAt - closedAt)} ms after close`}`);
    const lines = stdout.trim().split("\n").map((line) => JSON.parse(line) as Record<string, number>);
    assert(lines.some((line) => (line.screenshot_bytes ?? 0) > 0), stdout);
    assert(lines.some((line) => line.sockets_at_exit === 0), stdout);
    equal(relay.open_clients, 0);
  } finally {
    await relay?.close();
    await site.close();
    chromium.kill("SIGTERM");
    await chromiumExited;
    await rm(root, { recursive: true, force: true });
  }
});
