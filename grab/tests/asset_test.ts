import { escape_css_string, is_local, map_references, rewrite_css, unquote } from "../src/asset/css.ts";
import { decode_html_entities, descriptor_pat, ends_with_descriptor, highest_resolution_srcset_entry, is_conditional_comment, is_hiding_style, is_non_screen_media, link_is_script_preload, merge_srcset_entries, rewrite_html, rewrite_srcset_urls, strip_viewport_styles } from "../src/asset/html.ts";
import { assert, equal } from "./support.ts";

const remote = "https://www.foo.example.com/image.svg?z=1&a=2&a=1&x=hello%20world#icon";
const canonical = "https://www.foo.example.com/image.svg?a=2&a=1&x=hello%20world&z=1#icon";

Deno.test("CSS references share crawler canonicalization without reordering duplicate query keys", () => {
  const references: string[] = [];
  const result = rewrite_css(`a{background:url('${remote}')}b{background:url(foo bar.png)}`, "https://example.com/", (url) => { references.push(url); return "local.svg"; }, { sort_query: true, strip_www: true });
  equal(references, [canonical, "https://example.com/foo%20bar.png"]);
  assert(result.includes('url("local.svg")'));
});

Deno.test("CSS rewrites font sources and preserves source descriptors", () => {
  const references: string[] = [];
  const output = rewrite_css("@font-face { src: url(../fonts/f.woff2) format('woff2'); }", "https://example.com/css/fonts.css", (url) => {
    references.push(url);
    return "_grab/ex.com/fonts/f.woff2";
  });
  equal(references, ["https://example.com/fonts/f.woff2"]);
  equal(output, '@font-face { src: url("_grab/ex.com/fonts/f.woff2") format(\'woff2\'); }');
});

Deno.test("CSS keeps data and fragment references local without offering them to the crawler", () => {
  const references: string[] = [];
  const css = 'a{background:url(data:image/png;base64,AA)}b{mask:url(#shape)}';
  equal(rewrite_css(css, "https://example.com/css/site.css", (url) => { references.push(url); return "local"; }), css);
  equal(references, []);
  equal(is_local(""), true);
  equal(is_local("#shape"), true);
  equal(is_local("data:image/png;base64,AA"), true);
  equal(is_local("/image.png"), false);
});

Deno.test("CSS map rewrites imports before URLs and preserves descriptors", () => {
  const seen: string[] = [];
  const output = map_references("@import 'nested.css'; .x{background:url(img.jpg) center/cover}", (value) => { seen.push(value); return `mirror/${value}`; });
  equal(seen, ["nested.css", "img.jpg"]);
  equal(output, '@import "mirror/nested.css"; .x{background:url("mirror/img.jpg") center/cover}');
});

Deno.test("CSS helper quoting and escaping match the reference implementation", () => {
  equal(unquote("  'a.png'  "), "a.png");
  equal(unquote("'a.png"), "'a.png");
  equal(escape_css_string('a"b\\c\nd'), 'a\\"b\\\\c\\nd');
});

Deno.test("CSS rewrite decodes invalid UTF-8 with replacement characters", () => {
  const output = rewrite_css(
    new Uint8Array([0x2f, 0x2a, 0x20, 0xff, 0x20, 0x2a, 0x2f, 0x20, 0x62, 0x6f, 0x64, 0x79, 0x20, 0x7b, 0x7d]),
    "https://example.com/",
    (url) => url,
  );
  assert(output.includes("\uFFFD"), output);
});

Deno.test("HTML media, hidden style, and conditional comment helpers match Python cases", () => {
  equal(is_non_screen_media("print"), true);
  equal(is_non_screen_media("screen and (min-width: 1px)"), false);
  equal(is_non_screen_media("not screen"), true);
  equal(is_hiding_style("display: none"), true);
  equal(is_hiding_style("visibility:hidden"), true);
  equal(is_hiding_style("opacity:0"), false);
  equal(is_conditional_comment("[if IE]"), true);
  equal(is_conditional_comment(" ordinary comment "), false);
  equal(link_is_script_preload("prefetch", "module"), true);
  equal(link_is_script_preload("stylesheet", "script"), false);
});

