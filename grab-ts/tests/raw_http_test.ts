import { NodeConnection, node_is_error, node_listen, node_read_text_file } from "./support.ts";
import { createSecureServer } from "node:http2";
import { createServer as createHttpsServer } from "node:https";
import { Downloader } from "../src/download.ts";
import { RawHttpClient, RawHttpError, type RawResponse } from "../src/raw_http.ts";
import { assert, equal, serve } from "./support.ts";

test("raw HTTPS transport reuses HTTP/2 sessions and preserves compressed bytes", async () => {
  const cert = await node_read_text_file(new URL("./fixtures/h2-cert.pem", import.meta.url));
  const key = await node_read_text_file(new URL("./fixtures/h2-key.pem", import.meta.url));
  const gzip = new Uint8Array([0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0xff, 0xcb, 0x48, 0xcd, 0xc9, 0xc9, 0x07, 0x00, 0x86, 0xa6, 0x10, 0x36, 0x05, 0x00, 0x00, 0x00]);
  const server = createSecureServer({ key, cert });
  let sessions = 0;
  server.on("session", () => { sessions++; });
  server.on("request", (_request, response) => {
    response.writeHead(200, { "content-type": "application/octet-stream", "content-encoding": "gzip", "content-length": String(gzip.byteLength), "x-dup": ["one", "two"] });
    response.end(gzip);
  });
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
  const address = server.address();
  assert(address !== null && typeof address !== "string");
  const client = new RawHttpClient(cert);
  try {
    const receive = async (): Promise<number[]> => await client.request(new URL(`https://127.0.0.1:${address.port}/gzip`), "GET", {}, 2_000, async (response) => {
        assert(response.status === 200);
        equal(response.headers.get("content-encoding"), "gzip");
        equal(response.headerLines.filter((header) => header.name === "x-dup"), [
          { name: "x-dup", value: "one" },
          { name: "x-dup", value: "two" },
        ]);
        const chunks: Uint8Array[] = [];
        for await (const chunk of response.body) chunks.push(typeof chunk === "string" ? new TextEncoder().encode(chunk) : new Uint8Array(chunk));
        const bytes = new Uint8Array(chunks.reduce((length, chunk) => length + chunk.byteLength, 0));
        let offset = 0;
        for (const chunk of chunks) { bytes.set(chunk, offset); offset += chunk.byteLength; }
        response.cancel();
        return Array.from(bytes);
      });
    const [first, second] = await Promise.all([receive(), receive()]);
    const third = await receive();
    equal([first, second, third], [Array.from(gzip), Array.from(gzip), Array.from(gzip)]);
    equal(sessions, 1);
  } finally {
    client.close();
    await new Promise<void>((resolve) => server.close(() => resolve()));
  }
});

test("raw HTTPS opens a new HTTP/2 session after GOAWAY", async () => {
  const cert = await node_read_text_file(new URL("./fixtures/h2-cert.pem", import.meta.url));
  const key = await node_read_text_file(new URL("./fixtures/h2-key.pem", import.meta.url));
  const server = createSecureServer({ key, cert });
  let sessions = 0;
  server.on("session", (session) => {
    sessions++;
    session.on("stream", (stream, headers) => {
      stream.respond({ ":status": 200 });
      stream.end(headers[":path"] === "/first" ? "first" : "second");
      if (sessions === 1) setTimeout(() => session.goaway(0, stream.id), 20);
    });
  });
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
  const address = server.address();
  assert(address !== null && typeof address !== "string");
  const client = new RawHttpClient(cert);
  try {
    const first = await client.request(new URL(`https://127.0.0.1:${address.port}/first`), "GET", {}, 2_000, rawBodyText);
    await new Promise((resolve) => setTimeout(resolve, 50));
    const second = await client.request(new URL(`https://127.0.0.1:${address.port}/second`), "GET", {}, 2_000, rawBodyText);
    equal([first, second, sessions], ["first", "second", 2]);
  } finally {
    client.close();
    await new Promise<void>((resolve) => server.close(() => resolve()));
  }
});

