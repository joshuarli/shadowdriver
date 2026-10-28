/** URL canonicalization, crawl scope, and URL-to-mirror path contracts. */
import { sha256HexSync } from "shadowdriver";
import { domainToUnicode } from "node:url";

export class UrlxError extends Error {
  override name = "UrlxError";
}

/** The parsed URL fields consumed by grab. */
export class Url {
  constructor(
    public scheme: string,
    public host: string | null,
    public port: number | null,
    public path: string,
    public query: string | null,
    public fragment: string | null,
    public userinfo: string | null = null,
  ) {}

  static parse(input: string): Url {
    const text = preprocess(input);
    if (has_empty_special_host(text)) throw new UrlxError(`empty host: ${JSON.stringify(text)}`);
    let parsed: URL;
    try {
      parsed = new URL(text);
    } catch (error) {
      throw new UrlxError(`invalid URL ${JSON.stringify(text)}: ${String(error)}`);
    }
    if (parsed.hostname.split(".").some((label) => label.startsWith("xn--") && domainToUnicode(label) === label)) {
      throw new UrlxError(`invalid IDNA hostname: ${JSON.stringify(parsed.hostname)}`);
    }
    const scheme = parsed.protocol.slice(0, -1).toLowerCase();
    const host = parsed.hostname === "" ? null : parsed.hostname.toLowerCase();
    const portText = parsed.port;
    const port = portText === "" ? null : Number(portText);
    const path = parsed.pathname;
    const query = parsed.search === "" ? null : parsed.search.slice(1);
    const fragment = parsed.hash === "" ? null : parsed.hash.slice(1);
    const userinfo = parsed.username === "" && parsed.password === ""
      ? null
      : parsed.password === ""
      ? parsed.username
      : `${parsed.username}:${parsed.password}`;
    return new Url(scheme, host, port, path, query, fragment, userinfo);
  }

  authority(): string {
    return `${this.userinfo === null ? "" : `${this.userinfo}@`}${this.host ?? ""}${this.port === null ? "" : `:${this.port}`}`;
  }

  toString(): string {
    const authority = this.host !== null || this.scheme === "file";
    return `${this.scheme}:${authority ? `//${this.authority()}` : ""}${this.path}${this.query === null ? "" : `?${this.query}`}${this.fragment === null ? "" : `#${this.fragment}`}`;
  }

  with(changes: Partial<Url>): Url {
    return new Url(
      changes.scheme ?? this.scheme,
      changes.host === undefined ? this.host : changes.host,
      changes.port === undefined ? this.port : changes.port,
      changes.path ?? this.path,
      changes.query === undefined ? this.query : changes.query,
      changes.fragment === undefined ? this.fragment : changes.fragment,
      changes.userinfo === undefined ? this.userinfo : changes.userinfo,
    );
  }
}

