import { node_make_temp_dir, node_mkdir, node_read_file, node_remove, node_write_file } from "./support.ts";
import { Network } from "shadowdriver/protocol";
import { init_db, record_failure } from "../src/db.ts";
import { RateLimitError } from "../src/errors.ts";
import { read_script } from "../src/browser.ts";
import { download_scope, download_scopes_in_order } from "../src/profile_scan.ts";
import { media_path } from "../src/media.ts";
import type { BrowserOptions } from "../src/browser.ts";
import type { ProfileScope } from "../src/types.ts";

function assert(value: unknown, message = "assertion failed"): asserts value {
  if (!value) throw new Error(message);
}

const browser_options: BrowserOptions = { live: false, extensions: [], ublock: false, verbose: false };
const profile_scope: ProfileScope = { username: "alice", saved: "profile" };
const stored_image = "https://scontent.cdninstagram.com/t51.2885-15/image.jpg?stp=p1080x1080";
const image_bytes = new Uint8Array([0xff, 0xd8, 0xff, 0xd9]);

function seed_stored_post(db: ReturnType<typeof init_db>): void {
  db.exec(`INSERT INTO post(shortid,username,caption,post_type,scraped_at) VALUES('POST1','alice','caption','image',1);
    INSERT INTO profile_post(username,saved,shortid,seen_at,seq) VALUES('alice',0,'POST1',1,0);
    INSERT INTO media(shortid,idx,url) VALUES('POST1',0,'${stored_image}');`);
}

test("profile downloads preserve scope order and stop at the first rate limit", async () => {
  const limited = new RateLimitError("POST1", 120);
  const calls: string[] = [];
  let failure: unknown;
  try {
    await download_scopes_in_order([
      { scope: { username: "alice", saved: "profile" }, pending: ["POST1"] },
      { scope: { username: "alice", saved: "saved" }, pending: ["POST2"] },
      { scope: { username: "bob", saved: "profile" }, pending: ["POST3"] },
    ], async (scope, pending) => {
      calls.push(`${scope.username}:${scope.saved}:${pending[0]}`);
      return scope.username === "alice" && scope.saved === "profile" ? limited : null;
    });
  } catch (error) { failure = error; }
  assert(failure === limited);
  assert(JSON.stringify(calls) === JSON.stringify(["alice:profile:POST1"]));
});

function response_429(url: string): Record<string, unknown> {
  return {
    requestId: "request", loaderId: "loader", timestamp: 1, type: "Image", hasExtraInfo: false,
    response: { url, status: 429, statusText: "Too Many Requests", headers: { "Retry-After": "120" }, mimeType: "text/html", charset: "UTF-8", connectionReused: false, connectionId: 1, encodedDataLength: 0, securityState: "unknown" },
  };
}

test("a stored-post 429 records the trigger and prevents later worker downloads", async () => {
  const db = init_db(":memory:");
  const scope: ProfileScope = { username: "alice", saved: "profile" };
  db.exec(`INSERT INTO post(shortid,username,caption,post_type,scraped_at) VALUES('POST1','alice','first','image',1),('POST2','alice','second','image',1);
    INSERT INTO profile_post(username,saved,shortid,seen_at,seq) VALUES('alice',0,'POST1',1,0),('alice',0,'POST2',1,1);
    INSERT INTO media(shortid,idx,url) VALUES('POST1',0,'https://scontent.cdninstagram.com/t51.2885-15/one.jpg?stp=p1080x1080'),('POST2',0,'https://scontent.cdninstagram.com/t51.2885-15/two.jpg?stp=p1080x1080');`);
  const handlers = new Map<string, (event: unknown) => void>();
  const fetched: string[] = [];
  const tab = {
    block_requests: async () => undefined,
    add_handler: (method: string, callback: (event: unknown) => void) => { handlers.set(method, callback); },
    navigate: async () => undefined,
    ready: async () => undefined,
    evaluate: async (expression: string) => expression === "window.location.href" ? "https://www.instagram.com/alice/" : null,
    fetch_bytes: async (url: string) => {
      fetched.push(url);
      handlers.get(Network.events.responseReceived.method)?.(response_429(url));
      throw new Error("browser fetch rejected");
    },
    close: async () => undefined,
  };
  const browser = { new_tab: async () => tab };
  try {
    const limited = await download_scope(browser as never, db, scope, ["POST1", "POST2"], browser_options, { jobs: 1, media_dir: await node_make_temp_dir() });
    assert(limited instanceof RateLimitError && limited.shortid === "POST1" && limited.retry_after === 120);
    assert(fetched.length === 1 && fetched[0]?.includes("one.jpg"));
    assert(db.prepare("SELECT reason FROM profile_failure WHERE shortid='POST1' AND resolved_at IS NULL").get()?.reason?.toString().includes("HTTP 429"));
    assert(db.prepare("SELECT 1 FROM profile_failure WHERE shortid='POST2'").get() === undefined);
  } finally { db.close(); }
});

