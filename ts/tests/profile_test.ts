import { node_is_error, node_make_temp_dir, node_mkdir, node_read_file_info, node_read_text_file, node_remove, node_write_text_file } from "./support.ts";
import { browser_log_tail, kill, launch_browser_window, profile_process_commands } from "../mod.ts";
import { equal, rejects } from "./support.ts";
import { nodeProcess } from "../src/node_process.ts";
import { Readable } from "node:stream";

test("profile cleanup matches the exact Chromium profile and ignores stale process records", async () => {
  const root = await node_make_temp_dir({ prefix: "shadowdriver-ts-profile-" });
  const profile = `${root}/profile with space`;
  await node_mkdir(profile);
  await node_write_text_file(`${profile}/.shadowdriver-session.json`, JSON.stringify({ pid: 999991, port: 1234 }));
  const own = `/Applications/Google Chrome.app/Contents/MacOS/Google Chrome --user-data-dir=${profile} --headless=new`;
  const helper = `/Applications/Google Chrome.app/Contents/Frameworks/Google Chrome Helper.app/Contents/MacOS/Google Chrome Helper --user-data-dir=${profile} --type=renderer`;
  const child = `/Applications/Google Chrome.app/Contents/Frameworks/chrome_crashpad_handler --user-data-dir=${profile}`;
  const table = [
    `999992 1 ${own}`,
    `999993 1 /opt/chromium --user-data-dir=${profile}-neighbor --headless=new`,
    `999994 999992 ${helper}`,
    `999995 999994 ${child}`,
    `999996 1 /usr/bin/python tool.py --user-data-dir=${profile} --chrome`,
  ].join("\n");
  const previousCommandOutput = nodeProcess.command_output;
  const previousKill = nodeProcess.kill;
  const signals: Array<[number, NodeJS.Signals | number | undefined]> = [];
  let processLists = 0;
  try {
    nodeProcess.command_output = async () => {
      processLists += 1;
      return { success: true, code: 0, signal: null, stdout: Buffer.from(processLists <= 3 ? table : ""), stderr: Buffer.alloc(0) };
    };
    nodeProcess.kill = (pid, signal) => { signals.push([pid, signal]); return true; };
    equal(await profile_process_commands(profile), [`999992 ${own}`]);
    await kill(profile);
    equal(signals, [[999994, "SIGTERM"], [999995, "SIGTERM"], [999992, "SIGTERM"]]);
  } finally {
    nodeProcess.command_output = previousCommandOutput;
    nodeProcess.kill = previousKill;
    await node_remove(root, { recursive: true });
  }
});

test("profile cleanup rechecks the root command before signaling a reused PID", async () => {
  const profile = await node_make_temp_dir({ prefix: "shadowdriver-ts-profile-reused-pid-" });
  const browser = `/Applications/Google Chrome.app/Contents/MacOS/Google Chrome --user-data-dir=${profile} --headless=new`;
  const replacement = "/usr/bin/python unrelated-process.py";
  const previousCommandOutput = nodeProcess.command_output;
  const previousKill = nodeProcess.kill;
  const signals: Array<[number, NodeJS.Signals | number | undefined]> = [];
  let processLists = 0;
  try {
    nodeProcess.command_output = async () => {
      processLists += 1;
      const command = processLists === 1 ? browser : replacement;
      return { success: true, code: 0, signal: null, stdout: Buffer.from(`999992 1 ${command}`), stderr: Buffer.alloc(0) };
    };
    nodeProcess.kill = (pid, signal) => { signals.push([pid, signal]); return true; };
    await kill(profile);
    equal(signals, []);
    await rejects(() => node_read_file_info(`${profile}/.shadowdriver-session.json`), (error) => node_is_error(error, "ENOENT"));
  } finally {
    nodeProcess.command_output = previousCommandOutput;
    nodeProcess.kill = previousKill;
    await node_remove(profile, { recursive: true });
  }
});

test("browser log tail matches Rust framing, line selection, and clipping", async () => {
  const profile = await node_make_temp_dir({ prefix: "shadowdriver-ts-browser-log-" });
  const path = `${profile}/chromium.log`;
  try {
    await node_write_text_file(path, "first\r\nsecond\n");
    equal(await browser_log_tail(1, profile), `Browser log tail (${path}):\nsecond`);
    equal(await browser_log_tail(0, profile), `Browser log tail (${path}):\n(empty log)`);
    await node_write_text_file(path, `${"x".repeat(1001)}\n`);
    equal(await browser_log_tail(1, profile), `Browser log tail (${path}):\n${"x".repeat(700)} ... ${"x".repeat(250)}`);
    await node_write_text_file(path, `${"é".repeat(800)}\n`);
    equal(await browser_log_tail(1, profile), `Browser log tail (${path}):\n${"é".repeat(350)} ... ${"é".repeat(125)}`);
    await node_write_text_file(path, "");
    equal(await browser_log_tail(40, profile), `Browser log tail (${path}):\n(empty log)`);
    await node_remove(path);
    const missing = await browser_log_tail(40, profile);
    if (!missing.startsWith(`Browser log unavailable at ${path}: `)) throw new Error(`unexpected missing-log result: ${missing}`);
  } finally {
    await node_remove(profile, { recursive: true });
  }
});

