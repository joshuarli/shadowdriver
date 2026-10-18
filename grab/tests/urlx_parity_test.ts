import { DEFAULT_RESERVED, PAGE_DISALLOW, Kind, SubdomainsAll, SubdomainsNone, SubdomainsSome, TraversalDirection, Url, UrlxError, binary_exts, blacklisted_asset, canonicalize, dir, disallowed_page, ext, in_scope, is_shopify_checkout_web, is_tracking_subdomain, key, likely_page, local_path, mime_to_ext, normalize, original_image, parse_seed, rel, same_registrable_domain, same_site, substack_archive_page, traversal_direction } from "../src/urlx.ts";
import * as urlx from "../src/urlx.ts";
import type { ScopeConfig } from "../src/urlx.ts";
import { assert, equal } from "./support.ts";

function fails(operation: () => unknown, includes?: string): void {
  try {
    operation();
  } catch (error) {
    assert(error instanceof UrlxError, `expected UrlxError, got ${String(error)}`);
    if (includes !== undefined) assert(error.message.includes(includes), error.message);
    return;
  }
  throw new Error("operation unexpectedly succeeded");
}

Deno.test("test_parse_seed_bare_host, test_parse_seed_full_url, test_parse_seed_strips_www_is_off_by_default_switch", () => {
  const bare = parse_seed("example.com", true, true, false);
  equal([bare.scheme, bare.host, bare.path], ["https", "example.com", "/"]);
  const full = parse_seed("https://example.com/docs", true, true, false);
  equal([full.scheme, full.path], ["https", "/docs"]);
});

Deno.test("test_strip_www_only_when_it_is_the_sole_subdomain", () => {
  equal(parse_seed("www.example.com", true, true, false).host, "example.com");
  equal(parse_seed("www.foo.example.com", true, true, false).host, "www.foo.example.com");
});

Deno.test("test_parse_seed_empty and test_parse_seed_rejects_relative_and_invalid", () => {
  for (const input of ["", "   ", "https:example.com", "ex ample.com"]) {
    fails(() => parse_seed(input, true, true, false));
  }
});

Deno.test("test_hosts_are_processed_the_way_the_url_crate_processes_them", () => {
  const rows: [string, string][] = [
    ["faß.de", "xn--fa-hia.de"], ["ẞ.de", "xn--zca.de"], ["☃.example", "xn--n3h.example"],
    ["☃_☃.com", "xn--_-0xpb.com"], ["bücher.de", "xn--bcher-kva.de"], ["例え.テスト", "xn--r8jz45g.xn--zckzah"],
    ["é.com", "xn--9ca.com"], ["ＡＢＣ.com", "abc.com"], ["ⅷ.com", "viii.com"], ["①.com", "1.com"],
    ["a­b.com", "ab.com"], ["a​b.com", "ab.com"], ["a。b", "a.b"], ["ex%61mple.com", "example.com"],
    ["%c3%9f.de", "xn--zca.de"], ["127.1", "127.0.0.1"], ["0x7f.0.0.1", "127.0.0.1"],
    ["0177.1", "127.0.0.1"], ["2130706433", "127.0.0.1"], ["a_b.example", "a_b.example"],
    ['a"b.com', 'a"b.com'], ["a{b.com", "a{b.com"], ["xn--n3h.com", "xn--n3h.com"],
  ];
  for (const [host, expected] of rows) equal(Url.parse(`http://${host}/`).host, expected);
});

Deno.test("test_hosts_the_url_crate_rejects_are_rejected", () => {
  for (const host of [
    "1.2.3.4.5", "256.1.1.1", "09.1.1.1", "0x100000000", "a%20b.com", "a%2fb.com", "%ff.com", "xn--", "xn--a",
    "☃‍☃.com", "aא.com", "́a.com", "�.com", "a^b.com", "a|b.com", "a<b.com",
  ]) fails(() => Url.parse(`http://${host}/`));
});

Deno.test("test_a_numeric_host_is_in_scope_for_its_canonical_spelling", () => {
  const seed = parse_seed("http://127.0.0.1/", true, true, false);
  assert(same_site(seed, Url.parse("http://127.1/"), new SubdomainsAll()));
});

Deno.test("test_canonical_lowercases and test_canonical_strips_fragment and test_canonical_strips_default_port", () => {
  const url = parse_seed("HTTPS://Example.COM/Path#section", true, true, false);
  equal([url.scheme, url.host, url.path, url.fragment, url.port], ["https", "example.com", "/Path", null, null]);
  equal(parse_seed("https://example.com:443/foo", true, true, false).port, null);
});

Deno.test("test_normalize_rejects_javascript and test_normalize_rejects_fragment_only", () => {
  const base = parse_seed("https://example.com", true, true, false);
  fails(() => normalize(base, "javascript:void(0)", true, true), "non-crawlable scheme");
  fails(() => normalize(base, "#top", true, true), "fragment-only");
});

Deno.test("test_normalize_rejects_a_scheme_split_by_a_tab_or_newline", () => {
  const base = parse_seed("https://example.com/a/b/c.html", true, true, false);
  for (const ref of ["java\tscript:alert(1)", "java\nscript:alert(1)", "java\rscript:x"]) {
    fails(() => normalize(base, ref, true, true), "non-crawlable scheme");
  }
});