function has_empty_special_host(text: string): boolean {
  const scheme = /^([A-Za-z][A-Za-z0-9+.-]*):/.exec(text)?.[1]?.toLowerCase();
  if (scheme !== "http" && scheme !== "https" && scheme !== "ws" && scheme !== "wss" && scheme !== "ftp") return false;
  let rest = text.slice(text.indexOf(":") + 1);
  const tail = [rest.indexOf("?"), rest.indexOf("#")].filter((index) => index >= 0);
  const limit = tail.length === 0 ? rest.length : Math.min(...tail);
  rest = `${rest.slice(0, limit).replaceAll("\\", "/")}${rest.slice(limit)}`;
  const authorityAndTail = rest.replace(/^\/+/, "");
  const authority = authorityAndTail.split(/[/?#]/, 1)[0] ?? "";
  const address = authority.slice(authority.lastIndexOf("@") + 1);
  const bracket = address.startsWith("[") ? address.indexOf("]") : -1;
  if (address.startsWith("[") && bracket < 0) return false;
  const host = bracket >= 0 ? address.slice(0, bracket + 1) : address.split(":", 1)[0] ?? "";
  if (host !== "") return false;
  const port = bracket >= 0
    ? address.slice(bracket + 1).replace(/^:/, "")
    : address.includes(":")
    ? address.slice(address.indexOf(":") + 1)
    : "";
  return port === "" || (/^\d+$/.test(port) && Number(port) <= 65_535);
}

function preprocess(input: string): string {
  return input.replace(/^[\u0000-\u0020]+|[\u0000-\u0020]+$/g, "").replace(/[\t\n\r]/g, "");
}

export enum Kind {
  PAGE = "page",
  ASSET = "asset",
}

export const DEFAULT_RESERVED = "_grab";
const BINARY_EXTS = new Set([
  ".pdf", ".zip", ".gz", ".tar", ".tgz", ".rar", ".7z", ".dmg", ".exe", ".msi",
  ".png", ".jpg", ".jpeg", ".gif", ".webp", ".svg", ".ico", ".bmp", ".avif",
  ".mp3", ".mp4", ".webm", ".mov", ".avi", ".wav", ".ogg", ".flac", ".woff",
  ".woff2", ".ttf", ".otf", ".eot", ".css", ".js", ".json", ".xml", ".rss",
  ".doc", ".docx", ".xls", ".xlsx", ".ppt", ".pptx", ".csv", ".txt",
]);
export function binary_exts(): ReadonlySet<string> { return BINARY_EXTS; }

export function parse_seed(arg: string, sort_query: boolean, strip_www: boolean, http_only: boolean): Url {
  const seed = arg.trim();
  if (seed === "") throw new UrlxError("empty seed");
  const text = seed.includes("://") ? seed : `${http_only ? "http" : "https"}://${seed}`;
  let url: Url;
  try {
    url = Url.parse(text);
  } catch (error) {
    throw new UrlxError(`parse seed ${JSON.stringify(arg)}: ${String(error)}`);
  }
  if (url.host === null) throw new UrlxError(`seed ${JSON.stringify(arg)} has no host`);
  return canonical(url, true, sort_query, strip_www);
}

export function normalize(base: Url | null, reference: string, sort_query: boolean, strip_www: boolean): Url {
  const ref = preprocess(reference);
  if (ref === "") throw new UrlxError("empty reference");
  if (ref.startsWith("#")) throw new UrlxError("fragment-only reference");
  const low = ref.toLowerCase();
  for (const bad of ["javascript:", "mailto:", "tel:", "data:", "blob:", "about:", "ftp:", "sms:"]) {
    if (low.startsWith(bad)) throw new UrlxError(`non-crawlable scheme: ${bad}`);
  }
  let absolute: Url;
  try {
    const resolved = base === null ? new URL(ref) : new URL(ref, base.toString());
    absolute = Url.parse(resolved.toString());
  } catch (error) {
    throw new UrlxError(`parse ref ${JSON.stringify(reference)}: ${String(error)}`);
  }
  if (absolute.scheme !== "http" && absolute.scheme !== "https") throw new UrlxError(`non-http scheme: ${JSON.stringify(absolute.scheme)}`);
  if (absolute.host === null) throw new UrlxError("reference has no host");
  return canonical(absolute, false, sort_query, strip_www);
}

export function canonicalize(url: Url, sort_query: boolean, strip_www: boolean): Url {
  return canonical(url, false, sort_query, strip_www);
}

export function original_image(url: Url): Url | null {
  if (url.query === null) return null;
  const pairs = url.query.replaceAll(";", "&").split("&");
  if (!pairs.some((part) => part.includes("=") && part.slice(0, part.indexOf("=")) === "width")) return null;
  const kept = pairs.filter((part) => !part.includes("=") || part.slice(0, part.indexOf("=")) !== "width");
  return url.with({ query: kept.join("&") || null });
}

function canonical(url: Url, root: boolean, sortQuery: boolean, stripWww: boolean): Url {
  const scheme = url.scheme.toLowerCase();
  let host = url.host?.toLowerCase() ?? null;
  let port = url.port;
  if ((scheme === "http" && port === 80) || (scheme === "https" && port === 443)) port = null;
  if (stripWww && host !== null) {
    const labels = host.split(".");
    if (labels.length === 3 && labels[0] === "www") host = labels.slice(1).join(".");
  }
  let path = url.path;
  if (path === "") path = root ? "/" : "";
  else {
    const trailing = path.endsWith("/");
    path = clean_path(path);
    if (path === ".") path = "/";
    if (trailing && path !== "/") path += "/";
  }
  let query = url.query ?? "";
  if (sortQuery && query !== "") query = sort_query_pairs(query);
  query = safe_query(query);
  let result = url.with({ scheme, host, port, path, query: query === "" ? null : query, fragment: null });
  if (result.host === "substackcdn.com" && result.path.startsWith("/image/fetch/")) {
    const pos = result.path.lastIndexOf("http");
    if (pos >= 0) result = result.with({ path: `/image/fetch/${result.path.slice(pos)}` });
  }
  return result;
}

function clean_path(path: string): string {
  const out: string[] = [];
  for (const segment of path.split("/")) {
    if (segment === "" || segment === ".") continue;
    if (segment === "..") out.pop();
    else out.push(segment);
  }
  if (out.length === 0) return path.startsWith("/") ? "/" : ".";
  return `${path.startsWith("/") ? "/" : ""}${out.join("/")}`;
}

function sort_query_pairs(raw: string): string {
  return raw.split("&").map((part, index) => ({ part, index, key: part.split("=", 1)[0] ?? "" }))
    .sort((a, b) => a.key < b.key ? -1 : a.key > b.key ? 1 : a.index - b.index)
    .map(({ part }) => part).join("&");
}

function safe_query(raw: string): string {
  const bytes = new TextEncoder().encode(raw);
  let out = "";
  const allowed = "-._~!$&'()*+,;=:@/?";
  const hex = "0123456789ABCDEF";
  for (let i = 0; i < bytes.length; i++) {
    const b = bytes[i]!;
    if (b === 37 && i + 2 < bytes.length && is_hex(bytes[i + 1]!) && is_hex(bytes[i + 2]!)) {
      out += String.fromCharCode(b, bytes[i + 1]!, bytes[i + 2]!);
      i += 2;
    } else if ((b >= 48 && b <= 57) || (b >= 65 && b <= 90) || (b >= 97 && b <= 122) || allowed.includes(String.fromCharCode(b))) {
      out += String.fromCharCode(b);
    } else out += `%${hex[b >> 4]}${hex[b & 15]}`;
  }
  return out;
}
function is_hex(value: number): boolean { return (value >= 48 && value <= 57) || (value >= 65 && value <= 70) || (value >= 97 && value <= 102); }

export enum TraversalDirection { SAME = "same", DOWN = "down", UP = "up" }
export function traversal_direction(referrer: Url, candidate: Url): TraversalDirection {
  const ref = referrer.path.replace(/\/+$/, "").split("/").filter(Boolean);
  const cand = candidate.path.replace(/\/+$/, "").split("/").filter(Boolean);
  let common = 0;
  while (common < Math.min(ref.length, cand.length) && ref[common] === cand[common]) common++;
  const refRemaining = ref.length - common;
  const candRemaining = cand.length - common;
  if (refRemaining === 0 && candRemaining > 0) return TraversalDirection.DOWN;
  if (refRemaining === 0 && candRemaining === 0) return TraversalDirection.SAME;
  return TraversalDirection.UP;
}

export function key(url: Url): string {
  return url.path.length > 1 && url.path.endsWith("/") ? url.with({ path: url.path.slice(0, -1) }).toString() : url.toString();
}

export class SubdomainsNone { readonly kind = "none" as const }
export class SubdomainsAll { readonly kind = "all" as const }
export class SubdomainsSome { readonly kind = "some" as const; constructor(public readonly prefixes: readonly string[]) { this.prefixes = [...prefixes]; } }
export type Subdomains = SubdomainsNone | SubdomainsAll | SubdomainsSome;
export interface ScopeConfig { subdomains: Subdomains; scope_prefix?: string; exclude_paths?: readonly string[] }
export function same_site(seed: Url, url: Url, subdomains: Subdomains): boolean {
  const seedHost = seed.host ?? "";
  const host = url.host ?? "";
  if (seedHost === host) return true;
  if (subdomains.kind === "none") return false;
  if (subdomains.kind === "all") return host.endsWith(`.${seedHost}`);
  return subdomains.prefixes.some((prefix) => host === `${prefix}.${seedHost}` || host.endsWith(`.${prefix}.${seedHost}`));
}
export function same_registrable_domain(seed: Url, url: Url): boolean { return (seed.host ?? "") === (url.host ?? ""); }
export function ext(url: Url): string {
  const segment = last_segment(url.path);
  const dot = segment.lastIndexOf(".");
  return dot < 0 ? "" : segment.slice(dot);
}
export function in_scope(seed: Url, url: Url, cfg: ScopeConfig): boolean {
  if (!same_site(seed, url, cfg.subdomains)) return false;
  if (cfg.scope_prefix && !url.path.startsWith(cfg.scope_prefix)) return false;
  return (cfg.exclude_paths ?? []).every((exclude) => exclude === "" || !url.path.includes(exclude));
}
export function likely_page(url: Url): boolean { return !BINARY_EXTS.has(ext(url).toLowerCase()); }

export const PAGE_DISALLOW = [
  "/admin", "/*/admin", "/cart", "/*/cart", "/checkout", "/*/checkout", "/checkouts", "/*/checkouts", "/orders", "/*/orders", "/account", "/*/account", "/accounts", "/*/accounts", "/services", "/*/services", "/sf_*", "/recommendations/products", "/*/recommendations/products", "/web-pixels@", "/*/web-pixels@", "/customer_authentication", "/*/customer_authentication", "/collections/*sort_by*", "/*/collections/*sort_by*", "/collections/*+*", "/*/collections/*+*", "/blogs/*+*", "/*/blogs/*+*", "/basket", "/*/basket", "/login", "/*/login", "/signin", "/*/signin", "/signup", "/*/signup", "/register", "/*/register", "/wishlist", "/*/wishlist", "/search", "/*/search", "/cdn-cgi", "/*/cdn-cgi",
] as const;
export function substack_archive_page(url: Url): boolean {
  const host = url.host ?? "";
  return host.endsWith("substack.com") && (url.path === "/archive" || url.path.startsWith("/archive/"));
}
function glob_match(pattern: string, path: string): boolean {
  const parts = pattern.split("*");
  let pos = 0;
  for (let i = 0; i < parts.length; i++) {
    if (parts[i] === "") continue;
    const found = path.indexOf(parts[i]!, pos);
    if (found < 0 || (i === 0 && found !== 0)) return false;
    pos = found + parts[i]!.length;
  }
  return true;
}
export function disallowed_page(url: Url): boolean {
  const path = url.path.toLowerCase();
  return PAGE_DISALLOW.some((pattern) => pattern.includes("*") ? glob_match(pattern, path) : path.startsWith(pattern));
}
export function is_tracking_subdomain(host: string): boolean { return host.toLowerCase().split(".").includes("pixel"); }
export function is_shopify_checkout_web(url: Url): boolean {
  const path = url.path.replace(/\/+$/, "");
  return path === "/cdn/shopifycloud/checkout-web" || path.startsWith("/cdn/shopifycloud/checkout-web/");
}
export function blacklisted_asset(url: Url): boolean {
  const path = url.path.replace(/\/+$/, "");
  return is_shopify_checkout_web(url) || last_segment(path) === "favicon.ico" || path.includes("/web-pixels@") || is_cdn_fragment_url(url);
}
function is_cdn_fragment_url(url: Url): boolean {
  const host = url.host ?? "";
  const cdn = host === "substackcdn.com" || host.endsWith(".substackcdn.com");
  const hasSource = url.path.includes("http");
  return url.path.split("/").some((segment) => {
    if (!cdn_param_segment(segment)) return false;
    return !cdn || !hasSource;
  });
}
function cdn_param_segment(segment: string): boolean {
  if (single_cdn_param(segment)) return true;
  if (!segment.includes(",")) return false;
  const pieces = segment.split(",");
  return pieces.length >= 2 && pieces.every(single_cdn_param);
}
function single_cdn_param(segment: string): boolean {
  if (segment.startsWith("$s_!") && segment.endsWith("!")) return true;
  if ((segment.startsWith("w_") || segment.startsWith("h_")) && /^\d*$/.test(segment.slice(2))) return true;
  return ["c_", "f_", "q_", "fl_"].some((prefix) => {
    if (!segment.startsWith(prefix)) return false;
    const rest = segment.slice(prefix.length);
    return rest.length > 0 && [...rest].every((char) => /[A-Za-z0-9_]/.test(char) || ((prefix === "q_" || prefix === "fl_") && char === ":"));
  });
}

const hash = (text: string): string => sha256HexSync(text);
const NAME_MAX = 255;
export function local_path(seed_host: string, url: Url, kind: Kind, reserved: string): string {
  const namespace = reserved === "" ? DEFAULT_RESERVED : reserved;
  const host = url.host ?? "";
  if (kind === Kind.ASSET) {
    const [directory, rawBase] = split_asset(url);
    return join_clean(namespace, host, directory, truncate_name(apply_query(rawBase, url)));
  }
  const directory = collapse_index(url.path.replace(/^\/+|\/+$/g, ""));
  const leaf = apply_query("index.html", url);
  return host.toLowerCase() === seed_host.toLowerCase() ? join_clean(directory, leaf) : join_clean(host, directory, leaf);
}
function split_asset(url: Url): [string, string] {
  const clean = url.path.replace(/^\/+|\/+$/g, "");
  if (clean === "") return ["", "index"];
  if (url.path.endsWith("/")) return [clean, "index"];
  const i = clean.lastIndexOf("/");
  return i >= 0 ? [clean.slice(0, i), clean.slice(i + 1)] : ["", clean];
}
function collapse_index(path: string): string {
  for (const index of ["index.html", "index.htm"]) {
    if (path === index) return "";
    if (path.endsWith(`/${index}`)) return path.slice(0, -index.length - 1);
  }
  return path;
}
function apply_query(name: string, url: Url): string {
  const raw = url.query ?? "";
  if (!raw) return name;
  const dot = name.lastIndexOf(".");
  const tag = `__q-${hash(raw).slice(0, 6)}`;
  return dot > 0 ? `${name.slice(0, dot)}${tag}${name.slice(dot)}` : `${name}${tag}`;
}
function truncate_name(name: string): string {
  if (byte_len(name) <= NAME_MAX) return name;
  const tag = `__t-${hash(name).slice(0, 8)}`;
  const dot = name.lastIndexOf(".");
  const stem = dot > 0 ? name.slice(0, dot) : name;
  const ext = dot > 0 ? name.slice(dot) : "";
  if (byte_len(tag) + byte_len(ext) >= NAME_MAX) return `${take_prefix(stem, NAME_MAX - byte_len(tag))}${tag}`;
  return `${take_prefix(stem, NAME_MAX - byte_len(tag) - byte_len(ext))}${tag}${ext}`;
}
const byte_len = (value: string): number => new TextEncoder().encode(value).length;
function take_prefix(value: string, max: number): string {
  let result = "";
  for (const char of value) { if (byte_len(result + char) > max) break; result += char; }
  return result;
}
function join_clean(...parts: string[]): string { return parts.map((part) => part.replace(/^\/+|\/+$/g, "")).filter(Boolean).join("/"); }
export function mime_to_ext(content_type: string): string | null {
  const type = (content_type.split(";", 1)[0] ?? "").trim();
  return MIME_EXT[type] ?? null;
}
const MIME_EXT: Record<string, string> = {
  "image/png": ".png", "image/jpeg": ".jpg", "image/gif": ".gif", "image/webp": ".webp", "image/svg+xml": ".svg", "image/x-icon": ".ico", "image/vnd.microsoft.icon": ".ico", "image/bmp": ".bmp", "image/tiff": ".tiff", "text/css": ".css", "text/javascript": ".js", "application/javascript": ".js", "text/html": ".html", "text/plain": ".txt", "application/json": ".json", "application/xml": ".xml", "text/xml": ".xml", "application/pdf": ".pdf", "application/zip": ".zip", "application/gzip": ".gz", "application/x-gzip": ".gz", "font/woff": ".woff", "font/woff2": ".woff2", "font/ttf": ".ttf", "application/x-font-ttf": ".ttf", "font/sfnt": ".ttf", "font/otf": ".otf", "application/x-font-opentype": ".otf", "video/mp4": ".mp4", "video/webm": ".webm", "audio/mpeg": ".mp3", "audio/ogg": ".oga",
};

export function rel(from_dir: string, to_file: string): string {
  const from = clean_path(`/${from_dir.replace(/^\/+/, "")}`).split("/").filter(Boolean);
  const to = clean_path(`/${to_file.replace(/^\/+/, "")}`).split("/").filter(Boolean);
  let common = 0;
  while (common < Math.min(from.length, to.length) && from[common] === to[common]) common++;
  const relative = [...Array(from.length - common).fill(".."), ...to.slice(common)];
  if (relative.length === 0) return ".";
  return relative.map(encode_path_segment).join("/");
}
const PCHAR = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~!$&'()*+,;=:@";
function encode_path_segment(segment: string): string {
  let out = "";
  for (const byte of new TextEncoder().encode(segment)) {
    const char = String.fromCharCode(byte);
    out += byte < 128 && PCHAR.includes(char) ? char : `%${byte.toString(16).padStart(2, "0").toUpperCase()}`;
  }
  return out;
}
export function dir(file: string): string { const i = file.lastIndexOf("/"); return i < 0 ? "" : file.slice(0, i); }
function last_segment(path: string): string { const clean = path.replace(/\/+$/, ""); const i = clean.lastIndexOf("/"); return i < 0 ? clean : clean.slice(i + 1); }
