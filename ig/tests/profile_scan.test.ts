import { node_make_temp_dir, node_mkdir, node_write_file } from "./support.ts";
import { RateLimitError } from "../src/errors.ts";
import { init_db, record_failure, save_profile_shortids } from "../src/db.ts";
import { media_path } from "../src/media.ts";
import { incomplete_scopes, pending_profile_shortids } from "../src/profile_scan.ts";
import { raise_if_page_rate_limited } from "../src/scraper.ts";
import type { ProfileScope } from "../src/types.ts";
import { DEFAULT_SAVED_PROFILE, scan_profile_in_tab, scan_profiles_in_session } from "../src/profile_scan.ts";
import { read_script } from "../src/browser.ts";
import { Page } from "shadowdriver/protocol";

function assert(value: unknown, message = "assertion failed"): asserts value {
  if (!value) throw new Error(message);
}

function video_url(tag: string): string {
  const metadata = btoa(JSON.stringify({ vencode_tag: tag, duration_s: 30, bitrate: 1000 }));
  return `https://cdninstagram.com/video.mp4?efg=${metadata.replaceAll("+", "-").replaceAll("/", "_").replaceAll("=", "")}`;
}

test("direct profile scans continue after an ordinary scope failure", async () => {
  const db = init_db(":memory:");
  const scanned: string[] = [];
  const errors: string[] = [];
  const original_error = console.error;
  console.error = (...values: unknown[]) => { errors.push(values.join(" ")); };
  try {
    await scan_profiles_in_session({} as never, db, [
      { username: "broken", saved: "profile" },
      { username: "healthy", saved: "profile" },
    ], {}, async (_tab, _db, scope) => {
      scanned.push(scope.username);
      if (scope.username === "broken") throw new Error("grid failed");
    });
    assert(JSON.stringify(scanned) === JSON.stringify(["broken", "healthy"]));
    assert(errors.some((message) => message.includes("@broken failed") && message.includes("grid failed")));
  } finally { console.error = original_error; db.close(); }
});

test("saved scan default uses the logged-in collection key", () => {
  assert(DEFAULT_SAVED_PROFILE === "________emanon________");
});

test("grid selectors collect reel shortcodes", () => {
  const source = read_script("scan_shortids");
  assert(source.includes('href*="/reel/"') && source.includes("reel"));
});

test("grid readiness accepts post links when the layout probe is unavailable", async () => {
  const db = init_db(":memory:");
  const original_timeout = globalThis.setTimeout;
  globalThis.setTimeout = ((callback: TimerHandler, _delay?: number, ...args: unknown[]) => {
    queueMicrotask(() => typeof callback === "function" ? callback(...args) : undefined);
    return 0;
  }) as typeof setTimeout;
  let height_reads = 0;
  const tab = {
    activate: async () => undefined,
    ready: async () => undefined,
    get_cookies: async () => [{ domain: ".instagram.com", name: "sessionid", value: "session" }],
    add_handler: () => undefined,
    navigate: async () => undefined,
    evaluate: async (expression: string) => {
      if (expression === "window.location.href") return "https://www.instagram.com/saved/all-posts/";
      if (expression.includes("href: location.href")) return { href: "https://www.instagram.com/saved/all-posts/", text: "", statuses: [200] };
      if (expression.includes("const links = Array.from")) return false;
      if (expression.startsWith("Array.from(document.querySelectorAll")) return ["REEL1"];
      if (expression === "document.documentElement.scrollHeight") return ++height_reads === 1 ? 100 : 120;
      if (expression.startsWith("window.scrollTo")) return undefined;
      return false;
    },
  };
  try {
    await scan_profile_in_tab(tab as never, db, { username: "alice", saved: "saved" }, { max_pages: 1 });
    assert(db.prepare("SELECT saved FROM profile_post WHERE shortid='REEL1'").get()?.saved === 1);
  } finally { globalThis.setTimeout = original_timeout; db.close(); }
});