Deno.test("srcset entry helpers retain comma-containing URLs and choose largest descriptor", () => {
  equal(merge_srcset_entries("https://img.example/x?a=1,b=2 1x, /large.jpg 2x"), ["https://img.example/x?a=1,b=2 1x", " /large.jpg 2x"]);
  equal(descriptor_pat("640w"), true);
  equal(descriptor_pat("1.5x"), false);
  equal(ends_with_descriptor("image.png 2x"), true);
  equal(highest_resolution_srcset_entry(["small.png 1x", "large.png 2x"]), "large.png 2x");
  equal(rewrite_srcset_urls("a.jpg 1x, b.jpg 2x", (url) => `local/${url}`), "local/a.jpg 1x, local/b.jpg 2x");
});

Deno.test("viewport transform styles are removed while legitimate declarations remain", () => {
  equal(strip_viewport_styles("color: red; transform: scale3d(1,1,1); transform-origin: top; min-height: 100vh;"), "color: red");
});

Deno.test("HTML references share crawler canonicalization and preserve local fragment links", () => {
  const references: string[] = [];
  const [html] = rewrite_html(`<html><head></head><body><img src="${remote}"><a href="#section">local</a></body></html>`, "https://example.com/", (url) => { references.push(url); return "local.svg#icon"; }, { sort_query: true, strip_www: true });
  equal(references, [canonical]);
  assert(html.includes('href="#section"'));
});

Deno.test("HTML sanitization removes HTML and SVG event handlers", () => {
  const [html, report] = rewrite_html(
    '<details open ontoggle="window.__executed = true"><form formaction="/submit"></form><div on-custom="preserve"></div><svg><animate onbegin="window.__executed = true"></animate></svg></details>',
    "https://example.com/",
    (url) => url,
  );
  assert(!html.includes("ontoggle"));
  assert(!html.includes("onbegin"));
  assert(html.includes('formaction="/submit"'));
  assert(html.includes('on-custom="preserve"'));
  equal(report.handlers_removed, 2);
});

Deno.test("HTML removes iframe srcdoc documents while preserving other attributes and rewriting src", () => {
  for (const attributes of [
    `srcdoc='<script>alert(1)</script><img src=x onerror=alert(2)>'`,
    'SRCDOC="&lt;script&gt;alert(1)&lt;/script&gt;&lt;img src=x onerror=alert(2)&gt;"',
    `srcdoc="" srcdoc='<iframe srcdoc=&quot;&lt;script&gt;alert(1)&lt;/script&gt;&quot;></iframe>'`,
    "srcdoc=malicious",
  ]) {
    const references: Array<[string, string]> = [];
    const [html] = rewrite_html(
      `<iframe title="Embedded page" ${attributes} src="/embedded" sandbox="allow-scripts" width="640"></iframe>`,
      "https://example.com/",
      (url, kind) => { references.push([url, kind]); return "embedded/index.html"; },
    );
    equal(html, '<iframe title="Embedded page" src="embedded/index.html" sandbox="allow-scripts" width="640"></iframe>');
    equal(references, [["https://example.com/embedded", "page"]]);
  }
});

Deno.test("HTML removes scripts, hidden inputs, inert templates, and javascript URLs", () => {
  const [html, report] = rewrite_html(
    '<script>alert(1)</script><form><input type="hidden"><input type="text"></form><template><p>inert</p></template><a href="javascript:void(0)">link</a>',
    "https://example.com/",
    (url) => url,
  );
  assert(!html.includes("<script") && !html.includes("alert(1)"));
  assert(!html.includes('type="hidden"') && html.includes('type="text"'));
  assert(!html.includes("<template") && !html.includes("inert"));
  assert(html.includes('href="#"'));
  equal(report.scripts_removed, 1);
  equal(report.hidden_inputs_removed, 1);
  equal(report.templates_removed, 1);
  equal(report.js_urls_neutralized, 1);
});

