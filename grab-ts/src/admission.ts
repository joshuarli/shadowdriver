const POLL_MS = 25;

export type TerminationReason = "runtime-budget" | "interrupted";

export class RuntimeBudget {
  #reason: TerminationReason | null = null;
  #controller = new AbortController();

  get signal(): AbortSignal { return this.#controller.signal; }
  get is_cancelled(): boolean { return this.#reason !== null; }
  get termination_reason(): TerminationReason | null { return this.#reason; }

  cancel(): void { this.#stop("runtime-budget"); }
  interrupt(): void { this.#stop("interrupted"); }

  async cancelled(): Promise<void> {
    while (!this.is_cancelled) await delay(POLL_MS);
  }

  #stop(reason: TerminationReason): void {
    if (this.#reason !== null) return;
    this.#reason = reason;
    this.#controller.abort(reason);
  }
}

export class WaitGroup {
  #count = 0;
  #waiters = new Set<() => void>();

  get count(): number { return this.#count; }
  add(count: number): void { this.#count += count; }

  done(): void {
    this.#count -= 1;
    if (this.#count === 0) for (const wake of this.#waiters) wake();
  }

  done_n(count: number): void { for (let index = 0; index < count; index += 1) this.done(); }

  async wait(): Promise<void> {
    while (this.#count !== 0) await Promise.race([this.#changed(), delay(POLL_MS)]);
  }

  #changed(): Promise<void> {
    return new Promise((resolve) => {
      const wake = (): void => { this.#waiters.delete(wake); resolve(); };
      this.#waiters.add(wake);
    });
  }
}

export class WorkClaim {
  #released = false;
  constructor(readonly wait_group: WaitGroup) {}
  release(): void { if (!this.#released) { this.#released = true; this.wait_group.done(); } }
  [Symbol.dispose](): void { this.release(); }
}

export async function wait_for_site_cancellation(signal: AbortSignal): Promise<void> {
  while (!signal.aborted) await delay(POLL_MS);
}

export async function wait_for_work_or_site_cancellation(waitGroup: WaitGroup, signal: AbortSignal): Promise<boolean> {
  return await Promise.race([
    waitGroup.wait().then(() => true),
    wait_for_site_cancellation(signal).then(() => false),
  ]);
}

export type CancellableOperation<T> = (signal: AbortSignal) => Promise<T>;

export async function race<T>(operations: readonly CancellableOperation<T>[], signal?: AbortSignal): Promise<T> {
  const controllers = operations.map(() => new AbortController());
  const tasks = operations.map((operation, index) => Promise.resolve().then(() => operation(controllers[index]!.signal)));
  try {
    const result = await (signal === undefined
      ? Promise.race(tasks)
      : Promise.race([Promise.race(tasks), abortPromise(signal)]));
    controllers.forEach((controller) => controller.abort());
    await Promise.allSettled(tasks);
    return result;
  } catch (error) {
    controllers.forEach((controller) => controller.abort());
    await Promise.allSettled(tasks);
    throw error;
  }
}

export class WorkQueue<T> {
  #items: T[] = [];
  #closed = false;
  #readers = new Set<() => void>();
  #writers = new Set<() => void>();

  constructor(readonly capacity: number) {}
  get length(): number { return this.#items.length; }
  values(): readonly T[] { return [...this.#items]; }

  push_back(item: T): boolean {
    if (this.#closed) return false;
    this.#items.push(item);
    this.#wake(this.#readers);
    return true;
  }

  push_front(item: T): boolean {
    if (this.#closed) return false;
    this.#items.unshift(item);
    this.#wake(this.#readers);
    return true;
  }

  async push_back_wait(item: T): Promise<boolean> {
    while (!this.#closed) {
      if (this.#items.length < this.capacity) return this.push_back(item);
      await this.#wait(this.#writers);
    }
    return false;
  }

  async recv(): Promise<T | undefined> {
    while (true) {
      if (this.#items.length > 0) {
        const item = this.#items.shift()!;
        this.#wake(this.#writers);
        return item;
      }
      if (this.#closed) return undefined;
      await this.#wait(this.#readers);
    }
  }

  close(): void {
    this.#closed = true;
    this.#wake(this.#readers);
    this.#wake(this.#writers);
  }

  cancel(): number {
    this.#closed = true;
    const discarded = this.#items.length;
    this.#items = [];
    this.#wake(this.#readers);
    this.#wake(this.#writers);
    return discarded;
  }

  #wait(waiters: Set<() => void>): Promise<void> {
    return new Promise((resolve) => {
      const wake = (): void => { waiters.delete(wake); resolve(); };
      waiters.add(wake);
    });
  }

  #wake(waiters: Set<() => void>): void { for (const wake of [...waiters]) wake(); }
}

export const INITIAL_PAGE_ORIGIN_CONCURRENCY = 1;
export const MAX_PAGE_ORIGIN_QUIET_PERIOD = 300;
const SUCCESSFUL_DOCUMENTS_PER_ORIGIN_SLOT = 4;
const PAGE_ORIGIN_QUIET_EXPONENT_CAP = 4;

export class PageOriginBackoff {
  until = 0;
  next_start = 0;
  minimum_interval_seconds = 0;
  in_flight = 0;
  concurrency: number;
  recovering = false;
  consecutive_rate_limits = 0;
  successful_documents = 0;
  probe_active = false;

  constructor(initialConcurrency = INITIAL_PAGE_ORIGIN_CONCURRENCY) { this.concurrency = initialConcurrency; }

  set_minimum_interval(milliseconds: number): void {
    this.minimum_interval_seconds = Math.max(this.minimum_interval_seconds, milliseconds / 1000);
  }

  wait_until_or_claim_admission(now: number): number | null {
    const quietUntil = Math.max(this.until, this.next_start);
    if (quietUntil > now) return quietUntil;
    if (this.recovering) {
      if (!this.probe_active && this.in_flight === 0) {
        this.probe_active = true;
        this.in_flight += 1;
        this.next_start = now + this.minimum_interval_seconds;
        return null;
      }
      return now + POLL_MS / 1000;
    }
    if (this.in_flight < this.concurrency) {
      this.in_flight += 1;
      this.next_start = now + this.minimum_interval_seconds;
      return null;
    }
    return now + POLL_MS / 1000;
  }

  static adaptive_quiet_period(base: number, consecutiveRateLimits: number): number {
    const exponent = Math.min(Math.max(consecutiveRateLimits - 1, 0), PAGE_ORIGIN_QUIET_EXPONENT_CAP);
    return Math.min(base * (1 << exponent), MAX_PAGE_ORIGIN_QUIET_PERIOD);
  }

  finish(recoveryProbe: boolean, rateLimitDelay: number | null, renderSucceeded: boolean, maximum: number, now = performance.now() / 1000): number | null {
    this.in_flight = Math.max(this.in_flight - 1, 0);
    const wasRecovering = this.recovering;
    if (rateLimitDelay !== null) {
      this.consecutive_rate_limits += 1;
      this.successful_documents = 0;
      const quiet = PageOriginBackoff.adaptive_quiet_period(rateLimitDelay, this.consecutive_rate_limits);
      this.until = Math.max(this.until, now + quiet);
      this.concurrency = 1;
      this.recovering = true;
      this.probe_active = false;
      return quiet;
    }
    if (recoveryProbe) {
      this.probe_active = false;
      if (renderSucceeded) this.recovering = false;
    }
    if (renderSucceeded && !wasRecovering) {
      this.consecutive_rate_limits = 0;
      this.successful_documents += 1;
      const successesToGrow = Math.max(this.concurrency * SUCCESSFUL_DOCUMENTS_PER_ORIGIN_SLOT, SUCCESSFUL_DOCUMENTS_PER_ORIGIN_SLOT);
      if (this.concurrency < maximum && this.successful_documents >= successesToGrow) {
        this.concurrency += 1;
        this.successful_documents = 0;
      }
    }
    return null;
  }
}

export class BrowserAdmissionPermit {
  #released = false;
  constructor(readonly releaseSlot: () => void) {}
  release(): void { if (!this.#released) { this.#released = true; this.releaseSlot(); } }
  [Symbol.dispose](): void { this.release(); }
}

export class BrowserAdmission {
  #available: number;
  #waiting = new Map<number, number>();
  #nextSite: number | null = null;
  #waiters = new Set<() => void>();

  constructor(capacity: number) {
    if (capacity <= 0) throw new RangeError("browser admission capacity must be nonzero");
    this.#available = capacity;
  }

  get waiting_count(): ReadonlyMap<number, number> { return new Map(this.#waiting); }

  async acquire(siteIndex: number, signal: AbortSignal): Promise<BrowserAdmissionPermit | null> {
    this.#waiting.set(siteIndex, (this.#waiting.get(siteIndex) ?? 0) + 1);
    while (true) {
      if (signal.aborted) { this.#remove(siteIndex); return null; }
      if (this.#available > 0 && this.#nextWaitingSite() === siteIndex) {
        this.#available -= 1;
        this.#remove(siteIndex, false);
        this.#nextSite = siteIndex;
        this.#wake();
        return new BrowserAdmissionPermit(() => { this.#available += 1; this.#wake(); });
      }
      await waitForSignal(this.#waiters, signal);
    }
  }

  #nextWaitingSite(): number | null {
    const sites = [...this.#waiting.keys()].sort((a, b) => a - b);
    if (sites.length === 0) return null;
    if (this.#nextSite === null) return sites[0]!;
    return sites.find((site) => site > this.#nextSite!) ?? sites[0]!;
  }

  #remove(site: number, wake = true): void {
    const count = this.#waiting.get(site) ?? 0;
    if (count <= 1) this.#waiting.delete(site); else this.#waiting.set(site, count - 1);
    if (wake) this.#wake();
  }

  #wake(): void { for (const wake of [...this.#waiters]) wake(); }
}

export const BROWSER_CIRCUIT_THRESHOLD = 2;
export const BROWSER_CIRCUIT_MAX_BACKOFF = 30;

export class BrowserCircuit {
  #consecutiveFailures = 0;
  #openUntil: number | null = null;
  #probeActive = false;
  #waiters = new Set<() => void>();

  get is_open(): boolean { return this.#openUntil !== null; }
  get open_until(): number | null { return this.#openUntil; }

  async acquire(signal: AbortSignal): Promise<void> {
    while (!signal.aborted) {
      const now = performance.now() / 1000;
      if (this.#openUntil === null) return;
      if (this.#openUntil <= now && !this.#probeActive) { this.#probeActive = true; return; }
      await Promise.race([waitForSignal(this.#waiters, signal), delay(Math.max(POLL_MS, (this.#openUntil - now) * 1000))]);
    }
  }

  observe(infrastructureFailure: boolean, now = performance.now() / 1000): void {
    if (infrastructureFailure) {
      this.#consecutiveFailures += 1;
      if (this.#consecutiveFailures >= BROWSER_CIRCUIT_THRESHOLD) {
        const exponent = Math.min(this.#consecutiveFailures - BROWSER_CIRCUIT_THRESHOLD, 5);
        this.#openUntil = now + Math.min(1 << exponent, BROWSER_CIRCUIT_MAX_BACKOFF);
      }
    } else {
      this.#consecutiveFailures = 0;
      this.#openUntil = null;
    }
    this.#probeActive = false;
    for (const wake of [...this.#waiters]) wake();
  }
}

function waitForSignal(waiters: Set<() => void>, signal: AbortSignal): Promise<void> {
  if (signal.aborted) return Promise.resolve();
  return new Promise((resolve) => {
    const wake = (): void => { waiters.delete(wake); signal.removeEventListener("abort", wake); resolve(); };
    waiters.add(wake);
    signal.addEventListener("abort", wake, { once: true });
  });
}

function delay(milliseconds: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, milliseconds));
}

function abortPromise(signal: AbortSignal): Promise<never> {
  if (signal.aborted) return Promise.reject(signal.reason ?? new DOMException("aborted", "AbortError"));
  return new Promise((_resolve, reject) => signal.addEventListener("abort", () => reject(signal.reason ?? new DOMException("aborted", "AbortError")), { once: true }));
}
