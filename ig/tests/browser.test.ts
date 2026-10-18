import { RateLimitTracker, raise_if_login } from "../src/browser.ts";
import { RateLimitError } from "../src/errors.ts";
import { Network } from "shadowdriver/protocol";
import { UblockError } from "shadowdriver";
import { browser_extensions_with, new_tab, with_browser_effects } from "../src/browser.ts";
import { observe_image_urls } from "../src/scraper.ts";
import { SegmentCapture } from "../src/segment_capture.ts";

function assert(value: unknown, message = "assertion failed"): asserts value {
  if (!value) throw new Error(message);
}

function response_event(url: string, status: number, mimeType = "image/jpeg", type = "Image", headers: Record<string, string> = {}): Record<string, unknown> {
  return {
    requestId: "request", loaderId: "loader", timestamp: 1, type, hasExtraInfo: false,
    response: { url, status, statusText: "OK", headers, mimeType, charset: "UTF-8", connectionReused: false, connectionId: 1, encodedDataLength: 10, securityState: "unknown" },
  };
}

function request_event(requestId: string, url: string): Record<string, unknown> {
  return {
    requestId, loaderId: "loader", documentURL: url,
    request: { url, method: "GET", headers: {}, initialPriority: "Medium", referrerPolicy: "strict-origin-when-cross-origin" },
    timestamp: 1, wallTime: 1, initiator: { type: "other" }, redirectHasExtraInfo: false,
  };
}

function video_url(): string {
  const efg = btoa(JSON.stringify({ vencode_tag: "clips.720p" })).replaceAll("+", "-").replaceAll("/", "_").replaceAll("=", "");
  return `https://scontent.cdninstagram.com/video.mp4?efg=${efg}`;
}

Deno.test("browser rate-limit tracking preserves URL and retry delay and raises once", () => {
  const handlers = new Map<string, (event: unknown) => void>();
  const tab = { add_handler(method: string, handler: (event: unknown) => void) { handlers.set(method, handler); } };
  const reports: RateLimitError[] = [];
  const tracker = new RateLimitTracker();
  tracker.attach(tab as never, "POST1", (error) => reports.push(error));
  handlers.get(Network.events.responseReceived.method)?.({
    requestId: "request", loaderId: "loader", timestamp: 1, type: "Document", hasExtraInfo: false,
    response: { url: "https://www.instagram.com/p/POST1/", status: 429, statusText: "Too Many Requests", headers: { "Retry-After": "120" }, mimeType: "text/html", charset: "UTF-8", connectionReused: false, connectionId: 1, encodedDataLength: 0, securityState: "unknown" },
  });
  assert(reports.length === 1 && reports[0]?.shortid === "POST1" && reports[0]?.retry_after === 120);
  let error: unknown;
  try { tracker.raise_if_limited(); } catch (cause) { error = cause; }
  assert(error instanceof RateLimitError && error.url === "https://www.instagram.com/p/POST1/");
  let post_error: unknown;
  try { tracker.raise_if_limited("POST2"); } catch (cause) { post_error = cause; }
  assert(post_error instanceof RateLimitError && post_error.shortid === "POST2" && post_error.retry_after === 120);
  handlers.get(Network.events.responseReceived.method)?.({
    requestId: "request2", loaderId: "loader", timestamp: 2, type: "Document", hasExtraInfo: false,
    response: { url: "https://www.instagram.com/p/POST2/", status: 429, statusText: "Too Many Requests", headers: {}, mimeType: "text/html", charset: "UTF-8", connectionReused: false, connectionId: 1, encodedDataLength: 0, securityState: "unknown" },
  });
  assert(reports.length === 1);
});

Deno.test("browser login guard recognizes the account login route", () => {
  let rejected = false;
  try { raise_if_login("https://www.instagram.com/accounts/login/?next=/"); }
  catch (error) { rejected = String(error).includes("Instagram login required"); }
  assert(rejected);
  raise_if_login("https://www.instagram.com/");
});

