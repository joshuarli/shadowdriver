import { node_serve } from "./support.ts";
import { resolveEndpointWithRetry } from "../src/browser_discovery.ts";
import { BackendError } from "../src/types.ts";
import { assert, rejects } from "./support.ts";

for (const stage of ["headers", "body"] as const) {
  test(`DevTools discovery deadline interrupts stalled ${stage}`, async () => {
    let release!: () => void;
    const stalled = new Promise<void>((resolve) => { release = resolve; });
    const server = await node_serve({ hostname: "127.0.0.1", port: 0, onListen() {} }, async () => {
      if (stage === "headers") {
        await stalled;
        return new Response("{}");
      }
      return new Response(new ReadableStream<Uint8Array>({
        start(controller) {
          controller.enqueue(new TextEncoder().encode("{"));
          void stalled.then(() => { if (controller.desiredSize !== null) controller.close(); });
        },
      }), { headers: { "content-type": "application/json" } });
    });
    const operation = resolveEndpointWithRetry(`http://127.0.0.1:${server.port}`, 50);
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
      await server.close();
    }
  });
}
