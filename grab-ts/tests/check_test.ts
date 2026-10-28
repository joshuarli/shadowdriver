import { node_make_temp_dir, node_mkdir, node_remove, node_write_file, node_write_text_file } from "./support.ts";
import { auditCodec } from "../src/audit_codec.ts";
import {
  CheckError,
  check,
  check_with_options,
  inspect_resources,
  is_html_resource,
  is_textual_resource,
  resolve_reference,
  type CapturedResource,
} from "../src/check.ts";
import { assert, equal } from "./support.ts";

test("test_resolver_handles_local_suffixes_and_escaping", () => {
  equal(resolve_reference("nested/page/index.html", "../../_grab/cdn/photo%20one.jpg?size=2#hero"), {
    kind: "local", path: "_grab/cdn/photo one.jpg", suffix: "?size=2#hero",
  });
  equal(resolve_reference("index.html", "../../escape.jpg"), { kind: "escapes_root" });
  equal(resolve_reference("nested/index.html", "#fragment"), { kind: "local", path: "nested/index.html", suffix: "#fragment" });
  equal(resolve_reference("nested/index.html", "?x=1"), { kind: "local", path: "nested/index.html", suffix: "?x=1" });
});

test("test_resolver_distinguishes_network_navigation_and_ignored_schemes", () => {
  for (const value of ["https://example.test/a", "//cdn.example.test/a", "HTTPS://cdn.example.test/a"]) {
    equal(resolve_reference("index.html", value), { kind: "remote" });
  }
  equal(resolve_reference("index.html", "mailto:a@example.test"), { kind: "ignored" });
  equal(resolve_reference("index.html", "data:image/png;base64,AA"), { kind: "ignored" });
});

test("test_resolver_inverts_grab_relative_path_encoding_once", () => {
  equal(resolve_reference("nested/index.html", "../_grab/cdn/literal%25name.jpg"), {
    kind: "local", path: "_grab/cdn/literal%name.jpg", suffix: "",
  });
  equal(resolve_reference("index.html", "_grab/cdn/space%20and%20snowman%E2%98%83.jpg"), {
    kind: "local", path: "_grab/cdn/space and snowman☃.jpg", suffix: "",
  });
  equal(resolve_reference("index.html", "_grab/cdn/literal%252Fsegment.jpg"), {
    kind: "local", path: "_grab/cdn/literal%2Fsegment.jpg", suffix: "",
  });
  equal(resolve_reference("nested/index.html", "/about/"), { kind: "local", path: "about", suffix: "" });
  equal(resolve_reference("nested/index.html", "./sibling.html"), { kind: "local", path: "nested/sibling.html", suffix: "" });
});

test("test_check_distinguishes_broken_remote_resources_and_remote_navigation", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-check-broken-" });
  try {
    await node_write_text_file(`${root}/index.html`, '<html><head><link rel="stylesheet" href="/app.css"></head><body><a href="https://outside.test/page">offsite</a><img src="https://cdn.test/image.jpg"><img src="missing.png"><a href="nested/">nested</a></body></html>');
    await node_write_text_file(`${root}/app.css`, ".hero{background:url(../escape.png)}");
    await node_mkdir(`${root}/nested`);
    await node_write_text_file(`${root}/nested/index.html`, "<p>nested</p>");
    const report = await check_with_options(root, auditCodec, true, false);
    equal(report.files_checked, 3);
    equal(report.inventory.broken.length, 2);
    equal(report.inventory.remote_resources.length, 1);
    equal(report.inventory.external_navigation.length, 1);
    assert(report.inventory.broken.some((violation) => violation.reason === "missing-or-untracked-local-target"));
    assert(report.inventory.broken.some((violation) => violation.reason === "reference-escapes-mirror-root"));
    assert(report.inventory.broken.length + report.inventory.remote_resources.length > 0);
  } finally { await node_remove(root, { recursive: true }); }
});

test("test_check_is_visual_only_by_default", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-check-visual-" });
  try {
    await node_write_text_file(`${root}/index.html`, '<link rel="canonical" href="missing-canonical.html"><link rel="alternate" type="application/atom+xml" href="missing.atom"><link rel="stylesheet" href="missing.css"><a href="missing-page.html">page</a><img src="missing.png">');
    const report = await check(root, auditCodec);
    assert(report.visual_only);
    equal(report.inventory.broken.map((item) => item.resolved_target), ["missing.css", "missing.png"]);
  } finally { await node_remove(root, { recursive: true }); }
});

test("test_check_can_include_non_visual_references", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-check-nonvisual-" });
  try {
    await node_write_text_file(`${root}/index.html`, '<link rel="canonical" href="missing-canonical.html"><a href="missing-page.html">page</a>');
    const report = await check_with_options(root, auditCodec, false, false);
    assert(!report.visual_only);
    equal(new Set(report.inventory.broken.map((item) => item.resolved_target)), new Set(["missing-canonical.html", "missing-page.html"]));
  } finally { await node_remove(root, { recursive: true }); }
});