Deno.test("browser extension setup suppresses only expected uBlock setup errors", async () => {
  const options = { live: false, extensions: ["custom"], ublock: true, verbose: false };
  const original_error = console.error;
  console.error = () => undefined;
  try {
    const extensions = await browser_extensions_with(options, async () => { throw new UblockError("download unavailable"); });
    assert(JSON.stringify(extensions) === JSON.stringify(["custom"]));
  } finally { console.error = original_error; }
  const failure = new Error("unexpected failure");
  let observed: unknown;
  try { await browser_extensions_with(options, async () => { throw failure; }); }
  catch (error) { observed = error; }
  assert(observed === failure, String(observed));
});

Deno.test("image observation deduplicates Instagram originals and ignores non-image endpoints", () => {
  let handler: ((event: unknown) => void) | undefined;
  const urls = observe_image_urls({ add_handler: (_method: string, callback: (event: unknown) => void) => { handler = callback; } } as never);
  const original = "https://scontent.cdninstagram.com/v/t51.2885-15/image.jpg?stp=dst-jpg_p1080x1080";
  handler?.(response_event(original, 200));
  handler?.(response_event(original, 200));
  handler?.(response_event("https://scontent.cdninstagram.com/avatar.jpg", 200));
  handler?.(response_event("https://example.com/v/t51.2885-15/image.jpg", 200));
  assert(JSON.stringify(urls) === JSON.stringify([original]));
});

Deno.test("new browser tabs block the app's known noisy request", async () => {
  const blocks: unknown[] = [];
  const handlers = new Map<string, (event: unknown) => void>();
  const tab = {
    block_requests: async (rules: unknown[]) => { blocks.push(...rules); },
    add_handler: (method: string, callback: (event: unknown) => void) => { handlers.set(method, callback); },
    close: async () => undefined,
  };
  await new_tab({ new_tab: async () => tab } as never);
  assert(JSON.stringify(blocks) === JSON.stringify([{ protocol: "https", hostname: "edge-chat.facebook.com", pathname: "/mqtt/pull" }]));
  assert(handlers.has(Network.events.responseReceived.method));
  const logs: string[] = [];
  const original_error = console.error;
  console.error = (...values: unknown[]) => { logs.push(values.join(" ")); };
  try {
    handlers.get(Network.events.responseReceived.method)?.(response_event("https://www.instagram.com/p/POST1/", 429));
    handlers.get(Network.events.responseReceived.method)?.(response_event("https://www.instagram.com/p/POST2/", 200));
  } finally { console.error = original_error; }
  assert(logs.length === 1 && logs[0]?.includes("HTTP 429") && logs[0]?.includes("POST1"));
});

Deno.test("tab setup failure remains primary when tab cleanup also fails", async () => {
  const setup_error = new Error("request blocking failed");
  let close_calls = 0;
  const tab = {
    block_requests: async () => { throw setup_error; },
    add_handler: () => undefined,
    close: async () => { close_calls++; throw new Error("tab close failed"); },
  };
  let failure: unknown;
  const original_error = console.error;
  console.error = () => undefined;
  try { await new_tab({ new_tab: async () => tab } as never); }
  catch (error) { failure = error; }
  finally { console.error = original_error; }
  assert(failure === setup_error && close_calls === 1, String(failure));
});

Deno.test("browser session cleanup preserves the operation error", async () => {
  const primary = new Error("scrape failed");
  let close_calls = 0;
  const browser = { close: async () => { close_calls++; throw new Error("browser close failed"); } };
  const tab = {};
  const output: string[] = [];
  const original_error = console.error;
  console.error = (...values: unknown[]) => { output.push(values.join(" ")); };
  let failure: unknown;
  try {
    await with_browser_effects(
      { live: false, extensions: [], ublock: false, verbose: false },
      async () => { throw primary; },
      undefined,
      async () => browser as never,
      async () => tab as never,
    );
  } catch (error) { failure = error; }
  finally { console.error = original_error; }
  assert(failure === primary && close_calls === 1, String(failure));
  assert(output.length === 1 && output[0]?.includes("browser close failed"));
});

