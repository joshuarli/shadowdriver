import { AsyncLocalStorage } from "node:async_hooks";
import { dirname } from "node:path";

export const DEFAULT_LOG_FILTER = "info";
export const MAX_OPEN_SITE_LOG_WRITERS = 32;
export const RUST_LOG_ENV = "RUST_LOG";
export const TRACE = 5;

const levels = new Map<string, number>([
  ["off", 100],
  ["error", 40],
  ["warn", 30],
  ["info", 20],
  ["debug", 10],
  ["trace", TRACE],
]);
const off = 100;

export class LogMultiplexerError extends Error {
  override name = "LogMultiplexerError";
}

export interface LogLevelSource {
  readonly log_level?: string | null;
}

export interface LogRecord {
  readonly path: string;
  readonly text: string;
}

export interface MonotonicClock {
  now(): number;
}

export class MonotonicTimer {
  readonly #start: number;
  readonly #clock: MonotonicClock;

  constructor(clock: MonotonicClock = { now: () => performance.now() }) {
    this.#clock = clock;
    this.#start = clock.now();
  }

  format(): string {
    const millis = Math.max(0, Math.trunc(this.#clock.now() - this.#start));
    return `+${Math.floor(millis / 1000)}.${String(millis % 1000).padStart(3, "0")}s`;
  }
}

export class EnvFilter {
  readonly default: number;
  readonly targets: ReadonlyMap<string, number>;

  private constructor(defaultLevel: number, targets: ReadonlyMap<string, number>) {
    this.default = defaultLevel;
    this.targets = new Map(targets);
  }

  static parse_lossy(text: string): EnvFilter {
    let defaultLevel = off;
    const targets = new Map<string, number>();
    for (const original of text.split(",")) {
      const directive = original.trim();
      if (!directive) continue;
      const separator = directive.indexOf("=");
      let target: string;
      let level: number;
      if (separator === -1) {
        const parsed = parse_level(directive);
        if (parsed === undefined) {
          target = directive;
          level = TRACE;
        } else {
          target = "";
          level = parsed;
        }
      } else {
        target = directive.slice(0, separator);
        const levelText = directive.slice(separator + 1);
        if (!target) continue;
        if (!levelText) level = TRACE;
        else {
          const parsed = parse_level(levelText);
          if (parsed === undefined) continue;
          level = parsed;
        }
      }
      if (target) targets.set(target.replaceAll("::", "."), level);
      else defaultLevel = level;
    }
    return new EnvFilter(defaultLevel, targets);
  }

  level_for(name: string): number {
    const normalized = name.replaceAll("::", ".");
    let bestLength = -1;
    let result = this.default;
    for (const [target, candidate] of this.targets) {
      if ((normalized === target || normalized.startsWith(`${target}.`)) && target.length > bestLength) {
        bestLength = target.length;
        result = candidate;
      }
    }
    return result;
  }

  allows(level: number, target: string): boolean {
    return level >= this.level_for(target);
  }
}

export class GrabFormatter {
  readonly #timer: MonotonicTimer;

  constructor(timer = new MonotonicTimer()) {
    this.#timer = timer;
  }

  format(level: number, target: string, message: string, error?: unknown): string {
    const label = level >= 40 ? "ERROR" : level >= 30 ? "WARN" : level >= 20 ? "INFO" : level >= 10 ? "DEBUG" : "TRACE";
    const normalizedTarget = target ? target.replaceAll(".", "::") : "grab";
    let line = `${this.#timer.format()} ${label.padStart(5, " ")} ${normalizedTarget}: ${message}`;
    if (error !== undefined) {
      const detail = error instanceof Error ? error.stack ?? `${error.name}: ${error.message}` : String(error);
      line += `\n${detail}`;
    }
    return line;
  }
}

export interface LoggingOptions {
  readonly rust_log?: string | null;
  readonly stderr?: (text: string) => void;
}

export interface SiteLogContext {
  readonly owner: GrabLogger;
  readonly multiplexer: LogMultiplexer;
  readonly label: string;
  readonly path: string;
  readonly fileFilter: EnvFilter;
  readonly stderrFilter: EnvFilter;
  readonly formatter: GrabFormatter;
}

const siteStorage = new AsyncLocalStorage<SiteLogContext>();

export function current_site(): SiteLogContext | null {
  return siteStorage.getStore() ?? null;
}

export class SiteDispatch {
  readonly #context: SiteLogContext;

  constructor(context: SiteLogContext) {
    this.#context = context;
  }

  get context(): SiteLogContext {
    return this.#context;
  }

  run<T>(operation: () => T): T {
    return siteStorage.run(this.#context, operation);
  }
}

export class LogMultiplexer {
  readonly #writers = new Map<string, Deno.FsFile>();
  readonly #active = new Set<string>();
  readonly #lru: string[] = [];
  readonly #failures = new Map<string, string>();
  #tail: Promise<void> = Promise.resolve();
  #accepting = true;
  #shutdown: Promise<void> | undefined;

  async register_site(path: string): Promise<void> {
    this.#ensure_accepting();
    await this.#enqueue(async () => {
      const directory = dirname(path);
      try {
        await Deno.mkdir(directory, { recursive: true });
      } catch (error) {
        throw new LogMultiplexerError(`could not create site log directory ${directory}: ${error_text(error)}`);
      }
      try {
        const file = await Deno.open(path, { append: true, create: true, write: true });
        file.close();
      } catch (error) {
        throw new LogMultiplexerError(`could not create site log ${path}: ${error_text(error)}`);
      }
      this.#active.add(path);
      this.#failures.delete(path);
    });
  }

  write(record: LogRecord): void {
    if (!this.#accepting || !this.#active.has(record.path)) return;
    void this.#enqueue(async () => {
      if (!this.#active.has(record.path)) return;
      try {
        const writer = await this.#writer_for(record.path);
        await write_all(writer, new TextEncoder().encode(record.text));
      } catch (error) {
        await this.#record_failure(record.path, error_text(error));
      }
    }).catch((error: unknown) => this.#report_failure(record.path, error_text(error)));
  }

  async close_site(path: string): Promise<void> {
    this.#ensure_accepting();
    await this.#enqueue(async () => {
      this.#active.delete(path);
      const writer = this.#writers.get(path);
      if (writer !== undefined) {
        this.#writers.delete(path);
        this.#remove_lru(path);
        try {
          writer.close();
        } catch (error) {
          this.#failures.set(path, error_text(error));
        }
      }
      const failure = this.#failures.get(path);
      this.#failures.delete(path);
      if (failure !== undefined) throw new LogMultiplexerError(failure);
    });
  }