Deno.test("test_a_special_scheme_without_slashes_is_relative_to_the_base", () => {
  const base = parse_seed("https://example.com/a/b/c.html", true, true, false);
  equal(normalize(base, "https:/about", true, true).toString(), "https://example.com/about");
  equal(normalize(base, "https:a/b", true, true).toString(), "https://example.com/a/b/a/b");
  equal(normalize(base, "https:?q=1", true, true).toString(), "https://example.com/a/b/c.html?q=1");
  equal(normalize(base, "http://other.com/x", true, true).toString(), "http://other.com/x");
  equal(normalize(base, "https://other.com/x", true, true).toString(), "https://other.com/x");
});

Deno.test("test_a_backslash_is_a_separator_before_the_query_only and test_backslashes_are_slashes_for_special_schemes", () => {
  const base = parse_seed("https://example.com/a/b/c.html", true, true, false);
  equal(normalize(base, "https://example.com/dir\\sub?x=1", true, true).toString(), "https://example.com/dir/sub?x=1");
  equal(normalize(base, "https://example.com/p.html?q=a\\b", true, true).toString(), "https://example.com/p.html?q=a%5Cb");
  equal(Url.parse("https:\\example.com\\x").toString(), "https://example.com/x");
  equal(Url.parse("https:\\\\example.com\\x").toString(), "https://example.com/x");
});

Deno.test("test_same_site_exact, test_same_site_different, test_same_site_subdomain_allowed, test_same_site_subdomain_denied, test_same_site_subdomain_some, test_same_site_subdomain_never_goes_up, test_same_site_some_with_empty_prefix_list_is_exact_host", () => {
  const seed = parse_seed("https://example.com", true, true, false);
  const exact = Url.parse("https://example.com/foo");
  const other = Url.parse("https://other.com");
  const sub = Url.parse("https://sub.example.com");
  assert(same_site(seed, exact, new SubdomainsNone()));
  assert(same_site(seed, exact, new SubdomainsAll()));
  assert(!same_site(seed, other, new SubdomainsNone()));
  assert(!same_site(seed, other, new SubdomainsAll()));
  assert(same_site(seed, sub, new SubdomainsAll()));
  assert(!same_site(seed, sub, new SubdomainsNone()));
  for (const host of ["foo.example.com", "bar.example.com", "sub.foo.example.com"]) assert(same_site(seed, Url.parse(`https://${host}/`), new SubdomainsSome(["foo", "bar"])));
  assert(!same_site(seed, Url.parse("https://other.example.com/"), new SubdomainsSome(["foo", "bar"])));
  const subSeed = parse_seed("https://library.example.com", true, true, false);
  assert(!same_site(subSeed, Url.parse("https://example.com"), new SubdomainsAll()));
  assert(!same_site(subSeed, Url.parse("https://blog.example.com"), new SubdomainsAll()));
  assert(same_site(subSeed, Url.parse("https://sub.library.example.com"), new SubdomainsAll()));
  assert(same_site(seed, seed, new SubdomainsSome([])));
  assert(!same_site(seed, sub, new SubdomainsSome([])));
});

Deno.test("test_ext, test_ext_none, test_ext_preserves_case_and_uses_last_segment, test_likely_page_html, test_likely_page_pdf, test_likely_page_lowercases_the_extension, test_binary_exts_contains_the_download_extensions", () => {
  equal(ext(Url.parse("https://example.com/file.pdf?v=2")), ".pdf");
  equal(ext(Url.parse("https://example.com/file")), "");
  equal(ext(Url.parse("https://example.com/a.PDF")), ".PDF");
  equal(ext(Url.parse("https://example.com/a.b/file")), "");
  equal(ext(Url.parse("https://example.com/a.b/file.")), ".");
  equal(ext(Url.parse("https://example.com/dir/")), "");
  assert(likely_page(Url.parse("https://example.com/page")));
  assert(!likely_page(Url.parse("https://example.com/doc.PDF")));
  assert(likely_page(Url.parse("https://example.com/page.HTML")));
  assert([".pdf", ".zip", ".css", ".js", ".png", ".woff2"].every((suffix) => binary_exts().has(suffix)));
  assert(!binary_exts().has(".html"));
});

