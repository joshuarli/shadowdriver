import {
  DuplicateContributorError,
  DuplicateDefinitionError,
  ScalarConflictError,
  contribution_hash,
  contributors_json,
  exact_site_overrides,
  platform_contribution,
  resolve_capture_policy,
  resolve_for_page,
} from "../src/site/policy.ts";
import type { PolicyContribution } from "../src/site/policy.ts";
import { assert, equal } from "./support.ts";

Deno.test("page policy hashes and contributors match the Python reference", () => {
  const options = { scroll: true, settle_ms: 1500 };
  equal(resolve_for_page("example.com", null, options).stable_hash(), "586a24d925dc0ab9705f2403a3307c2416544fce4640a25ccf17274f655258a4");
  equal(resolve_for_page("example.com", "substack", options).stable_hash(), "a934117c320a8039ce1ff661d4f3cd282a1a3a0265210ef668e35ce7246badfe");
  equal(resolve_for_page("example.com", "shopify", options).stable_hash(), "a033bcf4e9146e8d39a482a726407279329171bb5ce601646098d011c681a656");
  equal(contributors_json(resolve_for_page("example.com", "shopify", options)),
    '[{"id":"generic.grab-defaults","tier":"generic","hash":"4016a0f0cc06afa0b182c054288c68ec7232eb03ab69db94fa450e7555ef4031"},' +
    '{"id":"platform.shopify","tier":"platform","hash":"156ba4ef0dac1762bebc14465feaa7cfa9b452a6c7e3e2160dbd596dcee08b3d"},' +
    '{"id":"cli.capture-options","tier":"cli","hash":"3e1cee50c58a65a33b7465ba1cc0bd94ccc91a5f37af79f03632e95c1b305190"}]');
});

Deno.test("platform policy contributions preserve their Python wire identities", () => {
  const shopify = platform_contribution("shopify");
  const substack = platform_contribution("substack");
  equal(shopify.id, "platform.shopify");
  equal(contribution_hash(shopify), "156ba4ef0dac1762bebc14465feaa7cfa9b452a6c7e3e2160dbd596dcee08b3d");
  equal(substack.id, "platform.substack");
  equal(substack.reason, "rendered Substack shell markers");
  equal(substack.patch, {});
  equal(contribution_hash(substack), "4c85cdd00ae6996bee3782ef328cf5e14dfb3337e28c17d47eb80a02a9ea8310");
});

Deno.test("policy precedence sorts generic, platform, site, and CLI tiers", () => {
  const make = (id: string, tier: PolicyContribution["tier"], auto_scroll: boolean): PolicyContribution => ({
    id, tier, reason: "test", patch: { scalars: { auto_scroll } },
  });
  const policy = resolve_capture_policy([
    make("cli", "cli", false), make("site", "site", true), make("platform", "platform", false), make("generic", "generic", true),
  ]);
  equal(policy.auto_scroll, false);
  equal(policy.contributors.map((item) => item.id), ["generic", "platform", "site", "cli"]);
});

Deno.test("policy composition rejects duplicate contributors and scalar conflicts", () => {
  const item: PolicyContribution = { id: "x", tier: "platform", reason: "test", patch: {} };
  let duplicate: unknown;
  try { resolve_capture_policy([item, item]); } catch (error) { duplicate = error; }
  assert(duplicate instanceof DuplicateContributorError);
  let conflict: unknown;
  try {
    resolve_capture_policy([
      { ...item, id: "a", patch: { scalars: { auto_scroll: true } } },
      { ...item, id: "b", patch: { scalars: { auto_scroll: false } } },
    ]);
  } catch (error) { conflict = error; }
  assert(conflict instanceof ScalarConflictError);
  equal(conflict.message, "conflicting auto_scroll values at platform tier: a and b");
});

Deno.test("policy rules deduplicate matching definitions and reject changed definitions", () => {
  const contribution = (id: string, definition: string): PolicyContribution => ({
    id, tier: id === "a" ? "generic" : "platform", reason: "test",
    patch: { request_blocks: [{ id: "block", pattern: definition }] },
  });
  equal(resolve_capture_policy([contribution("a", "/track"), contribution("b", "/track")]).request_blocks.length, 1);
  let error: unknown;
  try { resolve_capture_policy([contribution("a", "/track"), contribution("b", "/other")]); }
  catch (caught) { error = caught; }
  assert(error instanceof DuplicateDefinitionError);
  equal(error.message, "conflicting request block definition for block: a and b");
});

