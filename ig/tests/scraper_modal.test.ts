import { ProtocolError } from "shadowdriver";
import type { Tab } from "shadowdriver";
import { collect_modal_images, scrape_direct } from "../src/scraper.ts";
import type { Pace } from "../src/types.ts";

function assert(value: unknown, message = "assertion failed"): asserts value {
  if (!value) throw new Error(message);
}

const pace: Pace = { inter_post: [0, 0], modal_think: [0, 0], slide_render: 0 };
const images = [
  "https://scontent.cdninstagram.com/v/t51.82787-15/img1.jpg?stp=dst-jpg_p1080x1080",
  "https://scontent.fbcdn.net/v/t51.82787-15/img2.jpg?stp=dst-jpg_p1080x1080",
];

function video_url(tag: string): string {
  const metadata = btoa(JSON.stringify({ vencode_tag: tag, duration_s: 6, bitrate: 840187 }));
  return `https://scontent.cdninstagram.com/video.mp4?efg=${metadata.replaceAll("+", "-").replaceAll("/", "_").replaceAll("=", "")}`;
}

function modal_tab(carousel: boolean, modal_urls = images, click_failure: "out of bounds" | "other" | null = null, next_present = carousel, button_visible = true): Tab {
  let slide = 1;
  return {
    evaluate: async <A>(expression: string): Promise<A> => {
      if (expression === "location.href") return "https://www.instagram.com/p/POST1/" as A;
      if (expression.includes("href: location.href")) return { href: "https://www.instagram.com/p/POST1/", text: "", statuses: [200] } as A;
      if (expression.includes("VideoObject")) return { type: carousel ? "carousel" : "image", username: "alice", caption: "caption", mediaUrls: [] } as A;
      if (expression.includes("const og = document.querySelector")) return "jsonld" as A;
      if (expression.includes("PolarisPostRootQuery")) return true as A;
      if (expression.endsWith(".click()")) { slide = 2; return null as A; }
      if (expression.includes("CDN_PATH_RE")) return [] as A;
      if (expression.includes("video_versions") || expression.includes("performance.getEntriesByType")) return [] as A;
      if (expression.includes("article video,main video")) return false as A;
      if (expression.startsWith("!!document.querySelector('article button[aria-label=\"Next\"]')")) return (next_present && slide === 1) as A;
      if (expression.includes("srcset")) return modal_urls.slice(0, slide) as A;
      if (expression.includes("docX")) return (button_visible ? { docX: 500, docY: 400, viewH: 800, disabled: false } : null) as A;
      if (expression.includes("const r=button.getBoundingClientRect()")) return { x: 500, y: 400 } as A;
      if (expression.includes("URLSearchParams")) return slide as A;
      return null as A;
    },
    human_scroll: async () => undefined,
    human_click: async () => {
      if (click_failure !== null) throw new ProtocolError(`input.performActions: ${click_failure}`);
      slide = 2;
    },
  } as unknown as Tab;
}

Deno.test("direct scraping collects a visible single image from the modal", async () => {
  const post = await scrape_direct(modal_tab(false), "POST1", { pace });
  assert(post.post_type === "image" && post.username === "alice" && post.caption === "caption");
  assert(JSON.stringify(post.media_urls) === JSON.stringify([images[0]]));
});

Deno.test("direct scraping advances the article carousel and deduplicates slide media", async () => {
  const post = await scrape_direct(modal_tab(true), "POST1", { pace });
  assert(post.post_type === "carousel");
  assert(JSON.stringify(post.media_urls) === JSON.stringify(images));
});

Deno.test("direct scraping keeps video and image URLs in a mixed carousel", async () => {
  const video = video_url("carousel_item.dash_baseline_1");
  const slides = [
    "https://scontent.cdninstagram.com/v/t51.75761-15/one.jpg?stp=dst-jpg_e35_p1080x1080_tt6",
    "https://scontent.cdninstagram.com/v/t51.75761-15/two.jpg?stp=dst-jpg_e35_p1080x1080_tt6",
  ];
  const tab = {
    evaluate: async <A>(expression: string): Promise<A> => {
      if (expression === "location.href") return "https://www.instagram.com/p/MIX/" as A;
      if (expression.includes("href: location.href")) return { href: "https://www.instagram.com/p/MIX/", text: "", statuses: [200] } as A;
      if (expression.includes("VideoObject")) return { type: "image", username: "u", caption: "c", mediaUrls: slides.slice(0, 1) } as A;
      if (expression.includes("document.querySelector('article')")) return true as A;
      if (expression.includes("CDN_PATH_RE")) return slides as A;
      if (expression.includes("video_versions") || expression.includes("performance.getEntriesByType")) return [video] as A;
      if (expression.includes("article video,main video")) return true as A;
      if (expression.includes("article button[aria-label=\"Next\"]")) return true as A;
      return null as A;
    },
  } as never;
  const post = await scrape_direct(tab, "MIX", { pace });
  assert(post.post_type === "carousel");
  assert(JSON.stringify(post.media_urls) === JSON.stringify([video, ...slides]));
});