test("grid hard refresh reloads after successful or failed app refresh", async () => {
  for (const refreshFails of [false, true]) {
    const db = init_db(":memory:");
    const original_timeout = globalThis.setTimeout;
    globalThis.setTimeout = ((callback: TimerHandler, _delay?: number, ...args: unknown[]) => {
      queueMicrotask(() => typeof callback === "function" ? callback(...args) : undefined);
      return 0;
    }) as typeof setTimeout;
    const reloads: unknown[] = [];
    let refresh_attempts = 0;
    const tab = {
      activate: async () => undefined,
      ready: async () => undefined,
      get_cookies: async () => [{ domain: ".instagram.com", name: "sessionid", value: "session" }],
      add_handler: () => undefined,
      navigate: async () => undefined,
      send: async (command: unknown) => { reloads.push(command); },
      evaluate: async (expression: string) => {
        if (expression === "window.location.href") return "https://www.instagram.com/saved/all-posts/";
        if (expression.includes("href: location.href")) return { href: "https://www.instagram.com/saved/all-posts/", text: "", statuses: [200] };
        if (expression.includes("const links = Array.from")) return false;
        if (expression.startsWith("Array.from(document.querySelectorAll")) return [];
        if (expression === read_script("profile_app_refresh")) {
          refresh_attempts++;
          if (refreshFails) throw new Error("refresh unavailable");
          return true;
        }
        return false;
      },
    };
    try {
      let failed = false;
      try { await scan_profile_in_tab(tab as never, db, { username: "alice", saved: "saved" }, { max_pages: 1 }); }
      catch (error) { failed = String(error).includes("grid did not render"); }
      assert(failed && refresh_attempts === 1 && reloads.length === 1);
      assert(JSON.stringify(reloads[0]) === JSON.stringify(Page.reload({ ignoreCache: true })), JSON.stringify(reloads[0]));
    } finally { globalThis.setTimeout = original_timeout; db.close(); }
  }
});

test("direct profile scans stop on a rate limit", async () => {
  const db = init_db(":memory:");
  const scanned: string[] = [];
  try {
    let failed = false;
    try {
      await scan_profiles_in_session({} as never, db, [
        { username: "limited", saved: "profile" },
        { username: "later", saved: "profile" },
      ], {}, async (_tab, _db, scope) => {
        scanned.push(scope.username);
        throw new RateLimitError(scope.username, 60);
      });
    } catch (error) { failed = error instanceof RateLimitError; }
    assert(failed && JSON.stringify(scanned) === JSON.stringify(["limited"]));
  } finally { db.close(); }
});

async function with_fetch<A>(implementation: typeof fetch, operation: () => Promise<A>): Promise<A> {
  const original = globalThis.fetch;
  globalThis.fetch = implementation;
  try { return await operation(); }
  finally { globalThis.fetch = original; }
}

function timeline_tab(navigations: string[]): never {
  return {
    activate: async () => undefined,
    get_cookies: async () => [
      { domain: ".instagram.com", name: "csrftoken", value: "csrf" },
      { domain: ".instagram.com", name: "sessionid", value: "session" },
    ],
    navigate: async (url: string) => { navigations.push(url); },
  } as never;
}

test("pending scan work includes missing media and completed low-resolution videos", async () => {
  const db = init_db(":memory:");
  const directory = await node_make_temp_dir();
  const scope: ProfileScope = { username: "alice", saved: "profile" };
  const saved_scope: ProfileScope = { username: "alice", saved: "saved" };
  try {
    save_profile_shortids(db, scope, ["DONE1", "LOWV1", "WAIT1"]);
    save_profile_shortids(db, saved_scope, ["SAVED1"]);
    const lowVideo = video_url("clips.720p");
    db.exec(`UPDATE post SET username='alice',post_type='image',scraped_at=1 WHERE shortid='DONE1';
      UPDATE post SET username='alice',post_type='video',scraped_at=1 WHERE shortid='LOWV1';
      UPDATE post SET username='alice',post_type='image',scraped_at=1 WHERE shortid='WAIT1';
      UPDATE post SET username='alice',post_type='image',scraped_at=1 WHERE shortid='SAVED1';
      INSERT INTO media VALUES('DONE1',0,'https://cdn/image.jpg');
      INSERT INTO media VALUES('LOWV1',0,'${lowVideo}');
      INSERT INTO media VALUES('WAIT1',0,'https://cdn/wait.jpg');
      INSERT INTO media VALUES('SAVED1',0,'https://cdn/saved.jpg');`);
    for (const [id, type, url] of [["DONE1", "image", "https://cdn/image.jpg"], ["LOWV1", "video", lowVideo]] as const) {
      const path = media_path(id, type, 0, 1, directory, url, "alice");
      await node_mkdir(`${directory}/by-profile/alice`, { recursive: true });
      await node_write_file(path, new Uint8Array([1]));
    }
    record_failure(db, scope, "DONE1", new Error("old failure"));
    assert(JSON.stringify(pending_profile_shortids(db, scope, directory)) === JSON.stringify(["LOWV1", "WAIT1"]));
    assert(db.prepare("SELECT resolved_at FROM profile_failure WHERE shortid='DONE1'").get()?.resolved_at !== null);
    assert(JSON.stringify(incomplete_scopes(db, directory)) === JSON.stringify([scope, saved_scope]));
    assert(JSON.stringify(incomplete_scopes(db, directory, true)) === JSON.stringify([saved_scope]));
  } finally { db.close(); }
});

