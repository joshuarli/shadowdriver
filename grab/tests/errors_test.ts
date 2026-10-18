import { CrawlError, ErrorKind, kind_from_download_error } from "../src/errors.ts";
import { DownloadError } from "../src/download.ts";
import { equal } from "./support.ts";

Deno.test("error kinds keep their stable persisted spellings", () => {
  equal(ErrorKind, {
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
  });
});

Deno.test("crawl errors retain their reason and optional HTTP status", () => {
  const plain = CrawlError.new(ErrorKind.PAGE_RENDER, "no body");
  equal([plain.kind, plain.reason, plain.http_status], [ErrorKind.PAGE_RENDER, "no body", null]);

  const withStatus = CrawlError.with_status(ErrorKind.ASSET_HTTP, "404", 404);
  equal(withStatus.http_status, 404);
});

Deno.test("download transport stages map to the Python asset error taxonomy", () => {
  for (const stage of ["connect", "read", "other"] as const) {
    const error = new DownloadError(`network ${stage}: failed`, undefined, undefined, "network", stage);
    equal(error.variant, "network");
    equal(error.networkKind, stage);
    equal(kind_from_download_error(error), ErrorKind.ASSET_NETWORK);
  }
  const write = new DownloadError("network write: failed", undefined, undefined, "network", "write");
  equal(kind_from_download_error(write), ErrorKind.ASSET_WRITE);
  const timeout = new DownloadError("request timed out", undefined, undefined, "timeout");
  equal(kind_from_download_error(timeout), ErrorKind.TIMEOUT);
  equal(timeout.retryable, true);
});
