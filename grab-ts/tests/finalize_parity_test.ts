import { node_mkdir, node_read_file, node_read_file_info, node_read_text_file, node_remove, node_write_file, node_write_text_file } from "./support.ts";
import { auditCodec } from "../src/audit_codec.ts";
import type { CapturedResource } from "../src/check.ts";
import {
  failed,
  image_candidates,
  integrity_json,
  new_summary,
  run,
  type FinalizationCodec,
  type FinalizationState,
  type ResourceMeta,
} from "../src/finalize.ts";
import { equal, rejects, repository_work_dir } from "./support.ts";

class State implements FinalizationState {
  resources: CapturedResource[];
  finalized: Array<{ key: string; meta: ResourceMeta }> = [];
  on_finalize: ((key: string, meta: ResourceMeta) => void | Promise<void>) | undefined;

  constructor(resources: CapturedResource[]) {
    this.resources = resources.map((resource) => ({ ...resource }));
  }

  completed_resources(): readonly CapturedResource[] {
    return this.resources;
  }

  async mark_asset_finalized(key: string, meta: ResourceMeta): Promise<void> {
    this.finalized.push({ key, meta });
    await this.on_finalize?.(key, meta);
    const index = this.resources.findIndex((resource) => resource.key === key);
    if (index >= 0) this.resources[index] = { ...this.resources[index]!, local_path: meta.local_path, content_type: meta.content_type };
  }
}

const imageResources: CapturedResource[] = [
  { kind: "page", key: "https://example.test/", local_path: "index.html", content_type: "text/html" },
  { kind: "asset", key: "https://cdn.test/photo.jpg", local_path: "photo.jpg", content_type: "image/jpeg" },
];

function encodedWebp(size: number): Uint8Array {
  const bytes = new Uint8Array(size);
  bytes.set([0x52, 0x49, 0x46, 0x46], 0);
  bytes.set([0x57, 0x45, 0x42, 0x50], 8);
  return bytes;
}

function codec(encode: (bytes: Uint8Array) => ReturnType<FinalizationCodec["encode_webp"]>): FinalizationCodec {
  return { ...auditCodec, encode_webp: encode };
}

function resources(...imageRows: CapturedResource[]): CapturedResource[] {
  return [imageResources[0]!, ...imageRows];
}

async function withRoot(action: (root: string) => Promise<void>): Promise<void> {
  const root = `${repository_work_dir()}/finalize-${crypto.randomUUID()}`;
  await node_mkdir(root, { recursive: true });
  try {
    await action(root);
  } finally {
    await node_remove(root, { recursive: true });
  }
}

async function write(root: string, path: string, bytes: Uint8Array | string): Promise<void> {
  const fullPath = `${root}/${path}`;
  const slash = fullPath.lastIndexOf("/");
  await node_mkdir(fullPath.slice(0, slash), { recursive: true });
  if (typeof bytes === "string") await node_write_text_file(fullPath, bytes);
  else await node_write_file(fullPath, bytes);
}

test("finalization summaries expose failure and byte-saving calculations", () => {
  const empty = new_summary();
  const failedSummary = failed("failed to publish");
  const saved = { ...new_summary(), bytes_before: 4, bytes_saved: 1 };
  equal([
    empty.percent_saved(),
    saved.percent_saved(),
    failedSummary.infrastructure_error,
    failedSummary.integrity_clean,
    failedSummary.report_path,
  ], [0, 25, "failed to publish", false, ""]);
});

test("integrity reports serialize stable compact fields and violations", () => {
  const report = integrity_json({ ...new_summary(), integrity_clean: true }, [{
    containing_file: "index.html",
    reference_class: "navigation",
    raw_reference: 'missing"page.html',
    resolved_target: null,
    reason: "missing-or-untracked-local-target",
  }]);
  equal([
    report.startsWith('{\n"schema_version":1,'),
    report.includes('"integrity_clean":true'),
    report.includes('"raw_reference":"missing\\"page.html"'),
    report.includes(": "),
  ], [true, true, true, false]);
  equal(JSON.parse(report).violations.length, 1);
});

test("finalization selects referenced uppercase and content-type image candidates", async () => {
  await withRoot(async (root) => {
    const uppercase = { kind: "asset", key: "upper", local_path: "PHOTO.JPG", content_type: "image/jpeg" };
    const extensionless = { kind: "asset", key: "plain", local_path: "content-addressed-image", content_type: "image/jpeg" };
    await write(root, uppercase.local_path, new Uint8Array([0xff, 0xd8, 0xff, 1]));
    await write(root, extensionless.local_path, new Uint8Array([0xff, 0xd8, 0xff, 2]));
    const candidates = await image_candidates(root, [uppercase, extensionless], new Set([uppercase.local_path, extensionless.local_path]), auditCodec);
    equal(candidates.map((resource) => resource.key), ["upper", "plain"]);
  });
});

