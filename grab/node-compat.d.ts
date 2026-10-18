declare module "node:sqlite" {
  export type SQLOutputValue = string | number | bigint | null | Uint8Array;
  export type SQLInputValue = string | number | bigint | null | Uint8Array;

  export interface RunResult {
    readonly changes: number | bigint;
    readonly lastInsertRowid: number | bigint;
  }

  export class StatementSync {
    all(...parameters: SQLInputValue[]): Array<Record<string, SQLOutputValue>>;
    get(...parameters: SQLInputValue[]): Record<string, SQLOutputValue> | undefined;
    run(...parameters: SQLInputValue[]): RunResult;
  }

  export class DatabaseSync {
    constructor(path: string, options?: { readonly readOnly?: boolean });
    close(): void;
    exec(sql: string): void;
    prepare(sql: string): StatementSync;
  }
}

declare module "node:crypto" {
  export interface Hash {
    update(data: Uint8Array): this;
    digest(encoding: "hex"): string;
  }
  export function createHash(algorithm: string): Hash;
}

declare module "node:path" {
  export const sep: string;
  export function join(...paths: string[]): string;
  export function resolve(...paths: string[]): string;
  export function dirname(path: string): string;
  export function relative(from: string, to: string): string;
}

declare module "node:async_hooks" {
  export class AsyncLocalStorage<T> {
    getStore(): T | undefined;
    run<R>(store: T, callback: () => R): R;
  }
}

declare module "node:net" {
  export function isIP(input: string): 0 | 4 | 6;
}

declare module "node:http" {
  export interface RequestOptions {
    agent?: Agent;
    method?: string;
    headers?: Record<string, string>;
    connectionSignal?: AbortSignal;
    autoSelectFamily?: boolean;
    lookup?: (hostname: string, options: { all?: boolean }, callback: (error: Error | null, address: string | Array<{ address: string; family: number }>, family?: number) => void) => void;
  }
  export interface IncomingMessage extends AsyncIterable<Uint8Array | string> {
    statusCode?: number;
    rawHeaders: string[];
    complete: boolean;
    destroy(error?: Error): this;
  }
  export interface ClientRequest {
    destroy(error?: Error): this;
    end(): void;
    once(event: "error", listener: (error: Error) => void): this;
    once(event: "socket", listener: (socket: Socket) => void): this;
  }
  export interface Socket {
    destroy(error?: Error): this;
    once(event: "close", listener: () => void): this;
    once(event: "error", listener: (error: Error) => void): this;
  }
  export class Agent {
    constructor(options?: { keepAlive?: boolean; maxSockets?: number; maxFreeSockets?: number; timeout?: number; ca?: string });
    createConnection(options: RequestOptions, callback?: (error: Error | null, socket?: Socket) => void): Socket | undefined;
    destroy(): void;
    on(event: "free", listener: (socket: Socket) => void): this;
  }
  export function request(url: URL, options: RequestOptions, callback: (response: IncomingMessage) => void): ClientRequest;
}

declare module "node:https" {
  import type { Agent as HttpAgent, IncomingMessage, RequestOptions, ClientRequest } from "node:http";
  export class Agent extends HttpAgent {
    constructor(options?: RequestOptions & { keepAlive?: boolean; maxSockets?: number; maxFreeSockets?: number; timeout?: number; ALPNProtocols?: string[]; ca?: string | readonly string[]; minVersion?: string; maxVersion?: string });
  }
  export function request(url: URL, options: RequestOptions, callback: (response: IncomingMessage) => void): ClientRequest;
  export interface HttpsServer {
    address(): { port: number } | string | null;
    close(callback?: () => void): void;
    listen(port: number, host: string, callback: () => void): this;
    on(event: "request", listener: (request: { url?: string }, response: { writeHead(status: number, headers: Record<string, string | readonly string[]>): void; end(body?: string | Uint8Array): void }) => void): this;
    on(event: "secureConnection", listener: () => void): this;
  }
  export function createServer(options: { key: string; cert: string; ALPNProtocols?: string[] }, listener?: (request: { url?: string }, response: { writeHead(status: number, headers: Record<string, string | readonly string[]>): void; end(body?: string | Uint8Array): void }) => void): HttpsServer;
}

declare module "node:tls" {
  export interface TLSSocket extends AsyncIterable<Uint8Array | string> {
    alpnProtocol: string | false;
    destroy(error?: Error): this;
    once(event: "close", listener: () => void): this;
    once(event: "secureConnect", listener: () => void): this;
    once(event: "error", listener: (error: Error) => void): this;
  }
  export function connect(options: { host: string; port: number; servername?: string; ALPNProtocols: string[]; ca?: string | readonly string[]; minVersion?: string; maxVersion?: string; autoSelectFamily?: boolean; lookup?: import("node:http").RequestOptions["lookup"] }, listener?: () => void): TLSSocket;
  export function getCACertificates(type?: "default" | "system" | "bundled" | "extra"): string[];
}

declare module "node:http2" {
  export interface ClientHttp2Stream extends AsyncIterable<Uint8Array | string> {
    close(code?: number): this;
    destroy(error?: Error): this;
    end(): this;
    once(event: "close", listener: () => void): this;
    once(event: "response", listener: (headers: Record<string, string | number | string[] | undefined>, flags: number, rawHeaders: string[]) => void): this;
    once(event: "error", listener: (error: Error) => void): this;
  }
  export interface ClientHttp2Session {
    closed: boolean;
    destroyed: boolean;
    request(headers: Record<string, string>): ClientHttp2Stream;
    close(): this;
    destroy(error?: Error): this;
    once(event: "close", listener: () => void): this;
    once(event: "goaway", listener: () => void): this;
  }
  export interface ServerHttp2Stream {
    readonly id: number;
    respond(headers: Record<string, string | number>): void;
    end(body?: string | Uint8Array): void;
  }
  export interface ServerHttp2Session {
    on(event: "stream", listener: (stream: ServerHttp2Stream, headers: Record<string, string | number | string[] | undefined>) => void): this;
    goaway(code?: number, lastStreamID?: number): void;
  }
  export function connect(url: string, options: { createConnection: () => import("node:tls").TLSSocket }): ClientHttp2Session;
  export interface Http2SecureServer {
    listen(port: number, host: string, listener: () => void): this;
    address(): { port: number } | string | null;
    close(listener?: () => void): void;
    on(event: "session", listener: (session: ServerHttp2Session) => void): this;
    on(event: "request", listener: (request: { url?: string }, response: { writeHead(status: number, headers: Record<string, string | readonly string[]>): void; end(body: string | Uint8Array): void }) => void): this;
  }
  export function createSecureServer(options: { key: string; cert: string; minVersion?: string; maxVersion?: string }, listener?: (request: { url?: string }, response: { writeHead(status: number, headers: Record<string, string | readonly string[]>): void; end(body: string | Uint8Array): void }) => void): Http2SecureServer;
}
