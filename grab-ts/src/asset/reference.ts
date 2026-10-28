import { normalize, Url } from "../urlx.ts";

export interface ReferenceOptions {
  readonly sort_query?: boolean;
  readonly strip_www?: boolean;
}

/** Crawl keys use the URL contract; document references retain their fragment destination. */
export function normalize_reference(base: string, reference: string, options: ReferenceOptions): string | undefined {
  try {
    const canonical = normalize(Url.parse(base), reference, options.sort_query ?? false, options.strip_www ?? false);
    return `${canonical.toString()}${new URL(reference, base).hash}`;
  } catch { return undefined; }
}
