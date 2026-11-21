import { CdpConnection, ensureBrowserError } from "../src/cdp.ts";
import { ProtocolError } from "../mod.ts";
import type { JSONValue } from "../src/types.ts";
import { CdpPeer, FinWithholdingRelay, assert, equal, rejects } from "./support.ts";

test("CdpConnection rejects a response without a result or an error", async () => {
  const peer = await CdpPeer.start((command, _peer, socket) => socket.send(JSON.stringify({ id: command.id })));
  const connection = await CdpConnection.connect(peer.endpoint);
  try { await rejects(() => connection.command("Browser.getVersion", {}, undefined, 1000), (error) => error instanceof ProtocolError); }
  finally { connection.close(); await peer.close(); }
});

test("CdpConnection closes on malformed JSON and rejects subsequent commands immediately", async () => {
  const peer = await CdpPeer.start((_command, _peer, socket) => socket.send("{broken"));
  const connection = await CdpConnection.connect(peer.endpoint);
  try {
    await rejects(() => connection.command("Browser.getVersion"), (error) => error instanceof ProtocolError);
    const before = peer.commands.length;
    await rejects(() => connection.command("Browser.getVersion", {}, undefined, 50), (error) => error instanceof ProtocolError);
    equal(peer.commands.length, before);
  } finally { connection.close(); await peer.close(); }
});

test("CdpConnection marks transport closure as infrastructure and preserves its cause", async () => {
  const peer = await CdpPeer.start();
  const connection = await CdpConnection.connect(peer.endpoint);
  const pending = connection.command("test.pending");
  const transportFailure = rejects(() => pending, (error) => error instanceof ProtocolError);
  try {
    await peer.disconnect();
    const transportError = await transportFailure;
    assert(transportError instanceof ProtocolError);
    const browserError = ensureBrowserError(transportError, "https://example.com/");
    equal(browserError.kind, "connection_dead");
    assert(browserError.is_infrastructure());
    assert(transportError.cause instanceof Event);
    assert(browserError.cause === transportError);
  } finally {
    connection.close();
    await peer.close();
  }
});

test("CdpConnection routes replies by id and events by session", async () => {
  const pending: Array<() => void> = [];
  const peer = await CdpPeer.start((command, _peer, socket) => {
    pending.push(() => peer.reply(command, socket, { value: command.params.value ?? null }));
    if (pending.length === 2) {
      peer.event(socket, "Network.loadingFinished", { requestId: "other" }, "other");
      peer.event(socket, "Network.loadingFinished", { requestId: "ours" }, "ours");
      pending.reverse().forEach((respond) => respond());
    }
  });
  const connection = await CdpConnection.connect(peer.endpoint);
  const events: unknown[] = [];
  const off = connection.on("Network.loadingFinished", (params) => { events.push(params); }, "ours");
  try {
    equal(await Promise.all([connection.command("test.echo", { value: 1 }), connection.command("test.echo", { value: 2 })]), [{ value: 1 }, { value: 2 }]);
    equal(events, [{ requestId: "ours" }]);
  } finally { off(); connection.close(); await peer.close(); }
});

test("CdpConnection rejects unsupported, circular, and non-finite params before sending", async () => {
  const peer = await CdpPeer.start();
  const connection = await CdpConnection.connect(peer.endpoint);
  const circular: Record<string, unknown> = {};
  circular.self = circular;
  try {
    for (const params of [1n, () => undefined, new Date()] as const) {
      await rejects(
        () => connection.command("test.invalid", params as unknown as JSONValue),
        (error) => error instanceof TypeError && error.message.includes("JSON-compatible"),
      );
    }
    for (const value of [Number.NaN, Number.POSITIVE_INFINITY, Number.NEGATIVE_INFINITY]) {
      await rejects(
        () => connection.command("test.invalid", { value } as JSONValue),
        (error) => error instanceof RangeError && error.message.includes("non-finite"),
      );
    }
    await rejects(
      () => connection.command("test.invalid", circular as JSONValue),
      (error) => error instanceof TypeError && error.message.includes("circular"),
    );
    equal(peer.commands, []);
    equal(connection.stats().commands_started, 0);
  } finally {
    connection.close();
    await peer.close();
  }
});

test("CdpConnection.close releases the TCP socket when the peer never closes it after the close handshake", async () => {
  const peer = await CdpPeer.start();
  const relay = await FinWithholdingRelay.start(Number(new URL(peer.endpoint).port));
  try {
    const connection = await CdpConnection.connect(`ws://127.0.0.1:${relay.port}/devtools/browser/test`);
    await connection.command("Browser.getVersion");
    equal(relay.open_clients, 1);
    connection.close();
    assert(await relay.clients_closed(3000), "client socket stayed open after CdpConnection.close");
    equal(relay.open_clients, 0);
  } finally {
    await relay.close();
    await peer.close();
  }
});
