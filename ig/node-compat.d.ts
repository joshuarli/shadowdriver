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

declare module "node:path" {
  export const sep: string;
  export function join(...paths: string[]): string;
  export function resolve(...paths: string[]): string;
  export function dirname(path: string): string;
  export function basename(path: string, suffix?: string): string;
  export function extname(path: string): string;
  export function relative(from: string, to: string): string;
  export function isAbsolute(path: string): boolean;
}

declare module "node:os" {
  export function arch(): string;
  export function platform(): string;
  export function release(): string;
  export function version(): string;
  export function cpus(): Array<{ model: string }>;
}
