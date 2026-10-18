export type SavedScope = "profile" | "saved";
export type PostType = "image" | "carousel" | "video";

/** Collection identity is independent of the scraped post owner. */
export interface ProfileScope {
  readonly username: string;
  readonly saved: SavedScope;
}

export interface ScrapedPost {
  readonly shortid: string;
  readonly post_type: PostType;
  readonly media_urls: readonly string[];
  readonly username: string | null;
  readonly caption: string | null;
}

export interface Pace {
  readonly inter_post: readonly [number, number];
  readonly modal_think: readonly [number, number];
  readonly slide_render: number;
}

export const FAST: Pace = {
  inter_post: [1.5, 3], modal_think: [0.1, 0.4], slide_render: 0.2,
};

export function profile_arg(value: string): string {
  if (!/^@[A-Za-z0-9._]{1,30}$/.test(value)) throw new Error("expected @profile");
  return value.slice(1);
}

export function validate_shortid(value: string): string {
  if (!/^[A-Za-z0-9_-]+$/.test(value)) throw new Error(`invalid post shortid: ${value}`);
  return value;
}

export function extract_shortid(value: string): string {
  const match = /\/(?:p|reel)\/([A-Za-z0-9_-]+)/.exec(value);
  return validate_shortid(match?.[1] ?? value);
}

export function is_post_type(value: unknown): value is PostType {
  return value === "image" || value === "carousel" || value === "video";
}

export function object(value: unknown): Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value)
    ? value as Record<string, unknown> : {};
}

export function array(value: unknown): unknown[] { return Array.isArray(value) ? value : []; }
export function strings(value: unknown): string[] { return array(value).filter((item): item is string => typeof item === "string"); }
export function text(value: unknown): string | null { return typeof value === "string" ? value : null; }
export function number(value: unknown): number { const result = Number(value ?? 0); return Number.isFinite(result) ? result : 0; }
export function now(): number { return Math.floor(Date.now() / 1000); }

export interface Reporter {
  progress(message: string): void;
  detail(message: string): void;
  warning(message: string): void;
}

export function reporter(prefix: string): Reporter {
  return {
    progress: (message) => console.log(`${prefix} ${message}`),
    detail: (message) => console.log(`${prefix}   ${message}`),
    warning: (message) => console.error(`${prefix} ${message}`),
  };
}
