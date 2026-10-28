import { node_make_temp_dir, node_mkdir, node_read_directory, node_read_file, node_read_file_info, node_remove, node_write_file, node_write_text_file } from "./support.ts";
import { init_db } from "../src/db.ts";
import { atomic_write, download_bytes, save_post } from "../src/save_post.ts";
import { InstagramHttpError, RateLimitError } from "../src/errors.ts";
import { SegmentCapture } from "../src/segment_capture.ts";
import { save_video_post_media } from "../src/video_save.ts";
import { download_and_mux_av, mux_av } from "../src/video_save.ts";

function assert(value: unknown, message = "assertion failed"): asserts value {
  if (!value) throw new Error(message);
}

const image = new Uint8Array([0xff, 0xd8, 0xff, 0xd9]);
const mp4 = new Uint8Array([0, 0, 0, 16, 0x66, 0x74, 0x79, 0x70, 0x69, 0x73, 0x6f, 0x6d, 1, 2, 3, 4]);
const post = {
  shortid: "POST1",
  post_type: "image" as const,
  media_urls: ["https://scontent.cdninstagram.com/t51.2885-15/image.jpg?stp=p1080x1080"],
  username: "alice",
  caption: "caption",
};

test("AV mux writes an MP4 temporary output and atomically promotes it", async () => {
  const directory = await node_make_temp_dir();
  const destination = `${directory}/out.mp4`;
  await node_write_text_file(destination, "old output");
  let output_path = "";
  let input_paths: string[] = [];
  try {
    await mux_av(new Uint8Array([1]), new Uint8Array([2]), destination, undefined, async (binary, args) => {
      assert(binary === "ffmpeg");
      input_paths = [args[args.indexOf("-i") + 1]!, args[args.lastIndexOf("-i") + 1]!];
      output_path = args.at(-1)!;
      assert(output_path.endsWith("/output.mp4"));
      assert(output_path.includes("/.out.mp4.mux."));
      await node_write_file(output_path, mp4);
    });

    assert(input_paths.every((path) => path.endsWith(".mp4")));
    assert((await node_read_file(destination)).join(",") === mp4.join(","));
    const entries = await Array.fromAsync(node_read_directory(directory));
    assert(JSON.stringify(entries.map((entry) => entry.name).sort()) === JSON.stringify(["out.mp4"]));
  } finally { await node_remove(directory, { recursive: true }); }
});

test("atomic file writes remove their staging file after a failed replacement", async () => {
  const directory = await node_make_temp_dir();
  const destination = `${directory}/target`;
  await node_mkdir(destination);
  let rejected = false;
  try { await atomic_write(destination, new Uint8Array([1])); }
  catch { rejected = true; }
  assert(rejected);
  const entries = await Array.fromAsync(node_read_directory(directory));
  assert(JSON.stringify(entries.map((entry) => entry.name)) === JSON.stringify(["target"]));
});

async function with_fetch<A>(implementation: typeof fetch, operation: () => Promise<A>): Promise<A> {
  const original = globalThis.fetch;
  globalThis.fetch = implementation;
  try { return await operation(); }
  finally { globalThis.fetch = original; }
}

test("direct CDN downloads retry transient transport errors", async () => {
  let attempts = 0;
  await with_fetch(async () => {
    attempts++;
    if (attempts === 1) throw new TypeError("temporary network failure");
    return new Response(image);
  }, async () => {
    const body = await download_bytes("https://cdn.example/image.jpg");
    assert(body.join(",") === image.join(","));
  });
  assert(attempts === 2);
});

test("failed media validation preserves an existing destination", async () => {
  const db = init_db(":memory:");
  const directory = await node_make_temp_dir();
  const destination = `${directory}/by-profile/alice/POST1.jpg`;
  try {
    await node_mkdir(`${directory}/by-profile/alice`, { recursive: true });
    await node_write_file(destination, image);
    let rejected = false;
    try {
      await save_post(db, post, {
        media_dir: directory,
        scope: { username: "alice", saved: "profile" },
        captured_bodies: new Map([[post.media_urls[0]!, new Uint8Array([1, 2, 3])]]),
        skip_existing_files: false,
      });
    } catch { rejected = true; }
    assert(rejected);
    assert((await node_read_file(destination)).join(",") === image.join(","));
    assert(JSON.stringify((await Array.fromAsync(node_read_directory(`${directory}/by-profile/alice`))).map((entry) => entry.name)) === JSON.stringify(["POST1.jpg"]));
  } finally { db.close(); await node_remove(directory, { recursive: true }); }
});

