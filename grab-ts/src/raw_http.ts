import { Agent as HttpAgent, request as httpRequest, type IncomingMessage, type RequestOptions } from "node:http";
import { Agent as HttpsAgent, request as httpsRequest } from "node:https";
import { connect as http2Connect, type ClientHttp2Session, type ClientHttp2Stream } from "node:http2";
import { connect as tlsConnect, getCACertificates, type TLSSocket } from "node:tls";

export interface RawHeader {
  readonly name: string;
  readonly value: string;
}

export interface RawResponse {
  readonly status: number;
  readonly headers: Headers;
  readonly headerLines: readonly RawHeader[];
  readonly body: AsyncIterable<Uint8Array | string>;
  cancel(): void;
}

export type RawHttpFailureStage = "connect" | "read" | "write" | "timeout";

export class RawHttpError extends Error {
  constructor(readonly stage: RawHttpFailureStage, message: string, cause?: unknown) {
    super(message, { cause });
    this.name = "RawHttpError";
  }
}

const MAX_IDLE_HTTP1_CONNECTIONS = 32;
const MAX_IDLE_HTTP2_CONNECTIONS = 32;
const MAX_HTTP_CONNECTIONS = 64;
const HTTP_IDLE_TIMEOUT_MS = 60_000;

interface PooledSocket {
  destroy(error?: Error): unknown;
  once(event: "close", listener: () => void): unknown;
  once(event: "error", listener: (error: Error) => void): unknown;
}

type Socket = PooledSocket;
type ReleaseConnection = () => void;
type ConnectionRequestOptions = RequestOptions & { connectionSignal?: AbortSignal };
type AgentConnectionCallback = (error: Error | null, socket?: Socket) => void;
type AgentConnectionFactory = (options: ConnectionRequestOptions, callback?: AgentConnectionCallback) => Socket | undefined;

interface ConnectionWaiter {
  readonly signal: AbortSignal;
  readonly resolve: (release: ReleaseConnection) => void;
  readonly reject: (error: unknown) => void;
  readonly onAbort: () => void;
}

class ConnectionBudget {
  #active = 0;
  #waiters: ConnectionWaiter[] = [];
  #closed = false;

