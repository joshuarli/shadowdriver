import { UBLOCK_ORIGIN_VERSION, UblockError } from "./types.ts";
import { sha256Hex } from "./hash.ts";

const UBLOCK_SHA256 = "c2900bbe9a783e645389cdeb19be632a033ad11d8bee7a94b0d0c316a20a2b05";
const UBLOCK_URL =
  "https://github.com/gorhill/uBlock/releases/download/1.72.0/uBlock0_1.72.0.chromium.zip";

export interface UblockDownloadOptions {
  root: string;
  fetchArchive: (url: string) => Promise<Response>;
  expectedSha256: string;
  url: string;
}

export async function ensureUblockOrigin(options: UblockDownloadOptions): Promise<string> {
  const extensionDir = `${options.root}/extensions/ublock-origin/${UBLOCK_ORIGIN_VERSION}/chromium`;
  if (await isFile(`${extensionDir}/manifest.json`)) return extensionDir;

  const parent = `${options.root}/extensions/ublock-origin/${UBLOCK_ORIGIN_VERSION}`;
  const tempDir = `${parent}/.chromium.tmp-${Deno.pid}-${crypto.randomUUID()}`;
  await Deno.mkdir(parent, { recursive: true });
  await Deno.remove(extensionDir, { recursive: true }).catch(() => undefined);
  await Deno.mkdir(tempDir, { recursive: true });
  try {
    const response = await options.fetchArchive(options.url);
    if (!response.ok) throw new UblockError(`uBlock Origin download returned HTTP ${response.status}`);
    const archive = new Uint8Array(await response.arrayBuffer());
    const digest = await sha256Hex(archive);
    if (digest !== options.expectedSha256) {
      throw new UblockError(`uBlock Origin checksum mismatch: expected ${options.expectedSha256}, got ${digest}`);
    }
    const zipPath = `${tempDir}/ublock-origin.zip`;
    await Deno.writeFile(zipPath, archive);
    const unzip = await new Deno.Command("unzip", {
      args: ["-q", zipPath, "-d", tempDir],
      stdout: "null",
      stderr: "piped",
    }).output();
    if (!unzip.success) throw new UblockError(`unzip failed: ${new TextDecoder().decode(unzip.stderr).trim()}`);
    let manifestDir: string | undefined;
    for await (const entry of Deno.readDir(tempDir)) {
      const child = `${tempDir}/${entry.name}`;
      if (entry.isFile && entry.name === "manifest.json") manifestDir = tempDir;
      if (entry.isDirectory && await isFile(`${child}/manifest.json`)) manifestDir = child;
    }
    if (manifestDir === undefined) throw new UblockError("uBlock Origin archive did not contain manifest.json");
    await Deno.remove(extensionDir, { recursive: true }).catch(() => undefined);
    await Deno.rename(manifestDir, extensionDir);
    return extensionDir;
  } finally {
    await Deno.remove(tempDir, { recursive: true }).catch(() => undefined);
  }
}

async function isFile(path: string): Promise<boolean> {
  try { return (await Deno.stat(path)).isFile; }
  catch { return false; }
}

export function defaultUblockDownloadOptions(root: string): UblockDownloadOptions {
  return { root, fetchArchive: fetch, expectedSha256: UBLOCK_SHA256, url: UBLOCK_URL };
}
