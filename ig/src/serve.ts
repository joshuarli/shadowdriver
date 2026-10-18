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
  const file = await Deno.open(path, { read: true });
  try { await file.seek(start, Deno.SeekMode.Start); }
  catch (error) { file.close(); throw error; }
  let remaining = length;
  let closed = false;
  const close = () => { if (!closed) { closed = true; file.close(); } };
  return new ReadableStream({
    async pull(controller) {
      if (remaining === 0) { close(); controller.close(); return; }
      try {
        const buffer = new Uint8Array(Math.min(64 * 1024, remaining));
        const count = await file.read(buffer);
        if (count === null) { close(); controller.close(); return; }
        remaining -= count;
        controller.enqueue(buffer.subarray(0, count));
        if (remaining === 0) { close(); controller.close(); }
      } catch (error) { close(); controller.error(error); }
    },
    cancel() { close(); },
  });
}

export async function serve_archive(root = "site", port = 8080, signal?: AbortSignal): Promise<void> {
  if (!Number.isInteger(port) || port < 1 || port > 65535) throw new Error("port must be between 1 and 65535");
  const realRoot = await Deno.realPath(resolve(root));
  const server = Deno.serve({ hostname: "127.0.0.1", port, ...(signal === undefined ? {} : { signal }), onListen: () => console.log(`Serving ${root}/ at http://127.0.0.1:${port}/`) }, async (request) => {
    if (request.method !== "GET" && request.method !== "HEAD") return new Response("Method not allowed", { status: 405, headers: { Allow: "GET, HEAD" } });
    let path: string;
    try {
      const pathname = decodeURIComponent(new URL(request.url).pathname);
      if (pathname.includes("\0")) return new Response("Bad request", { status: 400 });
      path = await Deno.realPath(join(realRoot, pathname === "/" ? "index.html" : pathname.replace(/^\/+/, "")));
      const child = relative(realRoot, path);
      if (child === ".." || child.startsWith(`..${sep}`)) return new Response("Not found", { status: 404 });
      const info = await Deno.stat(path);
      if (!info.isFile) return new Response("Not found", { status: 404 });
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
      if (error instanceof Deno.errors.NotFound || error instanceof Deno.errors.NotADirectory) return new Response("Not found", { status: 404 });
      if (error instanceof URIError) return new Response("Bad request", { status: 400 });
      throw error;
    }
  });
  await server.finished;
}

if (import.meta.main) {
  const controller = new AbortController();
  const stop = () => controller.abort();
  Deno.addSignalListener("SIGINT", stop);
  Deno.addSignalListener("SIGTERM", stop);
  try { await serve_archive("site", Number(Deno.args[0] ?? "8080"), controller.signal); }
  finally { Deno.removeSignalListener("SIGINT", stop); Deno.removeSignalListener("SIGTERM", stop); }
}
