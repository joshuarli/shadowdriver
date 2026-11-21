import type { JSONValue } from "../src/types.ts";
import { fileURLToPath } from "node:url";
import { createServer } from "node:http";
import { WebSocket as NodeWebSocket, WebSocketServer } from "ws";
import { once } from "node:events";
import { join } from "node:path";

export async function tempProfileDirectory(prefix: string): Promise<string> {
  const root = fileURLToPath(new URL("../../.work/tmp/", import.meta.url));
  await mkdir(root, { recursive: true });
  return await mkdtemp(join(root, prefix));
}

export function assert(condition: unknown, message = "assertion failed"): asserts condition {
  if (!condition) throw new Error(message);
}

export function equal(actual: unknown, expected: unknown): void {
  assert(JSON.stringify(actual) === JSON.stringify(expected), `expected ${JSON.stringify(expected)}, got ${JSON.stringify(actual)}`);
}

export async function rejects(operation: () => Promise<unknown>, check: (error: unknown) => boolean): Promise<unknown> {
  try { await operation(); }
  catch (error) { assert(check(error), `unexpected error: ${String(error)}`); return error; }
  throw new Error("operation unexpectedly succeeded");
}

export interface Command {
  id: number;
  method: string;
  params: Record<string, JSONValue>;
  sessionId?: string;
}

type CommandHandler = (command: Command, peer: CdpPeer, socket: NodeWebSocket) => void | Promise<void>;

export class CdpPeer {
  readonly commands: Command[] = [];
  readonly #server = createServer();
  readonly #webSockets = new WebSocketServer({ noServer: true });
  readonly #sockets = new Set<NodeWebSocket>();
  #target = 0;

  private constructor(handler?: CommandHandler) {
    this.#server.on("upgrade", (request, socket, head) => this.#webSockets.handleUpgrade(request, socket, head, (webSocket) => {
      this.#webSockets.emit("connection", webSocket, request);
    }));
    this.#webSockets.on("connection", (socket: NodeWebSocket) => {
      this.#sockets.add(socket);
      socket.addEventListener("close", () => this.#sockets.delete(socket));
      socket.addEventListener("message", (event) => {
        const command = JSON.parse(String(event.data)) as Command;
        this.commands.push(command);
        const result = handler === undefined ? this.respond(command, socket) : handler(command, this, socket);
        if (result instanceof Promise) result.catch(() => socket.close());
      });
    });
  }

  static async start(handler?: CommandHandler): Promise<CdpPeer> {
    const peer = new CdpPeer(handler);
    peer.#server.listen(0, "127.0.0.1");
    await once(peer.#server, "listening");
    return peer;
  }

  get endpoint(): string {
    const address = this.#server.address();
    assert(address !== null && typeof address !== "string");
    return `ws://127.0.0.1:${address.port}/devtools/browser/test`;
  }

  reply(command: Command, socket: NodeWebSocket, result: JSONValue = {}): void {
    if (socket.readyState === NodeWebSocket.OPEN) socket.send(JSON.stringify({ id: command.id, result }));
  }

  event(socket: NodeWebSocket, method: string, params: JSONValue, sessionId?: string): void {
    socket.send(JSON.stringify({ method, params, ...(sessionId === undefined ? {} : { sessionId }) }));
  }

  respond(command: Command, socket: NodeWebSocket): void {
    switch (command.method) {
      case "Target.createTarget": this.reply(command, socket, { targetId: `target-${++this.#target}` }); return;
      case "Target.attachToTarget": this.reply(command, socket, { sessionId: `session-${String(command.params.targetId)}` }); return;
      case "Target.getTargets": this.reply(command, socket, { targetInfos: [] }); return;
      case "Browser.getVersion": this.reply(command, socket, { product: "Chromium/test", revision: "test", protocolVersion: "1.3", userAgent: "test", jsVersion: "test" }); return;
      case "Page.addScriptToEvaluateOnNewDocument": this.reply(command, socket, { identifier: "script" }); return;
      case "Target.closeTarget": this.reply(command, socket, { success: true }); return;
      case "Page.navigate":
        this.event(socket, "Network.responseReceived", {
          requestId: "document", type: "Document", frameId: "main", loaderId: "loader", timestamp: 0, hasExtraInfo: false,
          response: { url: command.params.url ?? "", status: 200, statusText: "OK", mimeType: "text/html", charset: "utf-8", headers: { "Content-Type": "text/html" }, connectionReused: false, connectionId: 0, encodedDataLength: 100, securityState: "secure" },
        }, command.sessionId);
        this.event(socket, "Network.loadingFinished", { requestId: "document", timestamp: 0, encodedDataLength: 100 }, command.sessionId);
        this.reply(command, socket, { frameId: "main" }); return;
      case "Runtime.evaluate": {
        const source = String(command.params.expression);
        const value: JSONValue = source.includes("__shadowdriverPageFingerprint") ? JSON.stringify({
          text: "test", textTruncated: false, elementCount: 5, linkCount: 0, imageCount: 0, loadedImageCount: 0,
          stylesheetCount: 0, controlCount: 0, documentWidth: 1920, documentHeight: 947, viewportWidth: 1920, viewportHeight: 947,
        }) : source.includes("html:") ? JSON.stringify({
          html: "<html><head><title>test</title></head><body>test</body></html>", url: "https://example.com/", title: "test", canvases: [], readiness: { termination: "stable", terminationReason: "stable" },
        }) : source === "document.readyState" ? "complete" : null;
        this.reply(command, socket, { result: { type: typeof value === "string" ? "string" : "object", value } }); return;
      }
      default: this.reply(command, socket);
    }
  }

  async disconnect(): Promise<void> {
    await Promise.all([...this.#sockets].map((socket) => new Promise<void>((resolve) => {
      if (socket.readyState === NodeWebSocket.CLOSED) { resolve(); return; }
      socket.addEventListener("close", () => resolve(), { once: true });
      socket.close();
    })));
  }

  async close(): Promise<void> {
    await this.disconnect();
    await new Promise<void>((resolve, reject) => this.#server.close((error) => error === undefined ? resolve() : reject(error)));
  }
}

