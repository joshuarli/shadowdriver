export function assert(condition: unknown, message = "assertion failed"): asserts condition {
  if (!condition) throw new Error(message);
}

export function equal(actual: unknown, expected: unknown): void {
  assert(JSON.stringify(actual) === JSON.stringify(expected), `expected ${JSON.stringify(expected)}, got ${JSON.stringify(actual)}`);
}

export async function rejects(operation: () => Promise<unknown>, check: (error: unknown) => boolean): Promise<unknown> {
  try { await operation(); }
  catch (error) { assert(check(error), `unexpected error: ${String(error)}`); return error; }
  throw new Error("operation unexpectedly succeeded");
}

export function repository_work_dir(): string {
  return decodeURIComponent(new URL("../../.work/tmp", import.meta.url).pathname);
}

export function serve(handler: (request: Request) => Response | Promise<Response>): { origin: string; close(): Promise<void> } {
  const server = Deno.serve({ hostname: "127.0.0.1", port: 0, onListen() {} }, handler);
  assert(server.addr.transport === "tcp");
  return { origin: `http://127.0.0.1:${server.addr.port}`, close: () => server.shutdown() };
}