Deno.test("HTML removes tracking pixels and hidden states while preserving protected UI", () => {
  const [html, report] = rewrite_html(
    '<img width="1" height="1" src="https://pixel.example/p.gif"><div style="display:none">hidden</div><div class="cookie-dialog" style="display:none">consent</div>',
    "https://example.com/",
    (url) => url,
  );
  assert(!html.includes("pixel.example") && !html.includes(">hidden</div>"));
  assert(html.includes("consent"));
  equal(report.tracking_pixels_removed, 1);
  equal(report.hidden_elements_removed, 1);
});

Deno.test("HTML can retain hidden states and rasterize captured canvases", () => {
  const [html, report] = rewrite_html(
    '<div data-grab-hidden style="display:none">hidden</div><canvas data-grab-canvas="0" width="4" height="2"></canvas>',
    "https://example.com/",
    (url) => url,
    { preserve_hidden_states: true, canvas_data_uris: ["data:image/png;base64,AAAA"] },
  );
  assert(html.includes("data-grab-hidden") && html.includes("hidden"));
  assert(!html.includes("<canvas") && html.includes('src="data:image/png;base64,AAAA"'));
  equal(report.computed_hidden_removed, 0);
  equal(report.canvases_rasterized, 1);
});

Deno.test("HTML reports and strips dead preload and alternate media links", () => {
  const [html, report] = rewrite_html(
    '<link rel="preconnect" href="https://cdn.example"><link rel="stylesheet" href="/print.css" media="print"><link rel="stylesheet" href="/screen.css" media="screen">',
    "https://example.com/",
    (url) => url,
  );
  assert(!html.includes("preconnect") && !html.includes("print.css") && html.includes("screen.css"));
  equal(report.dead_links_removed, 1);
  equal(report.alt_media_removed, 1);
});

Deno.test("HTML rewrites document, image, and stylesheet references but skips script preloads", () => {
  const references: Array<[string, string]> = [];
  const [html] = rewrite_html(
    '<a href="/docs">Docs</a><img src="/image.png"><link rel="stylesheet" href="/site.css"><link rel="preload" as="script" href="/app.js"><link rel="preload" as="style" href="/theme.css">',
    "https://example.com/",
    (url, kind) => { references.push([url, kind]); return `local/${kind}`; },
  );
  equal(references, [
    ["https://example.com/docs", "page"],
    ["https://example.com/image.png", "asset"],
    ["https://example.com/site.css", "asset"],
    ["https://example.com/theme.css", "asset"],
  ]);
  assert(html.includes('href="local/page"') && html.includes('src="local/asset"'));
});

Deno.test("HTML accept extension filtering comments out unsupported navigations", () => {
  const references: string[] = [];
  const [html] = rewrite_html('<a href="/manual.pdf">manual</a><a href="/chapter.html">chapter</a>', "https://example.com/", (url) => { references.push(url); return "local"; }, { accept_exts: new Set([".html"]) });
  equal(references, ["https://example.com/chapter.html"]);
  assert(html.includes("<!--<a href=\"/manual.pdf\">manual</a>-->"));
  assert(html.includes('href="local"'));
});

Deno.test("HTML injects UTF-8 charset and reports robots nofollow only when enabled", () => {
  const [html, inserted] = rewrite_html('<html><head><title>Page</title><meta name="robots" content="index, nofollow"></head></html>', "https://example.com/", (url) => url, { respect_meta_robots: true });
  assert(html.includes('<meta charset="utf-8">'));
  equal(inserted.charset_added, true);
  equal(inserted.meta_robots_nofollow, true);
  equal(rewrite_html('<meta name="robots" content="nofollow">', "https://example.com/", (url) => url)[1].meta_robots_nofollow, false);
});

