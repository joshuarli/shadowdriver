/** CSS reference rewriting shared by inline styles and style blocks. */
import { normalize_reference } from "./reference.ts";

export type RefKind = "page" | "asset";

/** Maps an absolute URL to the local reference written into a capture. */
export type RefSink = (url: string, kind: RefKind) => string;

const URL_RE = /url\(\s*("[^"]*"|'[^']*'|[^)'"]*)\s*\)/gi;
const IMPORT_RE = /@import\s+("[^"]*"|'[^']*')/gi;

export interface CssRewriteOptions {
  sort_query?: boolean;
  strip_www?: boolean;
}

/** Rewrite CSS url() and quoted @import references, preserving unresolved text. */
export function rewrite_css(
  css: string | Uint8Array,
  baseUrl: string,
  sink: RefSink,
  options: CssRewriteOptions = {},
): string {
  const text = typeof css === "string" ? css : new TextDecoder().decode(css);
  const rewrite = (reference: string): string | undefined => {
    if (is_local(reference)) return undefined;
    const absolute = normalize_reference(baseUrl, reference, options);
    return absolute === undefined ? undefined : sink(absolute, "asset");
  };
  return map_references(text, rewrite);
}

/** Rewrite CSS references through a mapping function; `undefined` preserves source. */
export function map_references(input: string, map: (reference: string) => string | undefined): string {
  const unquote = (value: string): string => {
    const trimmed = value.trim();
    return trimmed.length >= 2 && trimmed[0] === trimmed.at(-1) && (trimmed[0] === '"' || trimmed[0] === "'")
      ? trimmed.slice(1, -1)
      : trimmed;
  };
  const escape = (value: string): string => value.replaceAll("\\", "\\\\").replaceAll('"', '\\"').replaceAll("\n", "\\n");
  const imported = input.replace(IMPORT_RE, (whole, raw: string) => {
    const replacement = map(unquote(raw));
    return replacement === undefined ? whole : `@import "${escape(replacement)}"`;
  });
  return imported.replace(URL_RE, (whole, raw: string) => {
    const replacement = map(unquote(raw));
    return replacement === undefined ? whole : `url("${escape(replacement)}")`;
  });
}

export function is_local(reference: string): boolean {
  return reference === "" || reference.startsWith("#") || reference.startsWith("data:");
}

export function unquote(value: string): string {
  const trimmed = value.trim();
  return trimmed.length >= 2 && trimmed[0] === trimmed.at(-1) && (trimmed[0] === '"' || trimmed[0] === "'")
    ? trimmed.slice(1, -1)
    : trimmed;
}

export function escape_css_string(value: string): string {
  return value.replaceAll("\\", "\\\\").replaceAll('"', '\\"').replaceAll("\n", "\\n");
}
