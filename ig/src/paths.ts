import { is_system_error } from "./system_error.ts";
import * as fsSync from "node:fs";
import { basename, dirname, isAbsolute, join, relative, resolve, sep } from "node:path";

function resolve_existing(path: string, seen: Set<string>): string {
  const absolute = resolve(path);
  if (seen.has(absolute)) throw new Error(`cyclic symlink in output path: ${absolute}`);
  try { return fsSync.realpathSync(absolute); }
  catch (error) { if (!(is_system_error(error, "ENOENT"))) throw error; }
  seen.add(absolute);
  try {
    try {
      if (fsSync.lstatSync(absolute).isSymbolicLink()) {
        return resolve_existing(resolve(dirname(absolute), fsSync.readlinkSync(absolute)), seen);
      }
    } catch (error) { if (!(is_system_error(error, "ENOENT"))) throw error; }
    const parent = dirname(absolute);
    if (parent === absolute) return absolute;
    return join(resolve_existing(parent, seen), basename(absolute));
  } finally { seen.delete(absolute); }
}

function within(root: string, candidate: string): boolean {
  const path = relative(root, candidate);
  return path === "" || (path !== ".." && !path.startsWith(`..${sep}`) && !isAbsolute(path));
}

export function confined_path(root: string, child: string): string {
  if (isAbsolute(child) || child.split(/[\\/]/).includes("..")) throw new Error(`path escapes root: ${child}`);
  const real_root = resolve_existing(root, new Set());
  const path = resolve(real_root, child);
  const real_path = resolve_existing(path, new Set());
  if (!within(real_root, real_path)) throw new Error(`path escapes root: ${child}`);
  return path;
}

export function confined_target(root: string, target: string): string {
  const real_root = resolve_existing(root, new Set());
  const real_target = resolve_existing(target, new Set());
  if (!within(real_root, real_target)) throw new Error(`path escapes root: ${target}`);
  return real_target;
}