Deno.test("test_original_image, test_original_image_matches_only_width_key, test_original_image_handles_semicolon_query_separator, test_original_image_ignores_a_bare_width_word, test_extended_original_image_keeps_other_parameters", () => {
  const transformed = Url.parse("https://example.com/cdn/shop/files/photo.jpg?v=7&width=2400");
  equal(original_image(transformed)?.toString(), "https://example.com/cdn/shop/files/photo.jpg?v=7");
  equal(original_image(Url.parse("https://images.example.net/render/photo?width=2400&quality=80"))?.toString(), "https://images.example.net/render/photo?quality=80");
  equal(original_image(Url.parse("https://example.com/cdn/shop/files/photo.jpg?v=7")), null);
  equal(original_image(Url.parse("https://images.example.net/photo.jpg?max_width=2400&width=1200&width=2400"))?.toString(), "https://images.example.net/photo.jpg?max_width=2400");
  equal(original_image(Url.parse("https://shop.example/cdn/photo.jpg?amp;width=500&v=7"))?.toString(), "https://shop.example/cdn/photo.jpg?amp&v=7");
  for (const query of ["width", "width&a=1"]) equal(original_image(Url.parse(`https://images.example.net/photo.jpg?${query}`)), null);
  equal(original_image(Url.parse("https://images.example.net/photo.jpg?a=1&width&width=2&b=3"))?.toString(), "https://images.example.net/photo.jpg?a=1&width&b=3");
  equal(original_image(Url.parse("https://images.example.net/photo.jpg?w=1&width=2&v=3&width=4"))?.toString(), "https://images.example.net/photo.jpg?w=1&v=3");
});

Deno.test("test_local_path_page_root, test_local_path_page_slash_page, test_local_path_page_index_collapse, test_local_path_page_with_query, test_local_path_of_a_trailing_dot_segment_is_the_parent_directory, test_local_path_page_uses_host_directory_for_other_hosts, test_local_path_collapses_index_htm", () => {
  const page = (url: string, host = "example.com") => local_path(host, Url.parse(url), Kind.PAGE, "_grab");
  equal(page("https://example.com/"), "index.html");
  equal(page("https://example.com/about"), "about/index.html");
  equal(page("https://example.com/docs/index.html"), "docs/index.html");
  assert(page("https://example.com/page?q=1").startsWith("page/index__q-"));
  assert(page("https://example.com/page?q=1").endsWith(".html"));
  equal(page("https://example.com/a/b/.."), "a/index.html");
  equal(page("https://example.com/a/."), "a/index.html");
  equal(page("https://example.com/a/b/../"), "a/index.html");
  equal(page("https://other.com/about"), "other.com/about/index.html");
  equal(page("https://example.com/docs/index.htm"), "docs/index.html");
  equal(page("https://example.com/index.html"), "index.html");
  equal(page("https://example.com/about", "Example.COM"), "about/index.html");
});

Deno.test("test_local_path_asset, test_local_path_asset_truncates_long_name, test_truncate_name_keeps_the_result_within_name_max_for_long_extensions, test_local_path_asset_directory_and_index, test_local_path_falls_back_to_default_reserved_and_ignores_host_case", () => {
  equal(local_path("example.com", Url.parse("https://example.com/css/site.css"), Kind.ASSET, "_grab"), "_grab/example.com/css/site.css");
  const stem = "x".repeat(600);
  const jpg = local_path("ex.com", Url.parse(`https://ex.com/p/${stem}.jpg`), Kind.ASSET, "_grab").split("/").at(-1)!;
  const png = local_path("ex.com", Url.parse(`https://ex.com/p/${stem}.png`), Kind.ASSET, "_grab").split("/").at(-1)!;
  assert(new TextEncoder().encode(jpg).length <= 255);
  assert(new TextEncoder().encode(png).length <= 255);
  assert(jpg.endsWith(".jpg") && png.endsWith(".png") && jpg.includes("__t-") && png.includes("__t-") && jpg !== png);
  equal(local_path("ex.com", Url.parse("https://ex.com/p/short.jpg"), Kind.ASSET, "_grab"), "_grab/ex.com/p/short.jpg");
  equal(local_path("example.com", Url.parse("https://example.com/"), Kind.ASSET, "_grab"), "_grab/example.com/index");
  equal(local_path("example.com", Url.parse("https://example.com/img/"), Kind.ASSET, "_grab"), "_grab/example.com/img/index");
  equal(local_path("example.com", Url.parse("https://cdn.example.com/x.js"), Kind.ASSET, "_grab"), "_grab/cdn.example.com/x.js");
  equal(local_path("example.com", Url.parse("https://example.com/css/site.css"), Kind.ASSET, ""), `${DEFAULT_RESERVED}/example.com/css/site.css`);
  const longExtension = local_path("ex.com", Url.parse(`https://ex.com/p/${"x".repeat(10)}.${"y".repeat(300)}`), Kind.ASSET, "_grab").split("/").at(-1)!;
  assert(/^x{10}__t-[0-9a-f]{8}$/.test(longExtension), longExtension);
});