  acquire(signal: AbortSignal): Promise<ReleaseConnection> {
    if (signal.aborted) return Promise.reject(abortReason(signal));
    if (this.#closed) return Promise.reject(new Error("HTTP connection budget is closed"));
    if (this.#active < MAX_HTTP_CONNECTIONS && this.#waiters.length === 0) {
      this.#active++;
      return Promise.resolve(this.#releaseHandle());
    }
    return new Promise<ReleaseConnection>((resolve, reject) => {
      const waiter: ConnectionWaiter = {
        signal,
        resolve,
        reject,
        onAbort: () => {
          const index = this.#waiters.indexOf(waiter);
          if (index >= 0) this.#waiters.splice(index, 1);
          signal.removeEventListener("abort", waiter.onAbort);
          reject(abortReason(signal));
          this.#drain();
        },
      };
      signal.addEventListener("abort", waiter.onAbort, { once: true });
      this.#waiters.push(waiter);
      this.#drain();
    });
  }

  close(): void {
    if (this.#closed) return;
    this.#closed = true;
    for (const waiter of this.#waiters.splice(0)) {
      waiter.signal.removeEventListener("abort", waiter.onAbort);
      waiter.reject(new Error("HTTP connection budget is closed"));
    }
  }

  #releaseHandle(): ReleaseConnection {
    let released = false;
    return () => {
      if (released) return;
      released = true;
      this.#active--;
      this.#drain();
    };
  }

  #drain(): void {
    while (!this.#closed && this.#active < MAX_HTTP_CONNECTIONS && this.#waiters.length > 0) {
      const waiter = this.#waiters.shift()!;
      waiter.signal.removeEventListener("abort", waiter.onAbort);
      if (waiter.signal.aborted) {
        waiter.reject(abortReason(waiter.signal));
        continue;
      }
      this.#active++;
      waiter.resolve(this.#releaseHandle());
    }
  }
}

interface Http2Connection {
  readonly origin: string;
  readonly session: ClientHttp2Session;
  activeRequests: number;
  idleTimer?: ReturnType<typeof setTimeout>;
  reusable: boolean;
}

export class RawHttpClient {
  #httpAgent = new HttpAgent({ keepAlive: true, maxSockets: 64, maxFreeSockets: MAX_IDLE_HTTP1_CONNECTIONS, timeout: HTTP_IDLE_TIMEOUT_MS });
  #httpsAgent: HttpsAgent;
  #connectionBudget = new ConnectionBudget();
  #caCertificates: string[];
  #http1IdleSockets = new Map<PooledSocket, ReturnType<typeof setTimeout>>();
  #http1ObservedSockets = new WeakSet<object>();
  #leasedSockets = new Map<PooledSocket, ReleaseConnection>();
  #http2Sessions = new Map<string, Http2Connection>();
  #http2Connections = new Map<ClientHttp2Session, Http2Connection>();
  #http2IdleConnections = new Map<ClientHttp2Session, Http2Connection>();
  #http2Connecting = new Map<string, Promise<Http2Connection | null>>();
  #http1Origins = new Set<string>();
  #http1ProbeSockets = new Map<string, TLSSocket>();
  #closed = false;

  constructor(caCertificate?: string) {
    const systemCertificates = getCACertificates("system");
    this.#caCertificates = caCertificate === undefined ? systemCertificates : [...systemCertificates, caCertificate];
    this.#httpsAgent = new HttpsAgent({
      keepAlive: true,
      maxSockets: 64,
      maxFreeSockets: MAX_IDLE_HTTP1_CONNECTIONS,
      timeout: HTTP_IDLE_TIMEOUT_MS,
      ALPNProtocols: ["http/1.1"],
      minVersion: "TLSv1.2",
      maxVersion: "TLSv1.3",
      ca: this.#caCertificates,
    });
    this.#watchHttpAgent(this.#httpAgent);
    this.#watchHttpAgent(this.#httpsAgent);
    this.#wrapAgentConnectionFactory(this.#httpAgent);
    this.#wrapAgentConnectionFactory(this.#httpsAgent, (options) => {
      const origin = httpsAgentOrigin(options);
      const socket = origin === undefined ? undefined : this.#http1ProbeSockets.get(origin);
      if (origin !== undefined && socket !== undefined) this.#http1ProbeSockets.delete(origin);
      return socket;
    });
  }

  async request<T>(
    url: URL,
    method: string,
    headers: Readonly<Record<string, string>>,
    timeoutMs: number,
    consume: (response: RawResponse) => Promise<T>,
  ): Promise<T> {
    if (this.#closed) throw new Error("HTTP client is closed");
    if (url.protocol !== "http:" && url.protocol !== "https:") throw new TypeError(`unsupported HTTP protocol ${url.protocol}`);
    const deadline = Date.now() + timeoutMs;
    const remaining = (): number => Math.max(1, deadline - Date.now());
    const request = url.protocol === "https:" ? httpsRequest : httpRequest;
    const agent = url.protocol === "https:" ? this.#httpsAgent : this.#httpAgent;
    const options: ConnectionRequestOptions = {
      agent,
      method,
      headers: { "accept-encoding": "identity", ...headers },
      ...localhostLookupOptions(url.hostname),
    };
    const connectionController = new AbortController();
    options.connectionSignal = connectionController.signal;
    if (url.protocol === "https:") {
      const session = await this.#session(url, remaining());
      if (session !== null) return await this.#requestHttp2(session, url, method, headers, remaining(), consume);
    }
    return await new Promise<T>((resolve, reject) => {
      let finished = false;
      let response: IncomingMessage | undefined;
      const timer = setTimeout(() => {
        const error = new RawHttpError("timeout", `request timed out after ${timeoutMs} ms`);
        finish(error);
        connectionController.abort(error);
        req.destroy(error);
      }, remaining());
      const finish = (error: unknown, value?: T): void => {
        if (finished) return;
        finished = true;
        clearTimeout(timer);
        if (error !== undefined) reject(error);
        else resolve(value as T);
      };
      const req = request(url, options, (incoming) => {
        response = incoming;
        const headerData = responseHeaders(incoming);
        const raw = {
          status: incoming.statusCode ?? 0,
          ...headerData,
          body: wrapBody(incoming),
          cancel: () => { if (!incoming.complete) incoming.destroy(); },
        } satisfies RawResponse;
        Promise.resolve().then(() => consume(raw)).then(
          (value) => finish(undefined, value),
          (error: unknown) => finish(error),
        ).finally(() => {
          raw.cancel();
        });
      });
      req.once("socket", (socket) => this.#markHttp1SocketActive(socket as PooledSocket));
      req.once("error", (error) => finish(transportError(response === undefined ? "connect" : "read", error)));
      req.end();
    });
  }

  close(): void {
    if (this.#closed) return;
    this.#closed = true;
    this.#connectionBudget.close();
    for (const timer of this.#http1IdleSockets.values()) clearTimeout(timer);
    this.#http1IdleSockets.clear();
    this.#httpAgent.destroy();
    this.#httpsAgent.destroy();
    for (const socket of this.#leasedSockets.keys()) socket.destroy();
    for (const entry of this.#http2Connections.values()) {
      if (entry.idleTimer !== undefined) clearTimeout(entry.idleTimer);
      entry.session.destroy();
    }
    this.#http2Sessions.clear();
    this.#http2Connections.clear();
    this.#http2IdleConnections.clear();
    for (const socket of this.#http1ProbeSockets.values()) socket.destroy();
    this.#http1ProbeSockets.clear();
  }

  async #session(url: URL, timeoutMs: number): Promise<Http2Connection | null> {
    const origin = url.origin;
    const current = this.#http2Sessions.get(origin);
    if (current !== undefined && !current.session.closed && !current.session.destroyed) return current;
    if (this.#http1Origins.has(origin)) return null;
    const opening = this.#http2Connecting.get(origin);
    if (opening !== undefined) return await opening;
    const connection = this.#openSession(url, timeoutMs);
    this.#http2Connecting.set(origin, connection);
    try { return await connection; }
    finally { if (this.#http2Connecting.get(origin) === connection) this.#http2Connecting.delete(origin); }
  }

  async #openSession(url: URL, timeoutMs: number): Promise<Http2Connection | null> {
    const hostname = url.hostname.startsWith("[") ? url.hostname.slice(1, -1) : url.hostname;
    const controller = new AbortController();
    const timeoutError = new RawHttpError("timeout", `TLS connection timed out after ${timeoutMs} ms`);
    const timer = setTimeout(() => controller.abort(timeoutError), timeoutMs);
    let release: ReleaseConnection;
    try {
      release = await this.#connectionBudget.acquire(controller.signal);
    } catch (error) {
      clearTimeout(timer);
      throw error;
    }
    if (controller.signal.aborted) {
      clearTimeout(timer);
      release();
      throw abortReason(controller.signal);
    }
    let socket: TLSSocket;
    try {
      socket = tlsConnect({
        host: hostname,
        port: url.port === "" ? 443 : Number(url.port),
        ...(/^(?:\d{1,3}\.){3}\d{1,3}$/.test(hostname) || hostname.includes(":") ? {} : { servername: hostname }),
        ...localhostLookupOptions(hostname),
        ALPNProtocols: ["h2", "http/1.1"],
        minVersion: "TLSv1.2",
        maxVersion: "TLSv1.3",
        ca: this.#caCertificates,
      });
    } catch (error) {
      clearTimeout(timer);
      release();
      throw transportError("connect", error);
    }
    this.#leaseSocket(socket, release);
    await new Promise<void>((resolve, reject) => {
      let settled = false;
      const fail = (error: unknown): void => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        controller.signal.removeEventListener("abort", onAbort);
        reject(error);
      };
      const onAbort = (): void => {
        const error = abortReason(controller.signal);
        socket.destroy(asError(error));
        fail(error);
      };
      controller.signal.addEventListener("abort", onAbort, { once: true });
      socket.once("secureConnect", () => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        controller.signal.removeEventListener("abort", onAbort);
        resolve();
      });
      socket.once("error", (error) => fail(transportError("connect", error)));
      if (controller.signal.aborted) onAbort();
    });
    if (socket.alpnProtocol !== "h2") {
      this.#http1Origins.add(url.origin);
      this.#http1ProbeSockets.set(url.origin, socket);
      return null;
    }
    let session: ClientHttp2Session;
    try {
      session = http2Connect(url.origin, { createConnection: () => socket });
    } catch (error) {
      socket.destroy(asError(error));
      throw transportError("connect", error);
    }
    const entry: Http2Connection = { origin: url.origin, session, activeRequests: 0, reusable: true };
    this.#http2Sessions.set(url.origin, entry);
    this.#http2Connections.set(session, entry);
    session.once("goaway", () => this.#removeHttp2Reusable(entry));
    session.once("close", () => this.#removeHttp2Connection(entry));
    return entry;
  }

  async #requestHttp2<T>(entry: Http2Connection, url: URL, method: string, headers: Readonly<Record<string, string>>, timeoutMs: number, consume: (response: RawResponse) => Promise<T>): Promise<T> {
    const session = entry.session;
    return await new Promise<T>((resolve, reject) => {
      let settled = false;
      let requestReleased = false;
      let responseStarted = false;
      let stream: ClientHttp2Stream | undefined;
      const releaseRequest = (): void => {
        if (requestReleased) return;
        requestReleased = true;
        this.#releaseHttp2Request(entry);
      };
      const finish = (error: unknown, value?: T): void => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        if (error !== undefined) reject(error);
        else resolve(value as T);
      };
      const timer = setTimeout(() => {
        stream?.close(8);
        finish(new RawHttpError("timeout", `request timed out after ${timeoutMs} ms`));
      }, timeoutMs);
      try {
        stream = session.request({
          ":method": method,
          ":path": `${url.pathname}${url.search}`,
          ":authority": url.host,
          ...Object.fromEntries(Object.entries(headers).map(([name, value]) => [name.toLowerCase(), value])),
          "accept-encoding": "identity",
        });
      } catch (error) {
        finish(transportError("connect", error));
        return;
      }
      entry.activeRequests++;
      this.#markHttp2ConnectionActive(entry);
      stream.once("end", releaseRequest);
      stream.once("close", releaseRequest);
      stream.once("error", (error) => finish(transportError(responseStarted ? "read" : "connect", error)));
      stream.once("response", (fields, _flags, rawHeaders) => {
        responseStarted = true;
        const status = Number(fields[":status"] ?? 0);
        const headerData = h2ResponseHeaders(fields, rawHeaders);
        const raw: RawResponse = { status, ...headerData, body: wrapBody(stream!), cancel: () => stream!.close(8) };
        Promise.resolve().then(() => consume(raw)).then(
          (value) => finish(undefined, value),
          (error: unknown) => finish(error),
        ).finally(raw.cancel);
      });
      stream.end();
    });
  }

  #watchHttpAgent(agent: HttpAgent): void {
    agent.on("free", (socket) => this.#markHttp1SocketIdle(socket as PooledSocket));
  }

  #wrapAgentConnectionFactory(agent: HttpAgent, takePreconnected?: (options: ConnectionRequestOptions) => Socket | undefined): void {
    const createConnection = Reflect.get(agent, "createConnection") as AgentConnectionFactory;
    Reflect.set(agent, "createConnection", (options: ConnectionRequestOptions, callback?: AgentConnectionCallback): Socket | undefined => {
      const preconnected = takePreconnected?.(options);
      if (preconnected !== undefined) return preconnected;
      const signal = options.connectionSignal;
      if (signal === undefined || callback === undefined) return createConnection.call(agent, options, callback);
      void this.#connectionBudget.acquire(signal).then((release) => {
        let callbackCalled = false;
        const complete = (error: Error | null, socket?: Socket): void => {
          if (callbackCalled) return;
          callbackCalled = true;
          if (error !== null || socket === undefined) {
            release();
            callback(error ?? new Error("HTTP agent created no connection"));
            return;
          }
          this.#leaseSocket(socket, release);
          callback(null, socket);
        };
        try {
          const socket = createConnection.call(agent, options, complete);
          if (socket !== undefined) complete(null, socket);
        } catch (error) {
          complete(asError(error));
        }
      }, (error: unknown) => callback(asError(error)));
      return undefined;
    });
  }

  #leaseSocket(socket: Socket, release: ReleaseConnection): void {
    if (this.#leasedSockets.has(socket)) return;
    this.#leasedSockets.set(socket, release);
    socket.once("close", () => {
      this.#leasedSockets.delete(socket);
      release();
    });
    socket.once("error", () => socket.destroy());
  }

  #markHttp1SocketActive(socket: PooledSocket): void {
    const timer = this.#http1IdleSockets.get(socket);
    if (timer === undefined) return;
    clearTimeout(timer);
    this.#http1IdleSockets.delete(socket);
  }

  #markHttp1SocketIdle(socket: PooledSocket): void {
    this.#markHttp1SocketActive(socket);
    if (this.#closed) {
      socket.destroy();
      return;
    }
    if (!this.#http1ObservedSockets.has(socket)) {
      this.#http1ObservedSockets.add(socket);
      socket.once("close", () => this.#markHttp1SocketActive(socket));
    }
    const timer = setTimeout(() => this.#expireHttp1Socket(socket), HTTP_IDLE_TIMEOUT_MS);
    this.#http1IdleSockets.set(socket, timer);
    while (this.#http1IdleSockets.size > MAX_IDLE_HTTP1_CONNECTIONS) {
      const oldest = this.#http1IdleSockets.keys().next().value;
      if (oldest === undefined) break;
      this.#expireHttp1Socket(oldest);
    }
  }

  #expireHttp1Socket(socket: PooledSocket): void {
    this.#markHttp1SocketActive(socket);
    socket.destroy();
  }

  #markHttp2ConnectionActive(entry: Http2Connection): void {
    if (entry.idleTimer !== undefined) {
      clearTimeout(entry.idleTimer);
      delete entry.idleTimer;
    }
    this.#http2IdleConnections.delete(entry.session);
  }

  #releaseHttp2Request(entry: Http2Connection): void {
    entry.activeRequests = Math.max(0, entry.activeRequests - 1);
    if (entry.activeRequests !== 0) return;
    if (!entry.reusable) {
      entry.session.close();
      return;
    }
    if (this.#closed || this.#http2Sessions.get(entry.origin) !== entry || entry.session.closed || entry.session.destroyed) return;
    entry.idleTimer = setTimeout(() => this.#expireHttp2Connection(entry), HTTP_IDLE_TIMEOUT_MS);
    this.#http2IdleConnections.set(entry.session, entry);
    while (this.#http2IdleConnections.size > MAX_IDLE_HTTP2_CONNECTIONS) {
      const oldest = this.#http2IdleConnections.values().next().value;
      if (oldest === undefined) break;
      this.#expireHttp2Connection(oldest);
    }
  }

  #removeHttp2Reusable(entry: Http2Connection): void {
    entry.reusable = false;
    if (this.#http2Sessions.get(entry.origin) === entry) this.#http2Sessions.delete(entry.origin);
    this.#removeHttp2IdleConnection(entry);
    if (entry.activeRequests === 0) entry.session.close();
  }

  #removeHttp2Connection(entry: Http2Connection): void {
    entry.reusable = false;
    this.#removeHttp2Reusable(entry);
    this.#http2Connections.delete(entry.session);
  }

  #removeHttp2IdleConnection(entry: Http2Connection): void {
    if (entry.idleTimer !== undefined) {
      clearTimeout(entry.idleTimer);
      delete entry.idleTimer;
    }
    this.#http2IdleConnections.delete(entry.session);
  }

  #expireHttp2Connection(entry: Http2Connection): void {
    this.#removeHttp2Connection(entry);
    entry.session.destroy();
  }
}