Deno.test("direct scraping collects three carousel slides while deduplicating prior slide URLs", async () => {
  const third = "https://scontent.cdninstagram.com/v/t51.82787-15/img3.jpg?stp=dst-jpg_p1080x1080";
  const all_images = [...images, third];
  let slide = 1;
  const tab = {
    evaluate: async <A>(expression: string): Promise<A> => {
      if (expression === "location.href") return "https://www.instagram.com/p/POST1/" as A;
      if (expression.includes("href: location.href")) return { href: "https://www.instagram.com/p/POST1/", text: "", statuses: [200] } as A;
      if (expression.includes("VideoObject")) return { type: "carousel", username: "alice", caption: "caption", mediaUrls: [] } as A;
      if (expression.includes("const og = document.querySelector")) return "jsonld" as A;
      if (expression.includes("PolarisPostRootQuery")) return true as A;
      if (expression.endsWith(".click()")) { slide++; return null as A; }
      if (expression.includes("CDN_PATH_RE")) return [] as A;
      if (expression.includes("video_versions") || expression.includes("performance.getEntriesByType")) return [] as A;
      if (expression.includes("article video,main video")) return false as A;
      if (expression.startsWith("!!document.querySelector('article button[aria-label=\"Next\"]')")) return slide < 3 as A;
      if (expression.includes("srcset")) return all_images.slice(0, slide) as A;
      if (expression.includes("docX")) return { docX: 500, docY: 400, viewH: 800, disabled: false } as A;
      if (expression.includes("const r=button.getBoundingClientRect()")) return { x: 500, y: 400 } as A;
      if (expression.includes("URLSearchParams")) return slide as A;
      return null as A;
    },
    human_scroll: async () => undefined,
    human_click: async () => { slide++; },
  } as unknown as Tab;
  const post = await scrape_direct(tab, "POST1", { pace });
  assert(JSON.stringify(post.media_urls) === JSON.stringify(all_images));
});

Deno.test("carousel scraping returns initial media when no next slide is available", async () => {
  const post = await scrape_direct(modal_tab(true, images, null, false), "POST1", { pace });
  assert(JSON.stringify(post.media_urls) === JSON.stringify([images[0]]));
});

Deno.test("carousel scraping stops when the article next button has no visible position", async () => {
  const post = await scrape_direct(modal_tab(true, images, null, true, false), "POST1", { pace });
  assert(JSON.stringify(post.media_urls) === JSON.stringify([images[0]]));
});

Deno.test("modal scraping replaces duplicate low-resolution placeholders with captured originals", async () => {
  const low = "https://scontent.cdninstagram.com/v/t51.82787-15/img1.jpg?stp=dst-jpg_s150x150";
  const post = await scrape_direct(modal_tab(false, [low, low]), "POST1", { pace, captured_images: [images[0]!] });
  assert(JSON.stringify(post.media_urls) === JSON.stringify([images[0]]));
});

Deno.test("modal scraping prefers an unconstrained captured image variant", async () => {
  const low = "https://scontent.cdninstagram.com/v/t51.82787-15/img1.jpg?stp=dst-jpg_e35_p640x640_tt6";
  const high = "https://scontent.cdninstagram.com/v/t51.82787-15/img1.jpg?stp=dst-jpg_e35_tt6";
  const post = await scrape_direct(modal_tab(false, [low, low]), "POST1", { pace, captured_images: [high] });
  assert(JSON.stringify(post.media_urls) === JSON.stringify([high]));
});

Deno.test("carousel modal clicks fall back to DOM click only for out-of-bounds protocol errors", async () => {
  const post = await scrape_direct(modal_tab(true, images, "out of bounds"), "POST1", { pace });
  assert(post.media_urls.length === 2);
  let rejected = false;
  try { await scrape_direct(modal_tab(true, images, "other"), "POST1", { pace }); }
  catch (error) { rejected = error instanceof ProtocolError && error.message.includes("other"); }
  assert(rejected);
});

Deno.test("modal carousel stops after two clicks produce no new images or index movement", async () => {
  let clicks = 0;
  const tab = {
    evaluate: async <A>(expression: string): Promise<A> => {
      if (expression.includes("srcset")) return [images[0]] as A;
      if (expression.includes("docX")) return { docX: 500, docY: 400, viewH: 800, disabled: false } as A;
      if (expression.includes("const r=button.getBoundingClientRect()")) return { x: 500, y: 400 } as A;
      if (expression.includes("article button")) return true as A;
      if (expression.includes("URLSearchParams")) return 2 as A;
      return null as A;
    },
    human_scroll: async () => undefined,
    human_click: async () => { clicks++; },
  } as unknown as Tab;
  let clock = 0;
  const effects = { now: () => { const value = clock; clock += 4000; return value; }, wait: async () => undefined };
  const result = await collect_modal_images(tab, true, [], pace, undefined, effects);
  assert(JSON.stringify(result) === JSON.stringify([images[0]]));
  assert(clicks === 2, `expected two stagnant clicks, observed ${clicks}`);
});

Deno.test("modal carousel follows newly rendered slides when img_index is stale", async () => {
  const third = "https://scontent.cdninstagram.com/v/t51.82787-15/img3.jpg?stp=dst-jpg_p1080x1080";
  const all_images = [...images, third];
  let clicks = 0;
  const tab = {
    evaluate: async <A>(expression: string): Promise<A> => {
      if (expression.includes("srcset")) return all_images.slice(0, clicks + 1) as A;
      if (expression.includes("docX")) return { docX: 500, docY: 400, viewH: 800, disabled: false } as A;
      if (expression.includes("const r=button.getBoundingClientRect()")) return { x: 500, y: 400 } as A;
      if (expression.includes("article button")) return clicks < 2 as A;
      if (expression.includes("URLSearchParams")) return 2 as A;
      return null as A;
    },
    human_scroll: async () => undefined,
    human_click: async () => { clicks++; },
  } as unknown as Tab;
  let clock = 0;
  const effects = { now: () => { const value = clock; clock += 100; return value; }, wait: async () => undefined };
  const result = await collect_modal_images(tab, true, [], pace, undefined, effects);
  assert(JSON.stringify(result) === JSON.stringify(all_images));
  assert(clicks === 2, `expected to follow two rendered slides, observed ${clicks}`);
});