Deno.test("test_rel_same_dir, test_rel_parent, test_rel_self, test_rel_percent_encoded_path_survives_http_decode, test_encode_path_segment_fast_path, test_encode_path_segment_encodes_non_pchar, test_rel_preserves_dot_dot_segments, test_percent_decode_str_matches_srv_behavior, test_dir_with_path, test_dir_no_slash, test_rel_encodes_each_path_segment, test_rel_normalizes_redundant_slashes", () => {
  equal(rel("about", "about/team/index.html"), "team/index.html");
  equal(rel("docs/api", "index.html"), "../../index.html");
  equal(rel("", "index.html"), "index.html");
  equal(rel("a/b/c", "index.html"), "../../../index.html");
  equal(rel("", "a/b/c"), "a/b/c");
  for (const segment of ["index.html", "site.css", "logo-v2.png", "filters:no_upscale()", "6Pp-2gaSW03JFtDqfm9lRnKj7w0=", "..", ".", "_grab", "2026", "fonts.over-blog.com", "image.canalblog.com", "cdnjs.cloudflare.com", "hello_world~", "a!b$c&d'e(f)g*h+i,j;k=l:m@n"]) {
    equal(rel("x", `x/${segment}`), segment);
  }
  equal(rel("x", "a b/c.html"), "../a%20b/c.html");
  equal(rel("a b", "a b/c.html"), "c.html");
  equal(rel("docs", "docs"), ".");
  equal(rel("a//b", "a/b/c.html"), "c.html");
  equal(rel("/docs/", "/docs/api/index.html"), "api/index.html");
  equal(dir("foo/bar/baz.html"), "foo/bar");
  equal(dir("index.html"), "");
  const actual = rel("2026/06/plate-transitional-period-mid-17th-century.html", "_grab/image.canalblog.com/6Pp-2gaSW03JFtDqfm9lRnKj7w0=/filters:no_upscale()/image%2F1371349%2F20260619%2Fob_e149f6_19080.jpg");
  assert(actual.includes("%252F") && !actual.includes("%2F"));
  equal(percentDecodeStr(actual), "../../../_grab/image.canalblog.com/6Pp-2gaSW03JFtDqfm9lRnKj7w0=/filters:no_upscale()/image%2F1371349%2F20260619%2Fob_e149f6_19080.jpg");
  equal(rel("x", "tab\there/café"), "../tab%09here/caf%C3%A9");
  equal(percentDecodeStr("hello"), "hello");
  equal(percentDecodeStr("hello%20world"), "hello world");
  equal(percentDecodeStr("a%2Fb"), "a/b");
  equal(percentDecodeStr("a%252Fb"), "a%2Fb");
  equal(percentDecodeStr("100%"), "100%");
  equal(percentDecodeStr("%ZZ"), "%ZZ");
  equal(percentDecodeStr("%0"), "%0");
});

function percentDecodeStr(value: string): string {
  const bytes = new TextEncoder().encode(value);
  const output: number[] = [];
  for (let index = 0; index < bytes.length;) {
    if (bytes[index] === 0x25 && index + 2 < bytes.length) {
      const high = hexValue(bytes[index + 1]!);
      const low = hexValue(bytes[index + 2]!);
      if (high !== null && low !== null) {
        output.push((high << 4) | low);
        index += 3;
        continue;
      }
    }
    output.push(bytes[index]!);
    index++;
  }
  return new TextDecoder().decode(new Uint8Array(output));
}

function hexValue(byte: number): number | null {
  if (byte >= 0x30 && byte <= 0x39) return byte - 0x30;
  if (byte >= 0x61 && byte <= 0x66) return byte - 0x61 + 10;
  if (byte >= 0x41 && byte <= 0x46) return byte - 0x41 + 10;
  return null;
}

Deno.test("test_apply_query_preserves_extension, test_apply_query_appends_when_there_is_no_extension", () => {
  const logo = local_path("example.com", Url.parse("https://example.com/logo.png?v=3"), Kind.ASSET, "_grab").split("/").at(-1)!;
  assert(logo.startsWith("logo__q-") && logo.endsWith(".png"));
  const noExtension = local_path("example.com", Url.parse("https://example.com/thing?v=1"), Kind.ASSET, "_grab").split("/").at(-1)!;
  assert(noExtension.startsWith("thing__q-") && !noExtension.includes("."));
  equal(local_path("example.com", Url.parse("https://example.com/thing"), Kind.ASSET, "_grab").split("/").at(-1), "thing");
});

Deno.test("test_safe_raw_query_preserves_escapes, test_safe_raw_query_encodes_spaces, test_safe_raw_query_encodes_stray_percent_and_preserves_hex_case, test_query_is_percent_encoded_but_keeps_sub_delimiters", () => {
  equal(parse_seed("https://example.com/p?q=hello%20world", false, false, false).query, "q=hello%20world");
  equal(parse_seed("https://example.com/p?q=hello world", false, false, false).query, "q=hello%20world");
  equal(parse_seed("https://example.com/p?a%zz=1&x=100%", false, false, false).query, "a%25zz=1&x=100%25");
  equal(parse_seed("https://example.com/p?q=%2f%2F", false, false, false).query, "q=%2f%2F");
  equal(parse_seed("https://example.com/p?q=a b&r=x/y?z", true, false, false).query, "q=a%20b&r=x/y?z");
});

