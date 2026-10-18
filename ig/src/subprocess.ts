import { check_abort } from "./errors.ts";

/** Cancellation stops the owned media subprocess and waits for its exit before cleanup removes its files. */
export async function run_command(binary: string, args: readonly string[], signal?: AbortSignal, timeout_ms = 120_000): Promise<void> {
  check_abort(signal);
  const processSignal = signal ? AbortSignal.any([signal, AbortSignal.timeout(timeout_ms)]) : AbortSignal.timeout(timeout_ms);
  const child = new Deno.Command(binary, { args: [...args], stdin: "null", stdout: "null", stderr: "piped" }).spawn();
  const abort = () => { try { child.kill("SIGKILL"); } catch { /* The child can exit immediately before cancellation. */ } };
  processSignal.addEventListener("abort", abort, { once: true });
  try {
    if (processSignal.aborted) abort();
    const output = await child.output();
    processSignal.throwIfAborted();
    if (!output.success) throw new Error(`${binary} exited ${output.code}: ${new TextDecoder().decode(output.stderr).trim()}`);
  } finally { processSignal.removeEventListener("abort", abort); }
}
