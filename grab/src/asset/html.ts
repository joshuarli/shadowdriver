/** Single pass HTML reference rewriting and sanitization for captured pages. */

import { rewrite_css, type RefSink } from "./css.ts";
import { normalize_reference } from "./reference.ts";
import { is_whitespace, split_whitespace, trim_whitespace } from "../whitespace.ts";

export interface HtmlOptions {
  keep_noscript?: boolean;
  preserve_hidden_states?: boolean;
  keep_meta_refresh?: boolean;
  respect_meta_robots?: boolean;
  banner?: string;
  accept_exts?: ReadonlySet<string>;
  canvas_data_uris?: readonly string[];
  sort_query?: boolean;
  strip_www?: boolean;
}

export interface HtmlReport {
  scripts_removed: number;
  handlers_removed: number;
  noscript_removed: number;
  noscript_unwrapped: number;
  js_urls_neutralized: number;
  meta_refresh_removed: number;
  dead_links_removed: number;
  cond_comments_removed: number;
  tracking_pixels_removed: number;
  shopify_checkout_web_removed: number;
  hidden_inputs_removed: number;
  computed_hidden_removed: number;
  overlays_removed: number;
  hidden_elements_removed: number;
  alt_media_removed: number;
  canvases_rasterized: number;
  empty_stylesheet_links_removed: number;
  templates_removed: number;
  base_removed: number;
  meta_robots_nofollow: boolean;
  charset_added: boolean;
  banner_added: boolean;
}

export interface AttributeSpan {
  name: string;
  name_raw: string;
  name_start: number;
  value_start: number | undefined;
  value_end: number;
  quote: string;
}

type Attr = { name: string; rawName: string; value: string; raw: string; changed: boolean; removed: boolean };
type Namespace = "html" | "svg" | "math";
type Element = { name: string; rawName: string; attrs: Attr[]; selfClosing: boolean; void: boolean; namespace: Namespace; removed: boolean; keepContent: boolean; before: string[]; after: string[]; prepend: string[] };
type OpenElement = { name: string; textModeAllowed: boolean; dropContent: boolean; removed: boolean; keepContent: boolean; after: string[] };

const JS_URLS = ["href", "src", "action", "formaction", "poster", "data", "background", "xlink:href"];
const VOID = new Set("area base basefont bgsound br col embed hr img input keygen link meta param source track wbr".split(" "));
const MATH_TEXT_INTEGRATION_POINTS = new Set(["mi", "mo", "mn", "ms", "mtext"]);
const CASE_INSENSITIVE_SELECTOR_ATTRIBUTES = new Set([
  "accept", "accept-charset", "align", "alink", "axis", "bgcolor", "charset", "checked", "clear", "codetype",
  "color", "compact", "declare", "defer", "dir", "direction", "disabled", "enctype", "face", "frame",
  "hreflang", "http-equiv", "lang", "language", "link", "media", "method", "multiple", "nohref", "noresize",
  "noshade", "nowrap", "readonly", "rel", "rev", "rules", "scope", "scrolling", "selected", "shape", "target",
  "text", "type", "valign", "valuetype", "vlink",
]);
const FOREIGN_CONTENT_EXIT_TAGS = new Set([
  "b", "big", "blockquote", "body", "br", "center", "code", "dd", "div", "dl", "dt", "em", "embed",
  "h1", "h2", "h3", "h4", "h5", "h6", "head", "hr", "i", "img", "li", "listing", "menu", "meta",
  "nobr", "ol", "p", "pre", "ruby", "s", "small", "span", "strong", "strike", "sub", "sup", "table",
  "tt", "u", "ul", "var",
]);
const BINARY_EXTENSIONS = new Set([".pdf", ".zip", ".gz", ".tar", ".tgz", ".rar", ".7z", ".dmg", ".exe", ".msi", ".png", ".jpg", ".jpeg", ".gif", ".webp", ".svg", ".ico", ".bmp", ".avif", ".mp3", ".mp4", ".webm", ".mov", ".avi", ".wav", ".ogg", ".flac", ".woff", ".woff2", ".ttf", ".otf", ".eot", ".css", ".js", ".json", ".xml", ".rss", ".doc", ".docx", ".xls", ".xlsx", ".ppt", ".pptx", ".csv", ".txt"]);

