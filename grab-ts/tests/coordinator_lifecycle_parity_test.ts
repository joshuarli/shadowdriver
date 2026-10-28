import { NodeCommand, node_make_temp_dir, node_read_directory, node_read_file_info, node_read_text_file, node_remove } from "./support.ts";
import { DatabaseSync } from "node:sqlite";
import { Pool } from "shadowdriver";
import type { ChromiumStats } from "shadowdriver";
import { run } from "../src/coordinator.ts";
import { Seen } from "../src/seen.ts";
import { assert, equal, rejects } from "./support.ts";

test("Coordinator resets state for no-resume and refresh before browser startup", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-coordinator-reset-" });
  const statePath = `${root}/example.test/_grab/state.db`;
  const originalCreate = Pool.create;
  try {
    const cases = [
      { options: { resume: false }, resets: true },
      { options: { refresh: true }, resets: true },
      { options: {}, resets: false },
    ] as const;
    for (const entry of cases) {
      const state = new Seen(0);
      state.open(statePath);
      state.close();
      let stateExistsDuringStartup = false;
      Pool.create = async () => {
        stateExistsDuringStartup = await node_read_file_info(statePath).then((info) => info.isFile()).catch(() => false);
        throw new Error("stop before crawl");
      };
      await rejects(() => run({
        seeds: ["https://example.test/"], crawl: { out_dir: root }, ...entry.options,
      }), (error) => error instanceof Error && error.message.includes("failed to start browser"));
      equal(stateExistsDuringStartup, !entry.resets);
      if (!entry.resets) {
        assert(await node_read_file_info(statePath).then((info) => info.isFile()));
      } else {
        assert(!(await node_read_file_info(statePath).then(() => true).catch(() => false)));
      }
    }
  } finally { Pool.create = originalCreate; await node_remove(root, { recursive: true }); }
});

test("Coordinator applies quiet and log-level thresholds to runtime warnings", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-coordinator-log-level-" });
  const originalCreate = Pool.create;
  const originalWrite = process.stderr.write;
  try {
    const cases = [
      { options: { quiet: true, logLevel: "trace" }, expected: true },
      { options: { quiet: false, logLevel: "debug" }, expected: true },
      { options: { quiet: false, logLevel: "error" }, expected: false },
    ] as const;
    for (const entry of cases) {
      const stderr: string[] = [];
      process.stderr.write = ((bytes: string | Uint8Array) => {
        stderr.push(typeof bytes === "string" ? bytes : new TextDecoder().decode(bytes));
        return true;
      }) as typeof process.stderr.write;
      Pool.create = () => {
        console.warn("filtered warning");
        return Promise.reject(new Error("stop before crawl"));
      };
      await rejects(() => run({
        seeds: ["https://example.test/"], crawl: { out_dir: root, persist: false },
        quiet: entry.options.quiet, logLevel: entry.options.logLevel,
      }), (error) => error instanceof Error);
      equal(stderr.join("").includes("filtered warning"), entry.expected);
    }
  } finally {
    Pool.create = originalCreate;
    process.stderr.write = originalWrite;
    await node_remove(root, { recursive: true });
  }
});

test("Coordinator writes site-scoped warnings to grab.log in quiet mode", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-coordinator-site-log-" });
  const originalCreate = Pool.create;
  const pool = fakePool(async (url) => {
    console.warn("site-scoped runtime warning");
    return capture(url);
  }, telemetry_stats());
  try {
    Pool.create = () => Promise.resolve(pool);
    await run({ seeds: ["https://example.test/"], crawl: { out_dir: root, follow_sitemap: false }, quiet: true });
    const log = await node_read_text_file(`${root}/example.test/_grab/grab.log`);
    assert(log.includes("WARN grab::cloner: site-scoped runtime warning"), log);
  } finally { Pool.create = originalCreate; await node_remove(root, { recursive: true }); }
});