test("finalization disambiguates extension collisions and preserves query-derived names", async () => {
  await withRoot(async (root) => {
    const rows: CapturedResource[] = [
      { kind: "asset", key: "a", local_path: "images/foo.jpg", content_type: "image/jpeg" },
      { kind: "asset", key: "b", local_path: "images/foo.png", content_type: "image/png" },
      { kind: "asset", key: "c", local_path: "images/foo__q-one.jpg", content_type: "image/jpeg" },
    ];
    const state = new State(resources(...rows));
    await write(root, "index.html", '<img src="images/foo.jpg"><img src="images/foo.png"><img src="images/foo__q-one.jpg">');
    const jpeg = new Uint8Array(32).fill(1);
    jpeg.set([0xff, 0xd8, 0xff], 0);
    const png = new Uint8Array(32).fill(2);
    png.set([0x89, 0x50, 0x4e, 0x47], 0);
    await write(root, "images/foo.jpg", jpeg);
    await write(root, "images/foo.png", png);
    await write(root, "images/foo__q-one.jpg", jpeg);
    await run(root, state, codec(() => ({ kind: "encoded", bytes: encodedWebp(12) })));
    const destinations = state.finalized.map((entry) => entry.meta.local_path);
    equal([
      destinations.length,
      destinations[0]!.includes("__src-"),
      destinations[1]!.includes("__src-"),
      destinations[0] !== destinations[1],
      destinations[2],
    ], [3, true, true, true, "images/foo__q-one.webp"]);
  });
});