Deno.test("HTML and SVG use different attribute value matching rules", () => {
  const [, svg] = rewrite_html('<svg><link rel="STYLESHEET"></svg>', "https://example.com/", (url) => url);
  const [, html] = rewrite_html('<link rel="STYLESHEET">', "https://example.com/", (url) => url);
  const [, svgInput] = rewrite_html('<svg><input type="HIDDEN"></svg>', "https://example.com/", (url) => url);
  const [, htmlInput] = rewrite_html('<input type="HIDDEN">', "https://example.com/", (url) => url);
  equal(svg.empty_stylesheet_links_removed, 0);
  equal(html.empty_stylesheet_links_removed, 1);
  equal(svgInput.hidden_inputs_removed, 0);
  equal(htmlInput.hidden_inputs_removed, 1);
});

Deno.test("foreign noscript parses child handlers before dropping its content", () => {
  const calls: string[] = [];
  const [html, report] = rewrite_html('<svg><noscript><img src="/a.png"></noscript></svg>', "https://example.com/", (url) => {
    calls.push(url);
    return "assets/a.png";
  });
  equal(html, "<svg></svg>");
  equal(report.noscript_removed, 1);
  equal(calls, ["https://example.com/a.png"]);
});

Deno.test("CDATA is opaque in foreign content and ordinary markup in HTML", () => {
  const foreignInput = '<svg><![CDATA[a > <img src="/x.png">]]></svg>';
  const [foreign] = rewrite_html(foreignInput, "https://example.com/", () => "assets/x.png");
  equal(foreign, foreignInput);
  const [html] = rewrite_html('<div><![CDATA[a > <img src="/x.png">]]></div>', "https://example.com/", () => "assets/x.png");
  equal(html, '<div><![CDATA[a > <img src="assets/x.png">]]></div>');
});

Deno.test("SVG title integration points process children as HTML without entering RCDATA", () => {
  const [, report] = rewrite_html('<svg><title><link rel="STYLESHEET"></title></svg>', "https://example.com/", (url) => url);
  equal(report.empty_stylesheet_links_removed, 1);
  const [, afterTitle] = rewrite_html('<svg><title></title><link rel="STYLESHEET"></svg>', "https://example.com/", (url) => url);
  equal(afterTitle.empty_stylesheet_links_removed, 0);
  const [html] = rewrite_html('<svg><title><img src="/a.png"></title></svg>', "https://example.com/", () => "assets/a.png");
  equal(html, '<svg><title><img src="assets/a.png"></title></svg>');
});

Deno.test("SVG foreignObject children use HTML handling and SVG title text stays tokenized", () => {
  const [objectHtml] = rewrite_html('<svg><foreignObject><img src="/a.png"></foreignObject></svg>', "https://example.com/", () => "assets/a.png");
  equal(objectHtml, '<svg><foreignObject><img src="assets/a.png"></foreignObject></svg>');
  const [titleHtml] = rewrite_html('<svg><title><img src="/a.png"></title></svg>', "https://example.com/", () => "assets/a.png");
  equal(titleHtml, '<svg><title><img src="assets/a.png"></title></svg>');
  const [htmlTitle] = rewrite_html('<title><img src="/a.png"></title>', "https://example.com/", () => "assets/a.png");
  equal(htmlTitle, '<title><img src="/a.png"></title>');
});

Deno.test("MathML annotation XML enters HTML only for supported encodings", () => {
  const [, html] = rewrite_html('<math><annotation-xml encoding="text/html"><link rel="STYLESHEET"></annotation-xml></math>', "https://example.com/", (url) => url);
  const [, foreign] = rewrite_html('<math><annotation-xml encoding="nope/html"><link rel="STYLESHEET"></annotation-xml></math>', "https://example.com/", (url) => url);
  equal(html.empty_stylesheet_links_removed, 1);
  equal(foreign.empty_stylesheet_links_removed, 0);
  const [, textPoint] = rewrite_html('<math><mi><link rel="STYLESHEET"></mi></math>', "https://example.com/", (url) => url);
  equal(textPoint.empty_stylesheet_links_removed, 1);
});

