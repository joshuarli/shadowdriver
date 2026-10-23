import { DownloadError, Downloader } from "../src/download.ts";
import { assert, equal, rejects, serve } from "./support.ts";

test("asset timeout covers a response body that stalls after headers", async () => {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const server = await serve(() => new Response(new ReadableStream<Uint8Array>({
    start(controller) { controller.enqueue(new Uint8Array([1])); timer = setTimeout(() => controller.close(), 200); },
    cancel() { clearTimeout(timer); },
  })));
  try {
    await rejects(() => new Downloader({ timeoutMs: 30 }).get(server.origin, ""), (error) => error instanceof DownloadError && error.variant === "timeout" && error.retryable);
  } finally { clearTimeout(timer); await server.close(); }
});

test("asset connection failures preserve the connect layer", async () => {
  const server = await serve(() => new Response("unused"));
  const url = server.origin;
  await server.close();
  await rejects(() => new Downloader({ httpOnly: true, timeoutMs: 1_000 }).get(url, ""), (error) =>
    error instanceof DownloadError && error.variant === "network" && error.networkKind === "connect" && error.retryable);
});

test("download origin gates reject a zero slot limit", () => {
  let rejected = false;
  try { new Downloader({ maxPerOrigin: 0 }); } catch (error) { rejected = error instanceof RangeError; }
  assert(rejected);
});

test("asset size bound cancels a chunked response as soon as it exceeds the limit", async () => {
  let canceled = false;
  let timer: ReturnType<typeof setInterval> | undefined;
  const server = await serve(() => new Response(new ReadableStream<Uint8Array>({
    start(controller) {
      controller.enqueue(new Uint8Array(32));
      let chunks = 0;
      timer = setInterval(() => {
        if (++chunks >= 20) { clearInterval(timer); controller.close(); }
        else controller.enqueue(new Uint8Array(32));
      }, 10);
    },
    cancel() { canceled = true; clearInterval(timer); },
  })));
  try {
    await rejects(() => new Downloader({ maxBytes: 8, timeoutMs: 100 }).get(server.origin, ""), (error) => error instanceof DownloadError && error.message.includes("maximum size"));
    await new Promise((resolve) => setTimeout(resolve, 20));
    assert(canceled, "oversized body was not canceled");
  } finally { clearInterval(timer); await server.close(); }
});

test("asset minimum-size policy is nonretryable and applies to the response body", async () => {
  let heads = 0;
  let gets = 0;
  const server = await serve((request) => {
    if (request.method === "HEAD") { heads++; return new Response(null, { headers: { "content-length": "5" } }); }
    gets++;
    return new Response("small");
  });
  try {
    await rejects(() => new Downloader({ minBytes: 10 }).get(server.origin, ""), (error) => error instanceof DownloadError && error.retryable === false && error.kind === "too_small");
    equal(heads, 1);
    equal(gets, 0);
    await rejects(() => new Downloader({ minBytes: 10 }).get(server.origin, "", true), (error) => error instanceof DownloadError && error.retryable === false && error.kind === "too_small");
    equal(gets, 1);
  } finally { await server.close(); }
});

test("minimum-size probes cache successful HEAD results without forwarding the referer", async () => {
  let heads = 0;
  let gets = 0;
  const server = await serve((request) => {
    if (request.method === "HEAD") {
      heads++;
      equal(request.headers.get("referer"), null);
      equal(request.headers.get("user-agent"), "grab-test-agent");
      return new Response("long enough body");
    }
    gets++;
    return new Response("long enough body");
  });
  try {
    const downloader = new Downloader({ minBytes: 10, userAgent: "grab-test-agent" });
    await downloader.get(server.origin, "https://example.com/page");
    await downloader.get(server.origin, "https://example.com/page");
    equal(heads, 1);
    equal(gets, 2);
  } finally { await server.close(); }
});

test("download status errors match the Python transient classification", () => {
  for (const status of [403, 408, 425, 429, 500, 503]) {
    equal(new DownloadError(`HTTP ${status}`, status).retryable, true);
  }
  for (const status of [400, 404, 410]) {
    equal(new DownloadError(`HTTP ${status}`, status).retryable, false);
  }
});

test("PDF assets bypass browser-collected response bodies", async () => {
  let gets = 0;
  const server = await serve(() => { gets++; return new Response("network pdf"); });
  const url = `${server.origin}/file.pdf`;
  const downloader = new Downloader();
  downloader.remember([{
    url, body: new TextEncoder().encode("captured pdf"), content_type: "application/pdf", source: "browser",
    metadata: { status: 200, headers: [], header: () => undefined },
  }], [url]);
  try {
    const result = await downloader.get(url, "");
    equal(new TextDecoder().decode(result.bytes), "network pdf");
    equal(gets, 1);
  } finally { await server.close(); }
});

test("asset redirects are returned as the response body and are not followed", async () => {
  const paths: string[] = [];
  const server = await serve((request) => {
    const path = new URL(request.url).pathname;
    paths.push(path);
    return path === "/start" ? new Response("redirect page", { status: 302, headers: { location: "/target" } }) : new Response("target");
  });
  try {
    const response = await new Downloader().get(`${server.origin}/start`, "");
    equal(new TextDecoder().decode(response.bytes), "redirect page");
    equal(response.metadata.header("location"), "/target");
    equal(paths, ["/start"]);
  } finally { await server.close(); }
});