test("ordinary stored-post download failures are recorded and the worker advances", async () => {
  const db = init_db(":memory:");
  const scope: ProfileScope = { username: "alice", saved: "profile" };
  db.exec(`INSERT INTO post(shortid,username,caption,post_type,scraped_at) VALUES('POST1','alice','first','image',1),('POST2','alice','second','image',1);
    INSERT INTO profile_post(username,saved,shortid,seen_at,seq) VALUES('alice',0,'POST1',1,0),('alice',0,'POST2',1,1);
    INSERT INTO media(shortid,idx,url) VALUES('POST1',0,'https://scontent.cdninstagram.com/t51.2885-15/one.jpg?stp=p1080x1080'),('POST2',0,'https://scontent.cdninstagram.com/t51.2885-15/two.jpg?stp=p1080x1080');`);
  const fetched: string[] = [];
  const tab = {
    block_requests: async () => undefined,
    add_handler: () => undefined,
    navigate: async () => undefined,
    ready: async () => undefined,
    evaluate: async (expression: string) => expression === "window.location.href" ? "https://www.instagram.com/alice/" : null,
    fetch_bytes: async (url: string) => { fetched.push(url); throw new Error("browser fetch unavailable"); },
    close: async () => undefined,
  };
  const browser = { new_tab: async () => tab };
  const original_fetch = globalThis.fetch;
  globalThis.fetch = async () => new Response("missing", { status: 404 });
  const original_error = console.error;
  console.error = () => undefined;
  try {
    const limited = await download_scope(browser as never, db, scope, ["POST1", "POST2"], browser_options, { jobs: 1, media_dir: await node_make_temp_dir(), pace: { inter_post: [0, 0], modal_think: [0, 0], slide_render: 0 } });
    assert(limited === null && fetched.length === 2);
    assert(db.prepare("SELECT COUNT(*) AS count FROM profile_failure WHERE resolved_at IS NULL").get()?.count === 2);
  } finally {
    globalThis.fetch = original_fetch;
    console.error = original_error;
    db.close();
  }
});

test("stored metadata saves without a direct post tab and resolves its prior failure", async () => {
  const db = init_db(":memory:");
  seed_stored_post(db);
  record_failure(db, profile_scope, "POST1", new Error("old failure"));
  const directory = await node_make_temp_dir();
  let tabs = 0;
  const tab = {
    block_requests: async () => undefined,
    add_handler: () => undefined,
    navigate: async () => undefined,
    ready: async () => undefined,
    evaluate: async (expression: string) => expression === "window.location.href" ? "https://www.instagram.com/alice/" : null,
    fetch_bytes: async () => image_bytes,
    close: async () => undefined,
  };
  const browser = { new_tab: async () => { tabs++; return tab; } };
  try {
    const limited = await download_scope(browser as never, db, profile_scope, ["POST1"], browser_options, {
      media_dir: directory,
      pace: { inter_post: [0, 0], modal_think: [0, 0], slide_render: 0 },
    });
    assert(limited === null && tabs === 1, `unexpected direct post tab count: ${tabs}`);
    assert((await node_read_file(media_path("POST1", "image", 0, 1, directory, stored_image, "alice"))).join(",") === image_bytes.join(","));
    assert(db.prepare("SELECT resolved_at FROM profile_failure WHERE shortid='POST1'").get()?.resolved_at !== null);
  } finally { await node_remove(directory, { recursive: true }); db.close(); }
});

