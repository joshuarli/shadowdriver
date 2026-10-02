import { Browser, ProtocolError, browser_session } from "../mod.ts";
import { CdpPeer, assert, equal, rejects } from "./support.ts";

Deno.test("Browser new_tab closes a target when attachment fails", async () => {
  const peer = new CdpPeer((command, peer, socket) => {
    if (command.method === "Target.attachToTarget") socket.send(JSON.stringify({ id: command.id, error: { code: -1, message: "attachment failed" } }));
    else peer.respond(command, socket);
  });
  const browser = await Browser.connect({ control_url: peer.endpoint });
  try {
    await rejects(() => browser.new_tab(), (error) => error instanceof ProtocolError);
    assert(peer.commands.some((command) => command.method === "Target.closeTarget"), "unattached page target leaked");
  } finally { await browser.close(); await peer.close(); }
});

Deno.test("BrowserSessionContext shares one acquisition across concurrent enter calls", async () => {
  const peer = new CdpPeer();
  const context = browser_session({ control_url: peer.endpoint });
  try {
    const [first, second] = await Promise.all([context.enter(), context.enter()]);
    assert(first[0] === second[0] && first[1] === second[1]);
    equal(peer.commands.filter((command) => command.method === "Target.createTarget").length, 1);
  } finally { await context.close(); await peer.close(); }
});

Deno.test("BrowserSessionContext waits for an ongoing close before acquiring another browser", async () => {
  let finishClose: (() => void) | undefined;
  const peer = new CdpPeer((command, peer, socket) => {
    if (command.method === "Target.closeTarget" && finishClose === undefined) {
      return new Promise<void>((resolve) => { finishClose = () => { peer.respond(command, socket); resolve(); }; });
    }
    peer.respond(command, socket);
  });
  const context = browser_session({ control_url: peer.endpoint });
  try {
    await context.enter();
    const closing = context.close();
    while (finishClose === undefined) await new Promise((resolve) => setTimeout(resolve, 1));
    const entering = context.enter();
    await new Promise((resolve) => setTimeout(resolve, 10));
    equal(peer.commands.filter((command) => command.method === "Target.createTarget").length, 1);
    finishClose();
    await closing;
    await entering;
  } finally { finishClose?.(); await context.close(); await peer.close(); }
});

Deno.test("Browser force_terminate disconnects an external browser and forbids further tabs", async () => {
  const peer = new CdpPeer();
  const browser = await Browser.connect({ control_url: peer.endpoint });
  try {
    browser.force_terminate();
    await rejects(() => browser.new_tab(), (error) => error instanceof Error);
    assert(!peer.commands.some((command) => command.method === "Browser.close"));
  } finally { await browser.close(); await peer.close(); }
});
