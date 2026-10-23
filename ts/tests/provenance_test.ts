import { node_make_temp_dir, node_mkdir, node_remove, node_write_text_file } from "./support.ts";
import { BackendError } from "../mod.ts";
import { captureBuildHash, captureComponent, extensionProvenance, extensionStableHash, extensionTreeHash, launchPolicyHash } from "../src/provenance.ts";
import { assert, equal, rejects } from "./support.ts";

const scratchDir = new URL("../../.work/tmp/", import.meta.url).pathname;

test("provenance hashes match the Rust schema", async () => {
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
  equal(policyHash, "7f40a4002e2f0300a39c78c2022a870dee53d6d4d92374d0d36cd773563713b2");
  equal(
    captureBuildHash("0.1.0", policyHash, [], [captureComponent("one", "1"), captureComponent("two", "2")]),
    "7d83141ab9c3a117a3b7d3746e0bc8e08eaabe73ac05193762570e35dc389f7f",
  );

  await node_mkdir(scratchDir, { recursive: true });
  const root = await node_make_temp_dir({ dir: scratchDir, prefix: "shadowdriver-provenance-" });
  try {
    await node_mkdir(`${root}/nested`);
    await node_write_text_file(`${root}/manifest.json`, JSON.stringify({ manifest_version: 3, name: "Example", version: "1.2.3" }));
    await node_write_text_file(`${root}/a.txt`, "a");
    await node_write_text_file(`${root}/nested/z.txt`, "z");
    const extension = await extensionProvenance(root);
    equal(extension.content_hash, "698495621a02c3fd7a1cc886323e414882e9638252d04336a2e91c71ceac622e");
    equal(extensionStableHash(extension), "01a607527fc047afaf8d72a7fcbdb9ddc1a899f624eff57f94836595a025c0bd");
    equal(await extensionTreeHash(root), extension.content_hash);
  } finally {
    await node_remove(root, { recursive: true });
  }
});

test("provenance rejects malformed configured extensions", async () => {
  await node_mkdir(scratchDir, { recursive: true });
  const root = await node_make_temp_dir({ dir: scratchDir, prefix: "shadowdriver-provenance-invalid-" });
  try {
    await node_write_text_file(`${root}/manifest.json`, JSON.stringify({ manifest_version: 3, name: "Example" }));
    const failure = await rejects(() => extensionProvenance(root), (error) => error instanceof BackendError);
    assert(failure instanceof BackendError);
    assert(failure.message.includes("version must be a non-empty string"));
  } finally {
    await node_remove(root, { recursive: true });
  }
});