test("test_check_excludes_remote_links_by_default", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-check-remotes-" });
  try {
    await node_write_text_file(`${root}/index.html`, '<a href="https://outside.test/page">offsite</a><img src="missing.png">');
    const report = await check(root, auditCodec);
    equal([report.files_checked, report.inventory.broken.length, report.inventory.remote_resources.length, report.inventory.external_navigation.length], [1, 1, 0, 0]);
  } finally { await node_remove(root, { recursive: true }); }
});

test("test_a_reference_holding_a_bare_ampersand_resolves_as_written", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-check-ampersand-" });
  try {
    await node_mkdir(`${root}/_grab/cdn.test`, { recursive: true });
    await node_write_file(`${root}/_grab/cdn.test/x&copy.jpg`, new TextEncoder().encode("jpeg"));
    await node_write_text_file(`${root}/index.html`, '<img src="_grab/cdn.test/x&copy.jpg"><a href="_grab/cdn.test/x&copy.jpg?q=1&amp;page=2">same file, query form</a>');
    const report = await check(root, auditCodec);
    equal(report.inventory.broken, []);
  } finally { await node_remove(root, { recursive: true }); }
});

test("test_inspect_resources_reuses_the_audit_rules_for_manifest_resources", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-check-manifest-" });
  try {
    await node_mkdir(`${root}/_grab/cdn.test`, { recursive: true });
    await node_write_text_file(`${root}/index.html`, '<a href="https://outside.test/page">offsite</a><img src="https://cdn.test/remote.jpg"><img src="_grab/cdn.test/photo.jpg"><link rel="stylesheet" href="_grab/cdn.test/style.css">');
    await node_write_text_file(`${root}/_grab/cdn.test/photo.jpg`, "jpeg");
    await node_write_text_file(`${root}/_grab/cdn.test/style.css`, ".card{background:url(photo.jpg)}.missing{background:url(gone.png)}");
    const resources: CapturedResource[] = [
      { kind: "page", key: "https://site.test/", local_path: "index.html", content_type: "text/html" },
      { kind: "asset", key: "https://cdn.test/photo.jpg", local_path: "_grab/cdn.test/photo.jpg", content_type: "image/jpeg" },
      { kind: "asset", key: "https://cdn.test/style.css", local_path: "_grab/cdn.test/style.css", content_type: "text/css" },
    ];
    const inventory = await inspect_resources(root, resources, auditCodec);
    equal(inventory.local_targets, new Set(["_grab/cdn.test/photo.jpg", "_grab/cdn.test/style.css", "_grab/cdn.test/gone.png"]));
    equal(inventory.broken.map((item) => item.reason), ["missing-or-untracked-local-target"]);
    equal(inventory.remote_resources.map((item) => item.reason), ["remote-resource-dependency"]);
    equal(inventory.external_navigation.map((item) => item.reason), ["remote-navigation-link"]);
    equal(inventory.remote_resources[0]?.raw_reference, "https://cdn.test/remote.jpg");
  } finally { await node_remove(root, { recursive: true }); }
});

test("test_manifest_backed_audit_uses_the_manifest_not_the_filesystem", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-check-untracked-" });
  try {
    await node_write_text_file(`${root}/index.html`, '<img src="untracked.png">');
    await node_write_text_file(`${root}/untracked.png`, "png");
    const inventory = await inspect_resources(root, [{ kind: "page", key: "https://site.test/", local_path: "index.html", content_type: "text/html" }], auditCodec);
    equal(inventory.broken.map((item) => item.resolved_target), ["untracked.png"]);
  } finally { await node_remove(root, { recursive: true }); }
});

test("test_check_walks_every_saved_file_not_just_the_manifest", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-check-files-" });
  try {
    await node_write_text_file(`${root}/kept.html`, '<a href="also-kept.html">x</a>');
    await node_write_text_file(`${root}/also-kept.html`, "<p>ok</p>");
    const report = await check(root, auditCodec);
    equal([report.files_checked, report.inventory.broken.length], [2, 0]);
  } finally { await node_remove(root, { recursive: true }); }
});

test("test_textual_resource_classification", () => {
  const page = { kind: "page", key: "k", local_path: "index.html", content_type: "text/html" };
  const stylesheet = { kind: "asset", key: "k", local_path: "_grab/a/style.css", content_type: "text/css" };
  const image = { kind: "asset", key: "k", local_path: "_grab/a/photo.jpg", content_type: "image/jpeg" };
  assert(is_html_resource(page));
  assert(is_textual_resource(page));
  assert(!is_html_resource(stylesheet));
  assert(is_textual_resource(stylesheet));
  assert(!is_textual_resource(image));
});

test("check reports a missing mirror root as a typed error", async () => {
  let thrown: unknown;
  try { await check("/path/that/does/not/exist", auditCodec); } catch (error) { thrown = error; }
  assert(thrown instanceof CheckError);
});
