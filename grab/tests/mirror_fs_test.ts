import { node_lstat, node_make_temp_dir, node_read_directory, node_read_text_file, node_remove, node_symlink, node_write_text_file } from "./support.ts";
import { mirrorPath, writeMirrorFile } from "../src/mirror_fs.ts";
import { assert, equal, rejects } from "./support.ts";

test("mirror publication atomically replaces a regular file with complete bytes", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-mirror-write-" });
  try {
    await node_write_text_file(`${root}/page.html`, "old bytes");
    await writeMirrorFile(root, "page.html", new TextEncoder().encode("complete new bytes"));
    equal(await node_read_text_file(`${root}/page.html`), "complete new bytes");
    const names: string[] = [];
    for await (const entry of node_read_directory(root)) names.push(entry.name);
    equal(names, ["page.html"]);
  } finally { await node_remove(root, { recursive: true }); }
});

test("mirror publication refuses a destination symlink and preserves its target", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-mirror-symlink-" });
  const victim = `${root}-victim`;
  try {
    await node_write_text_file(victim, "preserve old bytes");
    await node_symlink(victim, `${root}/asset.svg`);
    await rejects(() => writeMirrorFile(root, "asset.svg", new TextEncoder().encode("replacement")), (error) => String(error).includes("unsafe mirror-local path"));
    equal(await node_read_text_file(victim), "preserve old bytes");
    assert((await node_lstat(`${root}/asset.svg`)).isSymbolicLink());
  } finally { await node_remove(root, { recursive: true }); await node_remove(victim); }
});

test("mirror resolution rejects symlinked parent directories", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-mirror-parent-" });
  const outside = await node_make_temp_dir({ prefix: "grab-mirror-outside-" });
  try {
    await node_symlink(outside, `${root}/linked`);
    await rejects(() => mirrorPath(root, "linked/page.html"), (error) => String(error).includes("unsafe mirror-local path"));
  } finally { await node_remove(root, { recursive: true }); await node_remove(outside, { recursive: true }); }
});
