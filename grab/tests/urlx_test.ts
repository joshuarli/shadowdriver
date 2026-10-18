import { Kind, SubdomainsAll, SubdomainsNone, SubdomainsSome, Url, binary_exts, blacklisted_asset, disallowed_page, ext, in_scope, is_shopify_checkout_web, is_tracking_subdomain, key, likely_page, local_path, mime_to_ext, normalize, original_image, parse_seed, same_site, substack_archive_page, traversal_direction, TraversalDirection } from "../src/urlx.ts";
import { assert, equal } from "./support.ts";
import cases from "./fixtures/urlx.json" with { type: "json" };

Deno.test("URL canonicalization and mirror paths match the Python oracle", () => {
  for (const row of cases) {
    const url = normalize(null, row.input, true, true);
    equal({ input: row.input, normalized: url.toString(), key: key(url), page_path: local_path("example.com", url, Kind.PAGE, "_grab"), asset_path: local_path("example.com", url, Kind.ASSET, "_grab") }, row);
  }
});

Deno.test("seed parsing and scope match the Python host policy cases", () => {
  equal(parse_seed("example.com", true, true, false).toString(), "https://example.com/");
  equal(parse_seed("www.foo.example.com", true, true, false).host, "www.foo.example.com");
  const seed = parse_seed("https://example.com", true, true, false);
  assert(same_site(seed, Url.parse("https://foo.example.com/"), new SubdomainsAll()));
  assert(same_site(seed, Url.parse("https://sub.foo.example.com/"), new SubdomainsSome(["foo"])));
  assert(!same_site(seed, Url.parse("https://other.example.com/"), new SubdomainsSome(["foo"])));
  assert(in_scope(seed, Url.parse("https://example.com/catalog/item"), { subdomains: new SubdomainsNone(), scope_prefix: "/catalog", exclude_paths: ["/private"] }));
  assert(!in_scope(seed, Url.parse("https://example.com/private/item"), { subdomains: new SubdomainsNone(), exclude_paths: ["/private"] }));
});

Deno.test("page admission helpers match navigation and exclusion rules", () => {
  assert(disallowed_page(Url.parse("https://shop.example.com/cart")));
  assert(disallowed_page(Url.parse("https://shop.example.com/collections/sort_by-price")));
  assert(!disallowed_page(Url.parse("https://shop.example.com/products/tea")));
  assert(substack_archive_page(Url.parse("https://writer.substack.com/archive/2025")));
  assert(!substack_archive_page(Url.parse("https://example.com/archive")));
  equal(traversal_direction(Url.parse("https://example.com/a"), Url.parse("https://example.com/a/b")), TraversalDirection.DOWN);
  equal(traversal_direction(Url.parse("https://example.com/a/b"), Url.parse("https://example.com/a")), TraversalDirection.UP);
  equal(traversal_direction(Url.parse("https://example.com/a"), Url.parse("https://example.com/a/")), TraversalDirection.SAME);
});

Deno.test("asset helpers cover images, blacklists, and content classification", () => {
  equal(ext(Url.parse("https://example.com/photo.PDF?q=1")), ".PDF");
  assert(!likely_page(Url.parse("https://example.com/photo.pdf")));
  assert(binary_exts().has(".webp"));
  equal(mime_to_ext("image/webp; charset=binary"), ".webp");
  assert(is_tracking_subdomain("track.pixel.example.org"));
  assert(!is_tracking_subdomain("pixelperfect.com"));
  assert(is_shopify_checkout_web(Url.parse("https://shop.example/cdn/shopifycloud/checkout-web/assets/app.js/")));
  assert(blacklisted_asset(Url.parse("https://shop.example/cdn/shopifycloud/checkout-web/assets/app.js")));
});

Deno.test("resized image query stripping matches the Python URL cases", () => {
  equal(original_image(Url.parse("https://example.com/photo.jpg?v=7&width=2400"))?.toString(), "https://example.com/photo.jpg?v=7");
  equal(original_image(Url.parse("https://example.com/photo.jpg?max_width=2400&width=1200&width=2400"))?.toString(), "https://example.com/photo.jpg?max_width=2400");
  equal(original_image(Url.parse("https://example.com/photo.jpg?width")), null);
});

Deno.test("mirror paths preserve page and asset namespace contracts", () => {
  const page = Url.parse("https://example.com/docs/");
  const asset = Url.parse("https://cdn.example.com/css/site.css");
  equal(local_path("example.com", page, Kind.PAGE, "_grab"), "docs/index.html");
  equal(local_path("example.com", asset, Kind.ASSET, "_grab"), "_grab/cdn.example.com/css/site.css");
  equal(key(Url.parse("https://example.com/docs/")), "https://example.com/docs");
});
