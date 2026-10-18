import { UblockError } from "../mod.ts";
import { sha256Hex } from "../src/hash.ts";
import { ensureUblockOrigin } from "../src/ublock.ts";
import { assert, equal, rejects } from "./support.ts";

const archiveFixture = "UEsDBBQAAAAAAJRpUl3IDHjWNwAAADcAAAANAAAAbWFuaWZlc3QuanNvbnsibWFuaWZlc3RfdmVyc2lvbiI6MywibmFtZSI6IkZpeHR1cmUiLCJ2ZXJzaW9uIjoiMS4wIn1QSwECFAMUAAAAAACUaVJdyAx41jcAAAA3AAAADQAAAAAAAAAAAAAAgAEAAAAAbWFuaWZlc3QuanNvblBLBQYAAAAAAQABADsAAABiAAAAAAA=";
const scratchDir = new URL("../../.work/tmp/", import.meta.url).pathname;

async function makeRoot(prefix: string): Promise<string> {
  await Deno.mkdir(scratchDir, { recursive: true });
  return await Deno.makeTempDir({ dir: scratchDir, prefix });
}

function makeArchive(): Uint8Array {
  const bytes = atob(archiveFixture);
  return Uint8Array.from(bytes, (character) => character.charCodeAt(0));
}

Deno.test("uBlock downloads a checksum-verified archive once and reuses the cache", async () => {
  const root = await makeRoot("shadowdriver-ublock-cache-");
  const archive = makeArchive();
  const digest = await sha256Hex(archive);
  const body = new ArrayBuffer(archive.byteLength);
  new Uint8Array(body).set(archive);
  let downloads = 0;
  try {
    const options = {
      root,
      url: "https://fixture.invalid/ublock.zip",
      expectedSha256: digest,
      fetchArchive: async (url: string) => {
        equal(url, "https://fixture.invalid/ublock.zip");
        downloads += 1;
        return new Response(body);
      },
    };
    const extension = await ensureUblockOrigin(options);
    equal(await Deno.readTextFile(`${extension}/manifest.json`), JSON.stringify({ manifest_version: 3, name: "Fixture", version: "1.0" }));
    equal(await ensureUblockOrigin(options), extension);
    equal(downloads, 1);
  } finally {
    await Deno.remove(root, { recursive: true });
  }
});

Deno.test("uBlock rejects a checksum mismatch and removes its temporary extraction", async () => {
  const root = await makeRoot("shadowdriver-ublock-invalid-");
  const archive = makeArchive();
  const body = new ArrayBuffer(archive.byteLength);
  new Uint8Array(body).set(archive);
  try {
    const error = await rejects(() => ensureUblockOrigin({
      root,
      url: "https://fixture.invalid/ublock.zip",
      expectedSha256: "0".repeat(64),
      fetchArchive: async () => new Response(body),
    }), (cause) => cause instanceof UblockError);
    assert(error instanceof UblockError);
    assert(error.message.includes("checksum mismatch"));
    const versionDir = `${root}/extensions/ublock-origin/1.72.0`;
    for await (const entry of Deno.readDir(versionDir)) assert(!entry.name.startsWith(".chromium.tmp-"));
    await rejects(() => Deno.stat(`${versionDir}/chromium/manifest.json`), () => true);
  } finally {
    await Deno.remove(root, { recursive: true });
  }
});