test("failed stored metadata refreshes through a direct post tab", async () => {
  const db = init_db(":memory:");
  seed_stored_post(db);
  const directory = await node_make_temp_dir();
  const original_fetch = globalThis.fetch;
  globalThis.fetch = async () => new Response("missing", { status: 404 });
  const tabs: string[] = [];
  const browser = {
    new_tab: async () => {
      let href = "about:blank";
      const tab_index = tabs.length;
      tabs.push("");
      return {
        block_requests: async () => undefined,
        add_handler: () => undefined,
        activate: async () => undefined,
        navigate: async (url: string) => { href = url; tabs[tab_index] = url; },
        ready: async () => undefined,
        evaluate: async (expression: string) => {
          if (expression === "location.href" || expression === "window.location.href") return href;
          if (expression.includes("href: location.href")) return { href, text: "", statuses: [200] };
          if (expression === read_script("signal")) return true;
          if (expression === read_script("scrape")) return { type: "image", username: "alice", caption: "fresh", mediaUrls: [stored_image] };
          if (expression === read_script("script_slide_urls") || expression === read_script("script_video_urls") || expression === read_script("performance_video_urls")) return [];
          if (expression.includes("article video,main video")) return false;
          if (expression.includes("document.querySelector('article')")) return true;
          if (expression === read_script("modal_imgs")) return [stored_image];
          if (expression.includes('svg[aria-label="Like"]')) return false;
          return null;
        },
        fetch_bytes: async () => {
          if (tab_index === 0) throw new Error("stored media unavailable");
          return image_bytes;
        },
        close: async () => undefined,
      };
    },
  };
  const original_error = console.error;
  console.error = () => undefined;
  try {
    const limited = await download_scope(browser as never, db, profile_scope, ["POST1"], browser_options, {
      media_dir: directory,
      pace: { inter_post: [0, 0], modal_think: [0, 0], slide_render: 0 },
    });
    assert(limited === null && tabs.length === 2, `expected metadata and direct tabs, got ${tabs.length}`);
    assert(tabs[0] === "https://www.instagram.com/alice/" && tabs[1] === "https://www.instagram.com/p/POST1/");
    assert(db.prepare("SELECT caption FROM post WHERE shortid='POST1'").get()?.caption === "fresh");
    assert((await node_read_file(media_path("POST1", "image", 0, 1, directory, stored_image, "alice"))).join(",") === image_bytes.join(","));
  } finally {
    console.error = original_error;
    globalThis.fetch = original_fetch;
    await node_remove(directory, { recursive: true });
    db.close();
  }
});

test("completed post processing failure resolves its existing failure", async () => {
  const db = init_db(":memory:");
  seed_stored_post(db);
  const directory = await node_make_temp_dir();
  const path = media_path("POST1", "image", 0, 1, directory, stored_image, "alice");
  await node_mkdir(path.slice(0, path.lastIndexOf("/")), { recursive: true });
  await node_write_file(path, image_bytes);
  record_failure(db, profile_scope, "POST1", new Error("old failure"));
  db.exec("CREATE TRIGGER reject_post_refresh BEFORE UPDATE ON post BEGIN SELECT RAISE(ABORT, 'post refresh rejected'); END");
  const tab = {
    block_requests: async () => undefined,
    add_handler: () => undefined,
    navigate: async () => undefined,
    ready: async () => undefined,
    evaluate: async (expression: string) => expression === "window.location.href" ? "https://www.instagram.com/alice/" : null,
    fetch_bytes: async () => { throw new Error("cached media should be reused"); },
    close: async () => undefined,
  };
  const original_error = console.error;
  console.error = () => undefined;
  try {
    const limited = await download_scope({ new_tab: async () => tab } as never, db, profile_scope, ["POST1"], browser_options, { media_dir: directory });
    assert(limited === null);
    assert(db.prepare("SELECT resolved_at FROM profile_failure WHERE shortid='POST1'").get()?.resolved_at !== null);
    assert((await node_read_file(path)).join(",") === image_bytes.join(","));
  } finally { console.error = original_error; await node_remove(directory, { recursive: true }); db.close(); }
});

