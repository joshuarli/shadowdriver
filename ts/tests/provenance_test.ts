import { BackendError } from "../mod.ts";
import { captureBuildHash, captureComponent, extensionProvenance, extensionStableHash, extensionTreeHash, launchPolicyHash } from "../src/provenance.ts";
import { assert, equal, rejects } from "./support.ts";

const scratchDir = new URL("../../.work/tmp/", import.meta.url).pathname;

Deno.test("provenance hashes match the Rust schema", async () => {
  const policy = {
    headless: true,
    http_only: false,
    identity_mode: "emulated" as const,
    stealth: true,
    user_agent: "test-agent",
    locale: "en-US",
    timezone_id: "UTC",
    load_deferred_before_frames: true,
    collect_assets: true,
    viewport_width: 1920,
    viewport_height: 947,
  };
  const policyHash = launchPolicyHash(policy);
  const browserNativeHash = launchPolicyHash({ ...policy, identity_mode: "browser_native" });
  assert(policyHash !== browserNativeHash);
  equal(policyHash, "f98afe1506a075581260ac9265ec167b8932b2bb67cef2894d396f05bed8f1c4");
  equal(
    captureBuildHash("0.1.0", policyHash, [], [captureComponent("one", "1"), captureComponent("two", "2")]),
    "471b900d64da9fc53af5c9c3871640dd32a8742a611322258c93aa8fcea6a1e5",
  );

  await Deno.mkdir(scratchDir, { recursive: true });
  const root = await Deno.makeTempDir({ dir: scratchDir, prefix: "shadowdriver-provenance-" });
  try {
    await Deno.mkdir(`${root}/nested`);
    await Deno.writeTextFile(`${root}/manifest.json`, JSON.stringify({ manifest_version: 3, name: "Example", version: "1.2.3" }));
    await Deno.writeTextFile(`${root}/a.txt`, "a");
    await Deno.writeTextFile(`${root}/nested/z.txt`, "z");
    const extension = await extensionProvenance(root);
    equal(extension.content_hash, "698495621a02c3fd7a1cc886323e414882e9638252d04336a2e91c71ceac622e");
    equal(extensionStableHash(extension), "01a607527fc047afaf8d72a7fcbdb9ddc1a899f624eff57f94836595a025c0bd");
    equal(await extensionTreeHash(root), extension.content_hash);
  } finally {
    await Deno.remove(root, { recursive: true });
  }
});

Deno.test("provenance rejects malformed configured extensions", async () => {
  await Deno.mkdir(scratchDir, { recursive: true });
  const root = await Deno.makeTempDir({ dir: scratchDir, prefix: "shadowdriver-provenance-invalid-" });
  try {
    await Deno.writeTextFile(`${root}/manifest.json`, JSON.stringify({ manifest_version: 3, name: "Example" }));
    const failure = await rejects(() => extensionProvenance(root), (error) => error instanceof BackendError);
    assert(failure instanceof BackendError);
    assert(failure.message.includes("version must be a non-empty string"));
  } finally {
    await Deno.remove(root, { recursive: true });
  }
});