function report(): HtmlReport {
  return { scripts_removed: 0, handlers_removed: 0, noscript_removed: 0, noscript_unwrapped: 0, js_urls_neutralized: 0,
    meta_refresh_removed: 0, dead_links_removed: 0, cond_comments_removed: 0, tracking_pixels_removed: 0,
    shopify_checkout_web_removed: 0, hidden_inputs_removed: 0, computed_hidden_removed: 0, overlays_removed: 0,
    hidden_elements_removed: 0, alt_media_removed: 0, canvases_rasterized: 0, empty_stylesheet_links_removed: 0,
    templates_removed: 0, base_removed: 0, meta_robots_nofollow: false, charset_added: false, banner_added: false };
}

function parseAttrs(raw: string): { name: string; attrs: Attr[]; selfClosing: boolean } {
  const match = /^<\s*([^\s/>]+)/.exec(raw);
  if (!match) return { name: "", attrs: [], selfClosing: false };
  const name = match[1]!.toLowerCase();
  const attrs: Attr[] = [];
  let i = match[0].length;
  while (i < raw.length) {
    while (/\s/.test(raw[i] ?? "")) i++;
    if (i >= raw.length || raw[i] === ">") break;
    if (raw[i] === "/") { i++; continue; }
    const start = i;
    while (i < raw.length && !/[\s/>=]/.test(raw[i]!)) i++;
    if (i === start) { i++; continue; }
    const rawName = raw.slice(start, i);
    let probe = i;
    while (/\s/.test(raw[probe] ?? "")) probe++;
    let value = "";
    if (raw[probe] === "=") {
      probe++;
      while (/\s/.test(raw[probe] ?? "")) probe++;
      if (raw[probe] === '"' || raw[probe] === "'") {
        const quote = raw[probe]!;
        const close = raw.indexOf(quote, probe + 1);
        const end = close < 0 ? raw.length : close;
        value = raw.slice(probe + 1, end);
        i = close < 0 ? raw.length : close + 1;
      } else {
        const valueStart = probe;
        while (probe < raw.length && !/[\s>]/.test(raw[probe]!)) probe++;
        value = raw.slice(valueStart, probe);
        i = probe;
      }
    } else i = probe;
    attrs.push({ name: rawName.toLowerCase(), rawName, value, raw: raw.slice(start, i), changed: false, removed: false });
  }
  return { name, attrs, selfClosing: /\/\s*>$/.test(raw) };
}

function enterNamespace(namespaces: Namespace[], name: string, attrs: readonly Attr[], selfClosing: boolean): void {
  const current = namespaces.at(-1)!;
  if (name === "svg") { namespaces.push("svg"); return; }
  if (name === "math") { namespaces.push("math"); return; }
  if (current === "html") return;
  if (FOREIGN_CONTENT_EXIT_TAGS.has(name)) { if (namespaces.length > 1) namespaces.pop(); return; }
  if (name === "font" && attrs.some((attr) => ["color", "size", "face"].includes(attr.name))) {
    if (namespaces.length > 1) namespaces.pop();
    return;
  }
  if (selfClosing) return;
  if ((current === "svg" && ["desc", "title", "foreignobject"].includes(name))
    || (current === "math" && MATH_TEXT_INTEGRATION_POINTS.has(name))
    || (current === "math" && name === "annotation-xml" && isHtmlAnnotationEncoding(attrs))) {
    namespaces.push("html");
  }
}

