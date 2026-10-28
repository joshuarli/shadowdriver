import { is_system_error } from "./system_error.ts";
import * as fs from "node:fs/promises";
import { createReadStream } from "node:fs";
import { createServer, type IncomingMessage, type ServerResponse } from "node:http";
import { Readable } from "node:stream";
import { once } from "node:events";
import { extname, join, relative, resolve, sep } from "node:path";

const MIME: Readonly<Record<string, string>> = {
  ".html": "text/html; charset=utf-8", ".json": "application/json; charset=utf-8",
  ".js": "text/javascript; charset=utf-8", ".css": "text/css; charset=utf-8",
  ".svg": "image/svg+xml", ".jpg": "image/jpeg", ".jpeg": "image/jpeg", ".png": "image/png", ".webp": "image/webp",
  ".mp4": "video/mp4", ".webm": "video/webm",
};

/** Inclusive byte ranges let browser video controls seek without reading an entire MP4 into memory. */
function byte_range(value: string | null, size: number): readonly [number, number] | null {
  if (value === null || size === 0) return null;
  const match = /^bytes=(\d*)-(\d*)$/.exec(value);
  if (!match || (!match[1] && !match[2])) throw new Error("invalid range");
  const start = match[1] ? Number(match[1]) : Math.max(0, size - Number(match[2]));
  const end = match[1] && match[2] ? Math.min(size - 1, Number(match[2])) : size - 1;
  if (!Number.isSafeInteger(start) || !Number.isSafeInteger(end) || start < 0 || start >= size || end < start || (!match[1] && Number(match[2]) === 0)) throw new Error("unsatisfiable range");
  return [start, end];
}

async function range_stream(path: string, start: number, length: number): Promise<ReadableStream<Uint8Array>> {
  return Readable.toWeb(createReadStream(path, { start, end: start + length - 1 })) as ReadableStream<Uint8Array>;
}

export async function serve_archive(root = "site", port = 8080, signal?: AbortSignal): Promise<void> {
  if (!Number.isInteger(port) || port < 1 || port > 65535) throw new Error("port must be between 1 and 65535");
  const realRoot = await fs.realpath(resolve(root));
  const handler = async (request: Request): Promise<Response> => {
    if (request.method !== "GET" && request.method !== "HEAD") return new Response("Method not allowed", { status: 405, headers: { Allow: "GET, HEAD" } });
    let path: string;
    try {
      const pathname = decodeURIComponent(new URL(request.url).pathname);
      if (pathname.includes("\0")) return new Response("Bad request", { status: 400 });
      path = await fs.realpath(join(realRoot, pathname === "/" ? "index.html" : pathname.replace(/^\/+/, "")));
      const child = relative(realRoot, path);
      if (child === ".." || child.startsWith(`..${sep}`)) return new Response("Not found", { status: 404 });
      const info = await fs.stat(path);
      if (!info.isFile()) return new Response("Not found", { status: 404 });
      let range: readonly [number, number] | null;
      try { range = byte_range(request.headers.get("range"), info.size); }
      catch { return new Response(null, { status: 416, headers: { "Content-Range": `bytes */${info.size}` } }); }
      const start = range?.[0] ?? 0;
      const end = range?.[1] ?? info.size - 1;
      const headers = new Headers({ "Content-Type": MIME[extname(path).toLowerCase()] ?? "text/html; charset=utf-8", "Accept-Ranges": "bytes", "Content-Length": String(Math.max(0, end - start + 1)) });
      if (range) headers.set("Content-Range", `bytes ${start}-${end}/${info.size}`);
      const body = request.method === "HEAD" ? null : await range_stream(path, start, Math.max(0, end - start + 1));
      return new Response(body, { status: range ? 206 : 200, headers });
    } catch (error) {
      if (is_system_error(error, "ENOENT") || is_system_error(error, "ENOTDIR")) return new Response("Not found", { status: 404 });
      if (error instanceof URIError) return new Response("Bad request", { status: 400 });
      throw error;
    }
  };
  const server = createServer((incoming, outgoing) => { void respond(handler, incoming, outgoing); });
  server.listen(port, "127.0.0.1");
  await once(server, "listening");
  console.log(`Serving ${root}/ at http://127.0.0.1:${port}/`);
  const stop = () => { server.close(); };
  signal?.addEventListener("abort", stop, { once: true });
  if (signal?.aborted) stop();
  try { await once(server, "close"); }
  finally { signal?.removeEventListener("abort", stop); }
}

async function respond(handler: (request: Request) => Promise<Response>, incoming: IncomingMessage, outgoing: ServerResponse): Promise<void> {
  try {
    const url = `http://${incoming.headers.host ?? "127.0.0.1"}${incoming.url ?? "/"}`;
    const init: RequestInit & { duplex?: "half" } = { method: incoming.method ?? "GET", headers: incoming.headers as HeadersInit };
    if (incoming.method !== "GET" && incoming.method !== "HEAD") { init.body = incoming as unknown as BodyInit; init.duplex = "half"; }
    const response = await handler(new Request(url, init));
    outgoing.writeHead(response.status, Object.fromEntries(response.headers));
    if (response.body === null) { outgoing.end(); return; }
    await new Promise<void>((resolve, reject) => {
      Readable.fromWeb(response.body! as unknown as import("node:stream/web").ReadableStream).on("error", reject).pipe(outgoing).on("finish", resolve);
    });
  } catch (error) {
    outgoing.statusCode = 500;
    outgoing.end(error instanceof Error ? error.message : String(error));
  }
}

if (import.meta.main) {
  const controller = new AbortController();
  const stop = () => controller.abort();
  process.on("SIGINT", stop);
  process.on("SIGTERM", stop);
  try { await serve_archive("site", Number(process.argv.slice(2)[0] ?? "8080"), controller.signal); }
  finally { process.off("SIGINT", stop); process.off("SIGTERM", stop); }
}