Deno.test("test_disallowed_page, test_extended_page_disallow_patterns_still_hold, test_page_disallow_table_is_the_rust_table", () => {
  for (const path of ["/cart", "/cart/", "/checkout", "/CHECKOUT", "/login", "/signin", "/signup", "/register", "/account", "/accounts", "/wishlist", "/search", "/basket", "/cdn-cgi/l/email-protection", "/cartography", "/admin", "/admin/settings", "/shop/admin", "/orders", "/orders/123", "/services", "/services/login_with_shop", "/checkouts", "/checkouts/abc", "/recommendations/products", "/shop/recommendations/products", "/sf_foo", "/sf_redirect", "/collections/mens-sort_by-price", "/shop/collections/mens-sort_by-asc", "/collections/mens+accessories", "/shop/collections/mens+accessories", "/blogs/2024+page=2", "/shop/blogs/2024+page=2", "/products/cart", "/shop/checkout", "/my/account", "/store/accounts", "/store/services", "/api/orders", "/web-pixels@6392291bw48edd0b4/sandbox/modern/products/pebble-lamp-vi", "/shop/web-pixels@abc123/sandbox.js", "/customer_authentication", "/customer_authentication/redirect", "/shop/customer_authentication"]) {
    assert(disallowed_page(Url.parse(`https://example.com${path}`)), path);
  }
  for (const path of ["/about", "/products/sword", "/", "/sword", "/product", "/collections/mens", "/shop/collections/mens", "/blogs/2024", "/not-customer_authentication", "/notadmin"]) {
    assert(!disallowed_page(Url.parse(`https://example.com${path}`)), path);
  }
  equal(PAGE_DISALLOW.length, 45);
  equal(PAGE_DISALLOW[0], "/admin");
  equal(PAGE_DISALLOW.at(-1), "/*/cdn-cgi");
});

Deno.test("test_substack_archive_page, test_is_tracking_subdomain", () => {
  for (const path of ["/archive", "/archive/", "/archive/2024"]) assert(substack_archive_page(Url.parse(`https://example.substack.com${path}`)));
  for (const path of ["/p/some-article", "/archival", "/archive-category"]) assert(!substack_archive_page(Url.parse(`https://example.substack.com${path}`)));
  assert(!substack_archive_page(Url.parse("https://example.com/archive")));
  for (const host of ["pixel.wp.com", "pixel.facebook.com", "PIXEL.example.com", "track.pixel.example.org"]) assert(is_tracking_subdomain(host));
  for (const host of ["example.com", "pixelperfect.com", "pixelated.co.uk", ""]) assert(!is_tracking_subdomain(host));
});

Deno.test("test_blacklisted_asset, test_blacklisted_asset_cdn_fragments, test_is_cdn_param_segment, test_is_cdn_param_segment_matches_rust_empty_remainder_rule, test_is_shopify_checkout_web_ignores_trailing_slashes", () => {
  for (const url of ["https://example.com/favicon.ico", "https://example.com/favicon.ico?v=2", "https://example.com/images/favicon.ico", "https://shop.example/cdn/shopifycloud/checkout-web/assets/app.css", "https://shop.example/cdn/shopifycloud/checkout-web/app.js", "https://example.com/web-pixels@6392291bw48edd0b4/sandbox/modern/products/pebble-lamp-vi", "https://example.com/shop/web-pixels@abc123/sandbox.js"]) assert(blacklisted_asset(Url.parse(url)), url);
  for (const url of ["https://example.com/logo.png", "https://example.com/", "https://shop.example/cdn/shopifycloud/checkout-web-extra/app.js"]) assert(!blacklisted_asset(Url.parse(url)), url);
  assert(is_shopify_checkout_web(Url.parse("https://shop.example/cdn/shopifycloud/checkout-web/")));
  assert(!is_shopify_checkout_web(Url.parse("https://shop.example/cdn/shopifycloud/checkout-website/")));
  const positive = ["w_424", "w_1360", "h_96", "c_limit", "c_fill", "f_auto", "f_webp", "q_auto:good", "q_auto:best", "fl_progressive:steep", "$s_!PB_O!", "$s_!abc123!", "w_", "h_", "w_424,c_limit,f_webp"];
  for (const segment of positive) assert(blacklisted_asset(Url.parse(`https://wineterroirs.substack.com/${segment}`)), segment);
  for (const segment of ["index.html", "logo.png", "p", "some-article", "", "c_", "f_", "q_", "fl_", "w_424,index.html"]) {
    assert(!blacklisted_asset(Url.parse(`https://wineterroirs.substack.com/${segment}`)), segment);
  }
  assert(!blacklisted_asset(Url.parse("https://substackcdn.com/image/fetch/w_1456,c_limit,f_webp,q_auto:good,fl_progressive:steep/https%3A%2F%2Fsubstack-post-media.s3.amazonaws.com%2Fpublic%2Fimages%2FUUID_DIM.jpeg")));
  assert(blacklisted_asset(Url.parse("https://substackcdn.com/image/fetch/$s_!PB_O!")));
  assert(blacklisted_asset(Url.parse("https://wineterroirs.substack.com/w_424,c_limit,f_webp,q_auto:good,fl_progressive:steep/https%3A%2F%2Fsubstack-post-media.s3.amazonaws.com%2Fpublic%2Fimages%2FUUID_DIM.jpeg")));
});

