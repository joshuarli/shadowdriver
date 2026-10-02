# ShadowDriver TypeScript SDK

The `shadowdriver/ts` package exposes the browser, tab, and pooled-render APIs
to Deno and TypeScript callers. Chromium remains the only browser backend.

```ts
import { browser_session } from "../shadowdriver/ts/mod.ts";

await using session = browser_session({ headless: true });
const [browser, tab] = await session.enter();
await tab.navigate("https://example.com");
console.log(await tab.evaluate("document.title"));
await tab.close();
await browser.close();
```

For pooled page capture, construct `BrowserOptions` and call `Pool.create()`:

```ts
import {
  BrowserCommonOptions,
  BrowserOptions,
  ChromiumBackendOptions,
  Pool,
} from "../shadowdriver/ts/mod.ts";

const pool = await Pool.create(new BrowserOptions(
  new BrowserCommonOptions({ headless: true, workers: 4, settle: 1.5 }),
  new ChromiumBackendOptions({ stealth: true }),
));
try {
  const rendered = await pool.render("https://example.com");
  console.log(rendered.title, rendered.collected_responses.length);
} finally {
  await pool.terminate();
}
```

Methods that return a duration accept seconds, except `sleep(ms)`, which keeps
the Python API's millisecond unit. Calls that download uBlock Origin need
network permission. Browser launch needs Deno's process, filesystem, and local
network permissions. No Node runtime or Selenium/WebDriver process is used.

The TypeScript package mirrors the Python API's names and result shapes. The
CDP transport is implemented in TypeScript; render readiness and telemetry
currently provide a compact subset of the Rust driver's detailed evidence.
The SDK also exports `sha256Hex` and `sha256HexSync` for deterministic hashing
in Deno consumers.