function video_url(tag: string): string {
  const metadata = btoa(JSON.stringify({ vencode_tag: tag, duration_s: 30, bitrate: 1000 }));
  return `https://cdninstagram.com/video.mp4?efg=${metadata.replaceAll("+", "-").replaceAll("/", "_").replaceAll("=", "")}`;
}

test("post save stages media, commits metadata, and promotes to the scoped path", async () => {
  const db = init_db(":memory:");
  const directory = await node_make_temp_dir();
  try {
    await save_post(db, post, {
      media_dir: directory,
      scope: { username: "alice", saved: "profile" },
      captured_bodies: new Map([[post.media_urls[0]!, image]]),
    });
    const destination = `${directory}/by-profile/alice/POST1.jpg`;
    assert((await node_read_file(destination)).join(",") === image.join(","));
    assert(db.prepare("SELECT caption FROM post WHERE shortid='POST1'").get()?.caption === "caption");
    assert(db.prepare("SELECT username FROM profile_post WHERE shortid='POST1'").get()?.username === "alice");
    assert((await Array.fromAsync(node_read_directory(directory + "/by-profile/alice"))).length === 1);
  } finally { db.close(); }
});

test("invalid downloaded media leaves the database and staged directory unchanged", async () => {
  const db = init_db(":memory:");
  const directory = await node_make_temp_dir();
  try {
    let rejected = false;
    try { await save_post(db, post, { media_dir: directory, captured_bodies: new Map([[post.media_urls[0]!, new Uint8Array([1, 2, 3])]]) }); }
    catch { rejected = true; }
    assert(rejected);
    assert(db.prepare("SELECT 1 FROM post WHERE shortid='POST1'").get() === undefined);
    assert(await node_read_file_info(`${directory}/by-profile/alice/POST1.jpg`).then(() => false, () => true));
    assert(await node_read_file_info(`${directory}/by-profile/alice`).then(() => false, () => true));
  } finally { db.close(); }
});

test("one failed carousel download prevents promotion of successful sibling media", async () => {
  const db = init_db(":memory:");
  const directory = await node_make_temp_dir();
  const carousel = { ...post, post_type: "carousel" as const, media_urls: [post.media_urls[0]!, post.media_urls[0]!.replace("image.jpg", "second.jpg")] };
  try {
    let rejected = false;
    try {
      await save_post(db, carousel, {
        media_dir: directory,
        captured_bodies: new Map([[carousel.media_urls[0]!, image], [carousel.media_urls[1]!, new Uint8Array([1, 2, 3])]]),
      });
    } catch (error) { rejected = error instanceof AggregateError; }
    assert(rejected);
    assert(db.prepare("SELECT 1 FROM post WHERE shortid='POST1'").get() === undefined);
    assert(await node_read_file_info(`${directory}/by-profile/alice/POST1_1.jpg`).then(() => false, () => true));
    assert(await node_read_file_info(`${directory}/by-profile/alice/POST1_2.jpg`).then(() => false, () => true));
  } finally { db.close(); }
});

test("failed browser media fetch falls back to the CDN with the Instagram referer", async () => {
  const db = init_db(":memory:");
  const directory = await node_make_temp_dir();
  let requested = "";
  await with_fetch(async (input, init) => {
    requested = String(input);
    assert(new Headers(init?.headers).get("Referer") === "https://www.instagram.com/");
    return new Response(image);
  }, async () => {
    try {
      await save_post(db, post, {
        media_dir: directory,
        browser_fetch: async () => { throw new Error("cross-origin fetch blocked"); },
      });
    } finally { db.close(); }
  });
  assert(requested === post.media_urls[0]);
  assert((await node_read_file(`${directory}/by-profile/alice/POST1.jpg`)).join(",") === image.join(","));
});

