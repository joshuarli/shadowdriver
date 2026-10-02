import { Network, Runtime } from "../src/protocol.generated.ts";
import { ProtocolError } from "../mod.ts";
import { assert, equal } from "./support.ts";

Deno.test("Generated protocol schemas enforce integer identities and finite numeric measurements", () => {
  equal(Runtime.parseExecutionContextId(7), 7);
  for (const decode of [() => Runtime.parseExecutionContextId(1.5), () => Network.events.loadingFinished.decode({ requestId: "a", timestamp: Infinity, encodedDataLength: 1 })]) {
    let failure: unknown;
    try { decode(); } catch (error) { failure = error; }
    assert(failure instanceof ProtocolError);
  }
});
