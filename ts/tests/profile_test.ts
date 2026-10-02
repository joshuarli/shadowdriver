import { kill, profile_process_commands } from "../mod.ts";
import { equal } from "./support.ts";

Deno.test("profile cleanup matches the exact Chromium profile and ignores stale process records", async () => {
  const root = await Deno.makeTempDir({ prefix: "shadowdriver-ts-profile-" });
  const profile = `${root}/profile with space`;
  await Deno.mkdir(profile);
  await Deno.writeTextFile(`${profile}/.shadowdriver-session.json`, JSON.stringify({ pid: 999991, port: 1234 }));
  const own = `999992 /Applications/Google Chrome.app/Contents/MacOS/Google Chrome --user-data-dir=${profile} --headless=new`;
  const neighbor = `999993 /opt/chromium --user-data-dir=${profile}-neighbor --headless=new`;
  const unrelated = `999991 /usr/bin/python tool.py --user-data-dir=${profile} --chrome`;
  const previousCommand = Deno.Command;
  const previousKill = Deno.kill;
  const signals: number[] = [];
  try {
    Deno.Command = class {
      async output() { return { success: true, stdout: new TextEncoder().encode([own, neighbor, unrelated].join("\n")) }; }
    } as unknown as typeof Deno.Command;
    Deno.kill = (pid) => { signals.push(pid); };
    equal(await profile_process_commands(profile), [own]);
    await kill(profile);
    equal(signals, [999992]);
  } finally {
    Deno.Command = previousCommand;
    Deno.kill = previousKill;
    await Deno.remove(root, { recursive: true });
  }
});
