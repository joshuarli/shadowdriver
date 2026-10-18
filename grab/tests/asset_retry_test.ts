import { HostRetryBatches } from "../src/asset_retry.ts";
import { equal } from "./support.ts";

Deno.test("HostRetryBatches coalesces same-host retries until the latest deadline", () => {
  const batches = new HostRetryBatches<string>();
  equal(batches.enqueue("example.com", "/a.css", 100), true);
  equal(batches.enqueue("example.com", "/b.css", 150), false);
  equal(batches.nextFlush("example.com"), 150);
  equal(batches.takeDue("example.com", 149), undefined);
  equal(batches.takeDue("example.com", 150), ["/a.css", "/b.css"]);
  equal(batches.finish("example.com"), true);
  equal(batches.size, 0);
});

Deno.test("HostRetryBatches keeps retry coordinators separate by host", () => {
  const batches = new HostRetryBatches<string>();
  equal(batches.enqueue("one.example", "/a.css", 100), true);
  equal(batches.enqueue("two.example", "/b.css", 100), true);
  equal(batches.size, 2);
  equal(batches.takeDue("one.example", 100), ["/a.css"]);
  equal(batches.takeDue("two.example", 100), ["/b.css"]);
  equal(batches.finish("one.example"), true);
  equal(batches.finish("two.example"), true);
  equal(batches.size, 0);
});
