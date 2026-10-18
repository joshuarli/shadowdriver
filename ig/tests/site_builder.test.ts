import { DatabaseSync } from "node:sqlite";
import { init_db } from "../src/db.ts";
import { build, build_post_page, build_profile, generate_thumbnail, load_posts, parse_caption, post_datetime_from_shortid, post_payload, run_thumbnail_workers, select_thumbnail_backend } from "../src/site_builder.ts";

function assert(value: unknown, message = "assertion failed"): asserts value {
  if (!value) throw new Error(message);
}

function archive_db(): DatabaseSync {
  const db = init_db(":memory:");
  db.exec(`INSERT INTO post(shortid,username,caption,post_type,scraped_at) VALUES('POST1','owner','12 likes, 3 comments - alice on January 2, 2020: "caption".','carousel',1);
    INSERT INTO profile_post(username,saved,shortid,seen_at,seq) VALUES('alice',0,'POST1',1,0),('alice',1,'POST1',2,0);
    INSERT INTO media(shortid,idx,url) VALUES('POST1',0,'https://cdn/image.jpg'),('POST1',1,'https://cdn/video.mp4');`);
  return db;
}

async function write(path: string, body = "x"): Promise<void> {
  await Deno.mkdir(path.slice(0, path.lastIndexOf("/")), { recursive: true });
  await Deno.writeTextFile(path, body);
}

Deno.test("caption parsing and shortcode dates match the archive reference", () => {
  const caption = parse_caption('12 likes, 3 comments - alice on January 2, 2020: "caption".');
  assert(caption.likes === 12 && caption.author === "alice" && caption.text === "caption");
  assert(caption.posted_at?.getFullYear() === 2020);
  assert(parse_caption("metadata only").text === "metadata only");
  assert(post_datetime_from_shortid("bad!") === null);
});

Deno.test("archive client navigates between posts with arrow keys", async () => {
  const script = await Deno.readTextFile(new URL("../web/assets/site.js", import.meta.url));
  assert(script.includes("function ensurePosts") && script.includes("function playActiveVideo") && script.includes("function lastSlideIndex"));
  assert(script.includes('link.href = post.url || "#";') && script.includes('gridItem.scrollIntoView({ block: "center", inline: "nearest" });'));
  assert(script.includes('if (event.key === "ArrowLeft" && !moveSlide(-1)) movePost(-1);'));
  assert(script.includes('if (event.key === "ArrowRight" && !moveSlide(1)) movePost(1);'));
});

Deno.test("thumbnail backend selection prefers libwebp then platform WebP converters", () => {
  assert(select_thumbnail_backend(" V libwebp", null, false, false) === "ffmpeg-webp");
  assert(select_thumbnail_backend(" V mjpeg", "webp Writable", false, true) === "ffmpeg-jpg-sips");
  assert(select_thumbnail_backend(" V mjpeg", null, true, false) === "ffmpeg-jpg-cwebp");
  const invalid: Array<readonly [string | null, string | null, boolean, boolean]> = [
    [null, null, false, false],
    [" V mpeg4", null, true, false],
    [" V mjpeg", null, false, false],
  ];
  for (const inputs of invalid) {
    let rejected = false;
    try { select_thumbnail_backend(...inputs); } catch { rejected = true; }
    assert(rejected);
  }
});

Deno.test("cwebp thumbnail conversion validates output and removes its working directory", async () => {
  const directory = await Deno.makeTempDir();
  const source = `${directory}/source.png`;
  const destination = `${directory}/thumb.webp`;
  await Deno.writeFile(source, new Uint8Array([1]));
  const commands: string[] = [];
  const execute = async (binary: string, args: readonly string[]) => {
    commands.push(binary);
    const output = args.at(-1)!;
    await Deno.writeFile(output, binary === "ffmpeg" ? new Uint8Array([2]) : new Uint8Array([3]));
  };
  await generate_thumbnail(source, destination, "ffmpeg-jpg-cwebp", undefined, execute);
  assert(JSON.stringify(commands) === JSON.stringify(["ffmpeg", "cwebp"]));
  assert((await Deno.readFile(destination)).join(",") === "3");
  const entries = await Array.fromAsync(Deno.readDir(directory));
  assert(JSON.stringify(entries.map((entry) => entry.name).sort()) === JSON.stringify(["source.png", "thumb.webp"]));
});