Deno.test("test_canonical_substack_cdn_dedup", () => {
  const source = "https%3A%2F%2Fsubstack-post-media.s3.amazonaws.com%2Fpublic%2Fimages%2FUUID_DIM.jpeg";
  const a = canonicalize(Url.parse(`https://substackcdn.com/image/fetch/w_1456,c_limit,f_webp,q_auto:good,fl_progressive:steep/${source}`), true, true);
  const b = canonicalize(Url.parse(`https://substackcdn.com/image/fetch/f_auto,q_auto:good,fl_progressive:steep/${source}`), true, true);
  equal(a.toString(), b.toString());
  assert(a.toString().includes("substackcdn.com/image/fetch/") && a.toString().includes("substack-post-media.s3.amazonaws.com"));
  equal(canonicalize(Url.parse("https://example.com/images/photo.jpg"), true, true).toString(), "https://example.com/images/photo.jpg");
});

Deno.test("test_key_strips_trailing_slash, test_key_preserves_root_slash, test_key_preserves_no_path_slash, test_key_strips_trailing_slash_with_query, test_key_keeps_root_query_and_single_char_paths", () => {
  equal(key(Url.parse("https://example.com/page")), key(Url.parse("https://example.com/page/")));
  equal(key(Url.parse("https://example.com/page")), "https://example.com/page");
  equal(key(Url.parse("https://example.com/")), "https://example.com/");
  equal(key(Url.parse("https://example.com")).toString(), "https://example.com/");
  equal(key(Url.parse("https://example.com/page/?q=1")), key(Url.parse("https://example.com/page?q=1")));
  assert(key(Url.parse("https://example.com/page/?q=1")).includes("page?q=1"));
  assert(!key(Url.parse("https://example.com/page/?q=1")).includes("/?"));
  equal(key(Url.parse("https://example.com/?q=1")), "https://example.com/?q=1");
  equal(key(Url.parse("https://example.com/a")), "https://example.com/a");
});

Deno.test("test_parse_seed_honours_http_only and test_parse_seed_strips_www_is_off_by_default_switch", () => {
  equal(parse_seed("example.com", true, true, true).scheme, "http");
  equal(parse_seed("http://example.com", true, true, true).scheme, "http");
  equal(parse_seed("https://example.com", true, true, true).scheme, "https");
  equal(parse_seed("www.example.com", true, false, false).host, "www.example.com");
});

Deno.test("test_url_parse_rejects_relative and test_url_round_trips_canonical_forms", () => {
  fails(() => Url.parse("page.html"));
  fails(() => Url.parse("//example.com/page"));
  for (const text of ["https://example.com/", "https://example.com/docs", "https://example.com:8443/x", "http://example.com/x?y=1#z", "https://sub.example.com/a/b/?c=1"]) equal(Url.parse(text).toString(), text);
});

Deno.test("test_default_ports_are_dropped_for_scheme", () => {
  equal(Url.parse("http://example.com:80/x").port, null);
  equal(Url.parse("https://example.com:443/x").port, null);
  equal(Url.parse("https://example.com:8443/x").port, 8443);
  equal(Url.parse("http://example.com:443/x").port, 443);
});

Deno.test("test_userinfo_keeps_only_the_separator_colon_literal", () => {
  equal(Url.parse("https://user:pass@example.com/x").toString(), "https://user:pass@example.com/x");
  equal(Url.parse("https://user:p:a@example.com/x").toString(), "https://user:p%3Aa@example.com/x");
  equal(Url.parse("https://user:pass@example.com/x").userinfo, "user:pass");
  equal([Url.parse("https://user:pass@example.com:8443/x").host, Url.parse("https://user:pass@example.com:8443/x").port], ["example.com", 8443]);
});

Deno.test("test_empty_userinfo_disappears_from_the_url and test_only_the_last_at_sign_starts_the_userinfo", () => {
  for (const text of ["https://@example.com/x", "https://:@example.com/x"]) {
    equal(Url.parse(text).toString(), "https://example.com/x");
    equal(Url.parse(text).userinfo, null);
  }
  equal(Url.parse("https://:p@example.com/x").toString(), "https://:p@example.com/x");
  equal(Url.parse("https://u:@example.com/x").toString(), "https://u@example.com/x");
  equal(Url.parse("https://u@v@example.com/x").toString(), "https://u%40v@example.com/x");
  equal(Url.parse("https://us er@example.com/x").userinfo, "us%20er");
  equal(Url.parse("https://u%3Ap@example.com/x").userinfo, "u%3Ap");
});

Deno.test("test_file_urls_allow_an_empty_host", () => {
  equal(Url.parse("file:///etc/passwd").toString(), "file:///etc/passwd");
  equal([Url.parse("file:///etc/passwd").host, Url.parse("file:///etc/passwd").path], [null, "/etc/passwd"]);
  for (const text of ["file://localhost/etc/passwd", "file://LOCALHOST/x"]) equal(Url.parse(text).toString(), text.includes("localhost/etc") ? "file:///etc/passwd" : "file:///x");
  equal(Url.parse("file:/etc/passwd").toString(), "file:///etc/passwd");
  equal(Url.parse("file:etc/passwd").toString(), "file:///etc/passwd");
  equal(Url.parse("file://host/x").toString(), "file://host/x");
  equal([Url.parse("file://host/x").host, Url.parse("file://host/x").port], ["host", null]);
});

