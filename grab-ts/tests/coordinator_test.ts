import { node_make_temp_dir, node_remove } from "./support.ts";
import { BrowserCommonOptions, BrowserOptions, Pool } from "shadowdriver";
import { Cloner } from "../src/cloner.ts";
import { run } from "../src/coordinator.ts";
import { assert, equal, rejects } from "./support.ts";

test("Coordinator joins all site work before releasing the shared pool after a failure", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-coordinator-" });
  const create = Pool.create;
  const runCloner = Cloner.prototype.run;
  let siteRuns = 0;
  let finished = false;
  let closedDuringSiteWork = false;
  try {
    Pool.create = () => Promise.resolve({
      chromium_stats: async () => undefined,
      terminate: () => { closedDuringSiteWork = !finished; return Promise.resolve(); },
      force_terminate: () => {},
    } as unknown as Pool);
    Cloner.prototype.run = function () {
      siteRuns += 1;
      if (siteRuns > 1) return Promise.reject(new Error("fast site failed"));
      return new Promise((_resolve, reject) => setTimeout(() => {
        finished = true;
        reject(new Error("slow site failed"));
      }, 50));
    };
    await rejects(() => run({ seeds: ["https://broken.example/", "https://working.example/"], crawl: { out_dir: root, persist: false, follow_sitemap: false } }), (error) => error instanceof Error);
    equal(siteRuns, 2);
    assert(finished, "Coordinator returned before the other site finished");
    assert(!closedDuringSiteWork, "shared browser was closed while site work was active");
  } finally {
    Cloner.prototype.run = runCloner;
    Pool.create = create;
    await node_remove(root, { recursive: true });
  }
});

test("Coordinator provisions aggregate browser pages without mutating caller options", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-capacity-" });
  const options = new BrowserOptions(new BrowserCommonOptions({ workers: 3 }));
  const create = Pool.create;
  let capacity = 0;
  try {
    Pool.create = (configuration) => {
      capacity = configuration.common.workers;
      return Promise.reject(new Error("stop before crawl"));
    };
    await rejects(() => run({ seeds: ["https://one.example/", "https://two.example/"], crawl: { out_dir: root, browser_pages: 3 }, browser: options }), (error) => error instanceof Error);
    equal(capacity, 6);
    equal(options.common.workers, 3);
  } finally { Pool.create = create; await node_remove(root, { recursive: true }); }
});
