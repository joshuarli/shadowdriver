import { readFile } from "node:fs/promises";
import { BrowserIdentityMode } from "../mod.ts";
import { chromium_args } from "../src/browser.ts";
import { assert, equal } from "./support.ts";

interface LaunchArgsCase {
  name: string;
  platform: string;
  headless: boolean;
  identity_mode: string;
  extensions: string[];
  keep_browser_extensions: boolean;
  http_only: boolean;
  no_sandbox: boolean;
  args: string[];
}

test("chromium launch args match the shared fixture", async () => {
  delete process.env.SHADOWDRIVER_RENDERER_PROCESS_LIMIT;
  const fixtureUrl = new URL("../../tests/fixtures/chromium_launch_args.json", import.meta.url);
  const fixture = JSON.parse(await readFile(fixtureUrl, "utf8")) as {
    profile_dir: string;
    port: number;
    cases: LaunchArgsCase[];
  };
  assert(fixture.cases.length > 0, "launch args fixture has no cases");
  const platform = process.platform === "darwin" ? "macos" : process.platform === "linux" ? "linux" : process.platform;
  let checked = 0;
  for (const row of fixture.cases) {
    if (row.platform !== platform) continue;
    const actual = chromium_args(
      fixture.profile_dir,
      fixture.port,
      row.headless,
      row.http_only,
      row.extensions,
      row.keep_browser_extensions,
      row.identity_mode === "browser_native" ? BrowserIdentityMode.BROWSER_NATIVE : BrowserIdentityMode.EMULATED,
    );
    // --no-sandbox is an explicit Rust-only row, not a silent extra argument.
    const expected = row.no_sandbox ? row.args.filter((arg) => arg !== "--no-sandbox") : row.args;
    equal(actual, expected);
    checked += 1;
  }
  assert(checked > 0, `launch args fixture has no cases for platform ${platform}`);
});
