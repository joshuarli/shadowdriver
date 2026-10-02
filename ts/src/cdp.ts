import {
  BackendError,
  BrowserCrashedError,
  BrowserError,
  BrowserInUseError,
  ChromiumStartupEnvironment,
  ProtocolError,
  UblockError,
} from "./types.ts";
import type { JSONValue } from "./types.ts";

export type CdpHandler = (params: JSONValue) => void | Promise<void>;

interface PendingCommand {
  resolve(value: JSONValue): void;
  reject(error: Error): void;
  timer: ReturnType<typeof setTimeout>;
}

interface EventHandler {
  sessionId: string | undefined;
  callback: CdpHandler;
}

function isObject(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isJsonValue(value: unknown): value is JSONValue {
  if (value === null || typeof value === "string" || typeof value === "boolean") return true;
  if (typeof value === "number") return Number.isFinite(value);
  if (Array.isArray(value)) return value.every(isJsonValue);
  if (isObject(value)) return Object.values(value).every(isJsonValue);
  return false;
}

function asJsonValue(value: unknown, description: string): JSONValue {
  if (!isJsonValue(value)) throw new ProtocolError(`${description} was not JSON-compatible`);
  return value;
}

export class CdpConnection {
  readonly #socket: WebSocket;
  readonly #pending = new Map<number, PendingCommand>();
  readonly #handlers = new Map<string, Set<EventHandler>>();
  #nextId = 1;
  #closed = false;

  private constructor(socket: WebSocket) {
    this.#socket = socket;
    socket.addEventListener("message", (event) => this.#onMessage(event.data));
    socket.addEventListener("error", () => this.#failAll(new ProtocolError("CDP WebSocket failed")));
    socket.addEventListener("close", () => this.#failAll(new ProtocolError("CDP WebSocket closed")));
  }

  static async connect(endpoint: string, timeout = 15_000): Promise<CdpConnection> {
    const socket = new WebSocket(endpoint);
    const connected = new Promise<void>((resolve, reject) => {
      const timer = setTimeout(() => reject(new ProtocolError(`CDP WebSocket did not open: ${endpoint}`)), timeout);
      socket.addEventListener("open", () => {
        clearTimeout(timer);
        resolve();
      }, { once: true });
      socket.addEventListener("error", () => {
        clearTimeout(timer);
        reject(new ProtocolError(`could not connect to CDP endpoint: ${endpoint}`));
      }, { once: true });
    });
    try {
      await connected;
    } catch (error) {
      socket.close();
      throw error;
    }
    return new CdpConnection(socket);
  }

  command(method: string, params: JSONValue = {}, sessionId?: string, timeout = 30_000): Promise<JSONValue> {
    if (this.#closed || this.#socket.readyState !== WebSocket.OPEN) {
      return Promise.reject(new ProtocolError("CDP connection is closed"));
    }
    if (!Number.isFinite(timeout) || timeout < 0) {
      return Promise.reject(new RangeError("timeout must be a finite duration >= 0"));
    }

    const id = this.#nextId++;
    return new Promise<JSONValue>((resolve, reject) => {
      const timer = setTimeout(() => {
        this.#pending.delete(id);
        reject(new BrowserError("timeout", `CDP command timed out: ${method}`, undefined, undefined, undefined, method));
      }, timeout);
      this.#pending.set(id, { resolve, reject, timer });
      const message = sessionId === undefined
        ? { id, method, params }
        : { id, method, params, sessionId };
      try {
        this.#socket.send(JSON.stringify(message));
      } catch (error) {
        clearTimeout(timer);
        this.#pending.delete(id);
        reject(asError(error, `could not send CDP command ${method}`));
      }
    });
  }

  on(method: string, callback: CdpHandler, sessionId?: string): () => void {
    const handlers = this.#handlers.get(method) ?? new Set<EventHandler>();
    const handler: EventHandler = { sessionId, callback };
    handlers.add(handler);
    this.#handlers.set(method, handlers);
    return () => {
      handlers.delete(handler);
      if (handlers.size === 0) this.#handlers.delete(method);
    };
  }

  close(): void {
    if (this.#closed) return;
    this.#closed = true;
    this.#socket.close();
    this.#failAll(new ProtocolError("CDP connection closed"));
  }

  #onMessage(data: unknown): void {
    const raw = typeof data === "string" ? data : data instanceof ArrayBuffer
      ? new TextDecoder().decode(data)
      : undefined;
    if (raw === undefined) {
      this.#failAll(new ProtocolError("CDP sent a non-text WebSocket message"));
      return;
    }

    let message: unknown;
    try {
      message = JSON.parse(raw) as unknown;
    } catch {
      this.#failAll(new ProtocolError("CDP sent malformed JSON"));
      return;
    }
    if (!isObject(message)) {
      this.#failAll(new ProtocolError("CDP sent a malformed message"));
      return;
    }

    if (typeof message.id === "number") {
      const pending = this.#pending.get(message.id);
      if (pending === undefined) return;
      this.#pending.delete(message.id);
      clearTimeout(pending.timer);
      if (isObject(message.error)) {
        const errorMessage = typeof message.error.message === "string" ? message.error.message : "CDP command failed";
        pending.reject(new ProtocolError(errorMessage));
        return;
      }
      try {
        pending.resolve(asJsonValue(message.result ?? {}, "CDP result"));
      } catch (error) {
        pending.reject(asError(error, "invalid CDP result"));
      }
      return;
    }

    if (typeof message.method !== "string") return;
    const params = asJsonValue(message.params ?? {}, "CDP event parameters");
    const sessionId = typeof message.sessionId === "string" ? message.sessionId : undefined;
    for (const handler of [...(this.#handlers.get(message.method) ?? [])]) {
      if (handler.sessionId !== undefined && handler.sessionId !== sessionId) continue;
      try {
        const result = handler.callback(params);
        if (result instanceof Promise) result.catch(() => undefined);
      } catch {
        // Event consumers cannot be allowed to stop response correlation.
      }
    }
  }

  #failAll(error: Error): void {
    for (const pending of this.#pending.values()) {
      clearTimeout(pending.timer);
      pending.reject(error);
    }
    this.#pending.clear();
  }
}

export interface LaunchOptions {
  binary?: string;
  profile_dir?: string;
  headless?: boolean;
  persistent?: boolean;
  stealth?: boolean;
  extensions?: readonly string[];
  control_url?: string;
  startup_environment?: ChromiumStartupEnvironment;
  user_agent?: string;
  locale?: string;
  timezone_id?: string;
}

export function isRecord(value: JSONValue): value is { [key: string]: JSONValue } {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

export function jsonString(value: JSONValue, key: string, fallback = ""): string {
  if (!isRecord(value)) return fallback;
  const field = value[key];
  return typeof field === "string" ? field : fallback;
}

export function jsonNumber(value: JSONValue, key: string, fallback = 0): number {
  if (!isRecord(value)) return fallback;
  const field = value[key];
  return typeof field === "number" ? field : fallback;
}

export function jsonArray(value: JSONValue, key: string): JSONValue[] {
  if (!isRecord(value)) return [];
  const field = value[key];
  return Array.isArray(field) ? field : [];
}

export function asError(error: unknown, fallback: string): Error {
  if (error instanceof Error) return error;
  return new Error(typeof error === "string" ? error : fallback);
}

export function validateDuration(value: number, name: string): void {
  if (!Number.isFinite(value) || value < 0) {
    throw new RangeError(`${name} must be a finite duration >= 0`);
  }
}

export function validateText(value: string, name: string): void {
  if (value.length === 0) throw new TypeError(`${name} must not be empty`);
}

export function delay(milliseconds: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, Math.max(0, milliseconds)));
}

export async function sha256Hex(bytes: Uint8Array): Promise<string> {
  const input = new Uint8Array(bytes.byteLength);
  input.set(bytes);
  const digest = await crypto.subtle.digest("SHA-256", input.buffer);
  return Array.from(new Uint8Array(digest), (byte) => byte.toString(16).padStart(2, "0")).join("");
}

export async function resolveControlEndpoint(controlUrl: string): Promise<string> {
  if (controlUrl.startsWith("ws://") || controlUrl.startsWith("wss://")) return controlUrl;
  const base = controlUrl.replace(/\/$/, "");
  const response = await fetch(`${base}/json/version`);
  if (!response.ok) throw new BackendError(`DevTools endpoint returned HTTP ${response.status}`);
  const data: unknown = await response.json();
  if (!isObject(data) || typeof data.webSocketDebuggerUrl !== "string") {
    throw new BackendError("DevTools endpoint did not return a browser WebSocket URL");
  }
  return data.webSocketDebuggerUrl;
}

export function ensureBrowserError(error: unknown, url?: string): BrowserError {
  if (error instanceof BrowserError) return error;
  const message = error instanceof Error ? error.message : String(error);
  if (/closed|websocket|connection/i.test(message)) {
    return new BrowserError("connection_dead", message, url, undefined, undefined, "chromium");
  }
  if (error instanceof TypeError && /fetch/i.test(error.message)) {
    return new BrowserError("backend", message, url, undefined, undefined, "chromium");
  }
  return new BrowserError("protocol", message, url, undefined, undefined, "chromium");
}

export function browserFailure(error: unknown): Error {
  if (error instanceof Error) return error;
  return new BrowserCrashedError(String(error));
}

export function backendFailure(error: unknown): Error {
  if (error instanceof Error) return error;
  return new BackendError(String(error));
}

export function browserInUseFailure(message: string): Error {
  return new BrowserInUseError(message);
}
