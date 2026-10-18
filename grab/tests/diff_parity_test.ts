import { DatabaseSync } from "node:sqlite";
import { Seen } from "../src/seen.ts";
import {
  compute,
  diff,
  DiffError,
  hash_file,
  is_empty,
  is_success,
  load_files,
  type ManifestEntry,
  open_db,
  render_diff,
} from "../src/diff.ts";
import { assert, equal, repository_work_dir } from "./support.ts";

const work = repository_work_dir();

Deno.test({
  name: "diff parity: identical captures and matching failures count as same",
  permissions: { read: true, write: true },
  fn: async () => withRoots(async (left, right) => {
    const entries: ManifestEntry[] = [
      { kind: "page", key: "https://ex.com/", status: "visited", content_hash: "abc" },
      { kind: "page", key: "https://ex.com/about", status: "failed", content_hash: "" },
      { kind: "asset", key: "https://ex.com/site.css", status: "done", content_hash: "def" },
    ];
    await createState(left, entries);
    await createState(right, entries);
    const result = await diff(left, right);
    equal([result.pages_same, result.assets_same, result.pages_changed, is_empty(result)], [2, 1, 0, true]);
  }),
});

Deno.test({
  name: "diff parity: additions, removals, status transitions, and root stats are reported",
  permissions: { read: true, write: true },
  fn: async () => withRoots(async (left, right) => {
    await createState(left, [
      row("page", "https://ex.com/a", "visited", "ha"),
      row("page", "https://ex.com/b", "failed", ""),
      row("asset", "https://ex.com/x.css", "done", "hx"),
      row("asset", "https://ex.com/y.png", "failed", ""),
      row("asset", "https://ex.com/z.js", "done", "hz"),
    ]);
    await createState(right, [
      row("page", "https://ex.com/a", "visited", "ha"),
      row("page", "https://ex.com/b", "visited", "hb"),
      row("page", "https://ex.com/new", "visited", "hn"),
      row("asset", "https://ex.com/x.css", "done", "hx"),
      row("asset", "https://ex.com/y.png", "failed", ""),
    ]);
    const result = await diff(left, right);
    equal([result.pages_same, result.pages_added, result.pages_removed, result.pages_changed], [1, 1, 0, 1]);
    equal([result.assets_same, result.assets_added, result.assets_removed, result.assets_changed], [2, 0, 1, 0]);
    equal([result.stats1.pages_ok, result.stats1.pages_fail, result.stats1.assets_ok, result.stats1.assets_fail], [1, 1, 2, 1]);
    equal([result.stats2.pages_ok, result.stats2.pages_fail, result.stats2.assets_ok, result.stats2.assets_fail], [3, 0, 1, 1]);
    equal(result.changed_pages.map(({ key }) => key), ["https://ex.com/b"]);
  }),
});

Deno.test({
  name: "diff parity: empty hashes on successful rows never prove equality",
  fn: () => {
    const result = compute("left", "right", [row("page", "p", "visited", "")], [row("page", "p", "visited", "")], new Map(), new Map());
    const changed = result.changed_pages[0];
    assert(changed !== undefined);
    equal([result.pages_same, result.pages_changed, changed.hash1, changed.hash2], [0, 1, "", ""]);
    const oneSided = compute("left", "right", [row("page", "p", "visited", "hash")], [row("page", "p", "visited", "")], new Map(), new Map());
    equal([oneSided.pages_same, oneSided.pages_changed], [0, 1]);
  },
});

Deno.test({
  name: "diff parity: success status sets match the Rust contract",
  fn: () => {
    assert(is_success("page", "visited"));
    assert(!is_success("page", "failed"));
    assert(!is_success("page", "not_found"));
    assert(is_success("asset", "done"));
    assert(!is_success("asset", "failed"));
    assert(!is_success("other", "visited"));
  },
});

Deno.test({
  name: "diff parity: hashes file bytes and ignores only the top-level _grab directory",
  permissions: { read: true, write: true },
  fn: async () => withRoots(async (left, right) => {
    await createState(left, []);
    await createState(right, []);
    await Deno.writeTextFile(`${left}/same.txt`, "same");
    await Deno.writeTextFile(`${left}/changed.txt`, "old");
    await Deno.writeTextFile(`${left}/gone.txt`, "gone");
    await Deno.writeTextFile(`${right}/same.txt`, "same");
    await Deno.writeTextFile(`${right}/changed.txt`, "new");
    await Deno.writeTextFile(`${right}/new.txt`, "new");
    await Deno.writeTextFile(`${left}/_grab/ignored.txt`, "ignored left");
    await Deno.writeTextFile(`${right}/_grab/ignored.txt`, "ignored right");
    await Deno.mkdir(`${left}/site/_grab`, { recursive: true });
    await Deno.writeTextFile(`${left}/site/_grab/kept.txt`, "nested");
    equal(await hash_file(`${left}/same.txt`), "0967115f2813a3541eaef77de9d9d5773f1c0c04314b0bbfe4ff3b3b1c55b5d5");
    const result = await diff(left, right);
    equal([result.files_same, result.files_added, result.files_removed, result.files_changed], [1, 1, 2, 1]);
    equal(result.changed_files, ["changed.txt"]);
    equal(result.added_files, ["new.txt"]);
    equal(result.removed_files, ["gone.txt", "site/_grab/kept.txt"]);
  }),
});

