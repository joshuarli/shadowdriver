import {
  BackendError,
  BrowserCrashedError,
  BrowserError,
  BrowserInUseError,
  ChromiumStartupEnvironment,
  ProtocolError,
  UblockError,
} from "./types.ts";
import type { BrowserErrorKind, JSONValue } from "./types.ts";
import type { CdpCommand, CdpEvent } from "./protocol.ts";

export type CdpHandler = (params: JSONValue, sessionId?: string) => void | Promise<void>;

interface PendingCommand {
  resolve(value: JSONValue): void;
  reject(error: Error): void;
  cleanup(): void;
  lateResult?: (value: JSONValue) => void;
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
  readonly #lateResults = new Map<number, (value: JSONValue) => void>();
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

  command(method: string, params: JSONValue = {}, sessionId?: string, timeout = 30_000, signal?: AbortSignal, lateResult?: (value: JSONValue) => void): Promise<JSONValue> {
    if (this.#closed || this.#socket.readyState !== WebSocket.OPEN) {
      return Promise.reject(new ProtocolError("CDP connection is closed"));
    }
    if (!Number.isFinite(timeout) || timeout < 0) {
      return Promise.reject(new RangeError("timeout must be a finite duration >= 0"));
    }
    if (signal?.aborted) return Promise.reject(asError(signal.reason, "CDP command aborted"));

    const id = this.#nextId++;
    return new Promise<JSONValue>((resolve, reject) => {
      const cleanup = (): void => {
        clearTimeout(timer);
        signal?.removeEventListener("abort", abort);
      };
      const fail = (error: Error): void => {
        this.#pending.delete(id);
        cleanup();
        if (lateResult !== undefined) this.#lateResults.set(id, lateResult);
        reject(error);
      };
      const abort = (): void => fail(asError(signal?.reason, "CDP command aborted"));
      const timer = setTimeout(() => fail(new BrowserError("timeout", `CDP command timed out: ${method}`, undefined, undefined, undefined, "chromium")), Math.min(timeout, 2_147_483_647));
      this.#pending.set(id, { resolve, reject, cleanup, ...(lateResult === undefined ? {} : { lateResult }) });
      signal?.addEventListener("abort", abort, { once: true });
      const message = sessionId === undefined
        ? { id, method, params }
        : { id, method, params, sessionId };
      try {
        this.#socket.send(JSON.stringify(message));
      } catch (error) {
        cleanup();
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

  async send<Result>(command: CdpCommand<Result>, sessionId?: string, timeout = 30_000, signal?: AbortSignal, lateResult?: (value: Result) => void): Promise<Result> {
    const value = await this.command(command.method, command.params, sessionId, timeout, signal, lateResult === undefined ? undefined : (value) => lateResult(command.decode(value)));
    return command.decode(value);
  }

  subscribe<Params>(event: CdpEvent<Params>, callback: (params: Params, sessionId?: string) => void | Promise<void>, sessionId?: string): () => void {
    return this.on(event.method, (value, session) => {
      let params: Params;
      try { params = event.decode(value); }
      catch (error) { this.#failAll(asError(error, "invalid CDP event")); return; }
      return callback(params, session);
    }, sessionId);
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
      if (pending === undefined) {
        const lateResult = this.#lateResults.get(message.id);
        this.#lateResults.delete(message.id);
        if (lateResult !== undefined && isObject(message.result)) {
          try { lateResult(asJsonValue(message.result, "late CDP result")); } catch { /* Cancellation cleanup is best effort. */ }
        }
        return;
      }
      this.#pending.delete(message.id);
      pending.cleanup();
      if (("error" in message) === ("result" in message) || ("result" in message && !isObject(message.result))) {
        pending.reject(new ProtocolError("CDP response must contain an object result or an error"));
        return;
      }
      if ("error" in message && !isObject(message.error)) {
        pending.reject(new ProtocolError("CDP sent a malformed command error"));
        return;
      }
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
    let params: JSONValue;
    try { params = asJsonValue(message.params ?? {}, "CDP event parameters"); }
    catch (error) { this.#failAll(asError(error, "invalid CDP event")); return; }
    const sessionId = typeof message.sessionId === "string" ? message.sessionId : undefined;
    for (const handler of [...(this.#handlers.get(message.method) ?? [])]) {
      if (handler.sessionId !== undefined && handler.sessionId !== sessionId) continue;
      try {
        const result = handler.callback(params, sessionId);
        if (result instanceof Promise) result.catch(() => undefined);
      } catch {
        // Event consumers cannot be allowed to stop response correlation.
      }
    }
  }

  #failAll(error: Error): void {
    this.#closed = true;
    if (this.#socket.readyState !== WebSocket.CLOSED) this.#socket.close();
    for (const pending of this.#pending.values()) {
      pending.cleanup();
      pending.reject(error);
    }
    this.#pending.clear();
    this.#lateResults.clear();
  }
}

export interface LaunchOptions {
  binary?: string;
  profile_dir?: string;
  headless?: boolean;
  http_only?: boolean;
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

export function delay(milliseconds: number, signal?: AbortSignal): Promise<void> {
  if (signal?.aborted) return Promise.reject(asError(signal.reason, "operation aborted"));
  return new Promise((resolve, reject) => {
    const cleanup = (): void => signal?.removeEventListener("abort", abort);
    const abort = (): void => { clearTimeout(timer); cleanup(); reject(asError(signal?.reason, "operation aborted")); };
    const timer = setTimeout(() => { cleanup(); resolve(); }, Math.min(Math.max(0, milliseconds), 2_147_483_647));
    signal?.addEventListener("abort", abort, { once: true });
  });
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
  if (error instanceof BackendError) return browserErrorWithCause("backend", error, url);
  if (error instanceof BrowserCrashedError) return browserErrorWithCause("browser_crashed", error, url);
  if (/closed|websocket|connection/i.test(message)) {
    return new BrowserError("connection_dead", message, url, undefined, undefined, "chromium");
  }
  if (error instanceof TypeError && /fetch/i.test(error.message)) {
    return new BrowserError("backend", message, url, undefined, undefined, "chromium");
  }
  return new BrowserError("protocol", message, url, undefined, undefined, "chromium");
}

function browserErrorWithCause(kind: BrowserErrorKind, cause: Error, url?: string): BrowserError {
  const error = new BrowserError(kind, cause.message, url, undefined, undefined, "chromium");
  Object.defineProperty(error, "cause", { value: cause });
  return error;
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