Deno.test("test_file_urls_are_not_seeds_or_crawl_targets, test_http_urls_still_require_a_host", () => {
  fails(() => parse_seed("file:///etc/passwd", true, true, false), "no host");
  fails(() => normalize(null, "file:///etc/passwd", true, true), "non-http scheme");
  equal(Url.parse("https:///x").toString(), "https://x/");
  fails(() => Url.parse("https://@/x"), "empty host");
  fails(() => Url.parse("https://:8080/x"), "empty host");
  fails(() => normalize(null, "ws://example.com/x", true, true), "non-http scheme");
});

Deno.test("test_input_whitespace_is_preprocessed_like_the_whatwg_parser", () => {
  for (const whitespace of ["\t", "\n", "\r"]) {
    equal(Url.parse(`https://example.com/a${whitespace}b`).toString(), "https://example.com/ab");
    equal(Url.parse(`https://example.com/x?a${whitespace}b=1#c${whitespace}d`).toString(), "https://example.com/x?ab=1#cd");
  }
  equal(Url.parse("https://exa\tmple.com/x").toString(), "https://example.com/x");
  equal(Url.parse(" \x00https://example.com/x\n").toString(), "https://example.com/x");
  equal(Url.parse("https://example.com/a b").toString(), "https://example.com/a%20b");
});

Deno.test("test_path_dot_segments_are_resolved_at_parse_time, test_dot_segment_ending_the_path_keeps_its_trailing_slash", () => {
  equal(Url.parse("https://example.com/a/b/../c").path, "/a/c");
  equal(Url.parse("https://example.com/a/./b").path, "/a/b");
  equal(Url.parse("https://example.com/a/b/../").path, "/a/");
  equal(Url.parse("https://example.com/../../x").path, "/x");
  equal(Url.parse("https://example.com/a/%2e%2e/b").path, "/b");
  const paths: [string, string][] = [["https://example.com/a/b/..", "/a/"], ["https://example.com/a/.", "/a/"], ["https://example.com/a/..", "/"], ["https://example.com/..", "/"], ["https://example.com/a/%2e%2e", "/"]];
  for (const [text, expected] of paths) {
    equal(Url.parse(text).path, expected);
  }
  equal(Url.parse("https://example.com/a/.").path, Url.parse("https://example.com/a/./").path);
});

Deno.test("test_path_bytes_are_percent_encoded", () => {
  equal(Url.parse("https://example.com/a b/c").path, "/a%20b/c");
  equal(Url.parse("https://example.com/café").path, "/caf%C3%A9");
  equal(Url.parse("https://example.com/image%2F1371349").path, "/image%2F1371349");
});

Deno.test("test_canonical_cleans_redundant_path_slashes_and_segments, test_canonical_preserves_meaningful_trailing_slash, test_canonical_drops_empty_query_but_keeps_content, test_query_parameters_are_sorted_by_key_when_enabled, test_query_sort_is_stable_for_duplicate_keys, test_query_sort_treats_bare_pairs_as_keys", () => {
  equal(parse_seed("https://example.com//a//b/./c/../", true, true, false).path, "/a/b/");
  equal(parse_seed("https://example.com/docs/", true, true, false).path, "/docs/");
  equal(parse_seed("https://example.com/docs", true, true, false).path, "/docs");
  equal(parse_seed("https://example.com/p?", true, true, false).query, null);
  equal(parse_seed("https://example.com/p?a=1", true, true, false).query, "a=1");
  equal(parse_seed("https://example.com/p?b=2&a=1", true, true, false).query, "a=1&b=2");
  equal(parse_seed("https://example.com/p?b=2&a=1", false, true, false).query, "b=2&a=1");
  equal(parse_seed("https://example.com/p?b=2&a=1&b=1", true, true, false).query, "a=1&b=2&b=1");
  equal(parse_seed("https://example.com/p?b&a=1", true, true, false).query, "a=1&b");
});

Deno.test("test_normalize_absolute_url, test_normalize_relative_reference, test_normalize_uppercase_absolute_reference, test_normalize_without_base_rejects_relative, test_normalize_rejects_empty_whitespace_and_other_schemes, test_normalize_drops_reference_fragment", () => {
  const base = parse_seed("https://example.com/docs/", true, true, false);
  equal(normalize(base, "page.html", true, true).toString(), "https://example.com/docs/page.html");
  equal(normalize(base, "../x", true, true).toString(), "https://example.com/x");
  equal(normalize(base, "/root", true, true).toString(), "https://example.com/root");
  equal(normalize(base, "//other.com/p", true, true).toString(), "https://other.com/p");
  equal(normalize(base, "?q=2", true, true).toString(), "https://example.com/docs/?q=2");
  const upper = normalize(base, "HTTPS://EXAMPLE.COM/Path", true, true);
  equal([upper.scheme, upper.host, upper.path], ["https", "example.com", "/Path"]);
  fails(() => normalize(null, "/page", true, true));
  fails(() => normalize(base, "   ", true, true));
  fails(() => normalize(base, "ftp://example.com/x", true, true), "non-crawlable scheme");
  fails(() => normalize(base, "ws://example.com/x", true, true), "non-http scheme");
  equal(normalize(base, "https://other.com/page#section", true, true).fragment, null);
});

