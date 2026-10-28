import { writeFileSync } from "node:fs";
import { Pool } from "shadowdriver";
import { CoordinatorInterruptedError, run } from "../../dist/coordinator.js";

const [outDir, marker] = process.argv.slice(2);
if (outDir === undefined || marker === undefined) throw new Error("expected output root and readiness marker");

let rejectRender;
Pool.create = () => Promise.resolve({
  render: () => new Promise((_resolve, reject) => {
    rejectRender = reject;
    writeFileSync(marker, "ready");
  }),
  chromium_stats: async () => undefined,
  terminate: async () => {},
  force_terminate: () => rejectRender?.(new Error("render pool closed")),
});

try {
  await run({ seeds: ["https://example.test/"], crawl: { out_dir: outDir, follow_sitemap: false }, quiet: true });
} catch (error) {
  if (error instanceof CoordinatorInterruptedError) process.exitCode = error.signal === "SIGTERM" ? 143 : 130;
  else {
    console.error(error instanceof Error ? error.message : String(error));
    process.exitCode = 1;
  }
}
