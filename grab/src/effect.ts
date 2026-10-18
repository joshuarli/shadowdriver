import { Cause, Effect, Exit } from "effect";

/** Run an internal effect while preserving the CLI's ordinary error values. */
export async function run_effect<A, E>(program: Effect.Effect<A, E>): Promise<A> {
  const exit = await Effect.runPromiseExit(program);
  if (Exit.isSuccess(exit)) return exit.value;
  throw Cause.squash(exit.cause);
}

/** Convert a fallible Promise boundary into an Effect with a domain error. */
export function try_promise<A, E>(
  operation: () => PromiseLike<A>,
  mapError: (cause: unknown) => E,
): Effect.Effect<A, E> {
  return Effect.tryPromise({ try: operation, catch: mapError });
}