test("profile cleanup retains the session record when a Chromium root survives forced termination", async () => {
  const profile = await node_make_temp_dir({ prefix: "shadowdriver-ts-profile-survives-" });
  const own = `/Applications/Google Chrome.app/Contents/MacOS/Google Chrome --user-data-dir=${profile} --headless=new`;
  const table = `999992 1 ${own}`;
  await node_write_text_file(`${profile}/.shadowdriver-session.json`, JSON.stringify({ pid: 999992, port: 1234 }));
  const previousCommandOutput = nodeProcess.command_output;
  const previousKill = nodeProcess.kill;
  const signals: Array<[number, NodeJS.Signals | number | undefined]> = [];
  try {
    nodeProcess.command_output = async () => ({ success: true, code: 0, signal: null, stdout: Buffer.from(table), stderr: Buffer.alloc(0) });
    nodeProcess.kill = (pid, signal) => { signals.push([pid, signal]); return true; };
    await kill(profile);
    equal(signals, [[999992, "SIGTERM"], [999992, "SIGKILL"]]);
    equal(JSON.parse(await node_read_text_file(`${profile}/.shadowdriver-session.json`)), { pid: 999992, port: 1234 });
  } finally {
    nodeProcess.command_output = previousCommandOutput;
    nodeProcess.kill = previousKill;
    await node_remove(profile, { recursive: true });
  }
});

test("profile cleanup removes the session record when SIGKILL stops a Chromium root", async () => {
  const profile = await node_make_temp_dir({ prefix: "shadowdriver-ts-profile-force-killed-" });
  const own = `/Applications/Google Chrome.app/Contents/MacOS/Google Chrome --user-data-dir=${profile} --headless=new`;
  const table = `999992 1 ${own}`;
  await node_write_text_file(`${profile}/.shadowdriver-session.json`, JSON.stringify({ pid: 999992, port: 1234 }));
  const previousCommandOutput = nodeProcess.command_output;
  const previousKill = nodeProcess.kill;
  const signals: Array<[number, NodeJS.Signals | number | undefined]> = [];
  let killed = false;
  try {
    nodeProcess.command_output = async () => ({ success: true, code: 0, signal: null, stdout: Buffer.from(killed ? "" : table), stderr: Buffer.alloc(0) });
    nodeProcess.kill = (pid, signal) => {
      signals.push([pid, signal]);
      if (signal === "SIGKILL") killed = true;
      return true;
    };
    await kill(profile);
    equal(signals, [[999992, "SIGTERM"], [999992, "SIGKILL"]]);
    await rejects(() => node_read_file_info(`${profile}/.shadowdriver-session.json`), (error) => node_is_error(error, "ENOENT"));
  } finally {
    nodeProcess.command_output = previousCommandOutput;
    nodeProcess.kill = previousKill;
    await node_remove(profile, { recursive: true });
  }
});

test("direct interactive launch logs output and enables extension developer mode", async () => {
  const profile = await node_make_temp_dir({ prefix: "shadowdriver-ts-launch-direct-" });
  const previousCommandOutput = nodeProcess.command_output;
  const previousSpawn = nodeProcess.spawn_process;
  const calls: Array<{ command: string; args: string[] }> = [];
  try {
    nodeProcess.command_output = async (command, args) => {
      calls.push({ command, args: [...args] });
      return { success: true, code: 0, signal: null, stdout: Buffer.alloc(0), stderr: Buffer.alloc(0) };
    };
    nodeProcess.spawn_process = async (command, args) => {
      calls.push({ command, args: [...args] });
      return {
        pid: 999997,
        status: Promise.resolve({ success: true, code: 0, signal: null }),
        stdout: Readable.from(["stdout line\n"]),
        stderr: Readable.from(["stderr line\n"]),
        kill: () => true,
        unref() {},
      };
    };
    const executable = `${profile}/Uninstalled Browser.app/Contents/MacOS/Chromium`;
    await launch_browser_window(profile, executable, "https://example.com/", ["--load-extension=/tmp/extension"]);
    equal(calls, [
      { command: "ps", args: ["ax", "-o", "pid=,ppid=,command="] },
      {
        command: executable,
        args: [
          `--user-data-dir=${profile}`,
          "--no-first-run",
          "--no-default-browser-check",
          ...(process.platform === "darwin" ? ["--use-mock-keychain"] : []),
          "--disable-hang-monitor",
          "--disable-prompt-on-repost",
          "--load-extension=/tmp/extension",
          "https://example.com/",
        ],
      },
    ]);
    const preferences = JSON.parse(await node_read_text_file(`${profile}/Default/Preferences`)) as { extensions: { ui: { developer_mode: boolean } } };
    equal(preferences.extensions.ui.developer_mode, true);
    let log = "";
    for (let attempt = 0; attempt < 20; attempt += 1) {
      log = await node_read_text_file(`${profile}/chromium.log`).catch(() => "");
      if (log.includes("stdout line") && log.includes("stderr line")) break;
      await new Promise((resolve) => setTimeout(resolve, 1));
    }
    if (!log.includes("stdout line") || !log.includes("stderr line")) throw new Error(`browser output was not captured: ${log}`);
  } finally {
    nodeProcess.command_output = previousCommandOutput;
    nodeProcess.spawn_process = previousSpawn;
    await node_remove(profile, { recursive: true });
  }
});

