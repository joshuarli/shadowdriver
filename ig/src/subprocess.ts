import { spawn } from "node:child_process";
import { check_abort } from "./errors.ts";

export interface CommandOutput {
  readonly success: boolean;
  readonly code: number | null;
  readonly signal: NodeJS.Signals | null;
  readonly stdout: Uint8Array;
  readonly stderr: Uint8Array;
}

export async function command_output(binary: string, args: readonly string[]): Promise<CommandOutput> {
  const child = spawn(binary, [...args], { stdio: ["ignore", "pipe", "pipe"], windowsHide: true });
  const stdout = collect(child.stdout);
  const stderr = collect(child.stderr);
  const status = await new Promise<{ code: number | null; signal: NodeJS.Signals | null }>((resolve, reject) => {
    child.once("error", reject);
    child.once("close", (code, signal) => resolve({ code, signal }));
  });
  const [stdoutBytes, stderrBytes] = await Promise.all([stdout, stderr]);
  return { ...status, success: status.code === 0, stdout: stdoutBytes, stderr: stderrBytes };
}

async function collect(stream: NodeJS.ReadableStream | null): Promise<Uint8Array> {
  if (stream === null) return Buffer.alloc(0);
  const chunks: Buffer[] = [];
  for await (const chunk of stream) chunks.push(typeof chunk === "string" ? Buffer.from(chunk) : Buffer.from(chunk));
  return Buffer.concat(chunks);
}

export async function run_command(binary: string, args: readonly string[], signal?: AbortSignal, timeout_ms = 120_000): Promise<void> {
  check_abort(signal);
  const processSignal = signal ? AbortSignal.any([signal, AbortSignal.timeout(timeout_ms)]) : AbortSignal.timeout(timeout_ms);
  const child = spawn(binary, [...args], { stdio: ["ignore", "ignore", "pipe"], windowsHide: true });
  const stderr = collect(child.stderr);
  const abort = () => { child.kill("SIGKILL"); };
  processSignal.addEventListener("abort", abort, { once: true });
  try {
    if (processSignal.aborted) abort();
    const status = await new Promise<{ code: number | null; signal: NodeJS.Signals | null }>((resolve, reject) => {
      child.once("error", reject);
      child.once("close", (code, childSignal) => resolve({ code, signal: childSignal }));
    });
    const error_output = await stderr;
    processSignal.throwIfAborted();
    if (status.code !== 0) throw new Error(`${binary} exited ${status.code}: ${new TextDecoder().decode(error_output).trim()}`);
  } finally {
    processSignal.removeEventListener("abort", abort);
  }
}