Deno.test("failed cwebp conversion removes temporary JPEG and thumbnail directory", async () => {
  const directory = await Deno.makeTempDir();
  const source = `${directory}/source.png`;
  const destination = `${directory}/thumb.webp`;
  await Deno.writeFile(source, new Uint8Array([1]));
  let rejected = false;
  try {
    await generate_thumbnail(source, destination, "ffmpeg-jpg-cwebp", undefined, async (binary, args) => {
      if (binary === "ffmpeg") await Deno.writeFile(args.at(-1)!, new Uint8Array([2]));
      else throw new Error("cwebp failed");
    });
  } catch (error) { rejected = String(error).includes("cwebp failed"); }
  const entries = await Array.fromAsync(Deno.readDir(directory));
  assert(rejected && JSON.stringify(entries.map((entry) => entry.name)) === JSON.stringify(["source.png"]));
  assert(await Deno.stat(destination).then(() => false, () => true));
});

Deno.test("video thumbnails retry at zero seconds and clean up after failed seeks", async () => {
  const directory = await Deno.makeTempDir();
  const source = `${directory}/source.mp4`;
  const destination = `${directory}/thumb.webp`;
  await Deno.writeFile(source, new Uint8Array([1]));
  const seeks: string[] = [];
  await generate_thumbnail(source, destination, "ffmpeg-jpg-cwebp", undefined, async (binary, args) => {
    if (binary === "ffmpeg") {
      const index = args.indexOf("-ss");
      const seek = index < 0 ? "none" : args[index + 1]!;
      seeks.push(seek);
      if (seek === "1") throw new Error("first frame unavailable");
      await Deno.writeFile(args.at(-1)!, new Uint8Array([2]));
    } else await Deno.writeFile(args.at(-1)!, new Uint8Array([3]));
  });
  assert(JSON.stringify(seeks) === JSON.stringify(["1", "0"]));
  assert((await Deno.readFile(destination)).join(",") === "3");
  assert(JSON.stringify((await Array.fromAsync(Deno.readDir(directory))).map((entry) => entry.name).sort()) === JSON.stringify(["source.mp4", "thumb.webp"]));

  const rejected_destination = `${directory}/failed.webp`;
  let rejected = false;
  try {
    await generate_thumbnail(source, rejected_destination, "ffmpeg-jpg-cwebp", undefined, async (_binary, args) => {
      if (args.includes("-ss")) throw new Error(`seek ${args[args.indexOf("-ss") + 1]} failed`);
      throw new Error("unexpected seek");
    });
  } catch (error) { rejected = String(error).includes("seek 0 failed"); }
  assert(rejected && await Deno.stat(rejected_destination).then(() => false, () => true));
  assert(JSON.stringify((await Array.fromAsync(Deno.readDir(directory))).map((entry) => entry.name).sort()) === JSON.stringify(["source.mp4", "thumb.webp"]));
});

Deno.test("thumbnail worker failure waits for sibling cleanup and preserves its successful output", async () => {
  const directory = await Deno.makeTempDir();
  const failed_source = `${directory}/failed.png`;
  const healthy_source = `${directory}/healthy.png`;
  const failed_destination = `${directory}/failed.webp`;
  const healthy_destination = `${directory}/healthy.webp`;
  await Deno.writeFile(failed_source, new Uint8Array([1]));
  await Deno.writeFile(healthy_source, new Uint8Array([1]));
  const backend = "ffmpeg-jpg-cwebp" as const;
  let rejected = false;
  try {
    await run_thumbnail_workers([[failed_destination, failed_source], [healthy_destination, healthy_source]], backend, 2, undefined, async (source, destination, selected, signal) => {
      await generate_thumbnail(source, destination, selected, signal, async (binary, args) => {
        if (binary === "ffmpeg") await Deno.writeFile(args.at(-1)!, new Uint8Array([2]));
        else if (source === failed_source) throw new Error("worker conversion failed");
        else await Deno.writeFile(args.at(-1)!, new Uint8Array([3]));
      });
    });
  } catch (error) { rejected = String(error).includes("worker conversion failed"); }
  assert(rejected && await Deno.stat(failed_destination).then(() => false, () => true));
  assert((await Deno.readFile(healthy_destination)).join(",") === "3");
  assert(JSON.stringify((await Array.fromAsync(Deno.readDir(directory))).map((entry) => entry.name).sort()) === JSON.stringify(["failed.png", "healthy.png", "healthy.webp"]));
});

