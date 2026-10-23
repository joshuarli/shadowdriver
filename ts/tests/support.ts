import type { JSONValue } from "../src/types.ts";

export async function tempProfileDirectory(prefix: string): Promise<string> {
  const root = new URL("../../.work/tmp/", import.meta.url).pathname;
  await Deno.mkdir(root, { recursive: true });
  return await Deno.makeTempDir({ dir: root, prefix });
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

type CommandHandler = (command: Command, peer: CdpPeer, socket: WebSocket) => void | Promise<void>;

/** A real local WebSocket peer, with no browser process or shared profile. */
export class CdpPeer {
  readonly commands: Command[] = [];
  readonly #server: Deno.HttpServer;
  readonly #sockets = new Set<WebSocket>();
  #target = 0;

  constructor(handler?: CommandHandler) {
    this.#server = Deno.serve({ hostname: "127.0.0.1", port: 0, onListen() {} }, (request) => {
      const { socket, response } = Deno.upgradeWebSocket(request);
      this.#sockets.add(socket);
      socket.addEventListener("close", () => this.#sockets.delete(socket));
      socket.addEventListener("message", (event) => {
        const command = JSON.parse(String(event.data)) as Command;
        this.commands.push(command);
        const result = handler === undefined ? this.respond(command, socket) : handler(command, this, socket);
        if (result instanceof Promise) result.catch(() => socket.close());
      });
      return response;
    });
  }

  get endpoint(): string {
    const address = this.#server.addr;
    assert(address.transport === "tcp");
    return `ws://127.0.0.1:${address.port}/devtools/browser/test`;
  }

  reply(command: Command, socket: WebSocket, result: JSONValue = {}): void {
    if (socket.readyState === WebSocket.OPEN) socket.send(JSON.stringify({ id: command.id, result }));
  }

  event(socket: WebSocket, method: string, params: JSONValue, sessionId?: string): void {
    socket.send(JSON.stringify({ method, params, ...(sessionId === undefined ? {} : { sessionId }) }));
  }

  respond(command: Command, socket: WebSocket): void {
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
      if (socket.readyState === WebSocket.CLOSED) { resolve(); return; }
      socket.addEventListener("close", () => resolve(), { once: true });
      socket.close();
    })));
  }

  async close(): Promise<void> {
    await this.disconnect();
    await this.#server.shutdown();
  }
}