Deno.test({
  name: "diff parity: empty manifests and matching file trees are empty",
  permissions: { read: true, write: true },
  fn: async () => withRoots(async (left, right) => {
    await createState(left, []);
    await createState(right, []);
    const result = await diff(left, right);
    assert(is_empty(result));
    equal([result.stats1.pages_ok, result.stats2.pages_ok, result.pages_same], [0, 0, 0]);
  }),
});

Deno.test({
  name: "diff parity: production state schema uses manifest content hashes",
  permissions: { read: true, write: true },
  fn: async () => withRoots(async (left, right) => {
    await createSeenState(left, "page-left", "asset-same");
    await createSeenState(right, "page-right", "asset-same");
    const result = await diff(left, right);
    equal([result.pages_changed, result.assets_same], [1, 1]);
  }),
});

Deno.test({
  name: "diff parity: missing state and unreadable roots report the failed path",
  permissions: { read: true, write: true },
  fn: async () => withRoots(async (left, right) => {
    let missing: unknown;
    try { open_db(left); } catch (error) { missing = error; }
    assert(missing instanceof DiffError && missing.message.includes(`${left}/_grab/state.db`), String(missing));
    let unreadable: unknown;
    try { await load_files(`${right}/absent`); } catch (error) { unreadable = error; }
    assert(unreadable instanceof DiffError && unreadable.message.includes("failed to read directory"), String(unreadable));
  }),
});

Deno.test({
  name: "diff parity: report layout includes page and file sections in stable order",
  fn: () => {
    const entries1 = [row("page", "https://ex.com/a", "visited", "ha"), row("page", "https://ex.com/b", "failed", "")];
    const entries2 = [row("page", "https://ex.com/a", "visited", "ha"), row("page", "https://ex.com/b", "visited", "hb")];
    const result = compute(
      "left",
      "right",
      entries1,
      entries2,
      new Map([[
        "style.css",
        { size: 2, hash: "old" },
      ], ["old.css", { size: 3, hash: "gone" }]]),
      new Map([[
        "style.css",
        { size: 2, hash: "new" },
      ], ["new.css", { size: 1, hash: "new" }]]),
    );
    const report = render_diff(result);
    assert(report.includes("Files (excluding _grab):     2 →     2"));
    assert(report.includes("Changed pages (1):\n  https://ex.com/b"));
    assert(report.includes("Changed files (1):\n  style.css"));
    assert(report.includes("New files (1):\n  new.css"));
    assert(report.includes("Gone files (1):\n  old.css"));
  },
});

Deno.test({
  name: "diff parity: report omits empty file sections while retaining empty page sections",
  fn: () => {
    const page = row("page", "https://ex.com/", "visited", "hash");
    const result = compute("left", "right", [page], [page], new Map(), new Map());
    equal(render_diff(result), "Files (excluding _grab):     0 →     0   (    0 same,    0 new,    0 gone,    0 changed)\n" +
      " Pages:    1 ok +   0 fail  →    1 ok +   0 fail   (   1 same,    0 new,    0 gone,    0 changed)\n" +
      "Assets:    0 ok +   0 fail  →    0 ok +   0 fail   (   0 same,    0 new,    0 gone,    0 changed)\n" +
      "Changed pages (0):\n  (none)\nNew pages (0):\n  (none)\nGone pages (0):\n  (none)");
  },
});

function row(kind: string, key: string, status: string, content_hash: string): ManifestEntry {
  return { kind, key, status, content_hash };
}

async function createState(root: string, entries: readonly ManifestEntry[]): Promise<void> {
  await Deno.mkdir(`${root}/_grab`, { recursive: true });
  const database = new DatabaseSync(`${root}/_grab/state.db`);
  try {
    database.exec(`CREATE TABLE capture_manifest (
      kind TEXT NOT NULL, key TEXT NOT NULL, status TEXT NOT NULL, content_hash TEXT NOT NULL,
      PRIMARY KEY(kind,key)
    )`);
    const insert = database.prepare("INSERT INTO capture_manifest(kind,key,status,content_hash) VALUES(?,?,?,?)");
    for (const entry of entries) insert.run(entry.kind, entry.key, entry.status, entry.content_hash);
  } finally {
    database.close();
  }
}

async function createSeenState(root: string, pageHash: string, assetHash: string): Promise<void> {
  await Deno.mkdir(`${root}/_grab`, { recursive: true });
  const state = new Seen(0);
  try {
    state.open(`${root}/_grab/state.db`);
    state.markVisitedMeta("https://ex.com/", "https://ex.com/", {
      localPath: "index.html", contentType: "text/html", contentLength: 1, contentHash: pageHash,
    });
    state.markAssetDoneMeta("https://ex.com/site.css", {
      localPath: "site.css", contentType: "text/css", contentLength: 1, contentHash: assetHash,
    });
  } finally {
    state.close();
  }
}

async function withRoots(run: (left: string, right: string) => Promise<void>): Promise<void> {
  await Deno.mkdir(work, { recursive: true });
  const parent = `${work}/diff-${crypto.randomUUID()}`;
  const left = `${parent}/left`;
  const right = `${parent}/right`;
  await Deno.mkdir(parent, { recursive: true });
  try { await run(left, right); }
  finally { await Deno.remove(parent, { recursive: true }); }
}