Deno.test("rich and Unicode policy digests match the Python reference", () => {
  const rich: PolicyContribution[] = [
    {
      id: "generic.rich", tier: "generic", reason: "generic rich fixture",
      patch: {
        scalars: { auto_scroll: false },
        document_start_hooks: [{ id: "grab.document-start", definition: "window.__grabStart = true;" }],
        page_classifiers: [{ id: "grab.soft-404", definition: "title-contains-404" }],
      },
    },
    {
      id: "platform.rich", tier: "platform", reason: "platform rich fixture",
      patch: {
        scalars: { settle_timeout_ms: 750 },
        behavior_hooks: [{ id: "grab.settle", definition: "void 0;" }],
        pre_capture_hooks: [{ id: "grab.reveal", definition: "window.__grabReveal && window.__grabReveal();" }],
        request_blocks: [{ id: "shopify.checkout-web", pattern: "/cdn/shopifycloud/checkout-web/" }],
        readiness_ignores: [{ id: "grab.ignore-fonts", signal: "font-load" }],
        rewrite_rules: [{ id: "grab.carousel", definition: "staticize-carousel" }],
      },
    },
  ];
  const resolved = resolve_capture_policy(rich);
  equal(resolved.stable_hash(), "e11946d989a6bb282e4eef976b874ab1b634528eea20575d87035d8f0298c5e4");
  equal(resolved.contributors.map((item) => item.id), ["generic.rich", "platform.rich"]);
  const unicode: PolicyContribution = {
    id: "unicode.é", tier: "site", reason: "café — 500",
    patch: {
      document_start_hooks: [{ id: "ünïcode.hook", definition: "window.__grabÉ = '✓';" }],
      request_blocks: [{ id: "blöck", pattern: "/träck/" }],
    },
  };
  equal(contribution_hash(unicode), "872a04d3893fb3434fbe8204602639c768b0f9839ee6425e9f3149ecb06520cc");
  equal(resolve_capture_policy([unicode]).stable_hash(), "a2e3138c0286d82124bd27180a73956b90d68c5846a968c14aedf58d4de19ed5");
});

Deno.test("resolved policy hashes and contributor order are stable across input order", () => {
  const generic: PolicyContribution = {
    id: "generic", tier: "generic", reason: "test",
    patch: { readiness_ignores: [{ id: "network.analytics", signal: "analytics" }] },
  };
  const platform: PolicyContribution = { id: "platform", tier: "platform", reason: "test", patch: { scalars: { settle_timeout_ms: 500 } } };
  const first = resolve_capture_policy([generic, platform]);
  const second = resolve_capture_policy([platform, generic]);
  equal(first.stable_hash(), "beb2c93b17585ee1bcddc1358faa0a84ccd239bd4c5d78dbec50cc052338eefb");
  equal(first.stable_hash(), second.stable_hash());
  equal(first.contributors.map((item) => item.id), second.contributors.map((item) => item.id));
});

Deno.test("same-tier scalar agreement is accepted and conflicting definitions fail", () => {
  const a: PolicyContribution = { id: "a", tier: "site", reason: "one", patch: { scalars: { auto_scroll: true } } };
  const b: PolicyContribution = { id: "b", tier: "site", reason: "two", patch: { scalars: { auto_scroll: true } } };
  equal(resolve_capture_policy([a, b]).auto_scroll, true);
  let conflict: unknown;
  try {
    resolve_capture_policy([a, { ...b, patch: { scalars: { auto_scroll: false } } }]);
  } catch (error) { conflict = error; }
  assert(conflict instanceof ScalarConflictError);
});

Deno.test("explicit false and unset decisions hash differently", () => {
  const unset = resolve_capture_policy([{ id: "a", tier: "cli", reason: "r", patch: {} }]);
  const explicit = resolve_capture_policy([{ id: "a", tier: "cli", reason: "r", patch: { scalars: { auto_scroll: false } } }]);
  equal(unset.auto_scroll, undefined);
  equal(explicit.auto_scroll, false);
  assert(unset.stable_hash() !== explicit.stable_hash());
});

Deno.test("contributor JSON uses the Python escaping and site override contract", () => {
  const id = 'id"with\\slash\nnewline\ttab\rcr é';
  const resolved = resolve_capture_policy([{ id, tier: "cli", reason: "r", patch: {} }]);
  equal(contributors_json(resolved), '[{"id":"id\\"with\\\\slash\\nnewline\\ttab\\rcr é","tier":"cli","hash":"27e475ecb36ec7f985d600103ebb97a3766c7f082b395f6a24388db291f5bdd0"}]');
  equal(exact_site_overrides(), []);
});

Deno.test("page policy folds effective options into the hash with millisecond clamping", () => {
  const base = resolve_for_page("example.com", null, { scroll: true, settle_ms: 1500 });
  const changed = resolve_for_page("example.com", null, { scroll: false, settle_ms: 1234 });
  equal(changed.settle_timeout_ms, 1234);
  equal(changed.auto_scroll, false);
  assert(base.stable_hash() !== changed.stable_hash());
  equal(resolve_for_page("example.com", null, { scroll: true, settle_ms: -1 }).settle_timeout_ms, 0);
});
