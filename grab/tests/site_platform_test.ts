import { detect_platform } from "../src/site/platform.ts";
import { assert, equal } from "./support.ts";

Deno.test("platform detection requires both rendered shell markers", () => {
  equal(detect_platform('<html data-substack-shell="ready"><header></header></html>'), null);
  equal(detect_platform('<html><header class="substack-shell-ready"></header></html>'), null);
  const detected = detect_platform('<html data-substack-shell="ready"><header class="substack-shell-ready"></header></html>');
  assert(detected !== null);
  equal(detected.platform, "substack");
  equal(detected.detector_id, "substack.rendered-shell-markers");
  equal(detected.evidence, "data-substack-shell + substack-shell-ready");
});

Deno.test("platform detection prefers Substack when markup has both platform markers", () => {
  const detected = detect_platform('<html data-substack-shell="ready" data-shopify-shell="ready"><header class="substack-shell-ready"><link href="/shop/theme.css"></header></html>');
  assert(detected !== null);
  equal(detected.platform, "substack");
});

Deno.test("Shopify detection requires the shell and theme stylesheet", () => {
  equal(detect_platform('<html data-shopify-shell="ready"></html>'), null);
  equal(detect_platform('<link href="/shop/theme.css">'), null);
  const detected = detect_platform('<html data-shopify-shell="ready"><link href="/shop/theme.css"></html>');
  assert(detected !== null);
  equal(detected.platform, "shopify");
  equal(detected.detector_id, "shopify.rendered-shell-markers");
  equal(detected.evidence, "data-shopify-shell + /shop/theme.css");
});

Deno.test("generic markup does not select a platform and each detector rejects the other's shell", () => {
  equal(detect_platform("<html><body><main>ordinary article</main></body></html>"), null);
  const substack = '<html data-substack-shell="ready"><header class="substack-shell-ready"></header></html>';
  const shopify = '<html data-shopify-shell="ready"><link href="/shop/theme.css"></html>';
  equal(detect_platform(substack)?.platform, "substack");
  equal(detect_platform(shopify)?.platform, "shopify");
});
