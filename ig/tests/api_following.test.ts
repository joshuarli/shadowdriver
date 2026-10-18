import { init_db } from "../src/db.ts";
import { InstagramHttpError, parse_retry_after, ProfileTimelineUnavailableError, WebApiError } from "../src/errors.ts";
import { fetch_following, save_following, stored_following_usernames } from "../src/following.ts";
import { post_from_timeline_node, fetch_profile_posts_page } from "../src/profile_timeline.ts";
import { auth_headers, profile_id, request_json } from "../src/web_api.ts";

function assert(value: unknown, message = "assertion failed"): asserts value {
  if (!value) throw new Error(message);
}

async function with_fetch<A>(implementation: typeof fetch, operation: () => Promise<A>): Promise<A> {
  const original = globalThis.fetch;
  globalThis.fetch = implementation;
  try { return await operation(); }
  finally { globalThis.fetch = original; }
}

function json(body: unknown, status = 200, headers: HeadersInit = {}): Response {
  return new Response(JSON.stringify(body), { status, headers: { "Content-Type": "application/json", ...headers } });
}

Deno.test("web API headers, authentication, URL validation, and HTTP error metadata match Python", async () => {
  const headers = auth_headers({ csrftoken: "csrf", sessionid: "session", ds_user_id: "3" }, "https://www.instagram.com/alice/");
  assert(headers.Cookie === "csrftoken=csrf; ds_user_id=3; sessionid=session");
  assert(headers["X-CSRFToken"] === "csrf" && headers["X-IG-App-ID"] === "936619743392459");
  assert(headers["X-ASBD-ID"] === "359341" && headers["X-Requested-With"] === "XMLHttpRequest");
  assert(headers["User-Agent"]?.includes("Chrome/") && headers.Referer === "https://www.instagram.com/alice/");
  let missing_cookie = false;
  try { auth_headers({ sessionid: "session" }, "https://www.instagram.com/"); }
  catch (error) { missing_cookie = error instanceof WebApiError; }
  assert(missing_cookie);
  let unsafe_url = false;
  try { await request_json("https://example.com/api/v1/x", { csrftoken: "c", sessionid: "s" }, "https://www.instagram.com/", "x"); }
  catch (error) { unsafe_url = error instanceof WebApiError; }
  assert(unsafe_url);
  let requests = 0;
  await with_fetch(async () => { requests++; return json({}); }, async () => {
    let missing_cookie = false;
    try { await request_json("https://www.instagram.com/api/v1/test/", { sessionid: "s" }, "https://www.instagram.com/", "test"); }
    catch (error) { missing_cookie = error instanceof WebApiError; }
    assert(missing_cookie && requests === 0, "request was sent without required cookies");
  });
  await with_fetch(async (_input, init) => {
    assert(init?.redirect === "error", "authenticated redirects were followed");
    return json({ status: "ok" });
  }, async () => {
    const data = await request_json("https://www.instagram.com/api/v1/test/", { csrftoken: "c", sessionid: "s" }, "https://www.instagram.com/", "test");
    assert(data.status === "ok");
  });
  await with_fetch(async () => json({}, 429, { "Retry-After": "120" }), async () => {
    let status: number | null = null;
    try { await request_json("https://www.instagram.com/api/v1/test/", { csrftoken: "c", sessionid: "s" }, "https://www.instagram.com/", "test"); }
    catch (error) { if (error instanceof WebApiError) status = error.status; }
    assert(status === 429);
  });
  assert(parse_retry_after("45") === 45);
  assert(parse_retry_after("1e3") === 1000);
  assert(parse_retry_after("-45") === 0);
  assert(parse_retry_after("NaN") === 0);
  assert(parse_retry_after("Infinity") === Infinity);
  assert(parse_retry_after("0x10") === null, "accepted JavaScript-only hexadecimal numeric syntax");
  assert(parse_retry_after("not a date") === null);
  const date_retry = parse_retry_after(new Date(Date.now() + 90_000).toUTCString());
  assert(date_retry !== null && date_retry > 0 && date_retry <= 90);
  assert(new InstagramHttpError("x", 429).backoff_seconds() === 900);
  assert(new ProfileTimelineUnavailableError("x", 429, 30).backoff_seconds() === 60);
  assert(new InstagramHttpError("x", 429, 20_000).backoff_seconds() === 7200);
});