test("raw HTTP/1 agents share and enforce a 32-socket idle budget", async () => {
  const cert = await node_read_text_file(new URL("./fixtures/h2-cert.pem", import.meta.url));
  const key = await node_read_text_file(new URL("./fixtures/h2-key.pem", import.meta.url));
  const targets: Array<{ origin: string; connections(): number; close(): Promise<void> }> = [];
  const client = new RawHttpClient(cert);
  try {
    for (let index = 0; index < 33; index++) {
      if (index % 2 === 0) {
        const server = await rawHttpServer();
        targets.push({ origin: server.origin, connections: () => server.connections, close: server.close });
      } else {
        const server = createHttpsServer({ key, cert, ALPNProtocols: ["http/1.1"] }, (_request, response) => {
          response.writeHead(200, { "content-length": "2" });
          response.end("ok");
        });
        let connections = 0;
        server.on("secureConnection", () => { connections++; });
        await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
        const address = server.address();
        assert(address !== null && typeof address !== "string");
        targets.push({
          origin: `https://127.0.0.1:${address.port}`,
          connections: () => connections,
          close: () => new Promise<void>((resolve) => server.close(() => resolve())),
        });
      }
      equal(await client.request(new URL(targets[index]!.origin), "GET", {}, 2_000, rawBodyText), "ok");
    }
    equal(targets[0]!.connections(), 1);
    equal(await client.request(new URL(targets[0]!.origin), "GET", {}, 2_000, rawBodyText), "ok");
    equal(targets[0]!.connections(), 2);
    equal(targets[1]!.connections(), 1);
  } finally {
    client.close();
    await Promise.all(targets.map((target) => target.close()));
  }
});

test("raw HTTP/1 and HTTP/2 share a 64-live-connection budget", async () => {
  const cert = await node_read_text_file(new URL("./fixtures/h2-cert.pem", import.meta.url));
  const key = await node_read_text_file(new URL("./fixtures/h2-key.pem", import.meta.url));
  const http1 = await heldHttp1Server();
  const extraHttp1 = await rawHttpServer();
  const http2 = createSecureServer({ key, cert });
  let http2Sessions = 0;
  http2.on("session", () => { http2Sessions++; });
  http2.on("request", (_request, response) => {
    response.writeHead(200, { "content-length": "2" });
    response.end("ok");
  });
  await new Promise<void>((resolve) => http2.listen(0, "127.0.0.1", resolve));
  const address = http2.address();
  assert(address !== null && typeof address !== "string");
  const client = new RawHttpClient(cert);
  const held = Array.from({ length: 64 }, (_, index) => client.request(new URL(`${http1.origin}/held/${index}`), "GET", {}, 5_000, rawBodyText));
  for (const request of held) void request.catch(() => {});
  try {
    await http1.waitForRequests(64);
    const extraOrigin = new URL(extraHttp1.origin);
    const origin = `https://127.0.0.1:${address.port}`;
    const [expiredHttp1, expiredHttp2] = await Promise.all([
      captureError(() => client.request(extraOrigin, "GET", {}, 80, rawBodyText)),
      captureError(() => client.request(new URL(origin), "GET", {}, 80, rawBodyText)),
    ]);
    assert(expiredHttp1 instanceof RawHttpError && expiredHttp1.stage === "timeout");
    assert(expiredHttp2 instanceof RawHttpError && expiredHttp2.stage === "timeout");
    equal(extraHttp1.connections, 0);
    equal(http2Sessions, 0);

    const recoveredHttp1 = client.request(extraOrigin, "GET", {}, 3_000, rawBodyText);
    const recoveredHttp2 = client.request(new URL(origin), "GET", {}, 3_000, rawBodyText);
    await new Promise((resolve) => setTimeout(resolve, 25));
    equal(extraHttp1.connections, 0);
    equal(http2Sessions, 0);
    http1.release("/held/0");
    equal(await held[0], "released");
    equal(await recoveredHttp1, "ok");
    equal(extraHttp1.connections, 1);
    http1.release("/held/1");
    equal(await held[1], "released");
    equal(await recoveredHttp2, "ok");
    equal(http2Sessions, 1);

    http1.releaseAll();
    equal(await Promise.all(held.slice(2)), Array.from({ length: 62 }, () => "released"));
  } finally {
    http1.releaseAll();
    client.close();
    await Promise.allSettled(held);
    await http1.close();
    await extraHttp1.close();
    await new Promise<void>((resolve) => http2.close(() => resolve()));
  }
});

