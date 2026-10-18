import { readBoundedResponseBody, ResponseTooLargeError } from "../src/http_body.ts";
import { assert, equal, rejects } from "./support.ts";

const context = { resource: "robots.txt", url: "https://example.com/robots.txt" };

Deno.test("bounded response reads reject oversized declared bodies before reading", async () => {
  let canceled = false;
  const response = new Response(new ReadableStream<Uint8Array>({
    pull(controller) { controller.enqueue(new Uint8Array([1])); },
    cancel() { canceled = true; },
  }, { highWaterMark: 0 }), { headers: { "content-length": "9" } });
  const error = await rejects(() => readBoundedResponseBody(response, 8, context), (error) => error instanceof ResponseTooLargeError) as ResponseTooLargeError;
  equal([error.resource, error.url, error.limit, error.received], ["robots.txt", "https://example.com/robots.txt", 8, 9]);
  assert(canceled, "declared oversized response was not canceled");
});

Deno.test("bounded response reads cancel chunked bodies at the first excess byte", async () => {
  let canceled = false;
  const chunks = [new Uint8Array(5), new Uint8Array(4)];
  let next = 0;
  const response = new Response(new ReadableStream<Uint8Array>({
    pull(controller) {
      const chunk = chunks[next++];
      if (chunk === undefined) controller.close();
      else controller.enqueue(chunk);
    },
    cancel() { canceled = true; },
  }, { highWaterMark: 0 }));
  const error = await rejects(() => readBoundedResponseBody(response, 8, context), (error) => error instanceof ResponseTooLargeError) as ResponseTooLargeError;
  equal([error.resource, error.url, error.limit, error.received], ["robots.txt", "https://example.com/robots.txt", 8, 9]);
  assert(canceled, "chunked oversized response was not canceled");
});

Deno.test("bounded response reads accept bodies at the limit and empty bodies", async () => {
  const exact = new Response(new Uint8Array([1, 2, 3]), { headers: { "content-length": "3" } });
  const empty = new Response(null);
  equal([...await readBoundedResponseBody(exact, 3, context)], [1, 2, 3]);
  equal([...await readBoundedResponseBody(empty, 0, context)], []);
});

Deno.test("bounded response reads stream-check malformed or understated lengths", async () => {
  let canceled = false;
  const chunks = [new Uint8Array(4), new Uint8Array(5)];
  let next = 0;
  const response = new Response(new ReadableStream<Uint8Array>({
    pull(controller) {
      const chunk = chunks[next++];
      if (chunk === undefined) controller.close();
      else controller.enqueue(chunk);
    },
    cancel() { canceled = true; },
  }, { highWaterMark: 0 }), { headers: { "content-length": "unknown" } });
  const error = await rejects(() => readBoundedResponseBody(response, 8, context), (error) => error instanceof ResponseTooLargeError) as ResponseTooLargeError;
  equal([error.resource, error.url, error.limit, error.received], ["robots.txt", "https://example.com/robots.txt", 8, 9]);
  assert(canceled, "malformed-length response was not canceled");
});

Deno.test("bounded response reads reject invalid limits before acquiring the body", async () => {
  let canceled = false;
  const response = new Response(new ReadableStream<Uint8Array>({ cancel() { canceled = true; } }));
  await rejects(() => readBoundedResponseBody(response, -1, context), (error) => error instanceof RangeError);
  await rejects(() => readBoundedResponseBody(response, 1.5, context), (error) => error instanceof RangeError);
  assert(!canceled, "invalid limits touched the response body");
});