Deno.test("authenticated requests retry transient responses but never retry HTTP 429", async () => {
  let attempts = 0;
  await with_fetch(async () => {
    attempts++;
    return attempts === 1 ? json({}, 503) : json({ status: "ok" });
  }, async () => {
    const data = await request_json("https://www.instagram.com/api/v1/test/", { csrftoken: "c", sessionid: "s" }, "https://www.instagram.com/", "test");
    assert(data.status === "ok" && attempts === 2);
  });
  attempts = 0;
  await with_fetch(async () => { attempts++; return json({}, 429); }, async () => {
    try { await request_json("https://www.instagram.com/api/v1/test/", { csrftoken: "c", sessionid: "s" }, "https://www.instagram.com/", "test"); }
    catch (error) { assert(error instanceof WebApiError && error.status === 429); }
  });
  assert(attempts === 1);
});

Deno.test("profile ID falls back to username feed for the rate-limited profile-info endpoint", async () => {
  const urls: string[] = [];
  await with_fetch(async (input) => {
    const url = String(input);
    urls.push(url);
    return url.includes("web_profile_info") ? json({}, 429) : json({ user: { pk: "1234" } });
  }, async () => {
    assert(await profile_id("alice", { csrftoken: "c", sessionid: "s" }) === "1234");
  });
  assert(urls.length === 2 && urls[1]?.includes("feed/user/alice/username"));
});

Deno.test("profile ID rejects a missing user from both web endpoints", async () => {
  await with_fetch(async () => json({ data: { user: null } }), async () => {
    let rejected = false;
    try { await profile_id("missing", { csrftoken: "c", sessionid: "s" }); }
    catch (error) { rejected = error instanceof WebApiError; }
    assert(rejected);
  });
});

Deno.test("timeline parsing handles image, video, carousel, placeholders, and usernames", () => {
  const image = post_from_timeline_node({ code: "IMG1", media_type: 1, image_versions2: { candidates: [
    { url: "https://cdn/null.jpg", width: 1000, height: 1000 }, { url: "https://cdn/image.jpg", width: 800, height: 600 },
  ] } }, "alice");
  assert(image?.post_type === "image" && image.username === "alice" && image.media_urls[0] === "https://cdn/image.jpg");
  const video = post_from_timeline_node({ code: "VID1", media_type: 2, video_versions: [{ url: "https://cdn/video.mp4", width: 720, height: 1280 }] });
  assert(video?.post_type === "video");
  const carousel = post_from_timeline_node({ code: "CAR1", media_type: 8, carousel_media: [
    { media_type: 1, image_versions2: { candidates: [{ url: "https://cdn/image.jpg", width: 640, height: 640 }] } },
    { media_type: 2, video_versions: [{ url: "https://cdn/video.mp4", width: 640, height: 640 }] },
  ] });
  assert(carousel?.post_type === "carousel" && carousel.media_urls.length === 2);
  assert(post_from_timeline_node({ code: "BAD/ID", media_type: 1 }) === null);
});

Deno.test("timeline carousel keeps usable media when sibling items are missing", () => {
  const post = post_from_timeline_node({
    code: "PARTIAL1",
    media_type: 8,
    carousel_media: [
      { media_type: 1, image_versions2: { candidates: [{ url: "https://cdn/image.jpg", width: 640, height: 640 }] } },
      { media_type: 1, image_versions2: { candidates: [{ url: "https://cdn/null.jpg", width: 1080, height: 1080 }] } },
      null,
      { media_type: 2, video_versions: [{ url: "https://cdn/video.mp4", width: 720, height: 1280 }] },
    ],
  });
  assert(post?.post_type === "carousel");
  assert(JSON.stringify(post.media_urls) === JSON.stringify(["https://cdn/image.jpg", "https://cdn/video.mp4"]));
  assert(post_from_timeline_node({ code: "EMPTY1", media_type: 1, image_versions2: { candidates: [{ url: "" }] } }) === null);
});

