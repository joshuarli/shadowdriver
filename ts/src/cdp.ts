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
import type { CdpStats } from "./types.ts";
import type { CdpCommand, CdpEvent } from "./protocol.ts";
import type { Duplex } from "node:stream";

export type CdpHandler = (params: JSONValue, sessionId?: string) => void | Promise<void>;

interface PendingCommand {
  method: string;
  tabSessionForResponseBody?: string;
  resolve(value: JSONValue): void;
  reject(error: Error): void;
  cleanup(): void;
  lateResult?: (value: JSONValue) => void;
}

type MutableCdpStats = { -readonly [Key in keyof CdpStats]: CdpStats[Key] };

export type CdpConnectionRole = "browser_control" | "tab";

const retainedClosedConnections = 256;
const recordedCommandTimeouts = 128;
const closeHandshakeGraceMs = 1000;

interface UpgradeDispatcher {
  dispatch(options: unknown, handler: object): boolean;
}

// Node's WebSocket (undici) waits without a deadline for the peer to close TCP
// after the close handshake; RFC 6455 section 7.1.1 lets the client close it.
// undici hands the upgraded socket only to its dispatcher, so connections wrap
// the global dispatcher (Symbol.for("undici.globalDispatcher.2"), the default
// WebSocketInit.dispatcher) to keep that socket.
function upgradeSocketDispatcher(onSocket: (socket: Duplex) => void): UpgradeDispatcher | undefined {
  if (typeof WebSocket !== "function") return undefined;
  const base: unknown = Reflect.get(globalThis, Symbol.for("undici.globalDispatcher.2"));
  if (base === null || typeof base !== "object" || typeof Reflect.get(base, "dispatch") !== "function") return undefined;
  const capture = (handler: object): object => new Proxy(handler, {
    get(target, property) {
      const value: unknown = Reflect.get(target, property, target);
      if (typeof value !== "function") return value;
      if (property === "onRequestUpgrade") {
        return (controller: unknown, statusCode: unknown, headers: unknown, socket: Duplex) => {
          onSocket(socket);
          return value.call(target, controller, statusCode, headers, socket);
        };
      }
      return value.bind(target);
    },
  });
  return new Proxy(base as UpgradeDispatcher, {
    get(target, property) {
      const value: unknown = Reflect.get(target, property, target);
      if (property === "dispatch") return (options: unknown, handler: object) => target.dispatch(options, capture(handler));
      return typeof value === "function" ? value.bind(target) : value;
    },
  });
}

class CdpTransportError extends ProtocolError {
  constructor(message: string, cause?: unknown) {
    super(message);
    if (cause !== undefined) Object.defineProperty(this, "cause", { value: cause });
  }
}

export class CdpConnectionRegistry {
  readonly #connections: MutableCdpStats[] = [];
  readonly #retired = empty_cdp_stats();
  readonly #commandTimeouts: CdpStats["command_timeouts"][number][] = [];
  #liveConnections = 0;
  #liveConnectionsHighWater = 0;
  #responseBodyInFlight = 0;
  #responseBodyInFlightHighWater = 0;

  createConnection(role: CdpConnectionRole): MutableCdpStats {
    const metrics = zero_cdp_stats();
    metrics.connections_created = 1;
    metrics.tab_connections_created = role === "tab" ? 1 : 0;
    metrics.live_connections = 1;
    metrics.live_connections_high_water = 1;
    this.#connections.push(metrics);
    this.#liveConnections += 1;
    this.#liveConnectionsHighWater = Math.max(this.#liveConnectionsHighWater, this.#liveConnections);
    return metrics;
  }

  closeConnection(metrics: MutableCdpStats): void {
    if (metrics.live_connections === 0) return;
    metrics.live_connections = 0;
    this.#liveConnections -= 1;
    this.#pruneClosedConnections();
  }

  responseBodyStarted(): void {
    this.#responseBodyInFlight += 1;
    this.#responseBodyInFlightHighWater = Math.max(this.#responseBodyInFlightHighWater, this.#responseBodyInFlight);
  }