  shutdown(): Promise<void> {
    if (this.#shutdown !== undefined) return this.#shutdown;
    this.#accepting = false;
    this.#shutdown = this.#enqueue(async () => {
      const errors: string[] = [];
      for (const [path, writer] of this.#writers) {
        try {
          writer.close();
        } catch (error) {
          errors.push(`${path}: ${error_text(error)}`);
        }
      }
      this.#writers.clear();
      this.#lru.length = 0;
      this.#active.clear();
      for (const [path, error] of this.#failures) errors.push(`${path}: ${error}`);
      this.#failures.clear();
      if (errors.length) throw new LogMultiplexerError(`site log writer errors: ${errors.join("; ")}`);
    });
    return this.#shutdown;
  }

  open_writer_count(): number {
    return this.#writers.size;
  }

  async #writer_for(path: string): Promise<Deno.FsFile> {
    let writer = this.#writers.get(path);
    if (writer === undefined) {
      while (this.#writers.size >= MAX_OPEN_SITE_LOG_WRITERS) {
        const evicted = this.#lru.shift();
        if (evicted === undefined) throw new LogMultiplexerError("site log writer cache lost its LRU state");
        const handle = this.#writers.get(evicted);
        if (handle === undefined) continue;
        this.#writers.delete(evicted);
        try {
          handle.close();
        } catch (error) {
          throw new LogMultiplexerError(`could not close evicted site log ${evicted}: ${error_text(error)}`);
        }
      }
      try {
        writer = await Deno.open(path, { append: true, create: true, write: true });
      } catch (error) {
        throw new LogMultiplexerError(`could not open site log ${path}: ${error_text(error)}`);
      }
      this.#writers.set(path, writer);
    }
    this.#remove_lru(path);
    this.#lru.push(path);
    return writer;
  }

  async #record_failure(path: string, message: string): Promise<void> {
    const writer = this.#writers.get(path);
    if (writer !== undefined) {
      this.#writers.delete(path);
      this.#remove_lru(path);
      try {
        writer.close();
      } catch (closeError) {
        message = `${message}; failed to close site log: ${error_text(closeError)}`;
      }
    }
    this.#failures.set(path, message);
    this.#report_failure(path, message);
  }

  #report_failure(path: string, message: string): void {
    write_stderr(`grab: error writing site log ${path}: ${message}\n`);
  }

  #enqueue(operation: () => Promise<void>): Promise<void> {
    const next = this.#tail.then(operation);
    this.#tail = next.catch(() => undefined);
    return next;
  }

  #ensure_accepting(): void {
    if (!this.#accepting) throw new LogMultiplexerError("site log multiplexer is shut down");
  }

  #remove_lru(path: string): void {
    const index = this.#lru.indexOf(path);
    if (index !== -1) this.#lru.splice(index, 1);
  }
}