Deno.test("archive loading separates saved collections and preserves mixed carousel media", () => {
  const db = archive_db();
  try {
    const archive = load_posts(db, "media");
    assert(archive.size === 2);
    const profile = archive.get("alice")?.[0];
    const saved = archive.get("alice-saved")?.[0];
    assert(profile?.media[0]?.type === "image" && profile.media[1]?.type === "video");
    assert(saved?.archive_label === "@alice saved");
    assert(profile?.author === "alice");
  } finally { db.close(); }
});

Deno.test("archive pages render video, carousel controls, and escaped caption content", () => {
  const db = archive_db();
  try {
    const post = load_posts(db, "media").get("alice")?.[0];
    assert(post);
    const profile = build_profile("alice", [post]);
    const standalone = build_post_page({ ...post, caption: { ...post.caption, text: "<script>" } });
    assert(profile.includes("carousel-icon") && profile.includes("play-icon") && profile.includes('href="assets/site.css"') && profile.includes('src="assets/site.js"'));
    assert(profile.includes('href="p/POST1"') && profile.includes('data-open-modal="POST1"'));
    assert(!profile.includes("onclick=") && !profile.includes("<style") && !profile.includes("<script>"));
    assert(standalone.includes("<video") && standalone.includes("&lt;script&gt;") && standalone.includes('href="../assets/site.css"'));
    assert(standalone.includes('href="../alice.html"') && standalone.includes('src="../images/by-profile/alice/POST1_2.mp4"'));
  } finally { db.close(); }
});

Deno.test("archive payload and profile markup preserve author, media, modal, and thumbnail contracts", () => {
  const db = archive_db();
  try {
    const post = load_posts(db, "media").get("alice")?.[0];
    assert(post && post.author === "alice", "caption author must override the shared post owner");
    const payload = post_payload(post);
    assert(payload.author === "alice" && payload.url === "https://www.instagram.com/p/POST1/");
    assert(JSON.stringify(payload.media) === JSON.stringify([
      { type: "image", src: "images/by-profile/alice/POST1_1.jpg" },
      { type: "video", src: "images/by-profile/alice/POST1_2.mp4" },
    ]));
    const profile = build_profile("alice", [{ ...post, thumb: "thumbs/98/POST1.webp" }]);
    assert(profile.includes('data-posts-src="data/alice.json"'));
    assert(profile.includes('<img src="thumbs/98/POST1.webp" alt="" loading="lazy">'));
    assert(profile.includes('src="assets/play.svg"') && profile.includes('id="post-modal"'));
    assert(profile.includes('class="modal-author"') && profile.includes('class="modal-post-link"'));
    assert(profile.includes('href="p/POST1"') && profile.includes('data-open-modal="POST1"'));
    assert(profile.includes('<link rel="stylesheet" href="assets/site.css">'));
    assert(profile.includes('<script src="assets/site.js" defer></script>'));
    assert(!profile.includes("onclick=") && !profile.includes("<style") && !profile.includes("<script>"));
    const video_grid = build_profile("alice", [{
      ...post,
      post_type: "video",
      media: [{ ...post.media[1]!, src: "images/by-profile/alice/POST1.mp4" }],
      thumb: "thumbs/98/POST1.webp",
    }]);
    assert(video_grid.includes('<img src="thumbs/98/POST1.webp" alt="" loading="lazy">'));
    const standalone = build_post_page(post);
    assert(standalone.includes('href="../assets/site.css"') && standalone.includes('href="../alice.html"'));
    assert(standalone.includes('src="../images/by-profile/alice/POST1_2.mp4"'));
  } finally { db.close(); }
});

