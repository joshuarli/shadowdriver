import { Cause, Effect, Exit } from "effect";

export async function run_effect<A, E>(program: Effect.Effect<A, E>): Promise<A> {
  const exit = await Effect.runPromiseExit(program);
  if (Exit.isSuccess(exit)) return exit.value;
  throw Cause.squash(exit.cause);
}

export function try_promise<A>(operation: () => PromiseLike<A>): Effect.Effect<A, Error> {
  return Effect.tryPromise({ try: operation, catch: (cause) => cause instanceof Error ? cause : new Error(String(cause)) });
}
