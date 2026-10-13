import { resolveEndpointWithRetry } from "../src/browser_discovery.ts";
import { BackendError } from "../src/types.ts";
import { assert, rejects } from "./support.ts";

for (const stage of ["headers", "body"] as const) {
  Deno.test(`DevTools discovery deadline interrupts stalled ${stage}`, async () => {
    let release!: () => void;
    const stalled = new Promise<void>((resolve) => { release = resolve; });
    const server = Deno.serve({ hostname: "127.0.0.1", port: 0, onListen() {} }, async () => {
      if (stage === "headers") {
        await stalled;
        return new Response("{}");
      }
      return new Response(new ReadableStream<Uint8Array>({
        start(controller) {
          controller.enqueue(new TextEncoder().encode("{"));
          stalled.then(() => { try { controller.close(); } catch { /* The client has aborted. */ } });
        },
      }), { headers: { "content-type": "application/json" } });
    });
    const address = server.addr;
    assert(address.transport === "tcp");
    const operation = resolveEndpointWithRetry(`http://127.0.0.1:${address.port}`, 50);
    const watchdog = setTimeout(release, 500);
    try {
      const start = performance.now();
      const error = await rejects(() => operation, (error) => error instanceof BackendError);
      assert(performance.now() - start < 400, "discovery exceeded its deadline");
      assert(error instanceof Error && error.cause instanceof DOMException,
        "discovery must retain the abort cause");
    } finally {
      clearTimeout(watchdog);
      release();
      await server.shutdown();
    }
  });
}