test("page rate-limit detection distinguishes throttling pages from ordinary errors", async () => {
  for (const state of [
    { href: "https://www.instagram.com/alice/", text: "Please wait a few minutes", statuses: [200] },
    { href: "https://www.instagram.com/alice/", text: "normal page", statuses: [200, 429] },
    { href: "https://www.instagram.com/alice/", text: "We restrict certain activity. Try again later", statuses: [200] },
  ]) {
    let error: unknown;
    try { await raise_if_page_rate_limited({ evaluate: async () => state } as never, "POST1"); } catch (cause) { error = cause; }
    assert(error instanceof RateLimitError && error.shortid === "POST1");
  }
  await raise_if_page_rate_limited({ evaluate: async () => ({ href: "", text: "Something went wrong", statuses: [500] }) } as never, "POST1");
});

test("profile scanning observes cancellation before requesting timeline pages", async () => {
  const db = init_db(":memory:");
  const controller = new AbortController();
  controller.abort(new Error("cancelled"));
  let requested = false;
  try {
    await with_fetch(async () => { requested = true; return new Response("{}"); }, async () => {
      let rejected = false;
      try { await scan_profile_in_tab(timeline_tab([]), db, { username: "alice", saved: "profile" }, { signal: controller.signal }); }
      catch { rejected = true; }
      assert(rejected && !requested);
    });
    assert(db.prepare("SELECT COUNT(*) AS count FROM profile_post").get()?.count === 0);
  } finally { db.close(); }
});

test("full timeline scans continue past known complete posts", async () => {
  for (const full of [false, true]) {
    const db = init_db(":memory:");
    db.exec(`INSERT INTO post(shortid,username,caption,post_type,scraped_at) VALUES('KNOWN1','alice','known','image',1);
      INSERT INTO profile_post(username,saved,shortid,seen_at,seq) VALUES('alice',0,'KNOWN1',1,0);
      INSERT INTO media(shortid,idx,url) VALUES('KNOWN1',0,'https://cdn/known.jpg');`);
    const cursors: Array<string | null> = [];
    try {
      await with_fetch(async (input) => {
        const url = new URL(String(input));
        const cursor = url.searchParams.get("max_id");
        cursors.push(cursor);
        const code = cursor === null ? "KNOWN1" : "NEW1";
        return new Response(JSON.stringify({ items: [{ code, media_type: 1, image_versions2: { candidates: [{ url: `https://cdn/${code}.jpg`, width: 1080, height: 1080 }] } }], more_available: true, next_max_id: cursor === null ? "NEXT" : "NEXT2" }), { headers: { "Content-Type": "application/json" } });
      }, async () => {
        await scan_profile_in_tab(timeline_tab([]), db, { username: "alice", saved: "profile" }, { full, max_pages: 2 });
      });
      assert(cursors.length === (full ? 2 : 1), `unexpected page count for full=${full}: ${cursors.length}`);
      assert((db.prepare("SELECT 1 FROM profile_post WHERE shortid='NEW1'").get() !== undefined) === full);
    } finally { db.close(); }
  }
});

test("full grid scans continue past known posts", async () => {
  const counts: number[] = [];
  for (const full of [false, true]) {
    const db = init_db(":memory:");
    const scope: ProfileScope = { username: "alice", saved: "profile" };
    save_profile_shortids(db, scope, ["KNOWN1"]);
    let grid_reads = 0;
    let timestamp = 0;
    const original_now = performance.now;
    performance.now = () => timestamp += 5000;
    const tab = {
      activate: async () => undefined,
      ready: async () => undefined,
      get_cookies: async () => [
        { domain: ".instagram.com", name: "csrftoken", value: "csrf" },
        { domain: ".instagram.com", name: "sessionid", value: "session" },
      ],
      add_handler: () => undefined,
      navigate: async () => undefined,
      evaluate: async (expression: string) => {
        if (expression === "window.location.href") return "https://www.instagram.com/alice/";
        if (expression.includes("href: location.href")) return { href: "https://www.instagram.com/alice/", text: "", statuses: [200] };
        if (expression === read_script("grid_layout")) return false;
        if (expression === read_script("scan_shortids")) { grid_reads++; return ["KNOWN1"]; }
        if (expression === "document.documentElement.scrollHeight") return 100;
        if (expression.startsWith("window.scrollTo")) return undefined;
        return false;
      },
    };
    try {
      await with_fetch(async () => new Response("{}"), async () => {
        await scan_profile_in_tab(tab as never, db, scope, { full, max_pages: 10 });
      });
      counts.push(grid_reads - 1);
    } finally {
      performance.now = original_now;
      db.close();
    }
  }
  assert(JSON.stringify(counts) === JSON.stringify([2, 6]), `unexpected grid scroll counts: ${JSON.stringify(counts)}`);
});