Deno.test("archive build writes the profile JSON data contract", async () => {
  const db = archive_db();
  const directory = await Deno.makeTempDir();
  const output = `${directory}/site`;
  try {
    await build(db, { out: output, media_dir: `${directory}/missing-media` });
    const data = JSON.parse(await Deno.readTextFile(`${output}/data/alice.json`)) as { posts: Array<Record<string, unknown>> };
    const post = data.posts[0];
    assert(post?.shortid === "POST1" && post.author === "alice");
    assert(post.url === "https://www.instagram.com/p/POST1/");
    assert(post.caption === "caption" && typeof post.meta === "string");
    assert(JSON.stringify(post.media) === JSON.stringify([
      { type: "image", src: "images/by-profile/alice/POST1_1.jpg" },
      { type: "video", src: "images/by-profile/alice/POST1_2.mp4" },
    ]));
    const profile = await Deno.readTextFile(`${output}/alice.html`);
    assert(profile.includes('data-posts-src="data/alice.json"') && profile.includes('loading="lazy"'));
  } finally { db.close(); await Deno.remove(directory, { recursive: true }); }
});

Deno.test("archive keyboard source advances posts when carousel slides are exhausted", async () => {
  const source = await Deno.readTextFile(new URL("../web/assets/site.js", import.meta.url));
  assert(source.includes('if (event.key === "ArrowLeft" && !moveSlide(-1)) movePost(-1);'));
  assert(source.includes('if (event.key === "ArrowRight" && !moveSlide(1)) movePost(1);'));
  assert(source.includes("openModal(post.shortid, dir < 0 ? lastSlideIndex(post) : 0);"));
  assert(source.includes("gridItem.scrollIntoView({ block: \"center\", inline: \"nearest\" });"));
});

Deno.test("archive generation rejects output symlink escapes", async () => {
  const root = await Deno.makeTempDir();
  const outside = await Deno.makeTempDir();
  await Deno.symlink(outside, `${root}/data`);
  const db = archive_db();
  let rejected = false;
  try { await build(db, { out: root, media_dir: `${root}/media` }); }
  catch (error) { rejected = String(error).includes("path escapes root"); }
  finally { db.close(); }
  assert(rejected, "build wrote through an escaping data symlink");
});

Deno.test("archive generation rejects malformed database identifiers before writing", async () => {
  for (const field of ["username", "shortid"] as const) {
    const root = await Deno.makeTempDir();
    const db = init_db(":memory:");
    db.exec(`INSERT INTO post(shortid,username,post_type,scraped_at) VALUES('POST1','owner','image',1);
      INSERT INTO profile_post(username,saved,shortid,seen_at,seq) VALUES('alice',0,'POST1',1,0);
      INSERT INTO media(shortid,idx,url) VALUES('POST1',0,'https://cdn/post.jpg');`);
    if (field === "username") db.prepare("UPDATE profile_post SET username='../outside'").run();
    else {
      db.exec("PRAGMA foreign_keys=OFF");
      db.exec("UPDATE post SET shortid='../outside'; UPDATE profile_post SET shortid='../outside'; UPDATE media SET shortid='../outside'");
    }
    let rejected = false;
    try { await build(db, { out: `${root}/site`, media_dir: `${root}/media` }); }
    catch (error) { rejected = String(error).includes("invalid"); }
    finally { db.close(); }
    assert(rejected, `accepted malformed ${field}`);
    assert(!(await Deno.stat(`${root}/site`).then(() => true, () => false)), `created output for malformed ${field}`);
  }
});