test("Coordinator records not-found pages as run errors in cumulative status", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-coordinator-not-found-" });
  const originalCreate = Pool.create;
  let renders = 0;
  const pool = fakePool(async (url) => {
    renders += 1;
    return { ...capture(url), document_metadata: { status: 404, headers: [], header: () => undefined } };
  }, telemetry_stats());
  try {
    Pool.create = () => Promise.resolve(pool);
    await run({ seeds: ["https://example.test/"], crawl: { out_dir: root, follow_sitemap: false }, quiet: true });
    const db = new DatabaseSync(`${root}/example.test/_grab/state.db`, { readOnly: true });
    try {
      assert(renders > 0);
      equal(db.prepare("SELECT outcome,finished_at IS NOT NULL AS finished FROM capture_attempts").get(), { outcome: "not_found", finished: 1 });
      equal(db.prepare("SELECT pages,page_errors FROM crawl_runs").get(), { pages: 0, page_errors: 1 });
    } finally { db.close(); }
  } finally { Pool.create = originalCreate; await node_remove(root, { recursive: true }); }
});

test("Chromium telemetry sanitizes tab fields without changing the TSV column count", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-coordinator-telemetry-fields-" });
  const originalCreate = Pool.create;
  const stats: ChromiumStats = {
    ...telemetry_stats(),
    tabs: [{
      target_id: "tab\t1", url: "https://example.com/a\nb\rc", heap_used_bytes: 0,
      heap_total_bytes: 0, documents: 0, nodes: 0, js_event_listeners: 0,
    }],
  };
  try {
    Pool.create = () => Promise.resolve(fakePool(async (url) => capture(url), stats));
    await run({ seeds: ["https://example.test/"], crawl: { out_dir: root, follow_sitemap: false }, quiet: true });
    const rows = (await node_read_text_file(`${root}/example.test/_grab/chromium.log`))
      .trimEnd().split("\n").map((line) => line.split("\t"));
    const tab = rows.find((row) => row[1] === "tab");
    assert(tab !== undefined);
    equal(tab.length, 56);
    equal(tab.slice(52), ["tab 1", "https://example.com/a b c", "0", "0"]);
  } finally { Pool.create = originalCreate; await node_remove(root, { recursive: true }); }
});

test("Coordinator records bounded shutdown and samples telemetry before closing the site", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-coordinator-bounded-" });
  const originalCreate = Pool.create;
  const pool = fakePool(async () => {
    await new Promise((resolve) => setTimeout(resolve, 300));
    return capture("https://example.test/");
  }, telemetry_stats());
  try {
    Pool.create = () => Promise.resolve(pool);
    const results = await run({
      seeds: ["https://example.test/"],
      crawl: { out_dir: root, follow_sitemap: false, max_runtime: 100 },
      quiet: true,
    });
    equal(results.length, 1);
    equal(results[0]?.runtime_expired, true);
    equal(results[0]?.finalization.integrity_clean, false);
    const db = new DatabaseSync(`${root}/example.test/_grab/state.db`, { readOnly: true });
    try {
      equal(db.prepare("SELECT status,termination_reason,finished_at IS NOT NULL AS finished FROM crawl_runs").get(), {
        status: "interrupted", termination_reason: "runtime-budget", finished: 1,
      });
    } finally { db.close(); }
    assert(await node_read_file_info(`${root}/example.test/_grab/grab.log`).then((info) => info.isFile()));
    const telemetry = (await node_read_text_file(`${root}/example.test/_grab/chromium.log`)).trimEnd().split("\n").map((row) => row.split("\t"));
    equal(telemetry[0]?.length, 56);
    equal(telemetry[0]?.[0], "timestamp_ms");
    equal(telemetry[1]?.[1], "snapshot");
    equal(telemetry[1]?.[2], "3");
    equal(telemetry[2]?.slice(48, 52), ["browser", "42", "1.5", "4096"]);
    equal(telemetry[3]?.slice(52), ["tab-1", "https://example.test/", "2048", "4096"]);
    equal(await node_read_text_file(`${root}/example.test/_grab/chromium-telemetry.meta`), "mode=single-site-process\n");
  } finally { Pool.create = originalCreate; await node_remove(root, { recursive: true }); }
});

