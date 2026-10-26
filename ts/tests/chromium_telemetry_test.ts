import { BrowserError, BrowserCommonOptions, BrowserOptions, ChromiumBackendOptions, Pool } from "../mod.ts";
import { BROWSER_CHROMIUM_SNAPSHOT, Browser, parse_process_table, process_tree } from "../src/browser.ts";
import { CdpConnection } from "../src/cdp.ts";
import { assert, equal, rejects } from "./support.ts";
import type { Command } from "./support.ts";
import type { JSONValue } from "../src/types.ts";
import { CdpPeer } from "./support.ts";
import type { WebSocket } from "ws";

test("CDP stats count messages, response bodies, logical tab sessions, timeouts, and late replies", async () => {
  const delayed: Array<{ command: Command; socket: WebSocket }> = [];
  const peer = await CdpPeer.start((command, _peer, socket) => {
    if (command.method === "Network.getResponseBody") delayed.push({ command, socket });
    else peer.respond(command, socket);
  });
  const connection = await CdpConnection.connect(peer.endpoint);
  const late: JSONValue[] = [];
  connection.record_tab_session_opened("session-1");
  try {
    const first = connection.command("Network.getResponseBody", { requestId: "body-1" }, "session-1", 1000);
    await until(() => delayed.length === 1);
    const pending = connection.stats();
    equal(pending.response_body_in_flight, 1);
    equal(pending.pending_commands, 1);
    equal(pending.pending_commands_high_water, 1);
    peer.reply(delayed[0]!.command, delayed[0]!.socket, { body: "YWJj", base64Encoded: true });
    await first;

    const timed = connection.command("Network.getResponseBody", { requestId: "body-2" }, "session-1", 2, undefined, (value) => late.push(value));
    await rejects(() => timed, (error) => error instanceof BrowserError && error.kind === "timeout");
    peer.reply(delayed[1]!.command, delayed[1]!.socket, { body: "eA==", base64Encoded: true });
    await until(() => connection.stats().late_responses === 1);

    connection.record_tab_session_opened("session-1");
    connection.record_tab_session_opened("session-1");
    let stats = connection.stats();
    equal(stats.connections_created, 1);
    equal(stats.tab_connections_created, 0);
    equal(stats.live_connections, 1);
    equal(stats.live_connections_high_water, 1);
    equal(stats.commands_started, 2);
    equal(stats.commands_completed, 1);
    equal(stats.commands_timed_out, 1);
    equal(stats.response_body_commands_timed_out, 1);
    equal(stats.response_body_commands, 2);
    equal(stats.response_body_bytes, 3);
    equal(stats.response_body_in_flight, 0);
    equal(stats.response_body_in_flight_high_water, 1);
    equal(stats.per_tab_body_in_flight_high_water, 1);
    equal(stats.dropped_responses, 1);
    equal(stats.command_timeouts.map(({ method, response_body }) => [method, response_body]), [["Network.getResponseBody", true]]);
    assert(stats.messages_sent === 2 && stats.messages_received === 2);
    assert(stats.bytes_sent > 0 && stats.bytes_received > 0 && stats.largest_received_message_bytes > 0);
    equal(late, [{ body: "eA==", base64Encoded: true }]);
    connection.record_tab_session_closed("session-1");
    stats = connection.stats();
    equal(stats.live_connections, 1);
    connection.close();
    equal(connection.stats().live_connections, 0);
  } finally {
    connection.close();
    await peer.close();
  }
});

test("CDP response-body high-water tracks the busiest tab session", async () => {
  const delayed: Array<{ command: Command; socket: WebSocket }> = [];
  const peer = await CdpPeer.start((command, _peer, socket) => {
    if (command.method === "Network.getResponseBody") delayed.push({ command, socket });
    else peer.respond(command, socket);
  });
  const connection = await CdpConnection.connect(peer.endpoint);
  connection.record_tab_session_opened("tab-1");
  connection.record_child_tab_session_opened("tab-1-child", "tab-1");
  connection.record_tab_session_opened("tab-2");
  try {
    const bodies = [
      connection.command("Network.getResponseBody", { requestId: "one-a" }, "tab-1"),
      connection.command("Network.getResponseBody", { requestId: "one-b" }, "tab-1"),
      connection.command("Network.getResponseBody", { requestId: "one-child" }, "tab-1-child"),
      connection.command("Network.getResponseBody", { requestId: "two-a" }, "tab-2"),
      connection.command("Network.getResponseBody", { requestId: "browser" }),
    ];
    await until(() => delayed.length === 5);
    let stats = connection.stats();
    equal(stats.response_body_in_flight, 5);
    equal(stats.response_body_in_flight_high_water, 5);
    equal(stats.per_tab_body_in_flight_high_water, 3);
    for (const item of delayed) peer.reply(item.command, item.socket, { body: "eA==", base64Encoded: true });
    await Promise.all(bodies);

    const next = connection.command("Network.getResponseBody", { requestId: "one-next-child" }, "tab-1-child");
    await until(() => delayed.length === 6);
    peer.reply(delayed[5]!.command, delayed[5]!.socket, { body: "eA==", base64Encoded: true });
    await next;
    stats = connection.stats();
    equal(stats.response_body_in_flight, 0);
    equal(stats.per_tab_body_in_flight_high_water, 3);
  } finally {
    connection.close();
    await peer.close();
  }
});

