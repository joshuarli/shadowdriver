/** Stable failure names persisted in crawl state and printed in run summaries. */
export const ErrorKind = {
  ASSET_HTTP: "asset-http",
  ASSET_NETWORK: "asset-network",
  ASSET_TOO_LARGE: "asset-too-large",
  ASSET_TOO_SMALL: "asset-too-small",
  ASSET_WRITE: "asset-write",
  BROWSER_INFRASTRUCTURE: "browser-infrastructure",
  FINALIZATION: "finalization",
  HOST_BANNED: "host-banned",
  PAGE_NOT_FOUND: "page-not-found",
  PAGE_RENDER: "page-render",
  PAGE_WRITE: "page-write",
  PAGE_UNREACHABLE: "page-unreachable",
  PAGE_REWRITE: "page-rewrite",
  RATE_LIMITED: "rate-limited",
  ROBOTS_DENIED: "robots-denied",
  TIMEOUT: "timeout",
} as const;

export type ErrorKind = (typeof ErrorKind)[keyof typeof ErrorKind];

export interface DownloadErrorLike extends Error {
  /** One of `http`, `too_large`, `too_small`, `network`, `timeout`, `host_banned`. */
  readonly variant: string;
  /** HTTP status for the `http` variant. */
  readonly code?: number | null;
  /** Network failure layer for the `network` variant. */
  readonly kind?: string | null;
  readonly networkKind?: string | null;
}

/** One failure with its reason and optional HTTP status. */
export class CrawlError extends Error {
  readonly kind: ErrorKind;
  readonly reason: string;
  readonly http_status: number | null;

  private constructor(kind: ErrorKind, reason: string, http_status: number | null) {
    super(reason);
    this.name = "CrawlError";
    this.kind = kind;
    this.reason = reason;
    this.http_status = http_status;
  }

  static new(kind: ErrorKind, reason: string): CrawlError {
    return new CrawlError(kind, reason, null);
  }

  static with_status(kind: ErrorKind, reason: string, http_status: number): CrawlError {
    return new CrawlError(kind, reason, http_status);
  }

  static from_download_error(error: DownloadErrorLike): CrawlError {
    const status = error.variant === "http" ? error.code ?? null : null;
    return new CrawlError(kind_from_download_error(error), error.message, status);
  }
}

/** Map a transport download failure to the persisted crawl error taxonomy. */
export function kind_from_download_error(error: DownloadErrorLike): ErrorKind {
  switch (error.variant) {
    case "http":
      return ErrorKind.ASSET_HTTP;
    case "too_large":
      return ErrorKind.ASSET_TOO_LARGE;
    case "too_small":
      return ErrorKind.ASSET_TOO_SMALL;
    case "timeout":
      return ErrorKind.TIMEOUT;
    case "host_banned":
      return ErrorKind.HOST_BANNED;
    case "network":
      return (error.networkKind ?? error.kind) === "write" ? ErrorKind.ASSET_WRITE : ErrorKind.ASSET_NETWORK;
    default:
      return ErrorKind.ASSET_NETWORK;
  }
}
