/** Validate worker counts before any durable state or browser resource is opened. */
export function positiveConcurrencyCount(name: string, value: number): number {
  if (!Number.isSafeInteger(value) || value < 1) throw new RangeError(`${name} must be a positive safe integer`);
  return value;
}