test("browser fetch HTTP 429 does not retry through the CDN", async () => {
  const db = init_db(":memory:");
  let requests = 0;
  let reported: unknown;
  await with_fetch(async () => { requests++; return new Response(image); }, async () => {
    let rejected = false;
    try {
      await save_post(db, post, {
        browser_fetch: async () => { throw new InstagramHttpError("rate limited", 429, 120, post.media_urls[0]); },
        on_rate_limit: (error) => { reported = error; },
      });
    } catch (error) { rejected = error instanceof RateLimitError && error.retry_after === 120; }
    assert(rejected && reported instanceof InstagramHttpError && requests === 0);
  });
  assert(db.prepare("SELECT 1 FROM post WHERE shortid='POST1'").get() === undefined);
  db.close();
});

test("selected complete captured video saves without ffmpeg or a CDN request", async () => {
  const db = init_db(":memory:");
  const directory = await node_make_temp_dir();
  const selected = video_url("clips.720p");
  const old = video_url("clips.1080p").replace("video.mp4", "old.mp4");
  const capture = new SegmentCapture();
  capture.add(old, 0, mp4, mp4.length);
  capture.add(selected, 0, mp4, mp4.length);
  const post = { shortid: "VID1", username: "alice", caption: null, post_type: "video" as const, media_urls: [selected] };
  try {
    await save_video_post_media({ evaluate: async () => [] } as never, db, post, {
      media_dir: directory, hq_video: false, capture, bases_before: new Set([old]),
    });
    assert((await node_read_file(`${directory}/by-profile/alice/VID1.mp4`)).join(",") === mp4.join(","));
    assert(db.prepare("SELECT post_type FROM post WHERE shortid='VID1'").get()?.post_type === "video");
  } finally { db.close(); }
});

test("HQ 429 stops video saving without falling back to the selected CDN URL", async () => {
  const db = init_db(":memory:");
  const selected = video_url("clips.720p");
  const post = { shortid: "VID1", username: "alice", caption: null, post_type: "video" as const, media_urls: [selected] };
  let requests = 0;
  await with_fetch(async () => { requests++; return new Response("{}", { status: 429, headers: { "Retry-After": "120" } }); }, async () => {
    let rejected = false;
    try {
      await save_video_post_media({ get_cookies: async () => [
        { domain: ".instagram.com", name: "csrftoken", value: "csrf" },
        { domain: ".instagram.com", name: "sessionid", value: "session" },
      ], evaluate: async () => [] } as never, db, post);
    } catch (error) { rejected = error instanceof RateLimitError && error.retry_after === 120; }
    assert(rejected && requests === 1);
  });
  assert(db.prepare("SELECT 1 FROM post WHERE shortid='VID1'").get() === undefined);
  db.close();
});

test("HQ mux saves the selected video track and persists its URL", async () => {
  const db = init_db(":memory:");
  const directory = await node_make_temp_dir();
  const selected = video_url("clips.720p");
  const video_track = "https://cdn.example/hq-video.mp4";
  const audio_track = "https://cdn.example/hq-audio.mp4";
  const manifest = `<MPD><Period><AdaptationSet contentType="video"><Representation width="1080" height="1920" bandwidth="500000"><BaseURL>${video_track}</BaseURL></Representation></AdaptationSet><AdaptationSet contentType="audio"><Representation bandwidth="64000"><BaseURL>${audio_track}</BaseURL></Representation></AdaptationSet></Period></MPD>`;
  const requests: string[] = [];
  const tab = {
    get_cookies: async () => [
      { domain: ".instagram.com", name: "csrftoken", value: "csrf" },
      { domain: ".instagram.com", name: "sessionid", value: "session" },
    ],
  };
  const video_post = { shortid: "VID1", username: "alice", caption: "caption", post_type: "video" as const, media_urls: [selected] };
  const execute = async (_binary: string, args: readonly string[]) => { await node_write_file(args.at(-1)!, mp4); };
  try {
    await with_fetch(async (input) => {
      const url = String(input);
      requests.push(url);
      if (url.includes("/api/v1/media/")) return Response.json({ items: [{ video_dash_manifest: manifest }] });
      return new Response(mp4);
    }, async () => await save_video_post_media(tab as never, db, video_post, { media_dir: directory, mux_download: { execute } }));
    assert(requests.length === 3 && requests.includes(video_track) && requests.includes(audio_track));
    assert(db.prepare("SELECT url FROM media WHERE shortid='VID1' AND idx=0").get()?.url === video_track);
    assert((await node_read_file(`${directory}/by-profile/alice/VID1.mp4`)).join(",") === mp4.join(","));
  } finally { db.close(); }
});