test("Coordinator passes debug-trace directory to failed page capture", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-coordinator-trace-" });
  const traceDir = `${root}/traces`;
  const originalCreate = Pool.create;
  const pool = fakePool(async () => { throw new Error("trace capture failure"); }, telemetry_stats());
  try {
    Pool.create = () => Promise.resolve(pool);
    await run({
      seeds: ["https://example.test/"],
      crawl: { out_dir: root, follow_sitemap: false, debug_trace_dir: traceDir },
      quiet: true,
    });
    const traces: string[] = [];
    for await (const entry of node_read_directory(traceDir)) if (entry.isFile()) traces.push(entry.name);
    equal(traces.length, 1);
    const trace = JSON.parse(await node_read_text_file(`${traceDir}/${traces[0]}`));
    equal(trace.url, "https://example.test/");
    equal(trace.error, "Error: trace capture failure");
  } finally { Pool.create = originalCreate; await node_remove(root, { recursive: true }); }
});

test("Coordinator retires telemetry only after each site's final sample", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-coordinator-telemetry-sites-" });
  const originalCreate = Pool.create;
  const pool = fakePool(async (url) => {
    await new Promise((resolve) => setTimeout(resolve, url.includes("fast") ? 10 : 80));
    return capture(url);
  }, telemetry_stats());
  try {
    Pool.create = () => Promise.resolve(pool);
    await run({
      seeds: ["https://fast.example.test/", "https://slow.example.test/"],
      crawl: { out_dir: root, follow_sitemap: false },
      quiet: true,
    });
    const fast = (await node_read_text_file(`${root}/fast.example.test/_grab/chromium.log`)).trimEnd().split("\n");
    const slow = (await node_read_text_file(`${root}/slow.example.test/_grab/chromium.log`)).trimEnd().split("\n");
    equal(fast.length, 1 + 2 * 3);
    equal(slow.length, 1 + 3 * 3);
    equal(await node_read_text_file(`${root}/fast.example.test/_grab/chromium-telemetry.meta`), "mode=shared-process\n");
    equal(await node_read_text_file(`${root}/slow.example.test/_grab/chromium-telemetry.meta`), "mode=shared-process\n");
  } finally { Pool.create = originalCreate; await node_remove(root, { recursive: true }); }
});

test("Coordinator unwinds a pool when cookie startup fails and preserves the startup error", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-coordinator-startup-" });
  const originalCreate = Pool.create;
  const originalWrite = process.stderr.write;
  let terminated = 0;
  try {
    Pool.create = () => Promise.resolve({
      set_cookies_file: async () => { throw new Error("cookie rejected"); },
      terminate: async () => { terminated += 1; throw new Error("pool cleanup failed"); },
    } as unknown as Pool);
    const stderr: string[] = [];
    process.stderr.write = ((bytes: string | Uint8Array) => {
      stderr.push(typeof bytes === "string" ? bytes : new TextDecoder().decode(bytes));
      return true;
    }) as typeof process.stderr.write;
    await rejects(() => run({
      seeds: ["https://example.test/"], crawl: { out_dir: root, persist: false }, cookiesFile: "/fake/cookies",
    }), (error) => error instanceof Error && error.message.includes("failed to install cookies from /fake/cookies: cookie rejected"));
    equal(terminated, 1);
    assert(stderr.join("").includes("pool cleanup failed"));
  } finally {
    Pool.create = originalCreate;
    process.stderr.write = originalWrite;
    await node_remove(root, { recursive: true });
  }
});

test("Coordinator handles SIGINT and SIGTERM as durable interruptions", async () => {
    for (const [signal, exitCode] of [["SIGINT", 130], ["SIGTERM", 143]] as const) {
      const root = await node_make_temp_dir({ prefix: "grab-coordinator-signal-" });
      const outputRoot = `${root}/mirror`;
      const marker = `${root}/render-started`;
      const child = new NodeCommand(process.execPath, {
        args: ["tests/fixtures/coordinator_signal_child.mjs", outputRoot, marker],
        cwd: process.cwd(), stdout: "piped", stderr: "piped",
      }).spawn();
      try {
        await wait_for_file(marker, 5_000);
        child.kill(signal);
        let timeout: ReturnType<typeof setTimeout> | undefined;
        let status;
        try {
          status = await Promise.race([
            child.status,
            new Promise<never>((_, reject) => {
              timeout = setTimeout(() => reject(new Error(`${signal} shutdown did not finish`)), 5_000);
            }),
          ]);
        } finally { clearTimeout(timeout); }
        equal(status.code, exitCode);
        const statePath = `${outputRoot}/example.test/_grab/state.db`;
        const db = new DatabaseSync(statePath, { readOnly: true });
        try {
          equal(db.prepare("SELECT status,termination_reason,finished_at IS NOT NULL AS finished FROM crawl_runs").get(), {
            status: "interrupted", termination_reason: "interrupted", finished: 1,
          });
          equal(db.prepare("SELECT COUNT(*) AS count FROM capture_attempts WHERE finished_at IS NULL").get(), { count: 0 });
        } finally { db.close(); }
        assert(!(await node_read_file_info(`${outputRoot}/example.test/_grab/diagnostics/integrity.json`).then(() => true).catch(() => false)));
        assert(await node_read_file_info(`${outputRoot}/example.test/_grab/grab.log`).then((info) => info.isFile()));
      } finally {
        try { child.kill("SIGKILL"); } catch { }
        await child.status;
        await node_remove(root, { recursive: true });
      }
    }
  });

