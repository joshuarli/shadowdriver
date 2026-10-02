interface Waiter { resolve(release: () => void): void; reject(error: unknown): void; signal: AbortSignal | undefined; abort(): void }

/** A released slot is transferred to its oldest waiter without becoming free. */
export class Semaphore {
  #active = 0;
  readonly #waiters: Waiter[] = [];

  constructor(readonly limit: number) {
    if (!Number.isSafeInteger(limit) || limit < 1) throw new RangeError("workers must be a positive integer");
  }

  acquire(signal?: AbortSignal): Promise<() => void> {
    if (signal?.aborted) return Promise.reject(signal.reason);
    if (this.#active < this.limit) { this.#active++; return Promise.resolve(this.#release()); }
    return new Promise((resolve, reject) => {
      const waiter: Waiter = { resolve, reject, signal, abort: () => {
        const index = this.#waiters.indexOf(waiter);
        if (index >= 0) this.#waiters.splice(index, 1);
        reject(signal?.reason);
      } };
      this.#waiters.push(waiter);
      signal?.addEventListener("abort", waiter.abort, { once: true });
    });
  }

  #release(): () => void {
    let released = false;
    return () => {
      if (released) return;
      released = true;
      const waiter = this.#waiters.shift();
      if (waiter === undefined) this.#active--;
      else {
        waiter.signal?.removeEventListener("abort", waiter.abort);
        waiter.resolve(this.#release());
      }
    };
  }
}
