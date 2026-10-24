import { fileURLToPath } from "node:url";
import { BackendError, Browser, BrowserIdentityMode, NativeCompatibilityMode } from "../../mod.ts";
import { assert, equal, node_make_temp_dir, node_read_text_file, node_realpath, node_remove, node_write_text_file, rejects } from "../support.ts";

test.skipIf(process.platform !== "darwin" || process.env.SHADOWDRIVER_CHROMIUM_BINARY === undefined)("managed persistent browser reuse validates live launch policy and external attachment stays unknown", async () => {
  const binary = process.env.SHADOWDRIVER_CHROMIUM_BINARY!;
  const repository = await node_realpath(fileURLToPath(new URL("../../../", import.meta.url)));
  for (const identity_mode of [BrowserIdentityMode.EMULATED, BrowserIdentityMode.BROWSER_NATIVE]) {
    const profile = await node_make_temp_dir({ dir: `${repository}/.work/tmp`, prefix: "ts-persistent-policy-" });
    const options = { binary, profile_dir: profile, persistent: true, identity_mode };
    const browser = await Browser.connect(options);
    const recordPath = `${profile}/.shadowdriver-session.json`;
    const saved = await node_read_text_file(recordPath);
    const record = JSON.parse(saved) as { pid: number; port: number };
    try {
      await browser.close(false);
      const same = await Browser.connect(options);
      try { assert((await same.provenance()).launch_policy_verified); equal(JSON.parse(await node_read_text_file(recordPath)).pid, record.pid); } finally { await same.close(false); }
      const changed = identity_mode === BrowserIdentityMode.EMULATED ? BrowserIdentityMode.BROWSER_NATIVE : BrowserIdentityMode.EMULATED;
      await rejects(() => Browser.connect({ ...options, identity_mode: changed }), error => error instanceof BackendError);
      await node_remove(recordPath);
      await rejects(() => Browser.connect(options), error => error instanceof BackendError);
      await node_write_text_file(recordPath, JSON.stringify({ ...record, pid: process.pid }));
      await rejects(() => Browser.connect(options), error => error instanceof BackendError);
      await node_write_text_file(recordPath, saved);
      const external = await Browser.connect({ ...options, identity_mode: changed, control_url: `http://127.0.0.1:${record.port}` });
      try { assert(!(await external.provenance()).launch_policy_verified); } finally { await external.close(true); }
      const retained = await Browser.connect(options);
      await retained.close(false);
    } finally { await browser.terminate(); await node_remove(profile, { recursive: true }); }
  }
});

test.skipIf(process.env.CHROMIUM_TEST_NATIVE_COMPATIBILITY !== "enabled")("native compatibility changes cannot relabel a warm browser or an unsupported external attachment", async () => {
  const binary = process.env.SHADOWDRIVER_CHROMIUM_BINARY!;
  const repository = await node_realpath(fileURLToPath(new URL("../../../", import.meta.url)));
  for (const native_compatibility of [NativeCompatibilityMode.DISABLED, NativeCompatibilityMode.ENABLED]) {
    const profile = await node_make_temp_dir({ dir: `${repository}/.work/tmp`, prefix: "ts-native-reuse-" });
    const options = { binary, profile_dir: profile, persistent: true, identity_mode: BrowserIdentityMode.BROWSER_NATIVE, native_compatibility };
    const browser = await Browser.connect(options);
    try {
      await browser.close(false);
      const same = await Browser.connect(options);
      try { assert((await same.provenance()).launch_policy_verified); } finally { await same.close(false); }
      const changed = native_compatibility === NativeCompatibilityMode.ENABLED ? NativeCompatibilityMode.DISABLED : NativeCompatibilityMode.ENABLED;
      await rejects(() => Browser.connect({ ...options, native_compatibility: changed }), error => error instanceof BackendError);
      const record = JSON.parse(await node_read_text_file(`${profile}/.shadowdriver-session.json`)) as { port: number };
      const attached = { ...options, native_compatibility: changed, control_url: `http://127.0.0.1:${record.port}` };
      if (changed === NativeCompatibilityMode.ENABLED) {
        await rejects(() => Browser.connect(attached), error => error instanceof BackendError);
      } else {
        const external = await Browser.connect(attached);
        try { assert(!(await external.provenance()).launch_policy_verified); } finally { await external.close(true); }
      }
      const retained = await Browser.connect(options);
      await retained.close(false);
    } finally {
      await browser.terminate();
      await node_remove(profile, { recursive: true });
    }
  }
});