test("HTML finalization rewrites local image forms while leaving unmapped references alone", () => {
  const input =
    '<html><head><link rel="icon" href="../_grab/cdn.test/photo.jpg?icon=1">' +
    '<style>.x{background:url(../_grab/cdn.test/photo.jpg#style)}</style></head><body>' +
    '<a href="../_grab/cdn.test/photo.jpg#link"><img src="../_grab/cdn.test/photo.jpg" ' +
    'srcset="../_grab/cdn.test/photo.jpg 400w, ../_grab/cdn.test/other.jpg 800w"></a>' +
    '<source src="../_grab/cdn.test/photo.jpg" srcset="../_grab/cdn.test/photo.jpg 2x">' +
    '<video poster="../_grab/cdn.test/photo.jpg#poster"></video>' +
    '<object data="../_grab/cdn.test/photo.jpg"></object>' +
    '<svg><image href="../_grab/cdn.test/photo.jpg"></image></svg>' +
    '<div style="background:url(../_grab/cdn.test/photo.jpg#inline)"></div></body></html>';
  const output = auditCodec.rewrite_html_references(input, "nested/index.html", (reference) => {
    const path = reference.split(/[?#]/, 1)[0]!;
    if (path !== "../_grab/cdn.test/photo.jpg") return null;
    return reference.replace("photo.jpg", "photo.webp");
  });
  for (const expected of [
    "../_grab/cdn.test/photo.webp?icon=1",
    "../_grab/cdn.test/photo.webp#link",
    "../_grab/cdn.test/photo.webp 400w",
    "../_grab/cdn.test/other.jpg 800w",
    "../_grab/cdn.test/photo.webp 2x",
    "../_grab/cdn.test/photo.webp#poster",
    "../_grab/cdn.test/photo.webp#style",
    "../_grab/cdn.test/photo.webp#inline",
  ]) equal(output.includes(expected), true);
  equal(output.startsWith('<html><head><link rel="icon" href='), true);
  equal(output.includes("</video>"), true);
});

test("HTML finalization maps a bare ampersand from the source spelling", () => {
  const path = "_grab/cdn.test/x&copy";
  const input = `<img src="${path}" alt="&copy; 2026"><a href='${path}?q=1&copy'>x</a><IMG SRC=${path}>`;
  const output = auditCodec.rewrite_html_references(input, "index.html", (reference) => {
    const url = reference.split(/[?#]/, 1)[0]!;
    return url === path ? reference.replace("x&copy", "x.webp") : null;
  });
  equal([
    output.includes(`<img src="_grab/cdn.test/x.webp" alt="&copy; 2026">`),
    output.includes(`<a href="_grab/cdn.test/x.webp?q=1&copy">x</a>`),
    output.includes(`<IMG SRC="_grab/cdn.test/x.webp">`),
  ], [true, true, true]);
});

test("HTML finalization decodes quote entities in inline CSS references", () => {
  const input = '<div style="background-image: url(&quot;_grab/site/photo.jpg#inline&quot;)"></div>';
  const output = auditCodec.rewrite_html_references(input, "index.html", (reference) =>
    reference === "_grab/site/photo.jpg#inline" ? "_grab/site/photo.webp#inline" : null
  );
  equal(output, '<div style="background-image: url(&quot;_grab/site/photo.webp#inline&quot;)"></div>');
});

test("HTML audit decodes quote entities only in inline CSS references", () => {
  const input = '<a href="&quot;_grab/site/page&amp;part&quot;">page</a><div style="background:url(&quot;_grab/site/image&amp;part&quot;)"></div>';
  const references = auditCodec.collect_html_references(input);
  equal(references.map(({ reference_class, raw }) => [reference_class, raw]), [
    ["a[href]", "&quot;_grab/site/page&part&quot;"],
    ["div[style]", "_grab/site/image&part"],
  ]);
});

test("HTML finalization preserves documents when every reference stays mapped to itself", () => {
  const source = '<!doctype html><img src="image.webp"><style>.hero{background:url("image.webp")}</style>';
  equal(auditCodec.rewrite_html_references(source, "index.html", () => null), source);
});

test("finalization rewrites mapped references after publishing and converges on rerun", async () => {
  await withRoot(async (root) => {
    const source = new Uint8Array(64).fill(5);
    source.set([0xff, 0xd8, 0xff], 0);
    const state = new State(imageResources);
    await write(root, "index.html", '<html><body><img src="photo.jpg?size=small"></body></html>');
    await write(root, "photo.jpg", source);
    let durableAtCommit = false;
    let rewrittenAtCommit = false;
    state.on_finalize = async (_key, meta) => {
      durableAtCommit = (await node_read_file(`${root}/${meta.local_path}`)).length > 12;
      rewrittenAtCommit = (await node_read_text_file(`${root}/index.html`)).includes("photo.webp?size=small");
    };
    const webp = encodedWebp(16);
    const summary = await run(root, state, codec(() => ({ kind: "encoded", bytes: webp })));
    equal([
      summary.images_converted,
      summary.images_kept_original,
      summary.bytes_saved > 0,
      summary.integrity_clean,
      durableAtCommit,
      rewrittenAtCommit,
      await node_read_file_info(`${root}/photo.jpg`).then(() => true, () => false),
      state.finalized[0]?.meta.local_path,
    ], [1, 0, true, true, true, true, false, "photo.webp"]);
    const before = await node_read_file(`${root}/index.html`);
    const second = await run(root, state, codec(() => ({ kind: "skipped", reason: "unused" })));
    equal([second.images_converted, second.integrity_clean, await node_read_file(`${root}/index.html`)], [0, true, before]);
  });
});

test("finalization keeps a non-beneficial conversion and its references", async () => {
  await withRoot(async (root) => {
    const state = new State(imageResources);
    await write(root, "index.html", '<img src="photo.jpg">');
    await write(root, "photo.jpg", new Uint8Array(16).fill(1));
    const original = new Uint8Array(16);
    original.set([0xff, 0xd8, 0xff], 0);
    await write(root, "photo.jpg", original);
    const summary = await run(root, state, codec(() => ({ kind: "encoded", bytes: encodedWebp(64) })));
    equal([
      summary.images_converted,
      summary.images_skipped,
      summary.images_kept_original,
      await node_read_file(`${root}/photo.jpg`),
      await node_read_text_file(`${root}/index.html`),
      await node_read_file_info(`${root}/photo.webp`).then(() => true, () => false),
    ], [0, 0, 1, original, '<img src="photo.jpg">', false]);
  });
});

test("finalization skips unsupported images without moving their references", async () => {
  await withRoot(async (root) => {
    const state = new State(imageResources);
    const image = new Uint8Array(32).fill(2);
    image.set([0x89, 0x50, 0x4e, 0x47], 0);
    await write(root, "index.html", '<img src="photo.jpg">');
    await write(root, "photo.jpg", image);
    const summary = await run(root, state, codec(() => ({ kind: "skipped", reason: "unsupported image" })));
    equal([
      summary.images_converted,
      summary.images_skipped,
      summary.images_kept_original,
      await node_read_file(`${root}/photo.jpg`),
      await node_read_text_file(`${root}/index.html`),
      await node_read_file_info(`${root}/photo.webp`).then(() => true, () => false),
    ], [0, 1, 1, image, '<img src="photo.jpg">', false]);
  });
});

test("mislabelled WebP is renamed without encoding or savings", async () => {
  await withRoot(async (root) => {
    const state = new State(imageResources);
    const original = encodedWebp(24);
    await write(root, "index.html", '<img src="photo.jpg">');
    await write(root, "photo.jpg", original);
    let encodeCalls = 0;
    const summary = await run(root, state, codec((bytes) => {
      if (auditCodec.sniff_image(bytes) === "webp") return { kind: "already_webp" };
      encodeCalls++;
      return { kind: "encoded", bytes: new Uint8Array() };
    }));
    equal([
      summary.images_converted,
      summary.bytes_saved,
      encodeCalls,
      await node_read_file(`${root}/photo.webp`),
      await node_read_file_info(`${root}/photo.jpg`).then(() => true, () => false),
    ], [1, 0, 0, original, false]);
  });
});

test("unproven WebP preserves original ownership", async () => {
  await withRoot(async (root) => {
    const state = new State(imageResources);
    const original = new Uint8Array(32).fill(1);
    original.set([0xff, 0xd8, 0xff], 0);
    const published = encodedWebp(16);
    await write(root, "index.html", '<img src="photo.webp">');
    await write(root, "photo.jpg", original);
    await write(root, "photo.webp", published);
    const summary = await run(root, state, codec(() => ({ kind: "skipped", reason: "must not re-encode" })));
    equal([
      summary.images_converted,
      summary.integrity_clean,
      state.finalized[0]?.meta.local_path,
      await node_read_file_info(`${root}/photo.jpg`).then(() => true, () => false),
    ], [0, false, undefined, true]);
  });
});

test("finalization leaves the source manifest intact if the rewrite leaves a reference", async () => {
  await withRoot(async (root) => {
    const state = new State(imageResources);
    await write(root, "index.html", '<img src="photo.jpg">');
    const source = new Uint8Array(32).fill(1);
    source.set([0xff, 0xd8, 0xff], 0);
    await write(root, "photo.jpg", source);
    const refusingCodec: FinalizationCodec = {
      ...codec(() => ({ kind: "encoded", bytes: encodedWebp(12) })),
      rewrite_html_references: (input) => input,
    };
    const summary = await run(root, state, refusingCodec);
    equal([
      summary.images_converted,
      summary.images_kept_original,
      state.finalized.length,
      await node_read_file_info(`${root}/photo.jpg`).then(() => true, () => false),
      await node_read_text_file(`${root}/index.html`),
    ], [0, 1, 0, true, '<img src="photo.jpg">']);
  });
});

test("finalization does not rewrite references when publishing the replacement fails", async () => {
  await withRoot(async (root) => {
    const state = new State(imageResources);
    const html = '<img src="photo.jpg">';
    await write(root, "index.html", html);
    const source = new Uint8Array(32).fill(1);
    source.set([0xff, 0xd8, 0xff], 0);
    await write(root, "photo.jpg", source);
    await node_mkdir(`${root}/photo.webp`);
    await rejects(
      () => run(root, state, codec(() => ({ kind: "encoded", bytes: encodedWebp(12) }))),
      (error) => String(error).includes("publish photo.webp"),
    );
    equal([
      await node_read_text_file(`${root}/index.html`),
      await node_read_file(`${root}/photo.jpg`),
      state.finalized.length,
    ], [html, source, 0]);
  });
});

test("finalization writes an audit report for broken local references", async () => {
  await withRoot(async (root) => {
    const state = new State(imageResources);
    const source = new Uint8Array(32).fill(1);
    source.set([0xff, 0xd8, 0xff], 0);
    await write(root, "index.html", '<img src="photo.jpg"><a href="missing%22quoted.html">x</a>');
    await write(root, "photo.jpg", source);
    const summary = await run(root, state, codec(() => ({ kind: "encoded", bytes: encodedWebp(12) })));
    const report = JSON.parse(await node_read_text_file(`${root}/${summary.report_path}`));
    equal([
      summary.images_converted,
      summary.broken_local_references,
      summary.remote_resource_dependencies,
      summary.integrity_clean,
      summary.report_path,
      report.schema_version,
      report.violations,
    ], [1, 1, 0, false, "_grab/diagnostics/integrity.json", 1, [{
      containing_file: "index.html",
      reference_class: "a[href]",
      raw_reference: "missing%22quoted.html",
      resolved_target: 'missing"quoted.html',
      reason: "missing-or-untracked-local-target",
    }]]);
  });
});



test("independent tracked WebP cannot replace a same-basename original", async () => {
  await withRoot(async (root) => {
    const state = new State([...imageResources, { kind: "asset", key: "other", local_path: "photo.webp", content_type: "image/webp" }]);
    const original = new Uint8Array(32).fill(1);
    original.set([0xff, 0xd8, 0xff]);
    await write(root, "index.html", '<img src="photo.webp">');
    await write(root, "photo.jpg", original);
    await write(root, "photo.webp", encodedWebp(16));
    const result = await run(root, state, codec(() => ({ kind: "skipped", reason: "unreferenced source" })));
    equal([result.integrity_clean, state.finalized.length], [true, 0]);
    equal(await node_read_file(`${root}/photo.jpg`), original);
  });
});
