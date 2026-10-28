import { NodeCommand, node_mkdir, node_remove, node_write_file, node_write_text_file } from "./support.ts";
import { Seen } from "../src/seen.ts";
import { assert, repository_work_dir } from "./support.ts";

const root = process.cwd();
const stateHash = "unchanged-manifest-hash";
const assetPath = "_grab/example.com/image.svg";

test("diff --check exits successfully for identical nonempty mirrors", async () => {
    await withMirrors(async (left, right) => {
      await createMirror(left, new TextEncoder().encode("<svg>same</svg>"));
      await createMirror(right, new TextEncoder().encode("<svg>same</svg>"));

      const result = await runDiff(left, right);

      assert(result.code === 0, `expected exit 0, got ${result.code}: ${result.stderr}`);
      assert(result.stdout.includes("Pages: same 1, added 0, removed 0, changed 0"), result.stdout);
      assert(result.stdout.includes("Assets: same 1, added 0, removed 0, changed 0"), result.stdout);
      assert(result.stdout.includes("Files: same 2, added 0, removed 0, changed 0"), result.stdout);
    });
  });

test("diff --check detects changed asset bytes when manifest hashes match", async () => {
    await withMirrors(async (left, right) => {
      await createMirror(left, new TextEncoder().encode("<svg>left</svg>"));
      await createMirror(right, new TextEncoder().encode("<svg>right</svg>"));

      const result = await runDiff(left, right);

      assert(result.code === 1, `expected exit 1, got ${result.code}: ${result.stdout}`);
      assert(result.stdout.includes("Assets: same 0, added 0, removed 0, changed 1"), result.stdout);
      assert(result.stdout.includes("Files: same 1, added 0, removed 0, changed 1"), result.stdout);
    });
  });

test("diff --check detects a missing asset when manifest rows match", async () => {
    await withMirrors(async (left, right) => {
      await createMirror(left, new TextEncoder().encode("<svg>same</svg>"));
      await createMirror(right, new TextEncoder().encode("<svg>same</svg>"));
      await node_remove(`${left}/${assetPath}`);

      const result = await runDiff(left, right);

      assert(result.code === 1, `expected exit 1, got ${result.code}: ${result.stdout}`);
      assert(result.stdout.includes("Assets: same 0, added 0, removed 0, changed 1"), result.stdout);
      assert(result.stdout.includes("Files: same 1, added 1, removed 0, changed 0"), result.stdout);
    });
  });

async function withMirrors(run: (left: string, right: string) => Promise<void>): Promise<void> {
  const directory = `${repository_work_dir()}/diff-cli-${crypto.randomUUID()}`;
  const left = `${directory}/left`;
  const right = `${directory}/right`;
  await node_mkdir(directory, { recursive: true });
  try {
    await run(left, right);
  } finally {
    await node_remove(directory, { recursive: true });
  }
}

async function createMirror(directory: string, asset: Uint8Array): Promise<void> {
  const grab = `${directory}/_grab`;
  await node_mkdir(`${directory}/_grab/example.com`, { recursive: true });
  await node_mkdir(`${directory}/_grab/logs`, { recursive: true });
  await node_mkdir(`${grab}/diagnostics`, { recursive: true });
  await node_write_text_file(`${directory}/index.html`, "<html>same page</html>");
  await node_write_file(`${directory}/${assetPath}`, asset);
  const state = new Seen(0);
  try {
    state.open(`${grab}/state.db`);
    state.markVisitedMeta("https://example.com/", "https://example.com/", {
      localPath: "index.html",
      contentType: "text/html",
      contentLength: 20,
      contentHash: "same-page-hash",
    });
    state.markAssetDoneMeta("https://example.com/image.svg", {
      localPath: assetPath,
      contentType: "image/svg+xml",
      contentLength: asset.byteLength,
      contentHash: stateHash,
    });
  } finally {
    state.close();
  }
  await node_write_text_file(`${grab}/diagnostics/integrity.json`, directory);
  await node_write_text_file(`${grab}/logs/crawl.log`, directory);
}

async function runDiff(left: string, right: string): Promise<{ code: number; stdout: string; stderr: string }> {
  const output = await new NodeCommand(process.execPath, {
    args: [
      "dist/main.js",
      "diff",
      "--check",
      left,
      right,
    ],
    cwd: root,
    stdout: "piped",
    stderr: "piped",
  }).output();
  return {
    code: output.code,
    stdout: new TextDecoder().decode(output.stdout),
    stderr: new TextDecoder().decode(output.stderr),
  };
}