test("raw HTTP/2 evicts the oldest idle session after the shared 32-session budget", async () => {
  const cert = await node_read_text_file(new URL("./fixtures/h2-cert.pem", import.meta.url));
  const key = await node_read_text_file(new URL("./fixtures/h2-key.pem", import.meta.url));
  const servers: Array<{ server: ReturnType<typeof createSecureServer>; origin: string; sessions: number }> = [];
  const client = new RawHttpClient(cert);
  try {
    for (let index = 0; index < 33; index++) {
      const server = createSecureServer({ key, cert });
      const item = { server, origin: "", sessions: 0 };
      server.on("session", () => { item.sessions++; });
      server.on("request", (_request, response) => {
        response.writeHead(200, { "content-length": "2" });
        response.end("ok");
      });
      await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
      const address = server.address();
      assert(address !== null && typeof address !== "string");
      item.origin = `https://127.0.0.1:${address.port}`;
      servers.push(item);
      equal(await client.request(new URL(item.origin), "GET", {}, 2_000, rawBodyText), "ok");
    }
    equal(servers[0]!.sessions, 1);
    equal(await client.request(new URL(servers[0]!.origin), "GET", {}, 2_000, rawBodyText), "ok");
    equal(servers[0]!.sessions, 2);
    equal(servers[1]!.sessions, 1);
  } finally {
    client.close();
    await Promise.all(servers.map(({ server }) => new Promise<void>((resolve) => server.close(() => resolve()))));
  }
});

test("raw HTTPS negotiates TLS 1.2 and TLS 1.3", async () => {
  const cert = await node_read_text_file(new URL("./fixtures/h2-cert.pem", import.meta.url));
  const key = await node_read_text_file(new URL("./fixtures/h2-key.pem", import.meta.url));
  for (const version of ["TLSv1.2", "TLSv1.3"] as const) {
    const server = createSecureServer({ key, cert, minVersion: version, maxVersion: version });
    server.on("request", (_request, response) => {
      response.writeHead(200, { "content-length": "2" });
      response.end("ok");
    });
    await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
    const address = server.address();
    assert(address !== null && typeof address !== "string");
    const client = new RawHttpClient(cert);
    try {
      const body = await client.request(new URL(`https://127.0.0.1:${address.port}/version`), "GET", {}, 2_000, rawBodyText);
      equal(body, "ok");
    } finally {
      client.close();
      await new Promise<void>((resolve) => server.close(() => resolve()));
    }
  }
});

test("raw HTTP/1 transport pools a socket and preserves visible duplicate headers", async () => {
  const server = await rawHttpServer();
  const client = new RawHttpClient();
  try {
    for (const path of ["/first", "/second"]) {
      const body = await client.request(new URL(`${server.origin}${path}`), "GET", {}, 2_000, async (response) => {
        assert(response.status === 200);
        equal(response.headers.get("x-dup"), "one");
        equal(response.headerLines.filter((header) => header.name === "x-dup"), [
          { name: "x-dup", value: "one" },
          { name: "x-dup", value: "two" },
        ]);
        equal(response.headers.get("x-ok"), "ok");
        equal(response.headers.get("x-binary"), null);
        return await rawBodyText(response);
      });
      equal(body, "ok");
    }
    equal(server.connections, 1);
    equal(server.paths, ["/first", "/second"]);
  } finally {
    client.close();
    await server.close();
  }
});

test("raw transport connects localhost names directly to either loopback family", async () => {
  for (const address of ["::1", "127.0.0.1"]) {
    const server = await rawHttpServer({ hostname: address, closeAfterResponse: true });
    const client = new RawHttpClient();
    try {
      for (const hostname of ["localhost", "site.golden.localhost", "Deep.Sub.LOCALHOST."]) {
        try {
          const body = await client.request(new URL(`http://${hostname}:${server.port}/`), "GET", {}, 2_000, async (response) => {
            const value = await rawBodyText(response);
            return `${response.status}:${value}`;
          });
          equal(body, "200:ok");
        } catch (error) {
          throw new Error(`${address} ${hostname}: ${String(error)}`, { cause: error });
        }
      }
      const outsideBoundary = await captureError(() => client.request(new URL(`http://localhost.invalid:${server.port}/`), "GET", {}, 2_000, rawBodyText));
      assert(outsideBoundary instanceof RawHttpError && outsideBoundary.stage === "connect");
    } finally {
      client.close();
      await server.close();
    }
  }
});