function responseHeaders(response: IncomingMessage): Pick<RawResponse, "headers" | "headerLines"> {
  const headerLines: RawHeader[] = [];
  const headers = new Headers();
  for (let index = 0; index + 1 < response.rawHeaders.length; index += 2) {
    const name = response.rawHeaders[index]!.toLowerCase();
    const value = response.rawHeaders[index + 1]!;
    if (!/^[\x09\x20-\x7e]*$/.test(value)) continue;
    headerLines.push({ name, value });
    if (!headers.has(name)) headers.set(name, value);
  }
  return { headers, headerLines };
}

function h2ResponseHeaders(fields: Record<string, string | number | string[] | undefined>, rawHeaders: readonly string[]): Pick<RawResponse, "headers" | "headerLines"> {
  const headerLines: RawHeader[] = [];
  const headers = new Headers();
  const entries = rawHeaders.length === 0
    ? Object.entries(fields)
    : Array.from({ length: Math.floor(rawHeaders.length / 2) }, (_, index) => [rawHeaders[index * 2]!, rawHeaders[index * 2 + 1]!] as const);
  for (const [rawName, rawValue] of entries) {
    if (rawName.startsWith(":" ) || rawValue === undefined) continue;
    const name = rawName.toLowerCase();
    const values = Array.isArray(rawValue) ? rawValue : [String(rawValue)];
    for (const value of values) {
      if (!/^[\x09\x20-\x7e]*$/.test(value)) continue;
      headerLines.push({ name, value });
      if (!headers.has(name)) headers.set(name, value);
    }
  }
  return { headers, headerLines };
}