test("a concurrent 429 closes active workers and leaves later posts unstarted", async () => {
  const db = init_db(":memory:");
  const scope: ProfileScope = { username: "alice", saved: "profile" };
  db.exec(`INSERT INTO post(shortid,username,caption,post_type,scraped_at) VALUES('POST1','alice','first','image',1),('POST2','alice','second','image',1),('POST3','alice','third','image',1);
    INSERT INTO profile_post(username,saved,shortid,seen_at,seq) VALUES('alice',0,'POST1',1,0),('alice',0,'POST2',1,1),('alice',0,'POST3',1,2);
    INSERT INTO media(shortid,idx,url) VALUES('POST1',0,'https://scontent.cdninstagram.com/t51.2885-15/one.jpg?stp=p1080x1080'),('POST2',0,'https://scontent.cdninstagram.com/t51.2885-15/two.jpg?stp=p1080x1080'),('POST3',0,'https://scontent.cdninstagram.com/t51.2885-15/three.jpg?stp=p1080x1080');`);
  let second_started!: () => void;
  const other_fetch_started = new Promise<void>((resolve) => { second_started = resolve; });
  let reject_other_fetch: ((error: Error) => void) | undefined;
  let tab_index = 0;
  const requested: string[] = [];
  const tabs: Array<{ close_count: number }> = [];
  const browser = {
    new_tab: async () => {
      const index = tab_index++;
      const handlers = new Map<string, Array<(event: unknown) => void>>();
      const tab = {
        close_count: 0,
        block_requests: async () => undefined,
        add_handler(method: string, callback: (event: unknown) => void) { handlers.set(method, [...handlers.get(method) ?? [], callback]); },
        navigate: async () => undefined,
        ready: async () => undefined,
        evaluate: async (expression: string) => expression === "window.location.href" ? "https://www.instagram.com/alice/" : null,
        fetch_bytes: async (url: string) => {
          requested.push(url);
          if (url.includes("one.jpg")) {
            await other_fetch_started;
            for (const handler of handlers.get(Network.events.responseReceived.method) ?? []) handler(response_429(url));
            throw new Error("browser fetch rejected");
          }
          second_started();
          return await new Promise<Uint8Array>((_resolve, reject) => { reject_other_fetch = reject; });
        },
        close: async () => {
          tab.close_count++;
          if (index === 1) reject_other_fetch?.(new Error("tab closed"));
        },
      };
      tabs.push(tab);
      return tab;
    },
  };
  try {
    const limited = await download_scope(browser as never, db, scope, ["POST1", "POST2", "POST3"], browser_options, {
      jobs: 2,
      media_dir: await node_make_temp_dir(),
      pace: { inter_post: [0, 0], modal_think: [0, 0], slide_render: 0 },
    });
    assert(limited instanceof RateLimitError && limited.shortid === "POST1");
    assert(requested.length === 2 && requested.some((url) => url.includes("one.jpg")) && requested.some((url) => url.includes("two.jpg")), requested.join(", "));
    assert(tabs.length === 2 && tabs.every((tab) => tab.close_count >= 1));
    assert(db.prepare("SELECT 1 FROM profile_failure WHERE shortid='POST1' AND resolved_at IS NULL").get() !== undefined);
    assert(db.prepare("SELECT 1 FROM profile_failure WHERE shortid='POST3'").get() === undefined);
  } finally { db.close(); }
});

test("direct post jobs scrape concurrently while database saves remain consistent", async () => {
  const db = init_db(":memory:");
  const scope: ProfileScope = { username: "alice", saved: "profile" };
  const directory = await node_make_temp_dir();
  const image_url = "https://scontent.cdninstagram.com/v/t51.2885-15/image.jpg?stp=dst-jpg_p1080x1080";
  const image = new Uint8Array([0xff, 0xd8, 0xff, 0xd9]);
  let active_scrapes = 0;
  let maximum_active_scrapes = 0;
  let release_scrapes!: () => void;
  const both_scrapes_started = new Promise<void>((resolve) => { release_scrapes = resolve; });
  let started = 0;
  const browser = {
    new_tab: async () => {
      let href = "about:blank";
      const handlers = new Map<string, (event: unknown) => void>();
      return {
        block_requests: async () => undefined,
        add_handler: (method: string, handler: (event: unknown) => void) => { handlers.set(method, handler); },
        activate: async () => undefined,
        navigate: async (url: string) => { href = url; },
        ready: async () => undefined,
        evaluate: async (expression: string) => {
          if (expression === "location.href" || expression === "window.location.href") return href;
          if (expression.includes("href: location.href")) return { href, text: "", statuses: [200] };
          if (expression === read_script("signal")) {
            active_scrapes++;
            maximum_active_scrapes = Math.max(maximum_active_scrapes, active_scrapes);
            started++;
            if (started === 2) release_scrapes();
            await both_scrapes_started;
            active_scrapes--;
            return true;
          }
          if (expression === read_script("scrape")) return { type: "image", username: "alice", caption: "caption", mediaUrls: [image_url] };
          if (expression === read_script("script_slide_urls")) return [];
          if (expression === read_script("script_video_urls") || expression === read_script("performance_video_urls")) return [];
          if (expression.includes("article video,main video")) return false;
          if (expression.includes("document.querySelector('article')")) return true;
          if (expression === read_script("modal_imgs")) return [image_url];
          if (expression.includes('svg[aria-label="Like"]')) return false;
          return null;
        },
        fetch_bytes: async () => image,
        close: async () => undefined,
      };
    },
  };
  try {
    const limited = await download_scope(browser as never, db, scope, ["POST1", "POST2", "POST3"], browser_options, {
      jobs: 2,
      media_dir: directory,
      pace: { inter_post: [0, 0], modal_think: [0, 0], slide_render: 0 },
    });
    assert(limited === null && maximum_active_scrapes === 2);
    assert(db.prepare("SELECT COUNT(*) AS count FROM profile_post WHERE username='alice' AND saved=0").get()?.count === 3);
    assert(db.prepare("SELECT COUNT(*) AS count FROM media").get()?.count === 3);
    for (const shortid of ["POST1", "POST2", "POST3"]) assert((await node_read_file(`${directory}/by-profile/alice/${shortid}.jpg`)).join(",") === image.join(","));
  } finally { db.close(); }
});
