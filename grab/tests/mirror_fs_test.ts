import { mirrorPath, writeMirrorFile } from "../src/mirror_fs.ts";
import { assert, equal, rejects } from "./support.ts";

Deno.test("mirror publication atomically replaces a regular file with complete bytes", async () => {
  const root = await Deno.makeTempDir({ prefix: "grab-ts-mirror-write-" });
  try {
    await Deno.writeTextFile(`${root}/page.html`, "old bytes");
    await writeMirrorFile(root, "page.html", new TextEncoder().encode("complete new bytes"));
    equal(await Deno.readTextFile(`${root}/page.html`), "complete new bytes");
    const names: string[] = [];
    for await (const entry of Deno.readDir(root)) names.push(entry.name);
    equal(names, ["page.html"]);
  } finally { await Deno.remove(root, { recursive: true }); }
});

Deno.test("mirror publication refuses a destination symlink and preserves its target", async () => {
  const root = await Deno.makeTempDir({ prefix: "grab-ts-mirror-symlink-" });
  const victim = `${root}-victim`;
  try {
    await Deno.writeTextFile(victim, "preserve old bytes");
    await Deno.symlink(victim, `${root}/asset.svg`);
    await rejects(() => writeMirrorFile(root, "asset.svg", new TextEncoder().encode("replacement")), (error) => String(error).includes("unsafe mirror-local path"));
    equal(await Deno.readTextFile(victim), "preserve old bytes");
    assert((await Deno.lstat(`${root}/asset.svg`)).isSymlink);
  } finally { await Deno.remove(root, { recursive: true }); await Deno.remove(victim); }
});

Deno.test("mirror resolution rejects symlinked parent directories", async () => {
  const root = await Deno.makeTempDir({ prefix: "grab-ts-mirror-parent-" });
  const outside = await Deno.makeTempDir({ prefix: "grab-ts-mirror-outside-" });
  try {
    await Deno.symlink(outside, `${root}/linked`);
    await rejects(() => mirrorPath(root, "linked/page.html"), (error) => String(error).includes("unsafe mirror-local path"));
  } finally { await Deno.remove(root, { recursive: true }); await Deno.remove(outside, { recursive: true }); }
});