Deno.test("profile media symlink migration copies internal media and rejects external links", async () => {
  const root = await Deno.makeTempDir();
  const images = `${root}/images`;
  await write(`${images}/st1/POST1.jpg`, "legacy-image");
  await Deno.mkdir(`${images}/by-profile/alice`, { recursive: true });
  await Deno.symlink("../../st1/POST1.jpg", `${images}/by-profile/alice/POST1.jpg`);
  await write(`${root}/thumbs/t1/POST1.webp`, "thumbnail");
  const db = init_db(":memory:");
  db.exec(`INSERT INTO post(shortid,username,post_type,scraped_at) VALUES('POST1','alice','image',1);
    INSERT INTO profile_post(username,saved,shortid,seen_at,seq) VALUES('alice',0,'POST1',1,0);
    INSERT INTO media(shortid,idx,url) VALUES('POST1',0,'https://cdn/image.jpg');`);
  try {
    await build(db, { out: root, media_dir: images });
    assert(!(await Deno.lstat(`${images}/by-profile/alice/POST1.jpg`)).isSymlink);
    assert(await Deno.readTextFile(`${images}/by-profile/alice/POST1.jpg`) === "legacy-image");
  } finally { db.close(); }

  const external_root = await Deno.makeTempDir();
  const external = await Deno.makeTempDir();
  await Deno.mkdir(`${external_root}/images/by-profile`, { recursive: true });
  await Deno.symlink(external, `${external_root}/images/by-profile/alice`);
  const external_db = archive_db();
  let rejected = false;
  try { await build(external_db, { out: external_root, media_dir: `${external_root}/media` }); }
  catch (error) { rejected = String(error).includes("path escapes root"); }
  finally { external_db.close(); }
  assert(rejected, "build accepted an external profile-media symlink");
});

Deno.test("partial builds prune stale archive pages and thumbnails but retain media", async () => {
  const root = await Deno.makeTempDir();
  const images = `${root}/images`;
  const db = init_db(":memory:");
  db.exec(`INSERT INTO post(shortid,username,caption,post_type,scraped_at) VALUES('POST1','alice','caption','image',1);
    INSERT INTO profile_post(username,saved,shortid,seen_at,seq) VALUES('alice',0,'POST1',1,0);
    INSERT INTO media(shortid,idx,url) VALUES('POST1',0,'https://cdn/image.jpg');`);
  await write(`${images}/by-profile/old/OLD1.jpg`, "old media");
  await write(`${root}/data/old.json`, "stale");
  await write(`${root}/p/OLD1`, "stale");
  await write(`${root}/thumbs/old/OLD1.webp`, "stale");
  try {
    await build(db, { out: root, media_dir: images });
    assert(await Deno.stat(`${images}/by-profile/old/OLD1.jpg`).then(() => true, () => false));
    assert(!(await Deno.stat(`${root}/data/old.json`).then(() => true, () => false)));
    assert(!(await Deno.stat(`${root}/p/OLD1`).then(() => true, () => false)));
    assert(!(await Deno.stat(`${root}/thumbs/old/OLD1.webp`).then(() => true, () => false)));
  } finally { db.close(); }
});

Deno.test("empty archives and missing sources preserve existing media trees", async () => {
  const root = await Deno.makeTempDir();
  const images = `${root}/images`;
  await write(`${images}/by-profile/alice/OLD1.jpg`, "old-profile-media");
  await write(`${images}/t1/OLD1.jpg`, "old-sharded-media");
  const empty = init_db(":memory:");
  try {
    await build(empty, { out: root, media_dir: images });
    assert(await Deno.readTextFile(`${images}/by-profile/alice/OLD1.jpg`) === "old-profile-media");
    assert(await Deno.readTextFile(`${images}/t1/OLD1.jpg`) === "old-sharded-media");
  } finally { empty.close(); }

  const db = init_db(":memory:");
  db.exec(`INSERT INTO post(shortid,username,post_type,scraped_at) VALUES('POST1','alice','image',1);
    INSERT INTO profile_post(username,saved,shortid,seen_at,seq) VALUES('alice',0,'POST1',1,0);
    INSERT INTO media(shortid,idx,url) VALUES('POST1',0,'https://cdn/missing.jpg');`);
  await write(`${images}/t1/OLD2.jpg`, "old-sharded-media");
  try {
    await build(db, { out: root, media_dir: images });
    assert(await Deno.readTextFile(`${images}/t1/OLD2.jpg`) === "old-sharded-media");
  } finally { db.close(); }
});

