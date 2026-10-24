import { lstat, readFile, readdir } from "node:fs/promises";
import { sha256Hex, sha256HexSync } from "./hash.ts";
import { BackendError } from "./types.ts";
import type { BrowserIdentityMode, CaptureComponentProvenance, ExtensionProvenance } from "./types.ts";

export interface BrowserLaunchPolicy {
  headless: boolean;
  http_only: boolean;
  identity_mode: BrowserIdentityMode;
  native_compatibility?: import("./types.ts").NativeCompatibilityMode;
  instrumentation?: import("./types.ts").BrowserInstrumentation;
  stealth: boolean;
  user_agent: string;
  locale: string;
  timezone_id: string;
  load_deferred_before_frames: boolean;
  collect_assets: boolean;
  viewport_width: number;
  viewport_height: number;
}

export async function extensionProvenance(path: string): Promise<ExtensionProvenance> {
  try {
    const root = await lstat(path);
    if (root.isSymbolicLink()) throw new Error(`extension tree contains a symlink: ${path}`);
    if (!root.isDirectory()) throw new Error(`extension root is not a directory: ${path}`);
    const manifestPath = `${path}/manifest.json`;
    const parsed: unknown = JSON.parse(await readFile(manifestPath, "utf8"));
    if (!isRecord(parsed)) throw new Error("invalid extension manifest: root must be an object");
    const manifestVersion = parsed.manifest_version;
    const name = parsed.name;
    const version = parsed.version;
    if (typeof manifestVersion !== "number" || !Number.isSafeInteger(manifestVersion) || manifestVersion < 0) {
      throw new Error("invalid extension manifest: manifest_version must be an unsigned integer");
    }
    if (typeof name !== "string" || name.length === 0) throw new Error("invalid extension manifest: name must be a non-empty string");
    if (typeof version !== "string" || version.length === 0) throw new Error("invalid extension manifest: version must be a non-empty string");
    return {
      manifest_version: manifestVersion,
      name,
      version,
      content_hash: await extensionTreeHash(path),
    };
  } catch (error) {
    throw new BackendError(`configured extension provenance: ${error instanceof Error ? error.message : String(error)}`, { cause: error });
  }
}

export async function extensionTreeHash(root: string): Promise<string> {
  const entries: Array<{ path: string; bytes: Uint8Array }> = [];
  const rootInfo = await lstat(root);
  if (rootInfo.isSymbolicLink()) throw new Error(`extension tree contains a symlink: ${root}`);
  if (!rootInfo.isDirectory()) throw new Error(`extension root is not a directory: ${root}`);
  const walk = async (directory: string, relativeDirectory: string): Promise<void> => {
    for (const entry of await readdir(directory, { withFileTypes: true })) {
      const entryPath = `${directory}/${entry.name}`;
      const relativePath = relativeDirectory === "" ? entry.name : `${relativeDirectory}/${entry.name}`;
      const info = await lstat(entryPath);
      if (info.isSymbolicLink()) throw new Error(`extension tree contains a symlink: ${entryPath}`);
      if (info.isDirectory()) await walk(entryPath, relativePath);
      else if (info.isFile()) entries.push({ path: relativePath, bytes: await readFile(entryPath) });
      else throw new Error(`extension tree contains a non-file entry: ${entryPath}`);
    }
  };
  await walk(root, "");
  entries.sort((left, right) => compareUtf8(left.path, right.path));
  const fields: Array<readonly [string, string | Uint8Array]> = [["schema", "shadowdriver-extension-tree-v1"]];
  for (const entry of entries) {
    fields.push(["path", entry.path], ["length", u64(entry.bytes.byteLength)], ["contents", entry.bytes]);
  }
  return await hashFields(fields);
}