import { link, lstat, mkdir, mkdtemp, open, readFile, readdir, realpath, rm, stat, symlink, writeFile } from "node:fs/promises";
import { lstatSync, mkdirSync, readFileSync, readlinkSync, readdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import type { Stats } from "node:fs";
import { constants as signalNumbers } from "node:os";
import { createServer as createHttpServer, type IncomingMessage, type ServerResponse } from "node:http";
import { createConnection, createServer as createNetServer, type Socket } from "node:net";
import { spawn, type ChildProcess } from "node:child_process";
import { on } from "node:events";
import { tmpdir } from "node:os";
import { randomUUID } from "node:crypto";

export type NodeNetAddress = { transport: "tcp"; port: number };

export class FinWithholdingRelay {
  readonly #server = createNetServer();
  readonly #clients = new Set<Socket>();
  readonly #clientClosed = new Map<Socket, Promise<void>>();

  private constructor(upstreamPort: number) {
    this.#server.on("connection", (client) => {
      this.#clients.add(client);
      this.#clientClosed.set(client, new Promise((resolve) => client.once("close", () => resolve())));
      const upstream = createConnection(upstreamPort, "127.0.0.1");
      client.on("data", (chunk) => upstream.write(chunk));
      upstream.on("data", (chunk) => client.write(chunk));
      client.on("end", () => upstream.end());
      client.on("close", () => { this.#clients.delete(client); upstream.destroy(); });
      client.on("error", () => upstream.destroy());
      upstream.on("error", () => undefined);
    });
  }

  static async start(upstreamPort: number): Promise<FinWithholdingRelay> {
    const relay = new FinWithholdingRelay(upstreamPort);
    relay.#server.listen(0, "127.0.0.1");
    await once(relay.#server, "listening");
    return relay;
  }

  get port(): number {
    const address = this.#server.address();
    assert(address !== null && typeof address !== "string");
    return address.port;
  }

  get open_clients(): number { return this.#clients.size; }

  async clients_closed(timeoutMs: number): Promise<boolean> {
    const closed = Promise.all(this.#clientClosed.values()).then(() => true);
    let timer: ReturnType<typeof setTimeout> | undefined;
    const expired = new Promise<boolean>((resolve) => { timer = setTimeout(() => resolve(false), timeoutMs); });
    try { return await Promise.race([closed, expired]); } finally { clearTimeout(timer); }
  }

  async close(): Promise<void> {
    for (const client of this.#clients) client.destroy();
    await new Promise<void>((resolve) => this.#server.close(() => resolve()));
  }
}

export class NodeConnection {
  constructor(readonly socket: Socket) {}
  async read(buffer: Uint8Array): Promise<number | null> {
    for (;;) {
      const chunk = this.socket.read(buffer.byteLength) as Buffer | null;
      if (chunk !== null) { buffer.set(chunk); return chunk.byteLength; }
      if (this.socket.destroyed) return null;
      const open = await Promise.race([
        once(this.socket, "readable").then(() => true),
        once(this.socket, "end").then(() => false),
      ]);
      if (!open) return null;
    }
  }
  write(bytes: Uint8Array): Promise<number> {
    return new Promise((resolve, reject) => this.socket.write(bytes, (error) => error === undefined ? resolve(bytes.byteLength) : reject(error)));
  }
  close(): void { this.socket.destroy(); }
}

export class NodeListener implements AsyncIterable<NodeConnection> {
  readonly addr: NodeNetAddress;
  constructor(readonly server: ReturnType<typeof createNetServer>) {
    const address = server.address();
    if (address === null || typeof address === "string") throw new Error("TCP server did not bind");
    this.addr = { transport: "tcp", port: address.port };
  }
  async *[Symbol.asyncIterator](): AsyncIterator<NodeConnection> {
    for await (const [socket] of on(this.server, "connection", { close: ["close"] })) yield new NodeConnection(socket as Socket);
  }
  close(): void { this.server.close(); }
}

export interface NodeCommandOptions {
  args?: readonly string[];
  cwd?: string | URL;
  env?: NodeJS.ProcessEnv;
  stdin?: "piped" | "null" | "inherit";
  stdout?: "piped" | "null" | "inherit";
  stderr?: "piped" | "null" | "inherit";
  signal?: AbortSignal;
}

export interface NodeCommandOutput {
  success: boolean;
  code: number;
  signal: NodeJS.Signals | null;
  stdout: Buffer;
  stderr: Buffer;
}

function stdio(mode: NodeCommandOptions["stdin"]): "pipe" | "ignore" | "inherit" {
  return mode === "piped" ? "pipe" : mode === "null" || mode === undefined ? "ignore" : "inherit";
}

function exit_code(code: number | null, signal: NodeJS.Signals | null): number {
  if (code !== null) return code;
  if (signal === null) return 1;
  const signalNumber = signalNumbers.signals[signal];
  if (signalNumber === undefined) throw new Error(`unknown process signal ${signal}`);
  return 128 + signalNumber;
}

export class NodeChildProcess {
  readonly status: Promise<NodeCommandOutput>;
  constructor(readonly child: ChildProcess) {
    this.status = new Promise((resolve, reject) => {
      child.once("error", reject);
      child.once("close", (code, signal) => {
        const exitCode = exit_code(code, signal);
        resolve({ success: exitCode === 0, code: exitCode, signal, stdout: Buffer.alloc(0), stderr: Buffer.alloc(0) });
      });
    });
  }
  kill(signal?: NodeJS.Signals): boolean { return this.child.kill(signal); }
  unref(): void { this.child.unref(); }
}

export class NodeCommand {
  constructor(readonly binary: string, readonly options: NodeCommandOptions = {}) {}
  spawn(): NodeChildProcess {
    return new NodeChildProcess(spawn(this.binary, [...(this.options.args ?? [])], {
      cwd: this.options.cwd instanceof URL ? fileURLToPath(this.options.cwd) : this.options.cwd,
      env: this.options.env === undefined ? process.env : { ...process.env, ...this.options.env },
      stdio: [stdio(this.options.stdin), stdio(this.options.stdout), stdio(this.options.stderr)],
      signal: this.options.signal,
    }));
  }
  async output(): Promise<NodeCommandOutput> {
    const child: ChildProcess = spawn(this.binary, [...(this.options.args ?? [])], {
      cwd: this.options.cwd instanceof URL ? fileURLToPath(this.options.cwd) : this.options.cwd,
      env: this.options.env === undefined ? process.env : { ...process.env, ...this.options.env },
      stdio: [stdio(this.options.stdin), "pipe", "pipe"],
      signal: this.options.signal,
    });
    const stdout: Buffer[] = [];
    const stderr: Buffer[] = [];
    child.stdout?.on("data", (chunk: Buffer) => stdout.push(chunk));
    child.stderr?.on("data", (chunk: Buffer) => stderr.push(chunk));
    const status = await new Promise<{ code: number | null; signal: NodeJS.Signals | null }>((resolve, reject) => {
      child.once("error", reject);
      child.once("close", (code, signal) => resolve({ code, signal }));
    });
    const code = exit_code(status.code, status.signal);
    return { ...status, code, success: code === 0, stdout: Buffer.concat(stdout), stderr: Buffer.concat(stderr) };
  }
}

export async function node_listen(options: string | { hostname?: string; port?: number }, defaultPort = 0): Promise<NodeListener> {
  const hostname = typeof options === "string" ? options : options.hostname ?? "127.0.0.1";
  const port = typeof options === "string" ? defaultPort : options.port ?? 0;
  const server = createNetServer();
  server.listen(port, hostname);
  await once(server, "listening");
  return new NodeListener(server);
}

export async function node_make_temp_dir(options: { dir?: string; prefix?: string } = {}): Promise<string> {
  const root = options.dir ?? fileURLToPath(new URL("../../.work/tmp/", import.meta.url));
  await mkdir(root, { recursive: true });
  return await mkdtemp(join(root, options.prefix ?? "tmp-"));
}

export async function node_make_temp_file(options: { dir?: string; prefix?: string } = {}): Promise<string> {
  const path = join(options.dir ?? tmpdir(), `${options.prefix ?? "tmp-"}${randomUUID()}`);
  const file = await import("node:fs/promises").then(({ open }) => open(path, "wx"));
  await file.close();
  return path;
}

export async function node_remove(path: string | URL, options: { recursive?: boolean } = {}): Promise<void> {
  await rm(path, { recursive: options.recursive ?? false });
}

export async function node_read_text_file(path: string | URL): Promise<string> { return await readFile(path, "utf8"); }
export async function node_write_text_file(path: string | URL, text: string): Promise<void> { await writeFile(path, text); }
export async function* node_read_directory(path: string | URL): AsyncGenerator<import("node:fs").Dirent> {
  for (const entry of await readdir(path, { withFileTypes: true })) yield entry;
}
export function node_read_directory_sync(path: string): import("node:fs").Dirent[] { return readdirSync(path, { withFileTypes: true }); }
export async function node_read_file_info(path: string | URL): Promise<Stats> { return await stat(path); }
export async function node_lstat(path: string | URL): Promise<Awaited<ReturnType<typeof lstat>>> { return await lstat(path); }
export function node_stat_sync(path: string): ReturnType<typeof statSync> { return statSync(path); }
export function node_lstat_sync(path: string): ReturnType<typeof lstatSync> { return lstatSync(path); }
export function node_read_text_file_sync(path: string): string { return readFileSync(path, "utf8"); }
export function node_write_text_file_sync(path: string, text: string): void { writeFileSync(path, text); }
export function node_readlink_sync(path: string): string { return readlinkSync(path); }
export function node_mkdir_sync(path: string, options?: { recursive?: boolean }): void { mkdirSync(path, options); }
export function node_remove_sync(path: string): void { rmSync(path); }
export async function node_mkdir(path: string, options?: { recursive?: boolean }): Promise<void> { await mkdir(path, options); }
export async function node_read_file(path: string | URL): Promise<Buffer> { return await readFile(path); }
export async function node_symlink(target: string, path: string): Promise<void> { await symlink(target, path); }
export async function node_write_file(path: string, bytes: Uint8Array): Promise<void> { await writeFile(path, bytes); }
export async function node_realpath(path: string): Promise<string> { return await realpath(path); }
export async function node_link(target: string, path: string): Promise<void> { await link(target, path); }

export function node_is_error(error: unknown, code: string): boolean {
  return error instanceof Error && "code" in error && error.code === code;
}

export function node_error(code: string, message: string): NodeJS.ErrnoException {
  return Object.assign(new Error(message), { code });
}

export async function node_serve(handler: (request: Request) => Response | Promise<Response>, hostname?: string): Promise<{ origin: string; port: number; close(): Promise<void> }>;
export async function node_serve(options: { hostname?: string; port?: number; onListen?: () => void; signal?: AbortSignal }, handler: (request: Request) => Response | Promise<Response>): Promise<{ origin: string; port: number; close(): Promise<void> }>;
export async function node_serve(
  handlerOrOptions: ((request: Request) => Response | Promise<Response>) | { hostname?: string; port?: number; onListen?: () => void; signal?: AbortSignal },
  handlerOrHost?: ((request: Request) => Response | Promise<Response>) | string,
): Promise<{ origin: string; port: number; close(): Promise<void> }> {
  const handler = typeof handlerOrOptions === "function" ? handlerOrOptions : handlerOrHost as (request: Request) => Response | Promise<Response>;
  const hostname = typeof handlerOrOptions === "function" ? typeof handlerOrHost === "string" ? handlerOrHost : "127.0.0.1" : handlerOrOptions.hostname ?? "127.0.0.1";
  const server = createHttpServer((incoming, outgoing) => { void respond(handler, incoming, outgoing); });
  server.listen(typeof handlerOrOptions === "function" ? 0 : handlerOrOptions.port ?? 0, hostname);
  await once(server, "listening");
  const address = server.address();
  if (address === null || typeof address === "string") throw new Error("HTTP server did not bind");
  if (typeof handlerOrOptions !== "function") handlerOrOptions.onListen?.();
  return {
    origin: `http://${hostname.includes(":") ? `[${hostname}]` : hostname}:${address.port}`,
    port: address.port,
    close: async () => await new Promise<void>((resolve, reject) => server.close((error) => error === undefined ? resolve() : reject(error))),
  };
}

async function respond(handler: (request: Request) => Response | Promise<Response>, incoming: IncomingMessage, outgoing: ServerResponse): Promise<void> {
  try {
    const url = `http://${incoming.headers.host ?? "127.0.0.1"}${incoming.url ?? "/"}`;
    const init: RequestInit & { duplex?: "half" } = { method: incoming.method ?? "GET", headers: incoming.headers as HeadersInit };
    if (incoming.method !== "GET" && incoming.method !== "HEAD") { init.body = incoming as unknown as BodyInit; init.duplex = "half"; }
    const response = await handler(new Request(url, init));
    outgoing.writeHead(response.status, Object.fromEntries(response.headers));
    if (response.body === null) { outgoing.end(); return; }
    const reader = response.body.getReader();
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      outgoing.write(value);
    }
    outgoing.end();
  } catch (error) {
    outgoing.statusCode = 500;
    outgoing.end(error instanceof Error ? error.message : String(error));
  }
}
