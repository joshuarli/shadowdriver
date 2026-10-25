import { readFile, writeFile } from "node:fs/promises";
import { sha256Hex } from "../src/hash.ts";

const root = new URL("../", import.meta.url);
const scripts = {
  DOCUMENT_START: "document_start.js",
  TAB_READINESS: "crawler/tab_readiness.js",
  STEALTH: "crawler/stealth.js",
  POOL_STEALTH: "chromium/stealth.js",
  FORCE_LAZY: "force_lazy.js",
  DOM_SETTLE: "dom_settle.js",
  SCROLL: "chromium/scroll.js",
  PRELOAD: "preload.js",
  PRE_CAPTURE: "pre_capture.js",
  FINAL_READINESS: "final_readiness.js",
  FINGERPRINT: "chromium/page_fingerprint.js",
  SERIALIZE: "chromium/serialize_page.js",
  FETCH_BYTES: "crawler/fetch_bytes.js",
} as const;
const output = ["// Generated browser programs. Their TypeScript sources own their behavior."];
const components: Array<{ name: string; content_hash: string }> = [];
for (const [name, path] of Object.entries(scripts)) {
  const source = await readFile(new URL(`./browser/generated/${path}`, root), "utf8");
  output.push(`export const ${name} = ${JSON.stringify(source)};`);
  components.push({ name: name.toLowerCase(), content_hash: await sha256Hex(source) });
}
output.push(`export const CAPTURE_COMPONENTS = ${JSON.stringify(components)} as const;`);
output.push(`export const CAPTURE_BUILD_HASH = ${JSON.stringify(await sha256Hex(JSON.stringify(components)))};`);
const generated = output.join("\n") + "\n";
const target = new URL("src/browser_scripts.generated.ts", root);
if (process.argv.includes("--check")) {
  if (await readFile(target, "utf8") !== generated) throw new Error("embedded browser programs are stale; run pnpm run scripts:generate from ts/");
} else await writeFile(target, generated);
