import { Pool } from "shadowdriver";
import { CoordinatorInterruptedError, run } from "../../src/coordinator.ts";

const [outDir, marker] = Deno.args;
if (outDir === undefined || marker === undefined) throw new Error("expected output root and readiness marker");

let rejectRender: ((error: Error) => void) | undefined;
Pool.create = () => Promise.resolve({
  render: () => new Promise((_resolve, reject) => {
    rejectRender = reject;
    Deno.writeTextFileSync(marker, "ready");
  }),
  chromium_stats: async () => undefined,
  terminate: async () => {},
  force_terminate: () => rejectRender?.(new Error("render pool closed")),
} as unknown as Pool);

try {
  await run({ seeds: ["https://example.test/"], crawl: { out_dir: outDir, follow_sitemap: false }, quiet: true });
} catch (error) {
  if (error instanceof CoordinatorInterruptedError) Deno.exitCode = error.signal === "SIGTERM" ? 143 : 130;
  else {
    console.error(error instanceof Error ? error.message : String(error));
    Deno.exitCode = 1;
  }
}
