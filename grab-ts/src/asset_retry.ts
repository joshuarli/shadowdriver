interface Batch<T> {
  pending: T[];
  nextFlush: number;
  coordinatorActive: boolean;
}

export class HostRetryBatches<T> {
  readonly #batches = new Map<string, Batch<T>>();

  get size(): number { return this.#batches.size; }

  enqueue(host: string, item: T, nextFlush: number): boolean {
    const batch = this.#batches.get(host) ?? { pending: [], nextFlush: 0, coordinatorActive: false };
    batch.pending.push(item);
    batch.nextFlush = Math.max(batch.nextFlush, nextFlush);
    this.#batches.set(host, batch);
    if (batch.coordinatorActive) return false;
    batch.coordinatorActive = true;
    return true;
  }

  nextFlush(host: string): number | undefined { return this.#batches.get(host)?.nextFlush; }

  takeDue(host: string, now: number): T[] | undefined {
    const batch = this.#batches.get(host);
    if (batch === undefined || batch.nextFlush > now) return undefined;
    const pending = batch.pending;
    batch.pending = [];
    batch.nextFlush = now;
    return pending;
  }

  finish(host: string): boolean {
    const batch = this.#batches.get(host);
    if (batch === undefined) return true;
    if (batch.pending.length > 0) return false;
    batch.coordinatorActive = false;
    this.#batches.delete(host);
    return true;
  }

  discard(host: string): number {
    const batch = this.#batches.get(host);
    if (batch === undefined) return 0;
    this.#batches.delete(host);
    return batch.pending.length;
  }

  clear(): number {
    let pending = 0;
    for (const batch of this.#batches.values()) pending += batch.pending.length;
    this.#batches.clear();
    return pending;
  }
}