function leaveNamespaceForEndTag(namespaces: Namespace[], name: string): void {
  const current = namespaces.at(-1)!;
  const previous = namespaces.at(-2);
  if (current === "html" && previous !== undefined
    && ((previous === "svg" && ["desc", "title", "foreignobject"].includes(name))
      || (previous === "math" && ([...MATH_TEXT_INTEGRATION_POINTS, "annotation-xml"].includes(name))))) {
    namespaces.pop();
  } else if ((current === "svg" && name === "svg") || (current === "math" && name === "math")
    || (current !== "html" && ["p", "br"].includes(name))) {
    if (namespaces.length > 1) namespaces.pop();
  }
}

function isHtmlAnnotationEncoding(attrs: readonly Attr[]): boolean {
  const encoding = attrs.find((attr) => attr.name === "encoding")?.value.toLowerCase();
  return encoding === "text/html" || encoding === "application/xhtml+xml";
}

function selectorIncludes(namespace: Namespace, attribute: string, value: string | undefined, expected: string): boolean {
  if (value === undefined) return false;
  const actual = namespace === "html" && CASE_INSENSITIVE_SELECTOR_ATTRIBUTES.has(attribute) ? value.toLowerCase() : value;
  const needle = namespace === "html" && CASE_INSENSITIVE_SELECTOR_ATTRIBUTES.has(attribute) ? expected.toLowerCase() : expected;
  return actual.includes(needle);
}

function selectorEquals(namespace: Namespace, attribute: string, value: string | undefined, expected: string): boolean {
  if (value === undefined) return false;
  const actual = namespace === "html" && CASE_INSENSITIVE_SELECTOR_ATTRIBUTES.has(attribute) ? value.toLowerCase() : value;
  const needle = namespace === "html" && CASE_INSENSITIVE_SELECTOR_ATTRIBUTES.has(attribute) ? expected.toLowerCase() : expected;
  return actual === needle;
}

