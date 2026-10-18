import { DatabaseSync } from "node:sqlite";
import { default_chromium_binary } from "shadowdriver";
import { assert, repository_work_dir } from "../support.ts";

const networkEnabled = Deno.env.get("GRAB_RUN_NETWORK_TESTS") === "1";

interface CaptureEvidence {
  readonly html: string;
  readonly extensions: readonly { name: string; version: string }[];
  readonly extensionIds: readonly string[];
  readonly extensionPreferences: unknown;
}

async function capture_adblock_tester(root: string, useUblock: boolean): Promise<CaptureEvidence> {
  const binary = await default_chromium_binary();
  const output = await new Deno.Command(Deno.execPath(), {
    cwd: new URL("../../", import.meta.url),
    args: [
      "run", "--allow-read", "--allow-write", "--allow-net", "--allow-env", "--allow-run", "--allow-sys",
      "src/main.ts", "--out", `${root}/mirrors`, "--profile-root", `${root}/browser`, "--binary", binary,
      ...(useUblock ? [] : ["--no-ublock"]), "--force", "--single", "adblock-tester.com",
    ],
    stdout: "piped",
    stderr: "piped",
  }).output();
  const stdout = new TextDecoder().decode(output.stdout);
  const stderr = new TextDecoder().decode(output.stderr);
  assert(output.code === 0, `${stdout}\n${stderr}`);
  const profile = JSON.parse(await Deno.readTextFile(`${root}/browser/profile/Default/Preferences`)) as {
    extensions?: { ui?: { developer_mode?: boolean }; settings?: Record<string, { state?: number; disable_reasons?: number; path?: string }> };
  };
  const database = new DatabaseSync(`${root}/mirrors/adblock-tester.com/_grab/state.db`, { readOnly: true });
  try {
    return {
      html: await Deno.readTextFile(`${root}/mirrors/adblock-tester.com/index.html`),
      extensions: database.prepare("SELECT name,version FROM browser_extensions ORDER BY name").all() as { name: string; version: string }[],
      extensionIds: database.prepare("SELECT extension_id FROM browser_observed_extension_ids ORDER BY extension_id").all()
        .map((row) => (row as { extension_id: string }).extension_id),
      extensionPreferences: {
        developerMode: profile.extensions?.ui?.developer_mode,
        installed: Object.entries(profile.extensions?.settings ?? {}).map(([id, extension]) => ({ id, ...extension })),
      },
    };
  } finally { database.close(); }
}

Deno.test({
  name: "uBlock capture blocks adblock tester results",
  ignore: !networkEnabled,
  timeout: 300_000,
  fn: async () => {
    const root = await Deno.makeTempDir({ dir: repository_work_dir(), prefix: "grab-network-ublock-" });
    try {
      const evidence = await capture_adblock_tester(root, true);
      const { html } = evidence;
      assert(html.includes("AdBlock Tester"), "captured page is not the adblock tester");
      const statuses = [...html.matchAll(/data-status="([^"]+)"/g)].map((match) => match[1]);
      const blocked = statuses.filter((status) => status === "blocked").length;
      assert(blocked >= 10, `expected at least 10 blocked results, got ${blocked}; statuses=${JSON.stringify(statuses)}; extensions=${JSON.stringify(evidence.extensions)}; extension_ids=${JSON.stringify(evidence.extensionIds)}; profile=${JSON.stringify(evidence.extensionPreferences)}`);
      assert(!statuses.includes("unblocked"), `captured page contains unblocked results: ${JSON.stringify(statuses)}`);
      assert(!statuses.includes("likelyUnblocked"), `captured page contains likely-unblocked results: ${JSON.stringify(statuses)}`);
      assert(statuses.includes("likelyBlocked"), `likely-blocked result is missing: ${JSON.stringify(statuses)}`);
    } finally {
      await Deno.remove(root, { recursive: true });
    }
  },
});

Deno.test({
  name: "capture without uBlock leaves adblock tester results unblocked",
  ignore: !networkEnabled,
  timeout: 300_000,
  fn: async () => {
    const root = await Deno.makeTempDir({ dir: repository_work_dir(), prefix: "grab-network-no-ublock-" });
    try {
      const { html } = await capture_adblock_tester(root, false);
      assert(
        html.includes('data-status="unblocked"') || html.includes('data-status="likelyUnblocked"'),
        "disabling uBlock did not produce an unblocked result",
      );
    } finally { await Deno.remove(root, { recursive: true }); }
  },
});