  responseBodyFinished(): void {
    this.#responseBodyInFlight -= 1;
  }

  commandTimedOut(connectionId: number, method: string, responseBody: boolean): void {
    if (this.#commandTimeouts.length < recordedCommandTimeouts) {
      this.#commandTimeouts.push({ connection_id: connectionId, method, response_body: responseBody });
    }
  }

  snapshot(): CdpStats {
    const output = { ...this.#retired };
    for (const metrics of this.#connections) addCdpMetrics(output, metrics);
    output.live_connections = this.#liveConnections;
    output.live_connections_high_water = this.#liveConnectionsHighWater;
    output.response_body_in_flight = this.#responseBodyInFlight;
    output.response_body_in_flight_high_water = this.#responseBodyInFlightHighWater;
    output.command_timeouts = this.#commandTimeouts.map((timeout) => ({ ...timeout }));
    return output;
  }

  #pruneClosedConnections(): void {
    const excess = this.#connections.filter((metrics) => metrics.live_connections === 0).length - retainedClosedConnections;
    if (excess <= 0) return;
    let retired = 0;
    for (let index = this.#connections.length - 1; index >= 0 && retired < excess; index--) {
      const metrics = this.#connections[index];
      if (metrics === undefined || metrics.live_connections !== 0) continue;
      addCdpMetrics(this.#retired, metrics);
      this.#connections.splice(index, 1);
      retired += 1;
    }
  }
}

function addCdpMetrics(output: MutableCdpStats, metrics: MutableCdpStats): void {
  const sumFields = [
    "connections_created", "tab_connections_created", "live_connections", "commands_started", "commands_completed",
    "commands_timed_out", "response_body_commands_timed_out", "other_commands_timed_out", "pending_commands",
    "pending_commands_high_water", "pending_lock_contentions", "pending_lock_wait_ns", "handler_lock_contentions",
    "handler_lock_wait_ns", "messages_sent", "messages_received", "bytes_sent", "bytes_received", "write_queue_depth",
    "write_queue_high_water", "response_body_commands", "response_body_bytes", "json_parse_ns", "dropped_responses",
    "dropped_events", "late_responses",
  ] as const;
  const numericOutput = output as unknown as Record<string, number>;
  const numericMetrics = metrics as unknown as Record<string, number>;
  for (const field of sumFields) numericOutput[field] = (numericOutput[field] ?? 0) + (numericMetrics[field] ?? 0);
  output.pending_lock_max_wait_ns = Math.max(output.pending_lock_max_wait_ns, metrics.pending_lock_max_wait_ns);
  output.handler_lock_max_wait_ns = Math.max(output.handler_lock_max_wait_ns, metrics.handler_lock_max_wait_ns);
  output.largest_received_message_bytes = Math.max(output.largest_received_message_bytes, metrics.largest_received_message_bytes);
  output.per_tab_body_in_flight_high_water = Math.max(output.per_tab_body_in_flight_high_water, metrics.per_tab_body_in_flight_high_water);
  output.json_parse_max_ns = Math.max(output.json_parse_max_ns, metrics.json_parse_max_ns);
}

let nextConnectionId = 1;

interface EventHandler {
  sessionId: string | undefined;
  callback: CdpHandler;
}

function isObject(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

type JsonValueError = "circular" | "non-finite" | "unsupported";

function jsonValueError(value: unknown, ancestors = new WeakSet<object>()): JsonValueError | undefined {
  if (value === null || typeof value === "string" || typeof value === "boolean") return undefined;
  if (typeof value === "number") return Number.isFinite(value) ? undefined : "non-finite";
  if (typeof value !== "object") return "unsupported";
  if (ancestors.has(value)) return "circular";
  if (!Array.isArray(value)) {
    try {
      const prototype = Object.getPrototypeOf(value);
      if (prototype !== Object.prototype && prototype !== null) return "unsupported";
    } catch {
      return "unsupported";
    }
  }
  ancestors.add(value);
  try {
    if (Array.isArray(value)) {
      for (let index = 0; index < value.length; index++) {
        if (!Object.hasOwn(value, index)) return "unsupported";
        const error = jsonValueError(value[index], ancestors);
        if (error !== undefined) return error;
      }
      return undefined;
    }
    for (const key of Reflect.ownKeys(value)) {
      if (typeof key !== "string") return "unsupported";
      const descriptor = Object.getOwnPropertyDescriptor(value, key);
      if (descriptor === undefined || !("value" in descriptor)) return "unsupported";
      const error = jsonValueError(descriptor.value, ancestors);
      if (error !== undefined) return error;
    }
    return undefined;
  } catch {
    return "unsupported";
  } finally {
    ancestors.delete(value);
  }
}

function isJsonValue(value: unknown): value is JSONValue {
  return jsonValueError(value) === undefined;
}

function commandParamsError(params: unknown): Error | undefined {
  const kind = jsonValueError(params);
  if (kind === undefined) return undefined;
  if (kind === "non-finite") return new RangeError("CDP command params contain a non-finite number");
  if (kind === "circular") return new TypeError("CDP command params contain a circular reference");
  return new TypeError("CDP command params were not JSON-compatible");
}

function asJsonValue(value: unknown, description: string): JSONValue {
  if (!isJsonValue(value)) throw new ProtocolError(`${description} was not JSON-compatible`);
  return value;
}

export class CdpConnection {
  readonly #socket: WebSocket;
  readonly #upgradedSocket: Duplex | undefined;
  #closeDeadline: ReturnType<typeof setTimeout> | undefined;
  readonly endpoint: string;
  readonly #registry: CdpConnectionRegistry;
  readonly #pending = new Map<number, PendingCommand>();
  readonly #lateResults = new Map<number, (value: JSONValue) => void>();
  readonly #handlers = new Map<string, Set<EventHandler>>();
  readonly #metrics: MutableCdpStats;
  readonly #responseBodyInFlightByTab = new Map<string, number>();
  readonly #connectionId = nextConnectionId++;
  readonly #tabSessions = new Map<string, string>();
  #nextId = 1;
  #closed = false;

  private constructor(socket: WebSocket, registry: CdpConnectionRegistry, role: CdpConnectionRole, upgradedSocket: Duplex | undefined) {
    this.#socket = socket;
    this.#upgradedSocket = upgradedSocket;
    this.endpoint = socket.url;
    this.#registry = registry;
    this.#metrics = registry.createConnection(role);
    socket.addEventListener("message", (event) => this.#onMessage(event.data));
    socket.addEventListener("error", (event) => this.#failAll(new CdpTransportError("CDP WebSocket failed", event)));
    socket.addEventListener("close", (event) => {
      clearTimeout(this.#closeDeadline);
      this.#failAll(new CdpTransportError("CDP WebSocket closed", event));
    });
  }

  get closed(): boolean {
    return this.#closed || this.#socket.readyState !== WebSocket.OPEN;
  }

  static async connect(endpoint: string, timeout = 15_000, registry = new CdpConnectionRegistry(), role: CdpConnectionRole = "browser_control"): Promise<CdpConnection> {
    let upgradedSocket: Duplex | undefined;
    const dispatcher = upgradeSocketDispatcher((socket) => { upgradedSocket = socket; });
    const socket = dispatcher === undefined
      ? new WebSocket(endpoint)
      : new (WebSocket as unknown as new (url: string, init: { dispatcher: UpgradeDispatcher }) => WebSocket)(endpoint, { dispatcher });
    const connected = new Promise<void>((resolve, reject) => {
      const timer = setTimeout(() => reject(new CdpTransportError(`CDP WebSocket did not open: ${endpoint}`)), timeout);
      socket.addEventListener("open", () => {
        clearTimeout(timer);
        resolve();
      }, { once: true });
      socket.addEventListener("error", (event) => {
        clearTimeout(timer);
        reject(new CdpTransportError(`could not connect to CDP endpoint: ${endpoint}`, event));
      }, { once: true });
    });
    try {
      await connected;
    } catch (error) {
      socket.close();
      throw error;
    }
    return new CdpConnection(socket, registry, role, upgradedSocket);
  }

  command(method: string, params: JSONValue = {}, sessionId?: string, timeout = 30_000, signal?: AbortSignal, lateResult?: (value: JSONValue) => void): Promise<JSONValue> {
    if (this.#closed || this.#socket.readyState !== WebSocket.OPEN) {
      return Promise.reject(new CdpTransportError("CDP connection is closed"));
    }
    if (!Number.isFinite(timeout) || timeout < 0) {
      return Promise.reject(new RangeError("timeout must be a finite duration >= 0"));
    }
    if (signal?.aborted) return Promise.reject(asError(signal.reason, "CDP command aborted"));
    const paramsError = commandParamsError(params);
    if (paramsError !== undefined) return Promise.reject(paramsError);

    const id = this.#nextId++;
    return new Promise<JSONValue>((resolve, reject) => {
      const cleanup = (): void => {
        clearTimeout(timer);
        signal?.removeEventListener("abort", abort);
      };
      const fail = (error: Error): void => {
        const pending = this.#pending.get(id);
        if (pending !== undefined) {
          this.#pending.delete(id);
          this.#metrics.pending_commands -= 1;
          if (method === "Network.getResponseBody") this.#finishResponseBody(pending);
          if (error instanceof BrowserError && error.kind === "timeout") {
            this.#metrics.commands_timed_out += 1;
            if (method === "Network.getResponseBody") this.#metrics.response_body_commands_timed_out += 1;
            else this.#metrics.other_commands_timed_out += 1;
            if (this.#metrics.command_timeouts.length < 128) {
              this.#metrics.command_timeouts = [...this.#metrics.command_timeouts, { connection_id: this.#connectionId, method, response_body: method === "Network.getResponseBody" }];
            }
            this.#registry.commandTimedOut(this.#connectionId, method, method === "Network.getResponseBody");
          }
        }
        cleanup();
        if (lateResult !== undefined) this.#lateResults.set(id, lateResult);
        reject(error);
      };
      const rejectBeforeSend = (error: Error): void => {
        cleanup();
        const pending = this.#pending.get(id);
        if (pending !== undefined) {
          this.#pending.delete(id);
          this.#metrics.pending_commands -= 1;
          if (method === "Network.getResponseBody") this.#finishResponseBody(pending);
        }
        reject(error);
      };
      const abort = (): void => fail(asError(signal?.reason, "CDP command aborted"));
      const timer = setTimeout(() => fail(new BrowserError("timeout", `CDP command timed out: ${method}`, undefined, undefined, undefined, "chromium")), Math.min(timeout, 2_147_483_647));
      const tabSessionForResponseBody = method === "Network.getResponseBody" && sessionId !== undefined
        ? this.#tabSessions.get(sessionId)
        : undefined;
      this.#pending.set(id, {
        method,
        ...(tabSessionForResponseBody === undefined ? {} : { tabSessionForResponseBody }),
        resolve,
        reject,
        cleanup,
        ...(lateResult === undefined ? {} : { lateResult }),
      });
      this.#metrics.commands_started += 1;
      this.#metrics.pending_commands += 1;
      this.#metrics.pending_commands_high_water = Math.max(this.#metrics.pending_commands_high_water, this.#metrics.pending_commands);
      if (method === "Network.getResponseBody") {
        this.#metrics.response_body_commands += 1;
        this.#metrics.response_body_in_flight += 1;
        this.#metrics.response_body_in_flight_high_water = Math.max(this.#metrics.response_body_in_flight_high_water, this.#metrics.response_body_in_flight);
        this.#registry.responseBodyStarted();
        if (tabSessionForResponseBody !== undefined) {
          const inFlight = (this.#responseBodyInFlightByTab.get(tabSessionForResponseBody) ?? 0) + 1;
          this.#responseBodyInFlightByTab.set(tabSessionForResponseBody, inFlight);
          this.#metrics.per_tab_body_in_flight_high_water = Math.max(this.#metrics.per_tab_body_in_flight_high_water, inFlight);
        }
      }
      signal?.addEventListener("abort", abort, { once: true });
      const message = sessionId === undefined
        ? { id, method, params }
        : { id, method, params, sessionId };
      let encoded: string;
      try {
        encoded = JSON.stringify(message);
      } catch (error) {
        rejectBeforeSend(asError(error, `could not encode CDP command ${method}`));
        return;
      }
      try {
        this.#socket.send(encoded);
      } catch (error) {
        rejectBeforeSend(new CdpTransportError(`could not send CDP command ${method}`, error));
        return;
      }
      const sentBytes = new TextEncoder().encode(encoded).length;
      this.#metrics.messages_sent += 1;
      this.#metrics.bytes_sent += sentBytes;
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
    this.#closeSocket();
    this.#failAll(new CdpTransportError("CDP connection closed"));
  }

  stats(): CdpStats {
    return this.#registry.snapshot();
  }

  record_tab_session_opened(sessionId: string): void {
    this.#tabSessions.set(sessionId, sessionId);
  }

  record_child_tab_session_opened(sessionId: string, tabSessionId: string): void {
    this.#tabSessions.set(sessionId, tabSessionId);
  }

  record_tab_session_closed(sessionId: string): void {
    this.#tabSessions.delete(sessionId);
  }

  #onMessage(data: unknown): void {
    const receivedBytes = typeof data === "string" ? new TextEncoder().encode(data).length
      : data instanceof ArrayBuffer ? data.byteLength
      : data instanceof Blob ? data.size
      : 0;
    this.#metrics.messages_received += 1;
    this.#metrics.bytes_received += receivedBytes;
    this.#metrics.largest_received_message_bytes = Math.max(this.#metrics.largest_received_message_bytes, receivedBytes);
    const raw = typeof data === "string" ? data : data instanceof ArrayBuffer
      ? new TextDecoder().decode(data)
      : undefined;
    if (raw === undefined) {
      this.#failAll(new ProtocolError("CDP sent a non-text WebSocket message"));
      return;
    }

    let message: unknown;
    const parseStarted = performance.now();
    try {
      message = JSON.parse(raw) as unknown;
    } catch {
      this.#record_json_parse(parseStarted);
      this.#failAll(new ProtocolError("CDP sent malformed JSON"));
      return;
    }
    this.#record_json_parse(parseStarted);
    if (!isObject(message)) {
      this.#failAll(new ProtocolError("CDP sent a malformed message"));
      return;
    }

    if (typeof message.id === "number") {
      const pending = this.#pending.get(message.id);
      if (pending === undefined) {
        const lateResult = this.#lateResults.get(message.id);
        this.#lateResults.delete(message.id);
        this.#metrics.dropped_responses += 1;
        if (lateResult !== undefined && isObject(message.result)) {
          this.#metrics.late_responses += 1;
          try { lateResult(asJsonValue(message.result, "late CDP result")); } catch { }
        }
        return;
      }
      this.#pending.delete(message.id);
      pending.cleanup();
      this.#metrics.pending_commands -= 1;
      this.#metrics.commands_completed += 1;
      if (pending.method === "Network.getResponseBody") {
        this.#finishResponseBody(pending);
        if ("result" in message && isObject(message.result)) {
          this.#metrics.response_body_bytes += response_body_bytes(message.result);
        }
      }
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

  #closeSocket(): void {
    if (this.#socket.readyState === WebSocket.CLOSED) return;
    this.#socket.close();
    const upgradedSocket = this.#upgradedSocket;
    if (upgradedSocket === undefined || this.#closeDeadline !== undefined) return;
    this.#closeDeadline = setTimeout(() => upgradedSocket.destroy(), closeHandshakeGraceMs);
    this.#closeDeadline.unref();
  }

  #failAll(error: Error): void {
    this.#closed = true;
    this.#closeSocket();
    for (const pending of this.#pending.values()) {
      pending.cleanup();
      this.#metrics.pending_commands -= 1;
      if (pending.method === "Network.getResponseBody") this.#finishResponseBody(pending);
      pending.reject(error);
    }
    this.#pending.clear();
    this.#lateResults.clear();
    this.#registry.closeConnection(this.#metrics);
  }

  #finishResponseBody(pending: PendingCommand): void {
    this.#metrics.response_body_in_flight -= 1;
    this.#registry.responseBodyFinished();
    const sessionId = pending.tabSessionForResponseBody;
    if (sessionId === undefined) return;
    const inFlight = (this.#responseBodyInFlightByTab.get(sessionId) ?? 1) - 1;
    if (inFlight === 0) this.#responseBodyInFlightByTab.delete(sessionId);
    else this.#responseBodyInFlightByTab.set(sessionId, inFlight);
  }

  #record_json_parse(started: number): void {
    const elapsed = Math.max(0, Math.round((performance.now() - started) * 1_000_000));
    this.#metrics.json_parse_ns += elapsed;
    this.#metrics.json_parse_max_ns = Math.max(this.#metrics.json_parse_max_ns, elapsed);
  }
}

function zero_cdp_stats(): MutableCdpStats {
  return {
    connections_created: 1, tab_connections_created: 0, live_connections: 1, live_connections_high_water: 1,
    commands_started: 0, commands_completed: 0, commands_timed_out: 0, response_body_commands_timed_out: 0,
    other_commands_timed_out: 0, pending_commands: 0, pending_commands_high_water: 0, pending_lock_contentions: 0,
    pending_lock_wait_ns: 0, pending_lock_max_wait_ns: 0, handler_lock_contentions: 0, handler_lock_wait_ns: 0,
    handler_lock_max_wait_ns: 0, messages_sent: 0, messages_received: 0, bytes_sent: 0, bytes_received: 0,
    largest_received_message_bytes: 0, write_queue_depth: 0, write_queue_high_water: 0, response_body_commands: 0,
    response_body_bytes: 0, response_body_in_flight: 0, response_body_in_flight_high_water: 0,
    json_parse_ns: 0, json_parse_max_ns: 0, dropped_responses: 0, dropped_events: 0, late_responses: 0,
    per_tab_body_in_flight_high_water: 0, command_timeouts: [],
  };
}

function empty_cdp_stats(): MutableCdpStats {
  const stats = zero_cdp_stats();
  stats.connections_created = 0;
  stats.live_connections = 0;
  stats.live_connections_high_water = 0;
  return stats;
}

function response_body_bytes(value: Record<string, unknown>): number {
  if (typeof value.body !== "string") return 0;
  if (value.base64Encoded !== true) return new TextEncoder().encode(value.body).length;
  const padding = value.body.endsWith("==") ? 2 : value.body.endsWith("=") ? 1 : 0;
  return Math.max(0, Math.floor(value.body.length * 3 / 4) - padding);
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
  if (error instanceof CdpTransportError) return browserErrorWithCause("connection_dead", error, url);
  if (error instanceof BackendError) return browserErrorWithCause("backend", error, url);
  if (error instanceof BrowserCrashedError) return browserErrorWithCause("browser_crashed", error, url);
  if (error instanceof TypeError && /fetch/i.test(error.message)) {
    return browserErrorWithCause("backend", error, url);
  }
  return browserErrorWithCause("protocol", error, url);
}

function browserErrorWithCause(kind: BrowserErrorKind, cause: unknown, url?: string): BrowserError {
  const message = cause instanceof Error ? cause.message : String(cause);
  const browserError = new BrowserError(kind, message, url, undefined, undefined, "chromium");
  if (cause !== undefined) Object.defineProperty(browserError, "cause", { value: cause });
  return browserError;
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