Deno.test("foreign breakout elements switch subsequent content back to HTML", () => {
  const [, div] = rewrite_html('<svg><div><link rel="STYLESHEET"></div></svg>', "https://example.com/", (url) => url);
  const [, font] = rewrite_html('<svg><font color="red"><link rel="STYLESHEET"></font></svg>', "https://example.com/", (url) => url);
  const [, plainFont] = rewrite_html('<svg><font><link rel="STYLESHEET"></font></svg>', "https://example.com/", (url) => url);
  equal(div.empty_stylesheet_links_removed, 1);
  equal(font.empty_stylesheet_links_removed, 1);
  equal(plainFont.empty_stylesheet_links_removed, 0);
});

Deno.test("self-closing SVG root remains on the foreign element stack", () => {
  const [html] = rewrite_html("<svg/><template><p>gone</p></template></svg><p>kept</p>", "https://example.com/", (url) => url);
  equal(html, "<svg/></svg><p>kept</p>");
});

Deno.test("self-closing SVG children do not consume their following siblings", () => {
  const [html] = rewrite_html('<svg><image href="a.png"/><image href="b.png"></image></svg>', "https://example.com/", (url) => `assets/${new URL(url).pathname.split("/").at(-1)}`);
  equal(html, '<svg><image href="assets/a.png" /><image href="assets/b.png"></image></svg>');
});

Deno.test("HTML noscript keeps raw content verbatim when requested and removes it by default", () => {
  const source = "<noscript>plain &amp; <b>bold</b></noscript>";
  const [kept, keepReport] = rewrite_html(source, "https://example.com/", (url) => url, { keep_noscript: true });
  equal(kept, "plain &amp; <b>bold</b>");
  equal([keepReport.noscript_unwrapped, keepReport.noscript_removed], [1, 0]);
  const [removed, removeReport] = rewrite_html("<div>a</div><noscript><p>x</p></noscript><div>b</div>", "https://example.com/", (url) => url);
  equal(removed, "<div>a</div><div>b</div>");
  equal(removeReport.noscript_removed, 1);
});

Deno.test("HTML noscript raw content never dispatches asset handlers", () => {
  const calls: string[] = [];
  const source = '<noscript><img src="/img/a.png"></noscript>';
  const [kept, keepReport] = rewrite_html(source, "https://example.com/", (url) => { calls.push(url); return "assets/a.png"; }, { keep_noscript: true });
  equal(kept, '<img src="/img/a.png">');
  equal(calls, []);
  equal(keepReport.tracking_pixels_removed, 0);
  const [removed, removeReport] = rewrite_html(source, "https://example.com/", (url) => { calls.push(url); return "assets/a.png"; });
  equal(removed, "");
  equal(calls, []);
  equal(removeReport.noscript_removed, 1);
});

Deno.test("HTML plaintext and script raw-text modes suppress nested tag handlers", () => {
  const plaintext = '<div>a</div><plaintext><script>alert(1)</script>';
  const [plain, plainReport] = rewrite_html(plaintext, "https://example.com/", (url) => url);
  equal(plain, plaintext);
  equal(plainReport.scripts_removed, 0);
  const calls: string[] = [];
  const [script, scriptReport] = rewrite_html('<script>var s = \'<img src="/a.png">\';</script>', "https://example.com/", (url) => { calls.push(url); return "assets/a.png"; });
  equal(script, "");
  equal(scriptReport.scripts_removed, 1);
  equal(calls, []);
});

