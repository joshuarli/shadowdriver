/** Filesystem publication for paths owned by one mirror root. */
export class UnsafeMirrorPathError extends Error {
  override name = "UnsafeMirrorPathError";
}

/** Keep the configurable asset/state namespace to one portable path segment. */
export function validateMirrorNamespace(value: string): string {
  if (typeof value !== "string") throw new TypeError("reserved must be one path segment");
  if (value === "") return "_grab";
  if (value === "." || value === ".." || value.includes("/") || value.includes("\\") || value.includes(":") || value.includes("\0")) {
    throw new TypeError("reserved must be one safe path segment");
  }
  return value;
}

/** Resolve a mirror-local file path while rejecting traversal and symlinks. */
export async function mirrorPath(root: string, local: string, createParents = false): Promise<string> {
  const parts = local.split("/");
  if (local === "" || local.startsWith("/") || local.includes("\\") || parts.some((part) => part === "" || part === "." || part === "..")) {
    throw unsafe(local);
  }
  let rootPath: string;
  try { rootPath = await Deno.realPath(root); }
  catch (error) { throw new UnsafeMirrorPathError(`inspect mirror root ${root}: ${errorText(error)}`); }
  if (!(await Deno.stat(rootPath)).isDirectory) throw new UnsafeMirrorPathError(`mirror root is not a directory: ${root}`);

  let parent = rootPath;
  for (const segment of parts.slice(0, -1)) {
    parent = `${parent}/${segment}`;
    if (createParents) {
      try { await Deno.mkdir(parent); }
      catch (error) { if (!(error instanceof Deno.errors.AlreadyExists)) throw new UnsafeMirrorPathError(`create mirror directory ${parent}: ${errorText(error)}`); }
    }
    try {
      const info = await Deno.lstat(parent);
      if (info.isSymlink || !info.isDirectory) throw unsafe(local);
      const actual = await Deno.realPath(parent);
      if (!isWithin(rootPath, actual)) throw unsafe(local);
    } catch (error) {
      if (error instanceof UnsafeMirrorPathError) throw error;
      if (!(error instanceof Deno.errors.NotFound) || createParents) throw new UnsafeMirrorPathError(`inspect mirror directory ${parent}: ${errorText(error)}`);
    }
  }

  const target = `${parent}/${parts.at(-1)!}`;
  try {
    const info = await Deno.lstat(target);
    if (info.isSymlink || !info.isFile) throw unsafe(local);
    const actual = await Deno.realPath(target);
    if (!isWithin(rootPath, actual)) throw unsafe(local);
  } catch (error) {
    if (error instanceof UnsafeMirrorPathError) throw error;
    if (!(error instanceof Deno.errors.NotFound)) throw new UnsafeMirrorPathError(`inspect mirror file ${target}: ${errorText(error)}`);
  }
  return target;
}

/** Publish complete bytes by atomically replacing a regular mirror file. */
export async function writeMirrorFile(root: string, local: string, bytes: Uint8Array): Promise<void> {
  const target = await mirrorPath(root, local, true);
  const slash = target.lastIndexOf("/");
  const parent = slash < 0 ? "." : target.slice(0, slash);
  const name = target.slice(slash + 1);
  const temporary = `${parent}/.${name}.grab-${Deno.pid}-${crypto.randomUUID()}.tmp`;
  let file: Deno.FsFile;
  try { file = await Deno.open(temporary, { createNew: true, write: true }); }
  catch (error) { throw new Error(`create mirror staging file ${temporary}: ${errorText(error)}`, { cause: error }); }
  try {
    let written = 0;
    while (written < bytes.byteLength) written += await file.write(bytes.subarray(written));
    await file.sync();
  } catch (error) {
    file.close();
    try { await Deno.remove(temporary); } catch { /* Preserve the write failure. */ }
    throw error;
  }
  file.close();
  try {
    await mirrorPath(root, local);
    await Deno.rename(temporary, target);
  } catch (error) {
    try { await Deno.remove(temporary); } catch { /* Preserve the publication failure. */ }
    throw error;
  }
}

function unsafe(local: string): UnsafeMirrorPathError { return new UnsafeMirrorPathError(`unsafe mirror-local path ${local}`); }
function isWithin(root: string, path: string): boolean { return path === root || path.startsWith(`${root}/`); }
function errorText(error: unknown): string { return error instanceof Error ? error.message : String(error); }
