import { spawn } from "node:child_process";
import type { Readable } from "node:stream";

export interface ProcessStatus {
  readonly success: boolean;
  readonly code: number | null;
  readonly signal: NodeJS.Signals | null;
}

export interface ManagedProcess {
  readonly pid: number;
  readonly status: Promise<ProcessStatus>;
  readonly stdout: Readable | null;
  readonly stderr: Readable | null;
  kill(signal?: NodeJS.Signals): boolean;
  unref(): void;
}

export interface ProcessOutput extends ProcessStatus {
  readonly stdout: Uint8Array;
  readonly stderr: Uint8Array;
}

export async function spawn_process(
  binary: string,
  args: readonly string[],
  stdio: readonly ["ignore" | "pipe", "ignore" | "pipe", "ignore" | "pipe"],
): Promise<ManagedProcess> {
  const child = spawn(binary, [...args], { stdio: [...stdio], windowsHide: true });
  let spawned = false;
  const status = new Promise<ProcessStatus>((resolve, reject) => {
    child.once("error", (error) => { if (spawned) reject(error); });
    child.once("exit", (code, signal) => resolve({ success: code === 0, code, signal }));
  });
  await new Promise<void>((resolve, reject) => {
    child.once("spawn", () => { spawned = true; resolve(); });
    child.once("error", reject);
  });
  if (child.pid === undefined) throw new Error(`process ${binary} started without a pid`);
  return {
    pid: child.pid,
    status,
    stdout: child.stdout,
    stderr: child.stderr,
    kill: (signal) => child.kill(signal),
    unref: () => child.unref(),
  };
}

export async function command_output(binary: string, args: readonly string[]): Promise<ProcessOutput> {
  const child = await spawn_process(binary, args, ["ignore", "pipe", "pipe"]);
  const stdout: Uint8Array[] = [];
  const stderr: Uint8Array[] = [];
  const stdoutDone = collect(child.stdout, stdout);
  const stderrDone = collect(child.stderr, stderr);
  const [status] = await Promise.all([child.status, stdoutDone, stderrDone]);
  return { ...status, stdout: Buffer.concat(stdout), stderr: Buffer.concat(stderr) };
}

export const nodeProcess = {
  spawn_process,
  command_output,
  kill: (pid: number, signal?: NodeJS.Signals) => process.kill(pid, signal),
};

async function collect(stream: Readable | null, chunks: Uint8Array[]): Promise<void> {
  if (stream === null) return;
  for await (const chunk of stream) chunks.push(typeof chunk === "string" ? Buffer.from(chunk) : chunk);
}