function wrapBody(body: AsyncIterable<Uint8Array | string>): AsyncIterable<Uint8Array | string> {
  return {
    async *[Symbol.asyncIterator]() {
      try {
        for await (const chunk of body) yield chunk;
      } catch (error) {
        throw transportError("read", error);
      }
    },
  };
}

function transportError(stage: RawHttpFailureStage, error: unknown): RawHttpError {
  if (error instanceof RawHttpError) return error;
  const message = error instanceof Error ? error.message : String(error);
  return new RawHttpError(stage, message, error);
}

function abortReason(signal: AbortSignal): unknown {
  return signal.reason ?? new Error("HTTP connection acquisition aborted");
}

function asError(error: unknown): Error {
  return error instanceof Error ? error : new Error(String(error));
}

function httpsAgentOrigin(value: unknown): string | undefined {
  if (value === null || typeof value !== "object") return undefined;
  const options = value as { host?: unknown; hostname?: unknown; port?: unknown };
  const hostname = typeof options.hostname === "string" ? options.hostname : options.host;
  if (typeof hostname !== "string") return undefined;
  const host = typeof options.hostname === "string" && hostname.includes(":") && !hostname.startsWith("[")
    ? `[${hostname}]`
    : hostname;
  const url = new URL(`https://${host}`);
  if (typeof options.port === "string" || typeof options.port === "number") url.port = String(options.port);
  return url.origin;
}

function localhostLookupOptions(hostname: string): Partial<Pick<RequestOptions, "lookup">> & { autoSelectFamily?: boolean } {
  if (!isLocalhostName(hostname)) return {};
  return { autoSelectFamily: true, lookup: localhostLookup };
}

function isLocalhostName(hostname: string): boolean {
  const normalized = hostname.replace(/\.$/, "").toLowerCase();
  return normalized === "localhost" || normalized.endsWith(".localhost");
}

function localhostLookup(
  _hostname: string,
  options: { all?: boolean | undefined },
  callback: (error: Error | null, address: string | Array<{ address: string; family: number }>, family?: number) => void,
): void {
  const addresses = [
    { address: "::1", family: 6 },
    { address: "127.0.0.1", family: 4 },
  ];
  if (options.all) callback(null, addresses);
  else callback(null, addresses[0]!.address, addresses[0]!.family);
}
