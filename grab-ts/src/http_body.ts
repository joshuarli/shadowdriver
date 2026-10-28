export class ResponseTooLargeError extends Error {
  override name = "ResponseTooLargeError";

  constructor(readonly resource: string, readonly url: string, readonly limit: number, readonly received: number) {
    super(`${resource} response from ${url} exceeds ${limit} bytes (received ${received})`);
  }
}

export async function readBoundedResponseBody(
  response: Response,
  maxBytes: number,
  context: { readonly resource: string; readonly url: string; readonly abort?: () => void },
): Promise<Uint8Array> {
  if (!Number.isSafeInteger(maxBytes) || maxBytes < 0) throw new RangeError("maxBytes must be a non-negative safe integer");
  const declared = response.headers.get("content-length");
  if (declared !== null && /^\d+$/.test(declared) && Number(declared) > maxBytes) {
    context.abort?.();
    await response.body?.cancel().catch(() => undefined);
    throw new ResponseTooLargeError(context.resource, context.url, maxBytes, Number(declared));
  }
  if (response.body === null) return new Uint8Array();
  const reader = response.body.getReader();
  const chunks: Uint8Array[] = [];
  let size = 0;
  try {
    while (true) {
      const chunk = await reader.read();
      if (chunk.done) break;
      const received = size + chunk.value.byteLength;
      if (received > maxBytes) {
        context.abort?.();
        throw new ResponseTooLargeError(context.resource, context.url, maxBytes, received);
      }
      size += chunk.value.byteLength;
      chunks.push(chunk.value);
    }
  } finally {
    await reader.cancel().catch(() => undefined);
    reader.releaseLock();
  }
  const body = new Uint8Array(size);
  let offset = 0;
  for (const chunk of chunks) { body.set(chunk, offset); offset += chunk.byteLength; }
  return body;
}