test("HQ mux process failure falls back to the original selected MP4", async () => {
  const db = init_db(":memory:");
  const directory = await node_make_temp_dir();
  const selected = video_url("clips.720p");
  const video_track = "https://cdn.example/hq-video.mp4";
  const audio_track = "https://cdn.example/hq-audio.mp4";
  const manifest = `<MPD><Period><AdaptationSet contentType="video"><Representation width="1080" height="1920" bandwidth="500000"><BaseURL>${video_track}</BaseURL></Representation></AdaptationSet><AdaptationSet contentType="audio"><Representation bandwidth="64000"><BaseURL>${audio_track}</BaseURL></Representation></AdaptationSet></Period></MPD>`;
  const requested: string[] = [];
  const tab = {
    get_cookies: async () => [
      { domain: ".instagram.com", name: "csrftoken", value: "csrf" },
      { domain: ".instagram.com", name: "sessionid", value: "session" },
    ],
  };
  const video_post = { shortid: "VID1", username: "alice", caption: null, post_type: "video" as const, media_urls: [selected] };
  try {
    await with_fetch(async (input) => {
      const url = String(input);
      requested.push(url);
      if (url.includes("/api/v1/media/")) return Response.json({ items: [{ video_dash_manifest: manifest }] });
      return new Response(mp4);
    }, async () => await save_video_post_media(tab as never, db, video_post, {
      media_dir: directory,
      mux_download: { execute: async () => { throw new Error("mux process failed"); } },
    }));
    assert(requested.length === 4 && requested.includes(video_track) && requested.includes(audio_track) && requested.includes(selected));
    assert(db.prepare("SELECT url FROM media WHERE shortid='VID1' AND idx=0").get()?.url === selected);
    assert((await node_read_file(`${directory}/by-profile/alice/VID1.mp4`)).join(",") === mp4.join(","));
  } finally { db.close(); }
});

test("non-rate-limit HQ lookup failure falls back to the selected MP4", async () => {
  const db = init_db(":memory:");
  const directory = await node_make_temp_dir();
  const selected = video_url("clips.720p");
  const post = { shortid: "VID1", username: "alice", caption: null, post_type: "video" as const, media_urls: [selected] };
  let requests = 0;
  const tab = {
    get_cookies: async () => [
      { domain: ".instagram.com", name: "csrftoken", value: "csrf" },
      { domain: ".instagram.com", name: "sessionid", value: "session" },
    ],
    evaluate: async () => [],
  };
  try {
    await with_fetch(async (input) => {
      requests++;
      return String(input).includes("/api/v1/media/") ? new Response("{}", { status: 404 }) : new Response(mp4);
    }, async () => await save_video_post_media(tab as never, db, post, { media_dir: directory }));
    assert(requests === 2);
    assert((await node_read_file(`${directory}/by-profile/alice/VID1.mp4`)).join(",") === mp4.join(","));
  } finally { db.close(); }
});

test("captured segment mux failure falls back to the selected CDN video", async () => {
  const db = init_db(":memory:");
  const directory = await node_make_temp_dir();
  const selected = video_url("clips.720p");
  const audio = video_url("dash.audio").replace("video.mp4", "audio.mp4");
  const capture = new SegmentCapture();
  capture.add(selected, 0, new Uint8Array([1, 2, 3]), 3);
  capture.add(audio, 0, new Uint8Array([4, 5, 6]), 3);
  const video_post = { shortid: "VID1", username: "alice", caption: null, post_type: "video" as const, media_urls: [selected] };
  let requested: string[] = [];
  const tab = { evaluate: async () => [audio] };
  try {
    await with_fetch(async (input) => { requested.push(String(input)); return new Response(mp4); }, async () => {
    await save_video_post_media(tab as never, db, video_post, {
      media_dir: directory,
      hq_video: false,
      capture,
      mux_download: { execute: async () => { throw new Error("mux process failed"); } },
    });
    });
    assert(requested.length === 1 && requested[0] === selected, requested.join(", "));
    assert((await node_read_file(`${directory}/by-profile/alice/VID1.mp4`)).join(",") === mp4.join(","));
  } finally { db.close(); }
});