test("normal profile scanning stores timeline metadata and refuses grid fallback on HTTP 429", async () => {
  const db = init_db(":memory:");
  const navigations: string[] = [];
  const scope: ProfileScope = { username: "alice", saved: "profile" };
  try {
    await with_fetch(async () => new Response(JSON.stringify({ items: [{
      code: "POST1", media_type: 1, caption: { text: "caption" },
      image_versions2: { candidates: [{ url: "https://cdn/image.jpg", width: 1080, height: 1080 }] },
    }], more_available: false }), { headers: { "Content-Type": "application/json" } }), async () => {
      await scan_profile_in_tab(timeline_tab(navigations), db, scope, { max_pages: 1 });
    });
    assert(db.prepare("SELECT caption,username FROM post WHERE shortid='POST1'").get()?.caption === "caption");
    assert(db.prepare("SELECT username FROM profile_post WHERE shortid='POST1'").get()?.username === "alice");

    let limited = false;
    await with_fetch(async () => new Response("{}", { status: 429, headers: { "Retry-After": "90" } }), async () => {
      try { await scan_profile_in_tab(timeline_tab(navigations), db, { username: "bob", saved: "profile" }); }
      catch (error) { limited = error instanceof RateLimitError && error.retry_after === 90; }
    });
    assert(limited && navigations.length === 0);
  } finally { db.close(); }
});

test("saved profile scanning uses the saved route and records saved-only membership", async () => {
  const db = init_db(":memory:");
  const navigations: string[] = [];
  let height = 0;
  const tab = {
    activate: async () => undefined,
    ready: async () => undefined,
    get_cookies: async () => [{ domain: ".instagram.com", name: "sessionid", value: "session" }],
    add_handler: () => undefined,
    navigate: async (url: string) => { navigations.push(url); },
    evaluate: async (expression: string) => {
      if (expression === "window.location.href") return "https://www.instagram.com/saved/all-posts/";
      if (expression.includes("href: location.href")) return { href: "https://www.instagram.com/saved/all-posts/", text: "", statuses: [200] };
      if (expression.includes("const links = Array.from")) return { perRow: 3, rowH: 300, headerH: 100 };
      if (expression.startsWith("Array.from(document.querySelectorAll")) return ["SAVED1"];
      if (expression.includes("document.documentElement.scrollHeight")) return ++height === 1 ? 100 : 120;
      return false;
    },
  };
  try {
    await scan_profile_in_tab(tab as never, db, { username: "alice", saved: "saved" }, { max_pages: 1 });
    assert(JSON.stringify(navigations) === JSON.stringify(["https://www.instagram.com/saved/all-posts/"]));
    assert(db.prepare("SELECT saved FROM profile_post WHERE shortid='SAVED1'").get()?.saved === 1);
    assert(db.prepare("SELECT 1 FROM profile_post WHERE shortid='SAVED1' AND saved=0").get() === undefined);
  } finally { db.close(); }
});

