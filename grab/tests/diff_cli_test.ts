import { Seen } from "../src/seen.ts";
import { assert, repository_work_dir } from "./support.ts";

const root = Deno.cwd();
const stateHash = "unchanged-manifest-hash";
const assetPath = "_grab/example.com/image.svg";

Deno.test({
  name: "diff --check exits successfully for identical nonempty mirrors",
  permissions: { read: true, write: true, run: [Deno.execPath()] },
  fn: async () => {
    await withMirrors(async (left, right) => {
      await createMirror(left, new TextEncoder().encode("<svg>same</svg>"));
      await createMirror(right, new TextEncoder().encode("<svg>same</svg>"));

      const result = await runDiff(left, right);

      assert(result.code === 0, `expected exit 0, got ${result.code}: ${result.stderr}`);
      assert(result.stdout.includes("Pages: same 1, added 0, removed 0, changed 0"), result.stdout);
      assert(result.stdout.includes("Assets: same 1, added 0, removed 0, changed 0"), result.stdout);
      assert(result.stdout.includes("Files: same 2, added 0, removed 0, changed 0"), result.stdout);
    });
  },
});

Deno.test({
  name: "diff --check detects changed asset bytes when manifest hashes match",
  permissions: { read: true, write: true, run: [Deno.execPath()] },
  fn: async () => {
    await withMirrors(async (left, right) => {
      await createMirror(left, new TextEncoder().encode("<svg>left</svg>"));
      await createMirror(right, new TextEncoder().encode("<svg>right</svg>"));

      const result = await runDiff(left, right);

      assert(result.code === 1, `expected exit 1, got ${result.code}: ${result.stdout}`);
      assert(result.stdout.includes("Assets: same 0, added 0, removed 0, changed 1"), result.stdout);
      assert(result.stdout.includes("Files: same 1, added 0, removed 0, changed 1"), result.stdout);
    });
  },
});

Deno.test({
  name: "diff --check detects a missing asset when manifest rows match",
  permissions: { read: true, write: true, run: [Deno.execPath()] },
  fn: async () => {
    await withMirrors(async (left, right) => {
      await createMirror(left, new TextEncoder().encode("<svg>same</svg>"));
      await createMirror(right, new TextEncoder().encode("<svg>same</svg>"));
      await Deno.remove(`${left}/${assetPath}`);

      const result = await runDiff(left, right);

      assert(result.code === 1, `expected exit 1, got ${result.code}: ${result.stdout}`);
      assert(result.stdout.includes("Assets: same 0, added 0, removed 0, changed 1"), result.stdout);
      assert(result.stdout.includes("Files: same 1, added 1, removed 0, changed 0"), result.stdout);
    });
  },
});

async function withMirrors(run: (left: string, right: string) => Promise<void>): Promise<void> {
  const directory = `${repository_work_dir()}/diff-cli-${crypto.randomUUID()}`;
  const left = `${directory}/left`;
  const right = `${directory}/right`;
  await Deno.mkdir(directory, { recursive: true });
  try {
    await run(left, right);
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
}

async function createMirror(directory: string, asset: Uint8Array): Promise<void> {
  const grab = `${directory}/_grab`;
  await Deno.mkdir(`${directory}/_grab/example.com`, { recursive: true });
  await Deno.mkdir(`${directory}/_grab/logs`, { recursive: true });
  await Deno.mkdir(`${grab}/diagnostics`, { recursive: true });
  await Deno.writeTextFile(`${directory}/index.html`, "<html>same page</html>");
  await Deno.writeFile(`${directory}/${assetPath}`, asset);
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
  await Deno.writeTextFile(`${grab}/diagnostics/integrity.json`, directory);
  await Deno.writeTextFile(`${grab}/logs/crawl.log`, directory);
}

async function runDiff(left: string, right: string): Promise<{ code: number; stdout: string; stderr: string }> {
  const output = await new Deno.Command(Deno.execPath(), {
    args: [
      "run",
      "--allow-read",
      "--allow-write",
      "--allow-env",
      "--allow-net",
      "src/main.ts",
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
