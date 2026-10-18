import { browser_log_tail, kill, launch_browser_window, profile_process_commands } from "../mod.ts";
import { equal, rejects } from "./support.ts";

Deno.test("profile cleanup matches the exact Chromium profile and ignores stale process records", async () => {
  const root = await Deno.makeTempDir({ prefix: "shadowdriver-ts-profile-" });
  const profile = `${root}/profile with space`;
  await Deno.mkdir(profile);
  await Deno.writeTextFile(`${profile}/.shadowdriver-session.json`, JSON.stringify({ pid: 999991, port: 1234 }));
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
  const previousCommand = Deno.Command;
  const previousKill = Deno.kill;
  const signals: Array<[number, Deno.Signal | number | undefined]> = [];
  let processLists = 0;
  try {
    Deno.Command = class {
      async output() {
        processLists += 1;
        return { success: true, stdout: new TextEncoder().encode(processLists <= 3 ? table : "") };
      }
    } as unknown as typeof Deno.Command;
    Deno.kill = (pid, signal) => { signals.push([pid, signal]); };
    equal(await profile_process_commands(profile), [`999992 ${own}`]);
    await kill(profile);
    equal(signals, [[999994, "SIGTERM"], [999995, "SIGTERM"], [999992, "SIGTERM"]]);
  } finally {
    Deno.Command = previousCommand;
    Deno.kill = previousKill;
    await Deno.remove(root, { recursive: true });
  }
});

Deno.test("profile cleanup rechecks the root command before signaling a reused PID", async () => {
  const profile = await Deno.makeTempDir({ prefix: "shadowdriver-ts-profile-reused-pid-" });
  const browser = `/Applications/Google Chrome.app/Contents/MacOS/Google Chrome --user-data-dir=${profile} --headless=new`;
  const replacement = "/usr/bin/python unrelated-process.py";
  const previousCommand = Deno.Command;
  const previousKill = Deno.kill;
  const signals: Array<[number, Deno.Signal | number | undefined]> = [];
  let processLists = 0;
  try {
    Deno.Command = class {
      async output() {
        processLists += 1;
        const command = processLists === 1 ? browser : replacement;
        return { success: true, stdout: new TextEncoder().encode(`999992 1 ${command}`) };
      }
    } as unknown as typeof Deno.Command;
    Deno.kill = (pid, signal) => { signals.push([pid, signal]); };
    await kill(profile);
    equal(signals, []);
    await rejects(() => Deno.stat(`${profile}/.shadowdriver-session.json`), (error) => error instanceof Deno.errors.NotFound);
  } finally {
    Deno.Command = previousCommand;
    Deno.kill = previousKill;
    await Deno.remove(profile, { recursive: true });
  }
});

Deno.test("browser log tail matches Rust framing, line selection, and clipping", async () => {
  const profile = await Deno.makeTempDir({ prefix: "shadowdriver-ts-browser-log-" });
  const path = `${profile}/chromium.log`;
  try {
    await Deno.writeTextFile(path, "first\r\nsecond\n");
    equal(await browser_log_tail(1, profile), `Browser log tail (${path}):\nsecond`);
    equal(await browser_log_tail(0, profile), `Browser log tail (${path}):\n(empty log)`);
    await Deno.writeTextFile(path, `${"x".repeat(1001)}\n`);
    equal(await browser_log_tail(1, profile), `Browser log tail (${path}):\n${"x".repeat(700)} ... ${"x".repeat(250)}`);
    await Deno.writeTextFile(path, `${"é".repeat(800)}\n`);
    equal(await browser_log_tail(1, profile), `Browser log tail (${path}):\n${"é".repeat(350)} ... ${"é".repeat(125)}`);
    await Deno.writeTextFile(path, "");
    equal(await browser_log_tail(40, profile), `Browser log tail (${path}):\n(empty log)`);
    await Deno.remove(path);
    const missing = await browser_log_tail(40, profile);
    if (!missing.startsWith(`Browser log unavailable at ${path}: `)) throw new Error(`unexpected missing-log result: ${missing}`);
  } finally {
    await Deno.remove(profile, { recursive: true });
  }
});

Deno.test("profile cleanup retains the session record when a Chromium root survives forced termination", async () => {
  const profile = await Deno.makeTempDir({ prefix: "shadowdriver-ts-profile-survives-" });
  const own = `/Applications/Google Chrome.app/Contents/MacOS/Google Chrome --user-data-dir=${profile} --headless=new`;
  const table = `999992 1 ${own}`;
  await Deno.writeTextFile(`${profile}/.shadowdriver-session.json`, JSON.stringify({ pid: 999992, port: 1234 }));
  const previousCommand = Deno.Command;
  const previousKill = Deno.kill;
  const signals: Array<[number, Deno.Signal | number | undefined]> = [];
  try {
    Deno.Command = class {
      async output() { return { success: true, stdout: new TextEncoder().encode(table) }; }
    } as unknown as typeof Deno.Command;
    Deno.kill = (pid, signal) => { signals.push([pid, signal]); };
    await kill(profile);
    equal(signals, [[999992, "SIGTERM"], [999992, "SIGKILL"]]);
    equal(JSON.parse(await Deno.readTextFile(`${profile}/.shadowdriver-session.json`)), { pid: 999992, port: 1234 });
  } finally {
    Deno.Command = previousCommand;
    Deno.kill = previousKill;
    await Deno.remove(profile, { recursive: true });
  }
});

