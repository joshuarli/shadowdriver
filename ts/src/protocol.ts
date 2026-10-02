import { Schema } from "effect";
import type { JSONValue } from "./types.ts";
import { ProtocolError } from "./types.ts";

export interface CdpCommand<Result> {
  readonly method: string;
  readonly params: JSONValue;
  decode(value: unknown): Result;
}

export interface CdpEvent<Params> {
  readonly method: string;
  decode(value: unknown): Params;
}

/** The schema and result type are emitted together from one protocol definition. */
function decoder<Result>(method: string, schema: Schema.ConstraintDecoder<unknown>): (value: unknown) => Result {
  const decode = Schema.decodeUnknownSync(schema);
  return (value) => {
    try { return decode(value) as Result; }
    catch (cause) { throw new ProtocolError(`invalid ${method} payload: ${String(cause)}`); }
  };
}

export function decodeProtocol<Result>(name: string, schema: Schema.ConstraintDecoder<unknown>, value: unknown): Result {
  return decoder<Result>(name, schema)(value);
}

export function cdpCommand<Result>(method: string, params: JSONValue, schema: Schema.ConstraintDecoder<unknown>): CdpCommand<Result> {
  return { method, params, decode: decoder<Result>(method, schema) };
}

export function cdpEvent<Params>(method: string, schema: Schema.ConstraintDecoder<unknown>): CdpEvent<Params> {
  return { method, decode: decoder<Params>(method, schema) };
}
