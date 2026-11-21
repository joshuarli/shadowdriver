import { mock_tab, node_make_temp_dir } from "./support.ts";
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

function post_tab(): { tab: never; expressions: string[] } {
  const expressions: string[] = [];
  const tab = mock_tab({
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
      return null as A;
    },
  });
  return { tab: tab as never, expressions };
}

function reporter_capture(details: string[]): Reporter {
  return { progress: () => undefined, detail: (message) => details.push(message), warning: () => undefined };
}

test("saving a post never clicks or touches the Like button, whatever Math.random returns", async () => {
  const original = Math.random;
  try {
    for (const value of [0, 0.01, 0.049, 0.5, 0.999]) {
      Math.random = () => value;
      const db = init_db(":memory:");
      const { tab, expressions } = post_tab();
      try {
        await scrape_post_in_tab(tab, db, "POST1", { pace, media_dir: await node_make_temp_dir(), reporter: reporter_capture([]) });
        assert(db.prepare("SELECT 1 FROM post WHERE shortid='POST1'").get() !== undefined, `post not saved at ${value}`);
        assert(!expressions.some((expression) => expression.includes('aria-label="Like"')), `Like referenced at ${value}`);
        assert(!expressions.some((expression) => expression.includes(".click()")), `click issued at ${value}`);
      } finally { db.close(); }
    }
  } finally { Math.random = original; }
});

test("post navigation waits through an about:blank document before readiness checks", async () => {
  const navigations: string[] = [];
  const ready_calls: number[] = [];
  let href_reads = 0;
  const tab = mock_tab({
    navigate: async (url: string) => { navigations.push(url); },
    _documentReady: async (timeout: number) => { ready_calls.push(timeout); },
    evaluate: async (expression: string) => {
      if (expression === "location.href") return ++href_reads < 3 ? "about:blank" : "https://www.instagram.com/p/POST1/";
      if (expression === "window.location.href") return "https://www.instagram.com/p/POST1/";
      if (expression.includes("href: location.href")) return { href: "https://www.instagram.com/p/POST1/", text: "", statuses: [200] };
      return null;
    },
  });
  await navigate_post(tab as never, "POST1", new RateLimitTracker());
  assert(JSON.stringify(navigations) === JSON.stringify(["https://www.instagram.com/p/POST1/"]));
  assert(href_reads === 3 && JSON.stringify(ready_calls) === JSON.stringify([20]));
});