Deno.test("HTML handlers still run inside removed template content", () => {
  const calls: string[] = [];
  const [html, report] = rewrite_html('<template><img src="/img/a.png"><input type="hidden"></template>', "https://example.com/", (url) => {
    calls.push(url);
    return "assets/a.png";
  });
  equal(html, "");
  equal(report.templates_removed, 1);
  equal(report.hidden_inputs_removed, 1);
  equal(calls, ["https://example.com/img/a.png"]);
  const [, commentReport] = rewrite_html("<template><!--[if IE]><p>old</p><![endif]--></template>", "https://example.com/", (url) => url);
  equal(commentReport.cond_comments_removed, 1);
});

Deno.test("HTML unclosed removed elements suppress the remaining document", () => {
  const [html, report] = rewrite_html("<div><script>var x = 1;<p>tail</p>", "https://example.com/", (url) => url);
  equal(html, "<div>");
  equal(report.scripts_removed, 1);
});

Deno.test("HTML stack handling preserves unmatched tags and pops to the matching open element", () => {
  const [nested] = rewrite_html('<div><div><img src="/a.png"></div></div>', "https://example.com/", () => "assets/a.png");
  equal(nested, '<div><div><img src="assets/a.png"></div></div>');
  const [unmatchedEnd] = rewrite_html("</div><p>x</p>", "https://example.com/", (url) => url);
  equal(unmatchedEnd, "</div><p>x</p>");
  const [strayStart] = rewrite_html("<p>x</p><img src='/a.png'", "https://example.com/", (url) => url);
  equal(strayStart, "<p>x</p><img src='/a.png'");
});

Deno.test("HTML source spelling and duplicate attributes survive exact reserialization", () => {
  const [casePreserved] = rewrite_html('<a HREF="/docs" TITLE=\'X\' data-a=1 tabindex>Docs</a>', "https://example.com/", () => "docs/index.html");
  equal(casePreserved, '<a HREF="docs/index.html" TITLE=\'X\' data-a=1 tabindex>Docs</a>');
  const [duplicates] = rewrite_html('<a href="/docs" data-x="1" href="/other">Docs</a>', "https://example.com/", () => "docs/index.html");
  equal(duplicates, '<a href="docs/index.html" data-x="1" href="/other">Docs</a>');
  const [escaped] = rewrite_html('<img src="/a.png" alt="b">', "https://example.com/", () => 'a&b"c.png');
  equal(escaped, '<img src="a&b&quot;c.png" alt="b">');
  const [selfClosing] = rewrite_html('<svg><image href="a.png"/></svg>', "https://example.com/", () => "assets/a.png");
  equal(selfClosing, '<svg><image href="assets/a.png" /></svg>');
});

Deno.test("URL entity decoding handles ampersands without decoding quotes", () => {
  equal(decode_html_entities("a&amp;b &quot;c&quot; &#X26;"), "a&b &quot;c&quot; &");
});

Deno.test("HTML untouched markup remains byte-identical except inserted head charset", () => {
  const html = '<html lang="en"><head><meta charset="utf-8"><title>A &amp; B</title></head><body><!-- keep --><p class=\'x\' data-q="say &quot;hi&quot;">Hi &copy;</p><br/><input type=text value=unquoted></body></html>';
  const [withHead] = rewrite_html(html, "https://example.com/", (url) => url);
  equal(withHead, html.replace("<head>", '<head><meta charset="utf-8">'));
  const noHead = "<div class='a' DATA-X=1><br/><p>a &lt; b &#169;</p><!-- c --></div>";
  equal(rewrite_html(noHead, "https://example.com/", (url) => url)[0], noHead);
  const declarations = '<!DOCTYPE html><?php echo "x"; ?><p>ok</p>';
  equal(rewrite_html(declarations, "https://example.com/", (url) => url)[0], declarations);
  const removedDeclarations = '<template><!DOCTYPE html><?php echo "x"; ?></template><p>ok</p>';
  equal(rewrite_html(removedDeclarations, "https://example.com/", (url) => url)[0], "<p>ok</p>");
});