test("process snapshots parse macOS ps rows and include every descendant once", () => {
  const processes = parse_process_table([
    "  10     1  1-02:03:04.50  1024",
    "  11    10  00:00.25       2",
    "  12    11  00:01.00       3",
    "bad row",
    "  -1     1  00:00.01       1",
  ].join("\n"));
  const tree = process_tree(10, processes);
  equal([...tree.keys()], [10, 11, 12]);
  equal(tree.get(10)?.cpu_seconds, 93_784.5);
  equal(tree.get(10)?.rss_bytes, 1024 * 1024);
  equal(tree.get(11)?.rss_bytes, 2 * 1024);
  equal(tree.get(12)?.parent_pid, 11);
});

test("pool stats collect CDP targets, process CPU, active-tab memory, and live snapshots", async () => {
  const peer = await CdpPeer.start((command, peer, socket) => {
    if (command.method === "Target.getTargets") {
      const targetId = "target-1";
      peer.reply(command, socket, { targetInfos: [
        { targetId, type: "page", title: "capture", url: "https://example.test/path", attached: true, canAccessOpener: false },
        { targetId: "worker", type: "service_worker", title: "worker", url: "https://example.test/worker.js", attached: false, canAccessOpener: false },
        { targetId: "other", type: "iframe", title: "frame", url: "https://example.test/frame", attached: false, canAccessOpener: false },
      ] });
      return;
    }
    if (command.method === "SystemInfo.getProcessInfo") {
      peer.reply(command, socket, { processInfo: [{ type: "browser", id: 99_999_999, cpuTime: 12.5 }] });
      return;
    }
    if (command.method === "Page.navigate") return;
    if (command.method === "Runtime.getHeapUsage") {
      peer.reply(command, socket, { usedSize: 4096, totalSize: 8192, embedderHeapUsedSize: 1, backingStorageSize: 2 });
      return;
    }
    if (command.method === "Memory.getDOMCounters") {
      peer.reply(command, socket, { documents: 3, nodes: 5, jsEventListeners: 6 });
      return;
    }
    peer.respond(command, socket);
  });
  const options = new BrowserOptions(
    new BrowserCommonOptions({ workers: 1, settle: 0, scroll: false, load_deferred_before_frames: false }),
    new ChromiumBackendOptions({ binary: "/bin/false", profile_dir: ".work/tmp/telemetry-profile", control_url: peer.endpoint, stealth: false }),
  );
  const pool = await Pool.create(options);
  const render = pool.render("https://example.test/path").catch(() => undefined);
  try {
    await until(() => peer.commands.some((command) => command.method === "Page.navigate"));
    const stats = await pool.chromium_stats();
    assert(stats !== undefined);
    equal([stats.target_count, stats.page_target_count, stats.worker_target_count], [3, 1, 1]);
    equal(stats.active_tab_count, 1);
    equal(stats.tabs, [{
      target_id: "target-1", url: "https://example.test/path", heap_used_bytes: 4096, heap_total_bytes: 8192,
      documents: 3, nodes: 5, js_event_listeners: 6,
    }]);
    equal(stats.processes.map(({ process_type, pid, cpu_time_seconds }) => [process_type, pid, cpu_time_seconds]), [["browser", 99_999_999, 12.5]]);
    assert(stats.open_fd_count === undefined || stats.open_fd_count >= 0);
    assert(stats.cdp.commands_started > 0 && stats.cdp.messages_sent > 0);

    const commandsBeforeLive = peer.commands.length;
    const live = await pool.chromium_live_stats();
    equal([live.active_tab_count, live.browser_pid, live.browser_process_count], [1, undefined, 0]);
    equal(peer.commands.length, commandsBeforeLive);
  } finally {
    await pool.terminate();
    await render;
    await rejects(
      () => pool.chromium_stats(),
      (error) => error instanceof BrowserError && error.kind === "pool_closed",
    );
    await peer.close();
  }
});

test("browser snapshot includes active tabs and optional memory metrics", async () => {
  const peer = await CdpPeer.start((command, peer, socket) => {
    if (command.method === "Target.getTargets") {
      peer.reply(command, socket, { targetInfos: [] });
      return;
    }
    if (command.method === "SystemInfo.getProcessInfo") {
      peer.reply(command, socket, { processInfo: [] });
      return;
    }
    peer.respond(command, socket);
  });
  const browser = await Browser.connect({
    binary: "/bin/false",
    profile_dir: ".work/tmp/telemetry-profile",
    control_url: peer.endpoint,
    persistent: false,
    stealth: false,
  });
  try {
    const tab = await browser.new_tab(undefined, false);
    const snapshot = await browser[BROWSER_CHROMIUM_SNAPSHOT]();
    equal(snapshot.tabs.map((entry) => entry.target_id), ["target-1"]);
    assert(snapshot.tabs[0]?.heap_used_bytes === undefined);
    await tab.close();
  } finally {
    await browser.close();
    await peer.close();
  }
});

async function until(predicate: () => boolean): Promise<void> {
  const deadline = performance.now() + 1000;
  while (!predicate() && performance.now() < deadline) await new Promise((resolve) => setTimeout(resolve, 1));
  assert(predicate(), "timed out waiting for the CDP peer");
}