function get(el: Element, name: string): string | undefined { return el.attrs.find((a) => !a.removed && a.name === name.toLowerCase())?.value; }
function has(el: Element, name: string): boolean { return get(el, name) !== undefined; }
// HTML and SVG event handler attributes use the `on` + event-name form, so this also catches newer event names.
function isEventHandlerAttribute(name: string): boolean { return /^on[a-z][a-z0-9]*$/u.test(name); }
function set(el: Element, name: string, value: string): void {
  const attr = el.attrs.find((a) => !a.removed && a.name === name.toLowerCase());
  if (attr) { attr.value = value; attr.changed = true; }
  else el.attrs.push({ name: name.toLowerCase(), rawName: name.toLowerCase(), value, raw: "", changed: true, removed: false });
}
function removeAttr(el: Element, name: string): void { for (const attr of el.attrs) if (attr.name === name.toLowerCase()) attr.removed = true; }
function remove(el: Element): void { el.removed = true; el.prepend.length = 0; }
function escapeAttr(value: string): string { return value.replaceAll('"', "&quot;"); }
function render(el: Element): string {
  let out = `<${el.rawName}`;
  for (const a of el.attrs) if (!a.removed) out += ` ${a.changed ? `${a.rawName}="${escapeAttr(a.value)}"` : a.raw}`;
  return `${out}${el.selfClosing ? `${el.attrs.some((a) => !a.removed) ? " " : ""}/>` : ">"}`;
}
function decodeUrlEntities(value: string): string { return value.replace(/&amp;|&#38;|&#x26;|&#X26;/g, "&"); }
function normalized(base: string, reference: string, opts: HtmlOptions): URL | undefined {
  try {
    const referenceUrl = normalize_reference(base, decodeUrlEntities(reference), opts);
    return referenceUrl === undefined ? undefined : new URL(referenceUrl);
  } catch { return undefined; }
}
function localPath(base: string, ref: string, sink: RefSink, kind: "page" | "asset", opts: HtmlOptions): string | undefined {
  const u = normalized(base, ref, opts);
  return u === undefined ? undefined : sink(u.href, kind);
}
function pageLike(url: URL): boolean { return !BINARY_EXTENSIONS.has(ext(url).toLowerCase()); }
function ext(url: URL): string { const leaf = url.pathname.split("/").at(-1) ?? ""; const m = /\.[^.]+$/.exec(leaf); return m?.[0] ?? ""; }
function whitespace(value: string): string[] { return split_whitespace(value); }
function hiding(style: string): boolean { const compact = split_whitespace(style.toLowerCase()).join(""); return compact.includes("display:none") || compact.includes("visibility:hidden"); }
function trackingPixel(el: Element): boolean {
  if ((get(el, "width") === "1" && get(el, "height") === "1") || has(el, "hidden") || get(el, "aria-hidden") === "true" || get(el, "id") === "wpstats") return true;
  const style = get(el, "style");
  if (style && hiding(style)) return true;
  const src = get(el, "src");
  if (src) { try { return new URL(src).hostname.toLowerCase().split(".").includes("pixel"); } catch { /* relative or malformed */ } }
  return false;
}
function nonScreen(media: string): boolean {
  if (trim_whitespace(media) === "") return false;
  for (const query of media.split(",")) {
    const tokens = splitMediaQuery(query).filter((s) => s && s !== "only" && s !== "and");
    const inverted = tokens[0] === "not";
    const type = inverted ? tokens[1] ?? "" : tokens[0] ?? "";
    if (type && (inverted ? !["screen", "all"].includes(type) : ["screen", "all"].includes(type))) return false;
  }
  return true;
}

function splitMediaQuery(query: string): string[] {
  const tokens: string[] = [];
  let current = "";
  for (const character of query) {
    if (is_whitespace(character) || character === "(") {
      tokens.push(trim_whitespace(current));
      current = "";
    } else current += character;
  }
  tokens.push(trim_whitespace(current));
  return tokens;
}

/** Rewrite a document and report sanitization changes. */
export function rewrite_html(html: string, baseUrl: string, sink: RefSink, options: HtmlOptions = {}): [string, HtmlReport] {
  const opts = options;
  const rep = report();
  const stack: OpenElement[] = [];
  const namespaces: Namespace[] = ["html"];
  let output = "";
  let pos = 0;
  const suppressed = (): boolean => stack.some((e) => e.dropContent);
  while (pos < html.length) {
    const foreign = namespaces.at(-1) !== "html";
    if (foreign && html.startsWith("<![CDATA[", pos)) {
      const end = html.indexOf("]]>", pos + 9);
      const stop = end < 0 ? html.length : end + 3;
      if (!suppressed()) output += html.slice(pos, stop);
      pos = stop;
      continue;
    }
    const current = stack.at(-1);
    const rawTextTag = current?.textModeAllowed ? current.name : undefined;
    if (rawTextTag === "plaintext") {
      if (!suppressed()) output += html.slice(pos);
      break;
    }
    if (rawTextTag && ["script", "style", "textarea", "title", "xmp", "iframe", "noembed", "noframes", "noscript"].includes(rawTextTag)) {
      const closeAt = html.toLowerCase().indexOf(`</${rawTextTag}`, pos);
      if (closeAt < 0) { if (!suppressed()) output += html.slice(pos); break; }
      if (!suppressed()) output += html.slice(pos, closeAt);
      pos = closeAt;
    }
    const lt = html.indexOf("<", pos);
    if (lt < 0) { if (!suppressed()) output += html.slice(pos); break; }
    if (!suppressed()) output += html.slice(pos, lt);
    if (html.startsWith("<!--", lt)) {
      const close = html.indexOf("-->", lt + 4);
      const end = close < 0 ? html.length : close + 3;
      const body = trim_whitespace(html.slice(lt + 4, close < 0 ? html.length : close));
      if (/^(\[if|<!\[endif\]|\[endif\])/.test(body)) { rep.cond_comments_removed++; }
      else if (!suppressed()) output += html.slice(lt, end);
      pos = end; continue;
    }
    if (/^<!doctype\b/i.test(html.slice(lt)) || html.startsWith("<?", lt)) {
      const end = findTagEnd(html, lt);
      const stop = end < 0 ? html.length : end + 1;
      if (!suppressed()) output += html.slice(lt, stop);
      pos = stop;
      continue;
    }
    const end = findTagEnd(html, lt);
    if (end < 0) { if (!suppressed()) output += html.slice(lt); break; }
    const raw = html.slice(lt, end + 1);
    const endMatch = /^<\/\s*([\w:-]+)/.exec(raw);
    if (endMatch) {
      const name = endMatch[1]!.toLowerCase();
      leaveNamespaceForEndTag(namespaces, name);
      let index = -1;
      for (let i = stack.length - 1; i >= 0; i--) if (stack[i]!.name === name) { index = i; break; }
      if (index >= 0) {
        const popped = stack.splice(index);
        const el = popped[0]!;
        if (!suppressed() && !el.removed) output += raw;
        if (!suppressed()) output += el.after.join("");
      } else if (!suppressed()) output += raw;
      pos = end + 1; continue;
    }
    if (!/^<[A-Za-z]/.test(raw)) { if (!suppressed()) output += raw; pos = end + 1; continue; }
    const parsed = parseAttrs(raw);
    const namespace = namespaces.at(-1)!;
    enterNamespace(namespaces, parsed.name, parsed.attrs, parsed.selfClosing);
    const el: Element = { name: parsed.name, rawName: raw.match(/^<\s*([^\s/>]+)/)?.[1] ?? parsed.name, attrs: parsed.attrs, selfClosing: parsed.selfClosing, void: namespace === "html" && VOID.has(parsed.name), namespace, removed: false, keepContent: false, before: [], after: [], prepend: [] };
    const attr = (name: string): string | undefined => get(el, name);
    const rewriteAttr = (name: string, kind: "page" | "asset" = "asset"): void => {
      const value = attr(name); if (value === undefined) return;
      const path = localPath(baseUrl, value, sink, kind, opts); if (path !== undefined) set(el, name, path);
    };
    const tag = el.name;
    if (tag === "canvas") {
      const n = Number(attr("data-grab-canvas")); const data = Number.isInteger(n) && n >= 0 ? opts.canvas_data_uris?.[n] : undefined;
      if (data !== undefined) { const dims = ["width", "height"].filter((x) => attr(x) !== undefined).map((x) => ` ${x}="${escapeAttr(attr(x)!)}"`).join(""); el.before.push(`<img src="${escapeAttr(data)}" data-grab-canvas-rasterized="${n}"${dims}>`); remove(el); rep.canvases_rasterized++; }
    }
    if (["a", "area"].includes(tag) && attr("href") !== undefined) {
      const u = normalized(baseUrl, attr("href")!, opts);
      if (u) {
        const page = pageLike(u); const extension = ext(u);
        if (!(page && [".html", ".htm"].includes(extension.toLowerCase())) && extension && opts.accept_exts?.size && !opts.accept_exts.has(extension)) { el.before.push("<!--"); el.after.push("-->"); }
        else set(el, "href", sink(u.href, page ? "page" : "asset"));
      }
    }
    if (["iframe", "frame"].includes(tag)) rewriteAttr("src", normalized(baseUrl, attr("src") ?? "", opts) && pageLike(normalized(baseUrl, attr("src") ?? "", opts)!) ? "page" : "asset");
    if (tag === "link" && attr("rel") && ["stylesheet", "icon", "apple-touch-icon", "apple-touch-icon-precomposed", "mask-icon", "manifest", "preload", "prefetch"].some((x) => whitespace(attr("rel")!.toLowerCase()).includes(x)) && attr("href")) {
      const rel = whitespace(attr("rel")!.toLowerCase()); const u = normalized(baseUrl, attr("href")!, opts);
      if (u && (/^\/cdn\/shopifycloud\/checkout-web(?:\/|$)/.test(u.pathname.replace(/\/+$/, "")))) {
        remove(el); rep.shopify_checkout_web_removed++;
      } else if (u && !(rel.some((x) => ["preload", "prefetch"].includes(x)) && ["script", "module"].includes((attr("as") ?? "").toLowerCase()))) {
        if (opts.accept_exts?.size && ext(u) && !opts.accept_exts.has(ext(u))) { el.before.push("<!--"); el.after.push("-->"); }
        else rewriteAttr("href");
      }
    }
    if (tag === "img") {
      if (trackingPixel(el)) { rep.tracking_pixels_removed++; remove(el); }
      else {
        const src = attr("src") ?? attr("data-src");
        if (src) { const path = localPath(baseUrl, src, sink, "asset", opts); if (path !== undefined) { set(el, "src", path); removeAttr(el, "data-src"); } }
        const srcset = attr("srcset") ?? attr("data-srcset");
        if (srcset !== undefined) { set(el, "srcset", rewrite_srcset_value(srcset, (v) => localPath(baseUrl, v, sink, "asset", opts))); removeAttr(el, "data-srcset"); }
      }
    }
    if (["image", "feimage", "use"].includes(tag) && attr("href") && !attr("href")!.startsWith("#")) rewriteAttr("href");
    if (tag === "source") { rewriteAttr("src"); if (attr("srcset") !== undefined) set(el, "srcset", rewrite_srcset_value(attr("srcset")!, (v) => localPath(baseUrl, v, sink, "asset", opts))); }
    if (tag === "video") { rewriteAttr("src"); rewriteAttr("poster"); }
    if (["audio", "track", "embed", "object"].includes(tag)) { rewriteAttr("src"); rewriteAttr("data"); }
    if (attr("style") !== undefined && tag !== "html") set(el, "style", rewrite_css(attr("style")!, baseUrl, sink, opts));
    if (tag === "html" && attr("style") !== undefined) {
      const clean = strip_viewport_styles(attr("style")!); if (clean) set(el, "style", clean); else removeAttr(el, "style");
    }
    if (tag === "input" && selectorEquals(namespace, "type", attr("type"), "hidden")) { rep.hidden_inputs_removed++; remove(el); }
    if (tag === "template" && !has(el, "shadowrootmode")) { rep.templates_removed++; remove(el); }
    if (tag === "base") { rep.base_removed++; remove(el); }
    if (tag === "link" && selectorIncludes(namespace, "rel", attr("rel"), "stylesheet") && (!attr("href") || attr("href") === "")) { rep.empty_stylesheet_links_removed++; remove(el); }
    if ((tag === "style" || (tag === "link" && selectorIncludes(namespace, "rel", attr("rel"), "stylesheet"))) && attr("media") && nonScreen(attr("media")!)) { rep.alt_media_removed++; remove(el); }
    if (tag === "script") { rep.scripts_removed++; remove(el); }
    if (tag === "iframe") removeAttr(el, "srcdoc");
    if (tag === "noscript") {
      if (opts.keep_noscript) { el.removed = true; el.keepContent = true; rep.noscript_unwrapped++; }
      else { remove(el); rep.noscript_removed++; }
    }
    if (tag === "meta" && selectorEquals(namespace, "http-equiv", attr("http-equiv"), "refresh") && (!opts.keep_meta_refresh || (attr("content") ?? "").toLowerCase().includes("javascript:"))) { rep.meta_refresh_removed++; remove(el); }
    if (tag === "meta" && opts.respect_meta_robots && (attr("name") ?? "").toLowerCase() === "robots" && (attr("content") ?? "").split(",").some((x) => trim_whitespace(x).toLowerCase() === "nofollow")) rep.meta_robots_nofollow = true;
    if (tag === "link") {
      const rel = whitespace((attr("rel") ?? "").toLowerCase()); const as = (attr("as") ?? "").toLowerCase(); const href = (attr("href") ?? "").toLowerCase();
      if (rel.some((x) => ["preconnect", "dns-prefetch", "modulepreload"].includes(x) || (["preload", "prefetch"].includes(x) && (as === "script" || href.endsWith(".js"))))) { rep.dead_links_removed++; remove(el); }
    }
    if (!opts.preserve_hidden_states && has(el, "data-grab-hidden")) { rep.computed_hidden_removed++; remove(el); }
    if (has(el, "data-grab-overlay")) { rep.overlays_removed++; remove(el); }
    for (const attribute of el.attrs) {
      if (!attribute.removed && isEventHandlerAttribute(attribute.name)) {
        rep.handlers_removed++;
        attribute.removed = true;
      }
    }
    for (const name of JS_URLS) { const value = attr(name); if (value !== undefined && trim_whitespace(value).toLowerCase().startsWith("javascript:")) { rep.js_urls_neutralized++; if (name === "href") set(el, name, "#"); else removeAttr(el, name); } }
    removeAttr(el, "ping"); removeAttr(el, "attributionsrc");
    const identity = [attr("id"), attr("class"), attr("role")].filter((x): x is string => x !== undefined).join(" ").toLowerCase();
    const protectedUi = ["modal", "dialog", "drawer", "menu", "tooltip", "cookie", "consent", "popup", "newsletter", "overlay"].some((x) => identity.includes(x));
    const loadingUi = ["loading", "skeleton", "placeholder", "spinner", "shimmer"].some((x) => `${attr("id") ?? ""} ${attr("class") ?? ""}`.toLowerCase().includes(x)) || attr("aria-busy") === "true";
    if (!opts.preserve_hidden_states && !protectedUi && !loadingUi && tag !== "img" && attr("style") && hiding(attr("style")!)) { rep.hidden_elements_removed++; remove(el); }
    if (tag === "head") { rep.charset_added = true; el.prepend.unshift('<meta charset="utf-8">'); }
    if (tag === "html" && opts.banner) { rep.banner_added = true; el.prepend.unshift(`<!-- ${opts.banner} -->`); }
    if (!suppressed()) output += el.before.join("");
    if (!suppressed() && !el.removed) output += el.attrs.some((a) => a.changed || a.removed) ? render(el) : raw;
    if (!suppressed()) output += el.prepend.join("");
    const canContent = !el.void && !(namespace !== "html" && el.selfClosing);
    if (canContent) stack.push({ name: tag, textModeAllowed: namespace === "html", dropContent: el.removed && !el.keepContent, removed: el.removed, keepContent: el.keepContent, after: el.after });
    else if (!suppressed()) output += el.after.join("");
    pos = end + 1;
  }
  output = rewrite_style_blocks(output, baseUrl, sink, opts);
  return [output, rep];
}

function findTagEnd(html: string, start: number): number {
  let quote = "";
  for (let i = start + 1; i < html.length; i++) {
    const c = html[i]!;
    if (quote) { if (c === quote) quote = ""; }
    else if (c === '"' || c === "'") quote = c;
    else if (c === ">") return i;
  }
  return -1;
}

export function rewrite_style_blocks(html: string, baseUrl: string, sink: RefSink, options: HtmlOptions = {}): string {
  return map_style_blocks(html, (inner) => rewrite_css(inner, baseUrl, sink, options));
}

export function map_style_blocks(html: string, map: (inner: string) => string): string {
  return html.replace(/(<style\b[^>]*>)([\s\S]*?)(<\/style\s*>)/gi, (_all, open: string, inner: string) => `${open}${map(inner)}</style>`);
}

export function strip_viewport_styles(style: string): string {
  const scale = style.toLowerCase().includes("scale3d(");
  return style.split(";").map(trim_whitespace).filter((x) => x && !x.toLowerCase().startsWith("transform:") && !x.toLowerCase().startsWith("transform-origin:") && !(scale && x.toLowerCase().startsWith("min-height:"))).join("; ");
}

export function scan_tag_attributes(tagText: string): AttributeSpan[] | undefined {
  const p = parseAttrs(tagText); if (!p.name) return undefined;
  const spans: AttributeSpan[] = [];
  for (const attr of p.attrs) {
    const start = tagText.indexOf(attr.raw, tagText.indexOf(attr.rawName));
    const eq = tagText.indexOf("=", start + attr.rawName.length);
    if (eq < 0) spans.push({ name: attr.name, name_raw: attr.rawName, name_start: start, value_start: undefined, value_end: 0, quote: "" });
    else {
      let valueStart = eq + 1; while (/\s/.test(tagText[valueStart] ?? "")) valueStart++;
      const quote = tagText[valueStart] === '"' || tagText[valueStart] === "'" ? tagText[valueStart]! : "";
      if (quote) valueStart++;
      const valueEnd = quote ? tagText.indexOf(quote, valueStart) : (() => { let e = valueStart; while (e < tagText.length && !/[\s>]/.test(tagText[e]!)) e++; return e; })();
      spans.push({ name: attr.name, name_raw: attr.rawName, name_start: start, value_start: valueStart, value_end: valueEnd, quote });
    }
  }
  return spans;
}

export function decode_html_entities(value: string): string {
  return value
    .replace(/&amp;|&AMP;|&#38;|&#x26;|&#X26;/g, "&");
}
export function link_rel_downloadable(rel: string): boolean { return whitespace(rel.toLowerCase()).some((x) => ["stylesheet", "icon", "apple-touch-icon", "apple-touch-icon-precomposed", "mask-icon", "manifest", "preload", "prefetch"].includes(x)); }
export function link_is_script_preload(rel: string, asAttr: string | undefined): boolean { return whitespace(rel.toLowerCase()).some((x) => ["preload", "prefetch"].includes(x)) && !!asAttr && ["script", "module"].includes(asAttr.toLowerCase()); }
export function is_hiding_style(style: string): boolean { return hiding(style); }
export function is_non_screen_media(media: string): boolean { return nonScreen(media); }
export function is_conditional_comment(data: string): boolean { const s = trim_whitespace(data); return s.startsWith("[if") || s.startsWith("<![endif]") || s.startsWith("[endif]"); }
export function escape_double_quotes_only(value: string): string { return escapeAttr(value); }

export function merge_srcset_entries(value: string): string[] {
  const entries: string[] = []; let buffer = "";
  for (const segment of value.split(",")) {
    if (!trim_whitespace(segment)) continue;
    if (!buffer) buffer = segment;
    else if (starts_new_entry(trim_whitespace(segment)) || ends_with_descriptor(buffer)) { entries.push(buffer); buffer = segment; }
    else buffer += `,${segment}`;
  }
  if (trim_whitespace(buffer)) entries.push(buffer);
  return entries;
}
export function starts_new_entry(value: string): boolean { return ["http://", "https://", "/", "./", "../"].some((p) => value.startsWith(p)); }
export function descriptor_pat(value: string): boolean { return /^\d+[wx]$/.test(value); }
export function ends_with_descriptor(entry: string): boolean { return descriptor_pat(split_whitespace(entry).at(-1) ?? ""); }
export function highest_resolution_srcset_entry(entries: Iterable<string>): string | undefined {
  let best: string | undefined; let score = -1;
  for (const entry of entries) {
    let n = 0; for (const part of split_whitespace(entry)) { const m = /^(\d+)[wx]$/.exec(part); if (m) { n = Number(m[1]); break; } }
    if (best === undefined || n >= score) { best = entry; score = n; }
  }
  return best;
}
export function rewrite_srcset_urls(value: string, rewrite: (url: string) => string | undefined): string {
  return merge_srcset_entries(decodeUrlEntities(value)).map((entry) => {
    const [url, ...descriptors] = split_whitespace(entry); if (!url) return trim_whitespace(entry);
    const replacement = rewrite(url); return replacement === undefined ? trim_whitespace(entry) : [replacement, ...descriptors].join(" ");
  }).join(", ");
}
export function rewrite_srcset_value(value: string, rewrite: (url: string) => string | undefined): string {
  const entries = merge_srcset_entries(decodeUrlEntities(value));
  const chosen = highest_resolution_srcset_entry(entries) ?? "";
  return rewrite_srcset_urls(chosen, rewrite);
}