function fakePool(render: (url: string) => Promise<ReturnType<typeof capture>>, stats?: ChromiumStats): Pool {
  return {
    render: (url: string) => render(url),
    chromium_stats: async () => stats,
    terminate: async () => {},
    force_terminate: () => {},
  } as unknown as Pool;
}

function telemetry_stats(): ChromiumStats {
  return {
    target_count: 3,
    page_target_count: 2,
    worker_target_count: 1,
    active_tab_count: 1,
    active_tab_high_water: 2,
    tab_startup: {
      concurrency_limit: 2, started: 1, completed: 1, failed: 0, in_flight: 0, in_flight_high_water: 1,
      queue_wait_ns: 0, queue_wait_max_ns: 0, queue_wait_count: 0, target_create_ns: 0, target_create_max_ns: 0,
      target_create_count: 0, websocket_connect_ns: 0, websocket_connect_max_ns: 0, websocket_connect_count: 0,
      target_attach_ns: 0, target_attach_max_ns: 0, target_attach_count: 0, target_preparation_ns: 0,
      target_preparation_max_ns: 0, target_preparation_count: 0,
    },
    cdp: {
      connections_created: 0, tab_connections_created: 0, live_connections: 0, live_connections_high_water: 0,
      commands_started: 0, commands_completed: 0, commands_timed_out: 0, response_body_commands_timed_out: 0,
      other_commands_timed_out: 0, pending_commands: 0, pending_commands_high_water: 0, pending_lock_contentions: 0,
      pending_lock_wait_ns: 0, pending_lock_max_wait_ns: 0, handler_lock_contentions: 0, handler_lock_wait_ns: 0,
      handler_lock_max_wait_ns: 0, messages_sent: 0, messages_received: 0, bytes_sent: 0, bytes_received: 0,
      largest_received_message_bytes: 0, write_queue_depth: 0, write_queue_high_water: 0, response_body_commands: 0,
      response_body_bytes: 0, response_body_in_flight: 0, response_body_in_flight_high_water: 0, json_parse_ns: 0,
      json_parse_max_ns: 0, dropped_responses: 0, dropped_events: 0, late_responses: 0,
      per_tab_body_in_flight_high_water: 0, command_timeouts: [],
    },
    open_fd_count: 17,
    processes: [{ process_type: "browser", pid: 42, memory_bytes: 2048, cpu_time_seconds: 1.5, rss_bytes: 4096 }],
    tabs: [{ target_id: "tab-1", url: "https://example.test/", heap_used_bytes: 2048, heap_total_bytes: 4096, documents: 1, nodes: 8, js_event_listeners: 3 }],
  };
}

function capture(url: string) {
  return {
    html: `<!doctype html><html><body><main>${"bounded runtime fixture ".repeat(80)}</main></body></html>`,
    final_url: url,
    document_metadata: { status: 200, headers: [], header: () => undefined },
    collected_responses: [], canvas_data_uris: [],
    browser_generation: 1,
    readiness: null,
  };
}

async function wait_for_file(path: string, timeoutMs: number): Promise<void> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    if (await node_read_file_info(path).then(() => true).catch(() => false)) return;
    await new Promise((resolve) => setTimeout(resolve, 10));
  }
  throw new Error(`readiness file did not appear: ${path}`);
}