test("raw transport exposes response headers before the body arrives", async () => {
  let releaseBody!: () => void;
  const bodyGate = new Promise<void>((resolve) => { releaseBody = resolve; });
  let notifyHeaders!: (status: number) => void;
  const headersArrived = new Promise<number>((resolve) => { notifyHeaders = resolve; });
  const server = await rawHttpServer({
    headThenBody: {
      head: new TextEncoder().encode("HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n"),
      body: new TextEncoder().encode("ok"),
      bodyGate,
    },
  });
  const client = new RawHttpClient();
  try {
    const request = client.request(new URL(server.origin), "GET", {}, 2_000, async (response) => {
      notifyHeaders(response.status);
      return await rawBodyText(response);
    });
    equal(await headersArrived, 200);
    releaseBody();
    equal(await request, "ok");
  } finally {
    releaseBody();
    client.close();
    await server.close();
  }
});

test("Downloader metadata keeps ordered duplicates and visible ASCII only", async () => {
  const server = await rawHttpServer();
  const downloader = new Downloader({ httpOnly: true });
  try {
    const response = await downloader.get(`${server.origin}/metadata`, "");
    equal(response.metadata.status, 200);
    equal(response.metadata.headers.filter((header) => header.name === "x-dup"), [
      { name: "x-dup", value: "one" },
      { name: "x-dup", value: "two" },
    ]);
    equal(response.metadata.header("x-dup"), "one");
    equal(response.metadata.header("x-ok"), "ok");
    equal(response.metadata.header("x-binary"), undefined);
  } finally {
    downloader.close();
    await server.close();
  }
});

test("Downloader sends the non-default Host port without replaying response cookies", async () => {
  const cookies: Array<string | null> = [];
  const hosts: Array<string | null> = [];
  const server = await serve((request) => {
    cookies.push(request.headers.get("cookie"));
    hosts.push(request.headers.get("host"));
    return new Response("ok", { headers: { "set-cookie": "sid=secret; Path=/" } });
  });
  const downloader = new Downloader({ httpOnly: true });
  try {
    for (let index = 0; index < 2; index++) {
      const response = await downloader.get(server.origin, "");
      equal(new TextDecoder().decode(response.bytes), "ok");
    }
    equal(cookies, [null, null]);
    equal(hosts, [new URL(server.origin).host, new URL(server.origin).host]);
  } finally {
    downloader.close();
    await server.close();
  }
});

test("raw HTTPS falls back to HTTP/1 and reuses its pooled TLS socket", async () => {
  const cert = await node_read_text_file(new URL("./fixtures/h2-cert.pem", import.meta.url));
  const key = await node_read_text_file(new URL("./fixtures/h2-key.pem", import.meta.url));
  const server = createHttpsServer({ key, cert, ALPNProtocols: ["http/1.1"] }, (_request, response) => {
    response.writeHead(200, { "content-length": "2" });
    response.end("ok");
  });
  let connections = 0;
  server.on("secureConnection", () => { connections++; });
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
  const address = server.address();
  assert(address !== null && typeof address !== "string");
  const client = new RawHttpClient(cert);
  try {
    for (const path of ["/first", "/second"]) {
      const body = await client.request(new URL(`https://127.0.0.1:${address.port}${path}`), "GET", {}, 2_000, rawBodyText);
      equal(body, "ok");
    }
    equal(connections, 1);
  } finally {
    client.close();
    await new Promise<void>((resolve) => server.close(() => resolve()));
  }
});

test("raw transport tags connection, response read, and timeout failures", async () => {
  const client = new RawHttpClient();
  const unused = await node_listen({ hostname: "127.0.0.1", port: 0 });
  assert(unused.addr.transport === "tcp");
  const unusedPort = unused.addr.port;
  unused.close();
  try {
    const connectError = await captureError(() => client.request(new URL(`http://127.0.0.1:${unusedPort}/`), "GET", {}, 2_000, rawBodyText));
    assert(connectError instanceof RawHttpError && connectError.stage === "connect");

    const truncated = await rawHttpServer({
      closeAfterResponse: true,
      response: new TextEncoder().encode("HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nok"),
    });
    try {
      const readError = await captureError(() => client.request(new URL(truncated.origin), "GET", {}, 2_000, rawBodyText));
      assert(readError instanceof RawHttpError && readError.stage === "read");
    } finally { await truncated.close(); }

    const stalled = await rawHttpServer({ delayMs: 100 });
    try {
      const timeoutError = await captureError(() => client.request(new URL(stalled.origin), "GET", {}, 20, rawBodyText));
      assert(timeoutError instanceof RawHttpError && timeoutError.stage === "timeout");
    } finally { await stalled.close(); }
  } finally { client.close(); }
});