test("CDN mux 429 propagates without retrying the video as a plain download", async () => {
  const db = init_db(":memory:");
  const selected = video_url("clips.720p");
  const audio = video_url("dash.audio").replace("video.mp4", "audio.mp4");
  const video_post = { shortid: "VID1", username: "alice", caption: null, post_type: "video" as const, media_urls: [selected] };
  const requested: string[] = [];
  const tab = { evaluate: async () => [audio] };
  try {
    await with_fetch(async (input) => {
      requested.push(String(input));
      return String(input) === audio ? new Response("{}", { status: 429, headers: { "Retry-After": "120" } }) : new Response(mp4);
    }, async () => {
      let failure: unknown;
      try { await save_video_post_media(tab as never, db, video_post, { hq_video: false }); }
      catch (error) { failure = error; }
      assert(failure instanceof RateLimitError && failure.retry_after === 120, String(failure));
    });
    assert(requested.length === 2 && requested.includes(selected) && requested.includes(audio), requested.join(", "));
    assert(db.prepare("SELECT 1 FROM post WHERE shortid='VID1'").get() === undefined);
  } finally { db.close(); }
});

test("CDN mux process failure falls back to a plain selected-video download", async () => {
  const db = init_db(":memory:");
  const directory = await node_make_temp_dir();
  const selected = video_url("clips.720p");
  const audio = video_url("dash.audio").replace("video.mp4", "audio.mp4");
  const video_post = { shortid: "VID1", username: "alice", caption: null, post_type: "video" as const, media_urls: [selected] };
  const requested: string[] = [];
  const tab = { evaluate: async () => [audio] };
  try {
    await with_fetch(async (input) => { requested.push(String(input)); return new Response(mp4); }, async () => {
      await save_video_post_media(tab as never, db, video_post, {
        media_dir: directory,
        hq_video: false,
        mux_download: { execute: async () => { throw new Error("mux process failed"); } },
      });
    });
    assert(requested.length === 3 && requested[0] === selected && requested[1] === audio && requested[2] === selected, requested.join(", "));
    assert(db.prepare("SELECT url FROM media WHERE shortid='VID1' AND idx=0").get()?.url === selected);
    assert((await node_read_file(`${directory}/by-profile/alice/VID1.mp4`)).join(",") === mp4.join(","));
  } finally { db.close(); }
});

test("mux waits for the already-started sibling download after a 429", async () => {
  let start_audio: (() => void) | undefined;
  let release_audio: (() => void) | undefined;
  const audio_started = new Promise<void>((resolve) => { start_audio = resolve; });
  const audio_release = new Promise<void>((resolve) => { release_audio = resolve; });
  let finished = false;
  await with_fetch(async (input) => {
    if (String(input).endsWith("video.mp4")) return new Response("{}", { status: 429, headers: { "Retry-After": "120" } });
    start_audio?.();
    await audio_release;
    return new Response(mp4);
  }, async () => {
    const operation = download_and_mux_av("https://cdn/video.mp4", "https://cdn/audio.mp4", "unused.mp4").finally(() => { finished = true; });
    await audio_started;
    await Promise.resolve();
    assert(!finished, "the 429 escaped before the active sibling finished");
    release_audio?.();
    let rejected = false;
    let failure: unknown;
    try { await operation; } catch (error) { failure = error; rejected = error instanceof RateLimitError && error.retry_after === 120; }
    assert(rejected, String(failure));
  });
});

test("mux leaves a queued sibling unstarted after a 429", async () => {
  const requested: string[] = [];
  await with_fetch(async (input) => {
    requested.push(String(input));
    return new Response("{}", { status: 429, headers: { "Retry-After": "120" } });
  }, async () => {
    let failure: unknown;
    try {
      await download_and_mux_av(
        "https://cdn/video.mp4",
        "https://cdn/audio.mp4",
        "unused.mp4",
        undefined,
        undefined,
        { max_concurrent_tracks: 1 },
      );
    } catch (error) { failure = error; }
    assert(failure instanceof RateLimitError && failure.retry_after === 120, String(failure));
    assert(requested.length === 1 && requested[0] === "https://cdn/video.mp4", requested.join(", "));
  });
});