Deno.test("site build materializes referenced media from a custom source and prunes stale output files", async () => {
  const root = await Deno.makeTempDir();
  const source = `${root}/source-images`;
  const db = init_db(":memory:");
  db.exec(`INSERT INTO post(shortid,username,post_type,scraped_at) VALUES('POST1','alice','image',1);
    INSERT INTO profile_post(username,saved,shortid,seen_at,seq) VALUES('alice',0,'POST1',1,0);
    INSERT INTO media(shortid,idx,url) VALUES('POST1',0,'https://cdn/image.jpg');`);
  await write(`${source}/by-profile/alice/POST1.jpg`, "current-media");
  await write(`${root}/thumbs/t1/POST1.webp`, "current-thumbnail");
  await write(`${root}/images/by-profile/old/OLD1.jpg`, "stale-media");
  try {
    await build(db, { out: root, media_dir: source });
    assert(await Deno.readTextFile(`${root}/images/by-profile/alice/POST1.jpg`) === "current-media");
    assert(await Deno.readTextFile(`${root}/thumbs/t1/POST1.webp`) === "current-thumbnail");
    assert(await Deno.readFile(`${source}/by-profile/alice/POST1.jpg`).then(() => true));
    assert(await Deno.stat(`${root}/images/by-profile/old/OLD1.jpg`).then(() => false, () => true));
  } finally { db.close(); }
});

Deno.test("refreshing site media leaves existing hard-link aliases on the old inode", async () => {
  const root = await Deno.makeTempDir();
  const source = `${root}/source-images`;
  const destination = `${root}/images/by-profile/alice/POST1.jpg`;
  const alias = `${root}/external/POST1.jpg`;
  const db = init_db(":memory:");
  db.exec(`INSERT INTO post(shortid,username,post_type,scraped_at) VALUES('POST1','alice','image',1);
    INSERT INTO profile_post(username,saved,shortid,seen_at,seq) VALUES('alice',0,'POST1',1,0);
    INSERT INTO media(shortid,idx,url) VALUES('POST1',0,'https://cdn/image.jpg');`);
  await write(`${source}/by-profile/alice/POST1.jpg`, "new media");
  await write(destination, "old");
  await Deno.mkdir(`${root}/external`, { recursive: true });
  await Deno.link(destination, alias);
  await write(`${root}/thumbs/t1/POST1.webp`, "thumbnail");
  try {
    await build(db, { out: root, media_dir: source });
    assert(await Deno.readTextFile(destination) === "new media");
    assert(await Deno.readTextFile(alias) === "old");
  } finally { db.close(); }
});

Deno.test("failed media promotion removes its staging directory and preserves the destination", async () => {
  const root = await Deno.makeTempDir();
  const source = `${root}/source-images`;
  const destination = `${root}/images/by-profile/alice/POST1.jpg`;
  const db = init_db(":memory:");
  db.exec(`INSERT INTO post(shortid,username,post_type,scraped_at) VALUES('POST1','alice','image',1);
    INSERT INTO profile_post(username,saved,shortid,seen_at,seq) VALUES('alice',0,'POST1',1,0);
    INSERT INTO media(shortid,idx,url) VALUES('POST1',0,'https://cdn/image.jpg');`);
  await write(`${source}/by-profile/alice/POST1.jpg`, "current-media");
  await Deno.mkdir(destination, { recursive: true });
  try {
    let rejected = false;
    try { await build(db, { out: root, media_dir: source }); }
    catch { rejected = true; }
    assert(rejected);
    const entries = await Array.fromAsync(Deno.readDir(`${root}/images/by-profile/alice`));
    assert(JSON.stringify(entries.map((entry) => entry.name)) === JSON.stringify(["POST1.jpg"]));
    assert((await Deno.stat(destination)).isDirectory);
  } finally { db.close(); await Deno.remove(root, { recursive: true }); }
});
