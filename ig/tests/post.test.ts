import { node_make_temp_dir } from "./support.ts";
import { init_db } from "../src/db.ts";
import { scrape_post_in_tab } from "../src/post.ts";
import { RateLimitTracker } from "../src/browser.ts";
import { navigate_post } from "../src/scraper.ts";
import type { Pace, Reporter } from "../src/types.ts";

function assert(value: unknown, message = "assertion failed"): asserts value {
  if (!value) throw new Error(message);
}

const pace: Pace = { inter_post: [0, 0], modal_think: [0, 0], slide_render: 0 };
const image_url = "https://scontent.cdninstagram.com/v/t51.2885-15/image.jpg?stp=dst-jpg_p1080x1080";

function post_tab(likeResult = true, likeError = false, onLikeAttempt?: () => void): { tab: never; expressions: string[] } {
  const expressions: string[] = [];
  const tab = {
    add_handler: () => undefined,
    activate: async () => undefined,
    navigate: async () => undefined,
    ready: async () => undefined,
    human_scroll: async () => undefined,
    human_click: async () => undefined,
    fetch_bytes: async () => new Uint8Array([0xff, 0xd8, 0xff, 0xd9]),
    evaluate: async <A>(expression: string): Promise<A> => {
      expressions.push(expression);
      if (expression === "location.href" || expression === "window.location.href") return "https://www.instagram.com/p/POST1/" as A;
      if (expression.includes("href: location.href")) return { href: "https://www.instagram.com/p/POST1/", text: "", statuses: [200] } as A;
      if (expression.includes("const og = document.querySelector")) return "jsonld" as A;
      if (expression.includes("VideoObject")) return { type: "image", username: "alice", caption: "caption", mediaUrls: [image_url] } as A;
      if (expression.includes("PolarisPostRootQuery")) return true as A;
      if (expression.includes("CDN_PATH_RE") || expression.includes("video_versions") || expression.includes("performance.getEntriesByType")) return [] as A;
      if (expression.includes("article video,main video") || expression.startsWith("!!document.querySelector('article button")) return false as A;
      if (expression.includes("srcset")) return [image_url] as A;
      if (expression.includes("svg[aria-label=\"Like\"]")) {
        if (likeError) throw new Error("post closed before like");
        onLikeAttempt?.();
        return likeResult as A;
      }
      return null as A;
    },
  };
  return { tab: tab as never, expressions };
}

function reporter_capture(details: string[]): Reporter {
  return { progress: () => undefined, detail: (message) => details.push(message), warning: () => undefined };
}

test("post like probability excludes the exact one-in-twenty threshold", async () => {
  const original = Math.random;
  Math.random = () => 0.05;
  const db = init_db(":memory:");
  const { tab, expressions } = post_tab();
  try {
    await scrape_post_in_tab(tab, db, "POST1", { pace, media_dir: await node_make_temp_dir(), reporter: reporter_capture([]) });
    assert(!expressions.some((expression) => expression.includes('svg[aria-label="Like"]')));
  } finally { Math.random = original; db.close(); }
});

test("post like action accepts the visible button or role-button target", async () => {
  const original = Math.random;
  Math.random = () => 0.049;
  const db = init_db(":memory:");
  const { tab, expressions } = post_tab();
  const details: string[] = [];
  try {
    await scrape_post_in_tab(tab, db, "POST1", { pace, media_dir: await node_make_temp_dir(), reporter: reporter_capture(details) });
    const like = expressions.find((expression) => expression.includes('svg[aria-label="Like"]')) ?? "";
    assert(like.includes("closest('button,[role=\"button\"]')"));
    assert(details.includes("liked"));
  } finally { Math.random = original; db.close(); }
});

test("absent like button does not start the optional interaction pause", async () => {
  const original = Math.random;
  Math.random = () => 0.01;
  const controller = new AbortController();
  const db = init_db(":memory:");
  const { tab, expressions } = post_tab(false, false, () => controller.abort(new Error("no like pause expected")));
  try {
    await scrape_post_in_tab(tab, db, "POST1", {
      pace,
      signal: controller.signal,
      media_dir: await node_make_temp_dir(),
      reporter: reporter_capture([]),
    });
    assert(expressions.some((expression) => expression.includes('svg[aria-label="Like"]')));
  } finally { Math.random = original; db.close(); }
});

test("post like failures are reported and do not fail an otherwise successful save", async () => {
  const original = Math.random;
  Math.random = () => 0.01;
  const db = init_db(":memory:");
  const { tab, expressions } = post_tab(false, true);
  const details: string[] = [];
  try {
    await scrape_post_in_tab(tab, db, "POST1", { pace, media_dir: await node_make_temp_dir(), reporter: reporter_capture(details) });
    assert(expressions.some((expression) => expression.includes('svg[aria-label="Like"]')));
    assert(details.some((message) => message.includes("like skipped") && message.includes("post closed")));
    assert(db.prepare("SELECT 1 FROM post WHERE shortid='POST1'").get() !== undefined);
  } finally { Math.random = original; db.close(); }
});

test("post navigation waits through an about:blank document before readiness checks", async () => {
  const navigations: string[] = [];
  const ready_calls: number[] = [];
  let href_reads = 0;
  const tab = {
    activate: async () => undefined,
    navigate: async (url: string) => { navigations.push(url); },
    ready: async (count: number) => { ready_calls.push(count); },
    evaluate: async (expression: string) => {
      if (expression === "location.href") return ++href_reads < 3 ? "about:blank" : "https://www.instagram.com/p/POST1/";
      if (expression === "window.location.href") return "https://www.instagram.com/p/POST1/";
      if (expression.includes("href: location.href")) return { href: "https://www.instagram.com/p/POST1/", text: "", statuses: [200] };
      return null;
    },
  };
  await navigate_post(tab as never, "POST1", new RateLimitTracker());
  assert(JSON.stringify(navigations) === JSON.stringify(["https://www.instagram.com/p/POST1/"]));
  assert(href_reads === 3 && JSON.stringify(ready_calls) === JSON.stringify([20]));
});