Deno.test("tab acquisition failure closes the browser without replacing its cause", async () => {
  const primary = new Error("tab setup failed");
  let close_calls = 0;
  const browser = { close: async () => { close_calls++; throw new Error("browser close failed"); } };
  const output: string[] = [];
  const original_error = console.error;
  console.error = (...values: unknown[]) => { output.push(values.join(" ")); };
  let failure: unknown;
  try {
    await with_browser_effects(
      { live: false, extensions: [], ublock: false, verbose: false },
      async () => undefined,
      undefined,
      async () => browser as never,
      async () => { throw primary; },
    );
  } catch (error) { failure = error; }
  finally { console.error = original_error; }
  assert(failure === primary && close_calls === 1, String(failure));
  assert(output.length === 1 && output[0]?.includes("browser close failed"));
});

Deno.test("browser cancellation waits for active browser shutdown", async () => {
  const controller = new AbortController();
  let shutdown_started!: () => void;
  let release_shutdown!: () => void;
  const shutdown_started_promise = new Promise<void>((resolve) => { shutdown_started = resolve; });
  const shutdown_gate = new Promise<void>((resolve) => { release_shutdown = resolve; });
  let closing: Promise<void> | null = null;
  const browser = { close: async () => {
    if (closing === null) {
      shutdown_started();
      closing = shutdown_gate;
    }
    await closing;
  } };
  const tab = {};
  let operation_started!: () => void;
  const operation_started_promise = new Promise<void>((resolve) => { operation_started = resolve; });
  let finished = false;
  const operation = with_browser_effects(
    { live: false, extensions: [], ublock: false, verbose: false },
    async () => {
      operation_started();
      return await new Promise<never>((_resolve, reject) => controller.signal.addEventListener("abort", () => reject(controller.signal.reason), { once: true }));
    },
    controller.signal,
    async () => browser as never,
    async () => tab as never,
  ).finally(() => { finished = true; });
  await operation_started_promise;
  controller.abort(new Error("cancelled"));
  await shutdown_started_promise;
  await Promise.resolve();
  assert(!finished, "session returned before browser shutdown finished");
  release_shutdown();
  let failure: unknown;
  try { await operation; } catch (error) { failure = error; }
  assert(failure === controller.signal.reason && finished);
});

Deno.test("live browser sessions connect in headful mode", async () => {
  let headless: boolean | undefined;
  const browser = { close: async () => undefined };
  await with_browser_effects(
    { live: true, extensions: [], ublock: false, verbose: false },
    async () => undefined,
    undefined,
    async (options) => { headless = options?.headless; return browser as never; },
    async () => ({} as never),
  );
  assert(headless === false);
});

Deno.test("browser network diagnostics include failed HTTP and transport details", async () => {
  const handlers = new Map<string, (event: unknown) => void>();
  const tab = {
    block_requests: async () => undefined,
    add_handler: (method: string, callback: (event: unknown) => void) => { handlers.set(method, callback); },
    close: async () => undefined,
  };
  const output: string[] = [];
  const original_error = console.error;
  console.error = (...values: unknown[]) => { output.push(values.join(" ")); };
  try {
    const normal_handlers = new Map<string, (event: unknown) => void>();
    const normal_tab = {
      block_requests: async () => undefined,
      add_handler: (method: string, callback: (event: unknown) => void) => { normal_handlers.set(method, callback); },
      close: async () => undefined,
    };
    await new_tab({ new_tab: async () => normal_tab } as never);
    normal_handlers.get(Network.events.requestWillBeSent.method)?.(request_event("default", "https://cdn.example/default-fail"));
    normal_handlers.get(Network.events.loadingFailed.method)?.({ requestId: "default", timestamp: 1, type: "Image", errorText: "net::ERR_FAILED", canceled: false });
    assert(output.length === 1 && output[0]?.includes("FAILED https://cdn.example/default-fail"));
    output.length = 0;
    await new_tab({ new_tab: async () => tab } as never, { live: false, extensions: [], ublock: false, verbose: true });
    handlers.get(Network.events.responseReceived.method)?.(response_event("https://cdn.example/fail", 503));
    handlers.get(Network.events.requestWillBeSent.method)?.(request_event("1", "https://cdn.example/fail"));
    handlers.get(Network.events.loadingFailed.method)?.({ requestId: "1", timestamp: 1, type: "Image", errorText: "net::ERR_FAILED", canceled: false });
    handlers.get(Network.events.requestWillBeSent.method)?.(request_event("2", "https://cdn.example/canceled"));
    handlers.get(Network.events.loadingFailed.method)?.({ requestId: "2", timestamp: 1, type: "Image", errorText: "net::ERR_ABORTED", canceled: true });
  } finally { console.error = original_error; }
  assert(output.length === 2 && output[0]?.includes("HTTP 503") && output[1]?.includes("net::ERR_FAILED"));
});