export function launchPolicyHash(policy: BrowserLaunchPolicy): string {
  return hashFieldsSync([
    ["schema", "shadowdriver-launch-policy-v3"],
    ["native_compatibility", policy.native_compatibility ?? "disabled"],
    ["instrumentation", policy.instrumentation ?? "instrumented_capture"],
    ["headless", bool(policy.headless)],
    ["http_only", bool(policy.http_only)],
    ["identity_mode", policy.identity_mode],
    ["stealth", bool(policy.stealth)],
    ["user_agent", policy.user_agent],
    ["locale", policy.locale],
    ["timezone_id", policy.timezone_id],
    ["load_deferred_before_frames", bool(policy.load_deferred_before_frames)],
    ["collect_assets", bool(policy.collect_assets)],
    ["viewport_width", u64(policy.viewport_width)],
    ["viewport_height", u64(policy.viewport_height)],
  ]);
}

export function extensionStableHash(extension: ExtensionProvenance): string {
  return hashFieldsSync([
    ["schema", "shadowdriver-extension-v1"],
    ["manifest_version", u64(extension.manifest_version)],
    ["name", extension.name],
    ["version", extension.version],
    ["content_hash", extension.content_hash],
  ]);
}

export function captureComponent(name: string, source: string): CaptureComponentProvenance {
  const contentHash = sha256HexSync(source);
  return { name, content_hash: contentHash };
}

export function captureComponentStableHash(component: CaptureComponentProvenance): string {
  return hashFieldsSync([
    ["schema", "shadowdriver-capture-component-v1"],
    ["name", component.name],
    ["content_hash", component.content_hash],
  ]);
}

export function captureBuildHash(
  version: string,
  policyHash: string,
  extensions: readonly ExtensionProvenance[],
  components: readonly CaptureComponentProvenance[],
): string {
  const extensionHashes = extensions.map(extensionStableHash).sort(compareUtf8);
  const componentHashes = components.map(captureComponentStableHash).sort(compareUtf8);
  const fields: Array<readonly [string, string | Uint8Array]> = [
    ["schema", "shadowdriver-capture-build-v1"],
    ["package_version", version],
    ["launch_policy_hash", policyHash],
    ...extensionHashes.map((hash) => ["extension", hash] as const),
    ...componentHashes.map((hash) => ["component", hash] as const),
  ];
  return hashFieldsSync(fields);
}

export function compareUtf8(left: string, right: string): number {
  const leftBytes = new TextEncoder().encode(left);
  const rightBytes = new TextEncoder().encode(right);
  for (let index = 0; index < Math.min(leftBytes.length, rightBytes.length); index++) {
    if (leftBytes[index] !== rightBytes[index]) return leftBytes[index]! - rightBytes[index]!;
  }
  return leftBytes.length - rightBytes.length;
}

function hashFieldsSync(fields: readonly (readonly [string, string | Uint8Array])[]): string {
  const encoder = new TextEncoder();
  const parts: Uint8Array[] = [];
  for (const [name, rawValue] of fields) {
    const nameBytes = encoder.encode(name);
    const valueBytes = typeof rawValue === "string" ? encoder.encode(rawValue) : rawValue;
    parts.push(u64(nameBytes.byteLength), nameBytes, u64(valueBytes.byteLength), valueBytes);
  }
  return sha256HexSync(join(parts));
}

async function hashFields(fields: readonly (readonly [string, string | Uint8Array])[]): Promise<string> {
  const encoder = new TextEncoder();
  const parts: Uint8Array[] = [];
  for (const [name, rawValue] of fields) {
    const nameBytes = encoder.encode(name);
    const valueBytes = typeof rawValue === "string" ? encoder.encode(rawValue) : rawValue;
    parts.push(u64(nameBytes.byteLength), nameBytes, u64(valueBytes.byteLength), valueBytes);
  }
  return await sha256Hex(join(parts));
}

function join(parts: readonly Uint8Array[]): Uint8Array {
  const length = parts.reduce((total, part) => total + part.byteLength, 0);
  const joined = new Uint8Array(length);
  let offset = 0;
  for (const part of parts) {
    joined.set(part, offset);
    offset += part.byteLength;
  }
  return joined;
}

function u64(value: number): Uint8Array {
  const bytes = new Uint8Array(8);
  new DataView(bytes.buffer).setBigUint64(0, BigInt(value), false);
  return bytes;
}

function bool(value: boolean): Uint8Array {
  return new Uint8Array([value ? 1 : 0]);
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}