Deno.test("timeline requests paginate and translate malformed or failed responses", async () => {
  const urls: string[] = [];
  await with_fetch(async (input) => {
    urls.push(String(input));
    return json({ items: [{ code: "POST1", media_type: 2, video_versions: [{ url: "https://cdn/video.mp4" }] }], more_available: false });
  }, async () => {
    const page = await fetch_profile_posts_page("alice", { csrftoken: "c", sessionid: "s" }, "CURSOR");
    assert(page.posts[0]?.shortid === "POST1" && !page.has_next_page);
  });
  assert(urls[0]?.includes("max_id=CURSOR"));
  await with_fetch(async (input) => {
    assert(!new URL(String(input)).searchParams.has("max_id"), "first timeline page included a cursor");
    return json({ items: [], more_available: false });
  }, async () => { await fetch_profile_posts_page("alice", { csrftoken: "c", sessionid: "s" }); });
  await with_fetch(async () => json({}), async () => {
    let translated = false;
    try { await fetch_profile_posts_page("alice", { csrftoken: "c", sessionid: "s" }); }
    catch (error) { translated = error instanceof ProfileTimelineUnavailableError; }
    assert(translated);
  });
  let attempts = 0;
  await with_fetch(async () => {
    attempts++;
    return attempts === 1 ? json({}, 400) : json({ items: [], more_available: false });
  }, async () => {
    const page = await fetch_profile_posts_page("alice", { csrftoken: "c", sessionid: "s" });
    assert(page.posts.length === 0 && attempts === 2);
  });
});

Deno.test("following pagination deduplicates users and saves complete replacements transactionally", async () => {
  const urls: string[] = [];
  await with_fetch(async (input) => {
    const url = String(input);
    urls.push(url);
    if (url.includes("web_profile_info")) return json({ data: { user: { id: "123" } } });
    if (!url.includes("max_id")) return json({ users: [{ username: "bob", pk: "1" }, { username: "bob", pk: "1" }], has_more: true, next_max_id: "CURSOR" });
    return json({ users: [{ username: "carol", pk: "2", is_private: true }], has_more: false });
  }, async () => {
    const users = await fetch_following("alice", { csrftoken: "c", sessionid: "s" });
    assert(users.length === 2 && users[0]?.username === "bob" && users[1]?.username === "carol");
    const pages = urls.filter((url) => url.includes("/friendships/123/following/"));
    assert(pages.length === 2 && new URL(pages[0]!).searchParams.get("count") === "200");
    assert(!new URL(pages[0]!).searchParams.has("max_id") && new URL(pages[1]!).searchParams.get("max_id") === "CURSOR");
    const db = init_db(":memory:");
    try {
      const first = save_following(db, "alice", users);
      assert(first.saved === 2 && first.new === 2 && first.stale === 0);
      db.prepare("UPDATE profile_following SET first_seen_at=123 WHERE username='alice' AND followee_username='carol'").run();
      const second = save_following(db, "alice", [users[1]!]);
      assert(second.new === 0 && second.stale === 1);
      assert(JSON.stringify(stored_following_usernames(db, "alice")) === JSON.stringify(["carol"]));
      assert(Number(db.prepare("SELECT first_seen_at FROM profile_following WHERE username='alice' AND followee_username='carol'").get()?.first_seen_at) === 123);
      assert(JSON.stringify(db.prepare("SELECT followee_username,current FROM profile_following WHERE username='alice' ORDER BY followee_username").all().map((row) => Object.values(row))) === JSON.stringify([["bob", 0], ["carol", 1]]));
    } finally { db.close(); }
  });
});

Deno.test("following rejects repeated cursors and does not replace cached state after a failed page", async () => {
  await with_fetch(async (input) => {
    const url = String(input);
    if (url.includes("web_profile_info")) return json({ data: { user: { id: "123" } } });
    const cursor = new URL(url).searchParams.get("max_id");
    return json({ users: [], has_more: true, next_max_id: cursor ?? "CURSOR" });
  }, async () => {
    let rejected = false;
    try { await fetch_following("alice", { csrftoken: "c", sessionid: "s" }); }
    catch (error) { rejected = error instanceof WebApiError; }
    assert(rejected);
  });
});