Deno.test("blocked client errors stay silent unless verbose requests one notice per URL", async () => {
  const original_error = console.error;
  const output: string[] = [];
  console.error = (...values: unknown[]) => { output.push(values.join(" ")); };
  const make_tab = () => {
    const handlers = new Map<string, (event: unknown) => void>();
    return {
      tab: {
        block_requests: async () => undefined,
        add_handler: (method: string, callback: (event: unknown) => void) => { handlers.set(method, callback); },
        close: async () => undefined,
      },
      handlers,
    };
  };
  try {
    const normal = make_tab();
    await new_tab({ new_tab: async () => normal.tab } as never);
    const blocked_url = "https://cdn.example/script.js?token=1";
    normal.handlers.get(Network.events.requestWillBeSent.method)?.(request_event("normal", blocked_url));
    normal.handlers.get(Network.events.loadingFailed.method)?.({ requestId: "normal", timestamp: 1, type: "Script", errorText: "net::ERR_BLOCKED_BY_CLIENT", canceled: false });
    assert(output.length === 0);
    const verbose = make_tab();
    await new_tab({ new_tab: async () => verbose.tab } as never, { live: false, extensions: [], ublock: false, verbose: true });
    for (const requestId of ["first", "second"]) {
      verbose.handlers.get(Network.events.requestWillBeSent.method)?.(request_event(requestId, blocked_url));
      verbose.handlers.get(Network.events.loadingFailed.method)?.({ requestId, timestamp: 1, type: "Script", errorText: "net::ERR_BLOCKED_BY_CLIENT", canceled: false });
    }
  } finally { console.error = original_error; }
  assert(Number(output.length) === 1 && output[0]?.includes("[ublock] cdn.example/script.js?token=1"));
});

Deno.test("video response bodies become complete captured tracks after loading finishes", async () => {
  const handlers = new Map<string, (event: unknown) => void>();
  const bytes = new Uint8Array([1, 2, 3, 4]);
  const body = btoa(String.fromCharCode(...bytes));
  const tab = {
    add_handler: (method: string, handler: (event: unknown) => void) => { handlers.set(method, handler); },
    send: async () => ({ base64Encoded: true, body }),
  };
  const capture = new SegmentCapture();
  capture.attach(tab as never);
  const url = `https://cdninstagram.com/video.mp4?efg=${btoa(JSON.stringify({ vencode_tag: "clips.720p" })).replaceAll("=", "")}`;
  handlers.get(Network.events.responseReceived.method)?.(response_event(url, 200, "video/mp4", "Media"));
  handlers.get(Network.events.loadingFinished.method)?.({ requestId: "request", timestamp: 1, encodedDataLength: bytes.length });
  await capture.drain();
  assert(capture.is_complete(url) && capture.assemble(url)?.join(",") === bytes.join(","));
});

Deno.test("failed and unsuccessful video responses never become captured media", async () => {
  const handlers = new Map<string, (event: unknown) => void>();
  let body_reads = 0;
  const tab = {
    add_handler: (method: string, handler: (event: unknown) => void) => { handlers.set(method, handler); },
    send: async () => { body_reads++; throw new Error("response body unavailable"); },
  };
  const capture = new SegmentCapture();
  capture.attach(tab as never);
  const failed_url = `${video_url()}&bytestart=0&byteend=5`;
  handlers.get(Network.events.responseReceived.method)?.(response_event(failed_url, 200, "video/mp4", "Media", { "Content-Range": "bytes 0-5/6" }));
  handlers.get(Network.events.loadingFailed.method)?.({ requestId: "request", timestamp: 1, type: "Media", errorText: "net::ERR_FAILED", canceled: false });
  handlers.get(Network.events.loadingFinished.method)?.({ requestId: "request", timestamp: 1, encodedDataLength: 6 });
  handlers.get(Network.events.responseReceived.method)?.(response_event("https://scontent.cdninstagram.com/error.mp4", 503, "video/mp4", "Media"));
  handlers.get(Network.events.loadingFinished.method)?.({ requestId: "request", timestamp: 2, encodedDataLength: 6 });
  await capture.drain();
  assert(body_reads === 0 && !capture.is_complete(failed_url));
});