Deno.test("profile cleanup removes the session record when SIGKILL stops a Chromium root", async () => {
  const profile = await Deno.makeTempDir({ prefix: "shadowdriver-ts-profile-force-killed-" });
  const own = `/Applications/Google Chrome.app/Contents/MacOS/Google Chrome --user-data-dir=${profile} --headless=new`;
  const table = `999992 1 ${own}`;
  await Deno.writeTextFile(`${profile}/.shadowdriver-session.json`, JSON.stringify({ pid: 999992, port: 1234 }));
  const previousCommand = Deno.Command;
  const previousKill = Deno.kill;
  const signals: Array<[number, Deno.Signal | number | undefined]> = [];
  let killed = false;
  try {
    Deno.Command = class {
      async output() { return { success: true, stdout: new TextEncoder().encode(killed ? "" : table) }; }
    } as unknown as typeof Deno.Command;
    Deno.kill = (pid, signal) => {
      signals.push([pid, signal]);
      if (signal === "SIGKILL") killed = true;
    };
    await kill(profile);
    equal(signals, [[999992, "SIGTERM"], [999992, "SIGKILL"]]);
    await rejects(() => Deno.stat(`${profile}/.shadowdriver-session.json`), (error) => error instanceof Deno.errors.NotFound);
  } finally {
    Deno.Command = previousCommand;
    Deno.kill = previousKill;
    await Deno.remove(profile, { recursive: true });
  }
});

Deno.test("direct interactive launch logs output and enables extension developer mode", async () => {
  const profile = await Deno.makeTempDir({ prefix: "shadowdriver-ts-launch-direct-" });
  const previousCommand = Deno.Command;
  const calls: Array<{ command: string; args: string[] }> = [];
  const encoder = new TextEncoder();
  const stream = (value: string): ReadableStream<Uint8Array> => new ReadableStream({
    start(controller) { controller.enqueue(encoder.encode(value)); controller.close(); },
  });
  try {
    Deno.Command = class {
      readonly #command: string;
      readonly #args: string[];
      constructor(command: string, options: { args?: string[] } = {}) {
        this.#command = command;
        this.#args = options.args ?? [];
      }
      async output() {
        calls.push({ command: this.#command, args: this.#args });
        return { success: true, code: 0, stdout: new Uint8Array(), stderr: new Uint8Array() };
      }
      spawn() {
        calls.push({ command: this.#command, args: this.#args });
        return { pid: 999997, stdout: stream("stdout line\n"), stderr: stream("stderr line\n"), unref() {} } as unknown as Deno.ChildProcess;
      }
    } as unknown as typeof Deno.Command;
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
          "--use-mock-keychain",
          "--disable-hang-monitor",
          "--disable-prompt-on-repost",
          "--load-extension=/tmp/extension",
          "https://example.com/",
        ],
      },
    ]);
    const preferences = JSON.parse(await Deno.readTextFile(`${profile}/Default/Preferences`)) as { extensions: { ui: { developer_mode: boolean } } };
    equal(preferences.extensions.ui.developer_mode, true);
    let log = "";
    for (let attempt = 0; attempt < 20; attempt += 1) {
      log = await Deno.readTextFile(`${profile}/chromium.log`).catch(() => "");
      if (log.includes("stdout line") && log.includes("stderr line")) break;
      await new Promise((resolve) => setTimeout(resolve, 1));
    }
    if (!log.includes("stdout line") || !log.includes("stderr line")) throw new Error(`browser output was not captured: ${log}`);
  } finally {
    Deno.Command = previousCommand;
    await Deno.remove(profile, { recursive: true });
  }
});

Deno.test({
  name: "macOS interactive launch invokes LaunchServices once with browser arguments",
  ignore: Deno.build.os !== "darwin",
  fn: async () => {
    const profile = await Deno.makeTempDir({ prefix: "shadowdriver-ts-launch-" });
    const app = `${profile}/Google Chrome.app`;
    const executable = `${app}/Contents/MacOS/Google Chrome`;
    await Deno.mkdir(`${app}/Contents/MacOS`, { recursive: true });
    const previousCommand = Deno.Command;
    const calls: Array<{ command: string; args: string[] }> = [];
    try {
      Deno.Command = class {
        readonly #command: string;
        readonly #args: string[];
        constructor(command: string, options: { args?: string[] } = {}) {
          this.#command = command;
          this.#args = options.args ?? [];
        }
        async output() {
          calls.push({ command: this.#command, args: this.#args });
          return { success: true, code: 0, stdout: new Uint8Array(), stderr: new Uint8Array() };
        }
        spawn() { throw new Error("interactive launch spawned a second browser command"); }
      } as unknown as typeof Deno.Command;
      await launch_browser_window(
        profile,
        executable,
        "https://example.com/",
        ["--load-extension=/tmp/extension", "--force-device-scale-factor=1"],
      );
      equal(calls, [
        { command: "ps", args: ["ax", "-o", "pid=,ppid=,command="] },
        {
          command: "open",
          args: [
            "-a",
            app,
            "--args",
            `--user-data-dir=${profile}`,
            "--no-first-run",
            "--no-default-browser-check",
            "--use-mock-keychain",
            "--disable-hang-monitor",
            "--disable-prompt-on-repost",
            "--load-extension=/tmp/extension",
            "--force-device-scale-factor=1",
            "https://example.com/",
          ],
        },
      ]);
      const launched = Number((await Deno.readTextFile(`${profile}/browser-launched`)).trim());
      if (Math.abs(Math.floor(Date.now() / 1000) - launched) > 1) throw new Error(`launch marker is not a seconds timestamp: ${launched}`);
      const preferences = JSON.parse(await Deno.readTextFile(`${profile}/Default/Preferences`)) as { extensions: { ui: { developer_mode: boolean } } };
      equal(preferences.extensions.ui.developer_mode, true);
    } finally {
      Deno.Command = previousCommand;
      await Deno.remove(profile, { recursive: true });
    }
  },
});