Deno.test("test_same_registrable_domain_is_exact_host_match, test_traversal_direction", () => {
  const seed = parse_seed("https://example.com", true, true, false);
  assert(same_registrable_domain(seed, parse_seed("https://example.com/x", true, true, false)));
  assert(!same_registrable_domain(seed, parse_seed("https://cdn.example.com/x", true, true, false)));
  const at = (path: string) => Url.parse(`https://example.com${path}`);
  for (const path of ["/a/b/c", "/a/b/c/d"]) equal(traversal_direction(at("/a/b/"), at(path)), TraversalDirection.DOWN);
  const directions: [string, string, TraversalDirection][] = [["/a/b/", "/a/b", TraversalDirection.SAME], ["/a/b", "/a/b", TraversalDirection.SAME], ["/a/b/", "/a", TraversalDirection.UP], ["/a/b/", "/x", TraversalDirection.UP], ["/", "/x", TraversalDirection.DOWN], ["/", "/", TraversalDirection.SAME]];
  for (const [from, to, expected] of directions) {
    equal(traversal_direction(at(from), at(to)), expected);
  }
});

Deno.test("test_in_scope_applies_prefix_and_excludes", () => {
  const seed = parse_seed("https://example.com", true, true, false);
  const cfg = { subdomains: new SubdomainsAll(), scope_prefix: "/docs", exclude_paths: ["/private"] };
  assert(in_scope(seed, Url.parse("https://example.com/docs/a"), cfg));
  assert(!in_scope(seed, Url.parse("https://example.com/blog"), cfg));
  assert(!in_scope(seed, Url.parse("https://example.com/docs/private/x"), cfg));
  assert(!in_scope(seed, Url.parse("https://other.com/docs/a"), cfg));
  assert(in_scope(seed, Url.parse("https://example.com/docs/a"), { subdomains: new SubdomainsNone(), scope_prefix: "", exclude_paths: [""] }));
});

Deno.test("test_mime_to_ext and test_python_attributes_mirror_rust_accessors", () => {
  const types: [string, string][] = [["image/png", ".png"], ["text/html; charset=utf-8", ".html"], ["  application/json  ", ".json"], ["font/woff2", ".woff2"]];
  for (const [mime, extension] of types) equal(mime_to_ext(mime), extension);
  equal(mime_to_ext("application/octet-stream"), null);
  equal(mime_to_ext("IMAGE/PNG"), null);
});

Deno.test("test_idna_host_is_punycoded and URL accessor values", () => {
  const url = Url.parse("https://münchen.de/straße");
  equal([url.host, url.path], ["xn--mnchen-3ya.de", "/stra%C3%9Fe"]);
  const parsed = parse_seed("https://example.com:8443/a?b=1#c", true, true, false);
  equal([parsed.scheme, parsed.host, parsed.port, parsed.path, parsed.query, parsed.fragment], ["https", "example.com", 8443, "/a", "b=1", null]);
});

Deno.test("test_extended_page_disallow_patterns_still_hold", () => {
  assert(!disallowed_page(Url.parse("https://example.com/notadmin")));
  assert(!disallowed_page(Url.parse("https://example.com/blogs")));
  assert(!disallowed_page(Url.parse("https://example.com/collections/")));
  assert(!disallowed_page(Url.parse("https://example.com/x/logo.png")));
  assert(disallowed_page(Url.parse("https://example.com/x/cart")));
  assert(disallowed_page(Url.parse("https://example.com/x/cart1")));
});

Deno.test("test_same_site_some_with_empty_prefix_list_is_exact_host and local path helpers", () => {
  const seed = parse_seed("https://example.com", true, true, false);
  assert(same_site(seed, seed, new SubdomainsSome([])));
  assert(!same_site(seed, Url.parse("https://foo.example.com"), new SubdomainsSome([])));
  equal(local_path("example.com", Url.parse("https://example.com/docs/index.html"), Kind.PAGE, "_grab"), "docs/index.html");
  equal(local_path("example.com", Url.parse("https://example.com/docs/index.htm"), Kind.PAGE, "_grab"), "docs/index.html");
});

Deno.test("test_public_surface_is_the_ported_pub_surface", () => {
  const expected = ["DEFAULT_RESERVED", "Kind", "PAGE_DISALLOW", "SubdomainsAll", "SubdomainsNone", "SubdomainsSome", "TraversalDirection", "Url", "UrlxError", "binary_exts", "blacklisted_asset", "canonicalize", "dir", "disallowed_page", "ext", "in_scope", "is_shopify_checkout_web", "is_tracking_subdomain", "key", "likely_page", "local_path", "mime_to_ext", "normalize", "original_image", "parse_seed", "rel", "same_registrable_domain", "same_site", "substack_archive_page", "traversal_direction"];
  equal(Object.keys(urlx).sort(), expected.sort());
  assert(Object.keys(urlx).every((name) => !name.startsWith("_")));
  const config: ScopeConfig = { subdomains: new SubdomainsNone(), scope_prefix: "", exclude_paths: [] };
  assert(in_scope(parse_seed("https://example.com", true, true, false), Url.parse("https://example.com"), config));
});
