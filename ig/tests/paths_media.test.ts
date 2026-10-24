import { node_make_temp_dir, node_mkdir, node_realpath, node_symlink, node_write_file } from "./support.ts";
import { confined_path, confined_target } from "../src/paths.ts";
import { dest_path, media_url_ext, profile_key } from "../src/media.ts";

function assert(value: unknown, message = "assertion failed"): asserts value {
  if (!value) throw new Error(message);
}

test("media paths preserve sharded and collection layouts and infer mixed carousel extensions", async () => {
  const root = await node_make_temp_dir();
  assert(dest_path("POST1", 0, 1, ".jpg", root).endsWith("/t1/POST1.jpg"));
  assert(dest_path("POST1", 0, 2, ".mp4", root, "alice-saved").endsWith("/by-profile/alice-saved/POST1_1.mp4"));
  assert(media_url_ext("image", "https://cdn.example/video.MP4?token=x") === ".mp4");
  assert(profile_key("alice", "saved") === "alice-saved");
});

test("media and archive paths reject traversal and escaping symlinks", async () => {
  const root = await node_make_temp_dir();
  const outside = await node_make_temp_dir();
  await node_symlink(outside, `${root}/escape`);
  await node_mkdir(`${root}/by-profile`);
  await node_symlink(outside, `${root}/by-profile/escape`);
  let media_rejected = false;
  try { dest_path("POST1", 0, 1, ".jpg", root, "../escape"); }
  catch { media_rejected = true; }
  assert(media_rejected, "invalid profile key was accepted");
  let shortcode_rejected = false;
  try { dest_path("../outside", 0, 1, ".jpg", root); }
  catch { shortcode_rejected = true; }
  assert(shortcode_rejected, "path-shaped shortcode was accepted");
  let media_symlink_rejected = false;
  try { dest_path("POST1", 0, 1, ".jpg", root, "escape"); }
  catch { media_symlink_rejected = true; }
  assert(media_symlink_rejected, "media destination followed an escaping symlink");
  let symlink_rejected = false;
  try { confined_path(root, "escape/file.html"); }
  catch { symlink_rejected = true; }
  assert(symlink_rejected, "archive path followed an escaping symlink");
  let target_rejected = false;
  try { confined_target(root, outside); }
  catch { target_rejected = true; }
  assert(target_rejected, "archive target escaped its root");
  const real_root = await node_realpath(root);
  assert(confined_path(root, "inside/file.html") === `${real_root}/inside/file.html`);
});

test("profile media symlink migration rejects external targets and keeps internal files", async () => {
  const root = await node_make_temp_dir();
  const outside = await node_make_temp_dir();
  await node_mkdir(`${root}/images/by-profile/alice`, { recursive: true });
  await node_write_file(`${root}/images/a1/POST1.jpg`, new Uint8Array([1, 2, 3])).catch(async () => {
    await node_mkdir(`${root}/images/a1`, { recursive: true });
    await node_write_file(`${root}/images/a1/POST1.jpg`, new Uint8Array([1, 2, 3]));
  });
  await node_symlink("../../a1/POST1.jpg", `${root}/images/by-profile/alice/POST1.jpg`);
  const resolved = confined_target(root, `${root}/images/by-profile/alice/POST1.jpg`);
  assert(resolved === await node_realpath(`${root}/images/a1/POST1.jpg`));
  await node_symlink(outside, `${root}/images/by-profile/alice/OUT1.jpg`);
  let rejected = false;
  try { confined_path(root, "images/by-profile/alice/OUT1.jpg"); }
  catch { rejected = true; }
  assert(rejected, "external profile symlink was accepted");
});