export class GrabLogger {
  readonly #filter: EnvFilter;
  readonly #formatter: GrabFormatter;
  readonly #stderr: (text: string) => void;
  readonly #configuredText: string;
  readonly #color: boolean;

  constructor(filter: EnvFilter, configuredText: string, stderr: (text: string) => void) {
    this.#filter = filter;
    this.#configuredText = configuredText;
    this.#stderr = stderr;
    this.#formatter = new GrabFormatter();
    this.#color = stderr_supports_color();
  }

  log(level: number, target: string, message: string, error?: unknown): void {
    const site = siteStorage.getStore();
    if (site !== undefined) {
      if (site.owner !== this) return;
      if (site.fileFilter.allows(level, target)) {
        site.multiplexer.write({ path: site.path, text: `${site.formatter.format(level, target, message, error)}\n` });
      }
      if (site.stderrFilter.allows(level, target)) {
        const line = `[${site.label}] ${site.formatter.format(level, target, message, error)}`;
        this.#stderr(`${terminal_color(level, line, this.#color)}\n`);
      }
      return;
    }
    if (this.#filter.allows(level, target)) {
      this.#stderr(`${terminal_color(level, this.#formatter.format(level, target, message, error), this.#color)}\n`);
    }
  }

  dispatch(label: string, path: string, multiplexer: LogMultiplexer, quiet: boolean): SiteDispatch {
    const text = this.#configuredText;
    return new SiteDispatch({
      owner: this,
      label,
      path,
      fileFilter: EnvFilter.parse_lossy(text),
      stderrFilter: EnvFilter.parse_lossy(quiet ? "warn" : text),
      formatter: new GrabFormatter(),
      multiplexer,
    });
  }
}

export function init_process(cfg: LogLevelSource, quiet: boolean, options: LoggingOptions = {}): GrabLogger {
  const environment = options.rust_log === undefined ? Deno.env.get(RUST_LOG_ENV) : options.rust_log;
  const configuredText = environment ?? (cfg.log_level || DEFAULT_LOG_FILTER);
  const processFilter = EnvFilter.parse_lossy(quiet ? "warn" : configuredText);
  return new GrabLogger(processFilter, configuredText, options.stderr ?? write_stderr);
}

export function site_dispatch(logger: GrabLogger, label: string, path: string, multiplexer: LogMultiplexer, quiet: boolean): SiteDispatch {
  return logger.dispatch(label, path, multiplexer, quiet);
}

async function write_all(file: Deno.FsFile, bytes: Uint8Array): Promise<void> {
  let offset = 0;
  while (offset < bytes.length) offset += await file.write(bytes.subarray(offset));
}

function parse_level(text: string): number | undefined {
  const named = levels.get(text.toLowerCase());
  if (named !== undefined) return named;
  if (!/^[0-9]+$/.test(text)) return undefined;
  const value = Number(text);
  return value >= 0 && value <= 5 ? [off, 40, 30, 20, 10, TRACE][value] : undefined;
}

function error_text(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function write_stderr(text: string): void {
  const bytes = new TextEncoder().encode(text);
  let offset = 0;
  while (offset < bytes.length) offset += Deno.stderr.writeSync(bytes.subarray(offset));
}

function stderr_supports_color(): boolean {
  let noColor: string | undefined;
  try { noColor = Deno.env.get("NO_COLOR"); }
  catch { return false; }
  return Deno.stderr.isTerminal() && (noColor === undefined || noColor === "");
}

function terminal_color(level: number, text: string, enabled: boolean): string {
  if (!enabled) return text;
  return `\u001b[${level >= 30 ? "31" : "90"}m${text}\u001b[0m`;
}