test("Downloader preserves compressed wire bytes and applies the limit before decompression", async () => {
  const gzip = new Uint8Array([0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0xff, 0xcb, 0x48, 0xcd, 0xc9, 0xc9, 0x07, 0x00, 0x86, 0xa6, 0x10, 0x36, 0x05, 0x00, 0x00, 0x00]);
  const encodings: string[] = [];
  const server = await serve((request) => {
    encodings.push(request.headers.get("accept-encoding") ?? "");
    return new Response(gzip, { headers: { "content-encoding": "gzip", "content-length": String(gzip.byteLength), "content-type": "application/octet-stream" } });
  });
  const downloader = new Downloader({ maxBytes: gzip.byteLength });
  try {
    const response = await downloader.get(server.origin, "");
    equal(Array.from(response.bytes), Array.from(gzip));
    equal(response.metadata.header("content-encoding"), "gzip");
    equal(encodings, ["identity"]);
    await rejects(
      () => new Downloader({ maxBytes: gzip.byteLength - 1 }).get(server.origin, ""),
      (error) => error instanceof DownloadError && error.kind === "too_large",
    );
  } finally { downloader.close(); await server.close(); }
});

test("repeated rate limits ban a host at the configured threshold", async () => {
  let requests = 0;
  const server = await serve(() => { requests++; return new Response("slow down", { status: 429, headers: { "retry-after": "0" } }); });
  const downloader = new Downloader({ banThreshold: 1 });
  try {
    await rejects(() => downloader.get(server.origin, ""), (error) => error instanceof DownloadError && error.status === 429);
    await rejects(() => downloader.get(server.origin, ""), (error) => error instanceof DownloadError && error.kind === "host_banned");
    equal(requests, 1);
  } finally { await server.close(); }
});

test("Retry-After accepts unsigned integer seconds and rejects HTTP dates", async () => {
  const cases: Array<[string, number | undefined]> = [
    ["7", 7_000], [" +3 ", 3_000], ["0", 0],
    ["Wed, 21 Oct 2015 07:28:00 GMT", undefined], ["-1", undefined], ["1.5", undefined],
    ["99999999999999999999", undefined], ["18446744073709551615", 120_000],
  ];
  for (const [header, expected] of cases) {
    const server = await serve(() => new Response("slow down", { status: 429, headers: { "retry-after": header } }));
    try {
      await rejects(() => new Downloader().get(server.origin, ""), (error) => error instanceof DownloadError && error.retryAfterMs === expected);
    } finally { await server.close(); }
  }
});

test("HTML challenge bodies served as assets become retryable rate-limit signals", async () => {
  let requests = 0;
  const server = await serve(() => { requests++; return new Response(" \n <html><body>challenge</body></html>", { headers: { "content-type": "text/css" } }); });
  try {
    await rejects(() => new Downloader().get(server.origin, ""), (error) => error instanceof DownloadError && error.status === 429 && error.retryable);
    equal(requests, 1);
  } finally { await server.close(); }
});

test("HTML body detection uses the Python content-type and five-byte boundaries", async () => {
  const cases: Array<[string, string, boolean]> = [
    ["<!DOC", "", true], ["<!DO", "", false], ["<html>", "text/html", false],
    ["<html>", "application/xhtml+xml", false], ["<html>", "application/json", true],
    ["\u000b<html>x", "text/css", false], ["   \n\t", "text/css", false],
  ];
  for (const [body, contentType, challenge] of cases) {
    const server = await serve(() => new Response(body, { headers: { "content-type": contentType } }));
    try {
      if (challenge) await rejects(() => new Downloader().get(server.origin, ""), (error) => error instanceof DownloadError && error.status === 429);
      else equal(new TextDecoder().decode((await new Downloader().get(server.origin, "")).bytes), body);
    } finally { await server.close(); }
  }
});

test("buffered CSS accepts exactly one excess byte and discards that whole chunk", async () => {
  const server = await serve((request) => {
    const chunks = new URL(request.url).pathname === "/one.css" ? [51, 50] : [51, 51];
    return new Response(new ReadableStream<Uint8Array>({ start(controller) { for (const size of chunks) controller.enqueue(new Uint8Array(size).fill(99)); controller.close(); } }), { headers: { "content-type": "text/css" } });
  });
  try {
    const downloader = new Downloader({ maxBytes: 100 });
    equal((await downloader.get(`${server.origin}/one.css`, "")).bytes.byteLength, 0);
    await rejects(() => downloader.get(`${server.origin}/two.css`, ""), (error) => error instanceof DownloadError && error.kind === "too_large");
  } finally { await server.close(); }
});

test("http-only assets downgrade HTTPS URLs without a TLS probe", async () => {
  const paths: string[] = [];
  const server = await serve((request) => { paths.push(new URL(request.url).pathname); return new Response("asset"); });
  try {
    const url = server.origin.replace("http:", "https:");
    const response = await new Downloader({ httpOnly: true }).get(url, "");
    equal(new TextDecoder().decode(response.bytes), "asset");
    equal(paths, ["/"]);
  } finally { await server.close(); }
});

test("HTTP assets probe HTTPS first and fall back when TLS is unavailable", async () => {
  const paths: string[] = [];
  const server = await serve((request) => { paths.push(new URL(request.url).pathname); return new Response("asset"); });
  try {
    const response = await new Downloader({ timeoutMs: 1_000 }).get(server.origin, "");
    equal(new TextDecoder().decode(response.bytes), "asset");
    equal(paths, ["/"]);
  } finally { await server.close(); }
});

test("asset concurrency slots are shared by URLs on the same host", async () => {
  let active = 0;
  let maximum = 0;
  const server = await serve(async () => {
    active++;
    maximum = Math.max(maximum, active);
    await new Promise((resolve) => setTimeout(resolve, 20));
    active--;
    return new Response("asset");
  });
  try {
    const downloader = new Downloader({ maxPerOrigin: 1, timeoutMs: 1_000 });
    await Promise.all([downloader.get(`${server.origin}/a.css`, ""), downloader.get(`${server.origin}/b.css`, "")]);
    equal(maximum, 1);
  } finally { await server.close(); }
});