async function rawBodyText(response: RawResponse): Promise<string> {
  const chunks: Uint8Array[] = [];
  for await (const chunk of response.body) chunks.push(typeof chunk === "string" ? new TextEncoder().encode(chunk) : new Uint8Array(chunk));
  response.cancel();
  const bytes = new Uint8Array(chunks.reduce((length, chunk) => length + chunk.byteLength, 0));
  let offset = 0;
  for (const chunk of chunks) { bytes.set(chunk, offset); offset += chunk.byteLength; }
  return new TextDecoder().decode(bytes);
}

async function rawHttpServer(options: { hostname?: string; response?: Uint8Array; delayMs?: number; closeAfterResponse?: boolean; headThenBody?: { head: Uint8Array; body: Uint8Array; bodyGate: Promise<void> } } = {}): Promise<{ origin: string; port: number; connections: number; paths: string[]; close(): Promise<void> }> {
  const hostname = options.hostname ?? "127.0.0.1";
  const listener = await node_listen({ hostname, port: 0 });
  assert(listener.addr.transport === "tcp");
  const paths: string[] = [];
  const active = new Set<NodeConnection>();
  let connections = 0;
  let failure: unknown;
  let closing = false;
  const serving = (async () => {
    try {
      for await (const connection of listener) {
        connections++;
        active.add(connection);
        try {
          await serveHttp1Connection(connection, paths, options);
        } catch (error) {
          if (!closing && !(node_is_error(error, "EBADF"))) failure = error;
        } finally {
          active.delete(connection);
          connection.close();
        }
      }
    } catch (error) {
      if (!closing && !(node_is_error(error, "EBADF"))) failure = error;
    }
  })();
  return {
    origin: hostname.includes(":") ? `http://[${hostname}]:${listener.addr.port}` : `http://${hostname}:${listener.addr.port}`,
    port: listener.addr.port,
    get connections() { return connections; },
    paths,
    close: async () => {
      closing = true;
      listener.close();
      for (const connection of active) connection.close();
      await serving;
      if (failure !== undefined) throw failure;
    },
  };
}

async function heldHttp1Server(): Promise<{ origin: string; waitForRequests(count: number): Promise<void>; release(path: string): void; releaseAll(): void; close(): Promise<void> }> {
  const listener = await node_listen({ hostname: "127.0.0.1", port: 0 });
  assert(listener.addr.transport === "tcp");
  const active = new Set<NodeConnection>();
  const workers = new Set<Promise<void>>();
  const gates = new Map<string, Promise<void>>();
  const openGates = new Map<string, () => void>();
  let requests = 0;
  let closing = false;
  let failure: unknown;
  const hold = (path: string): Promise<void> => {
    let open!: () => void;
    const gate = new Promise<void>((resolve) => { open = resolve; });
    gates.set(path, gate);
    openGates.set(path, open);
    return gate;
  };
  for (let index = 0; index < 64; index++) void hold(`/held/${index}`);
  const defaultGate = hold("*");
  const serving = (async () => {
    try {
      for await (const connection of listener) {
        active.add(connection);
        const worker = (async () => {
          try {
            const path = await readHttpPath(connection);
            requests++;
            await (gates.get(path) ?? defaultGate);
            await writeBytes(connection, new TextEncoder().encode("HTTP/1.1 200 OK\r\nContent-Length: 8\r\nConnection: close\r\n\r\nreleased"));
          } catch (error) {
            if (!closing && !(node_is_error(error, "EBADF"))) failure = error;
          } finally {
            active.delete(connection);
            connection.close();
          }
        })();
        workers.add(worker);
        void worker.finally(() => workers.delete(worker));
      }
    } catch (error) {
      if (!closing && !(node_is_error(error, "EBADF"))) failure = error;
    }
  })();
  return {
    origin: `http://127.0.0.1:${listener.addr.port}`,
    waitForRequests: async (count) => {
      const deadline = Date.now() + 3_000;
      while (requests < count && Date.now() < deadline) await new Promise((resolve) => setTimeout(resolve, 5));
      assert(requests === count, `expected ${count} held requests, received ${requests}`);
    },
    release: (path) => openGates.get(path)?.(),
    releaseAll: () => { for (const open of openGates.values()) open(); },
    close: async () => {
      closing = true;
      for (const open of openGates.values()) open();
      listener.close();
      for (const connection of active) connection.close();
      await serving;
      await Promise.allSettled([...workers]);
      if (failure !== undefined) throw failure;
    },
  };
}