test("normal profile scanning falls back to the grid after a non-rate-limit timeline error", async () => {
  const db = init_db(":memory:");
  const navigations: string[] = [];
  let readiness_waits = 0;
  let height = 0;
  const tab = {
    activate: async () => undefined,
    ready: async () => { readiness_waits++; },
    get_cookies: async () => [
      { domain: ".instagram.com", name: "csrftoken", value: "csrf" },
      { domain: ".instagram.com", name: "sessionid", value: "session" },
    ],
    add_handler: () => undefined,
    navigate: async (url: string) => { navigations.push(url); },
    evaluate: async (expression: string) => {
      if (expression === "window.location.href") return "https://www.instagram.com/alice/";
      if (expression.includes("href: location.href")) return { href: "https://www.instagram.com/alice/", text: "", statuses: [200] };
      if (expression.includes("const links = Array.from")) return { perRow: 3, rowH: 300, headerH: 100 };
      if (expression.startsWith("Array.from(document.querySelectorAll")) return ["GRID1"];
      if (expression.includes("document.documentElement.scrollHeight")) return ++height === 1 ? 100 : 120;
      return false;
    },
  };
  try {
    await with_fetch(async () => new Response("{}", { status: 404 }), async () => {
      await scan_profile_in_tab(tab as never, db, { username: "alice", saved: "profile" }, { max_pages: 1 });
    });
    assert(JSON.stringify(navigations) === JSON.stringify(["https://www.instagram.com/alice/"]));
    assert(readiness_waits === 0, `grid scan waited for global tab readiness ${readiness_waits} times`);
    assert(db.prepare("SELECT 1 FROM profile_post WHERE username='alice' AND saved=0 AND shortid='GRID1'").get() !== undefined);
  } finally { db.close(); }
});

test("default grid scanning continues past a thousand visible posts", async () => {
  const db = init_db(":memory:");
  const scope: ProfileScope = { username: "alice", saved: "saved" };
  const ids = Array.from({ length: 1004 }, (_, index) => `P${String(index).padStart(4, "0")}`);
  ids.push("KNOWN1");
  save_profile_shortids(db, scope, ["KNOWN1"]);
  let visible = 1;
  let height = 100;
  const tab = {
    activate: async () => undefined,
    ready: async () => undefined,
    get_cookies: async () => [{ domain: ".instagram.com", name: "sessionid", value: "session" }],
    add_handler: () => undefined,
    navigate: async () => undefined,
    evaluate: async (expression: string) => {
      if (expression === "window.location.href") return "https://www.instagram.com/saved/all-posts/";
      if (expression.includes("href: location.href")) return { href: "https://www.instagram.com/saved/all-posts/", text: "", statuses: [200] };
      if (expression.includes("const links = Array.from")) return { perRow: 3, rowH: 300, headerH: 100 };
      if (expression.startsWith("Array.from(document.querySelectorAll")) return ids.slice(0, visible);
      if (expression.includes("document.documentElement.scrollHeight")) return height;
      if (expression.startsWith("window.scrollTo")) {
        if (visible < ids.length) { visible++; height += 100; }
      }
      return false;
    },
  };
  try {
    const log = console.log;
    console.log = () => undefined;
    try { await scan_profile_in_tab(tab as never, db, scope); }
    finally { console.log = log; }
    assert(db.prepare("SELECT COUNT(*) AS count FROM profile_post WHERE username='alice' AND saved=1").get()?.count === 1005);
  } finally { db.close(); }
});

test("grid scanning continues when new posts appear after a reordered known post", async () => {
  const db = init_db(":memory:");
  const scope: ProfileScope = { username: "alice", saved: "saved" };
  save_profile_shortids(db, scope, ["KNOWN1"]);
  const pages = [["KNOWN1"], ["NEW1", "KNOWN1"], ["NEW2", "NEW1", "KNOWN1"]];
  let page = 0;
  let height = 100;
  const tab = {
    activate: async () => undefined,
    ready: async () => undefined,
    get_cookies: async () => [{ domain: ".instagram.com", name: "sessionid", value: "session" }],
    add_handler: () => undefined,
    navigate: async () => undefined,
    evaluate: async (expression: string) => {
      if (expression === "window.location.href") return "https://www.instagram.com/saved/all-posts/";
      if (expression.includes("href: location.href")) return { href: "https://www.instagram.com/saved/all-posts/", text: "", statuses: [200] };
      if (expression.includes("const links = Array.from")) return { perRow: 3, rowH: 300, headerH: 100 };
      if (expression.startsWith("Array.from(document.querySelectorAll")) return pages[Math.min(page, pages.length - 1)];
      if (expression.includes("document.documentElement.scrollHeight")) return height;
      if (expression.startsWith("window.scrollTo") && page < pages.length) { page++; height += 100; }
      return false;
    },
  };
  try {
    const log = console.log;
    console.log = () => undefined;
    try { await scan_profile_in_tab(tab as never, db, scope); }
    finally { console.log = log; }
    assert(JSON.stringify(db.prepare("SELECT shortid FROM profile_post WHERE username='alice' AND saved=1 ORDER BY seq").all().map((row) => row.shortid)) === JSON.stringify(["KNOWN1", "NEW1", "NEW2"]));
  } finally { db.close(); }
});