Deno.test("video response body failures are drained and left to the fallback path", async () => {
  const handlers = new Map<string, (event: unknown) => void>();
  const tab = {
    add_handler: (method: string, handler: (event: unknown) => void) => { handlers.set(method, handler); },
    send: async () => { throw new Error("response body unavailable"); },
  };
  const capture = new SegmentCapture();
  capture.attach(tab as never);
  const url = `${video_url()}&bytestart=0&byteend=5`;
  handlers.get(Network.events.responseReceived.method)?.(response_event(url, 200, "video/mp4", "Media", { "Content-Range": "bytes 0-5/6" }));
  handlers.get(Network.events.loadingFinished.method)?.({ requestId: "request", timestamp: 1, encodedDataLength: 6 });
  await capture.drain();
  const bases = capture.known_bases();
  assert(bases.size === 1);
  assert(!capture.is_complete([...bases][0]!));
});

Deno.test("video observation caps concurrent response-body reads at four", async () => {
  const handlers = new Map<string, (event: unknown) => void>();
  const releases: Array<() => void> = [];
  let active_reads = 0;
  let maximum_active_reads = 0;
  const tab = {
    add_handler: (method: string, handler: (event: unknown) => void) => { handlers.set(method, handler); },
    send: async () => {
      active_reads++;
      maximum_active_reads = Math.max(maximum_active_reads, active_reads);
      return await new Promise<{ base64Encoded: boolean; body: string }>((resolve) => releases.push(() => { active_reads--; resolve({ base64Encoded: false, body: "video" }); }));
    },
  };
  const capture = new SegmentCapture();
  capture.attach(tab as never);
  for (let index = 0; index < 5; index++) {
    const response = response_event(`${video_url()}&request=${index}`, 200, "video/mp4", "Media") as Record<string, unknown>;
    response.requestId = `request-${index}`;
    handlers.get(Network.events.responseReceived.method)?.(response);
  }
  for (let index = 0; index < 5; index++) {
    handlers.get(Network.events.loadingFinished.method)?.({ requestId: `request-${index}`, timestamp: index, encodedDataLength: 5 });
  }
  await Promise.resolve();
  assert(maximum_active_reads === 4, `observed ${maximum_active_reads} concurrent reads`);
  for (const release of releases) release();
  await capture.drain();
});

Deno.test("video observation evicts the oldest unfinished request at its metadata limit", async () => {
  const handlers = new Map<string, (event: unknown) => void>();
  const read_ids: string[] = [];
  const tab = {
    add_handler: (method: string, handler: (event: unknown) => void) => { handlers.set(method, handler); },
    send: async (command: { params: { requestId: string } }) => { read_ids.push(command.params.requestId); return { base64Encoded: false, body: "video" }; },
  };
  const capture = new SegmentCapture();
  capture.attach(tab as never);
  for (let index = 0; index <= 256; index++) {
    const response = response_event(`${video_url()}&request=${index}`, 200, "video/mp4", "Media") as Record<string, unknown>;
    response.requestId = `request-${index}`;
    handlers.get(Network.events.responseReceived.method)?.(response);
  }
  handlers.get(Network.events.loadingFinished.method)?.({ requestId: "request-0", timestamp: 0, encodedDataLength: 5 });
  handlers.get(Network.events.loadingFinished.method)?.({ requestId: "request-256", timestamp: 256, encodedDataLength: 5 });
  await capture.drain();
  assert(read_ids.length === 1 && read_ids[0] === "request-256", read_ids.join(", "));
});