async function readHttpPath(connection: NodeConnection): Promise<string> {
  let pending: Uint8Array<ArrayBufferLike> = new Uint8Array(0);
  let end = findHeaderEnd(pending);
  while (end < 0) {
    const buffer = new Uint8Array(4096);
    const read = await connection.read(buffer);
    if (read === null) throw new Error("HTTP request ended before its headers");
    pending = concatBytes(pending, buffer.subarray(0, read));
    end = findHeaderEnd(pending);
  }
  const firstLine = new TextDecoder().decode(pending.subarray(0, end)).split("\r\n", 1)[0];
  const path = firstLine?.split(" ")[1];
  assert(path !== undefined);
  return path;
}

async function serveHttp1Connection(connection: NodeConnection, paths: string[], options: { response?: Uint8Array; delayMs?: number; closeAfterResponse?: boolean; headThenBody?: { head: Uint8Array; body: Uint8Array; bodyGate: Promise<void> } }): Promise<void> {
  let pending: Uint8Array<ArrayBufferLike> = new Uint8Array(0);
  for (;;) {
    let end = findHeaderEnd(pending);
    while (end < 0) {
      const buffer = new Uint8Array(4096);
      const read = await connection.read(buffer);
      if (read === null) return;
      pending = concatBytes(pending, buffer.subarray(0, read));
      end = findHeaderEnd(pending);
    }
    const head = new TextDecoder().decode(pending.subarray(0, end));
    pending = pending.subarray(end + 4);
    const path = head.split(" ")[1];
    assert(path !== undefined);
    paths.push(path);
    if (options.delayMs !== undefined) await new Promise((resolve) => setTimeout(resolve, options.delayMs));
    if (options.headThenBody !== undefined) {
      await writeBytes(connection, options.headThenBody.head);
      await options.headThenBody.bodyGate;
      await writeBytes(connection, options.headThenBody.body);
    } else {
      await writeBytes(connection, options.response ?? duplicateHeaderResponse());
    }
    if (options.closeAfterResponse) return;
  }
}

function findHeaderEnd(bytes: Uint8Array): number {
  for (let index = 0; index + 3 < bytes.length; index++) {
    if (bytes[index] === 13 && bytes[index + 1] === 10 && bytes[index + 2] === 13 && bytes[index + 3] === 10) return index;
  }
  return -1;
}

function duplicateHeaderResponse(): Uint8Array {
  const prefix = new TextEncoder().encode("HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: keep-alive\r\nX-Dup: one\r\nX-Dup: two\r\nX-Binary: ");
  const suffix = new TextEncoder().encode("\r\nX-Ok: ok\r\n\r\nok");
  const bytes = new Uint8Array(prefix.length + 2 + suffix.length);
  bytes.set(prefix);
  bytes[prefix.length] = 0xff;
  bytes[prefix.length + 1] = 0xfe;
  bytes.set(suffix, prefix.length + 2);
  return bytes;
}

function concatBytes(first: Uint8Array, second: Uint8Array): Uint8Array {
  const result = new Uint8Array(first.length + second.length);
  result.set(first);
  result.set(second, first.length);
  return result;
}

async function writeBytes(connection: NodeConnection, bytes: Uint8Array): Promise<void> {
  let offset = 0;
  while (offset < bytes.length) offset += await connection.write(bytes.subarray(offset));
}

async function captureError(operation: () => Promise<unknown>): Promise<unknown> {
  try { await operation(); }
  catch (error) { return error; }
  throw new Error("operation unexpectedly succeeded");
}
