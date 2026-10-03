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

The TypeScript package mirrors Python API names and result shapes, and embeds
the shared browser capture programs. Policy hashing, form values, shadow DOM,
canvas artifacts, strict screenshot stability, and network restrictions have
focused parity coverage. Browser recovery, detailed target evidence, CDP
telemetry, and process/DOM statistics remain incomplete. Debug traces are
rejected explicitly. See [SDK contracts](../docs/typescript.md) for these limits.

```sh
deno task bootstrap
pnpm install
pnpm run typecheck
pnpm run test
pnpm run test:browser
```

The strict check verifies generated CDP contracts and embedded browser scripts
before checking the SDK and test sources with Deno and TypeScript 7. Unit tests
use local WebSocket peers; browser tests use disposable profiles and localhost
fixtures. Neither task runs stress gates or linting.

The SDK also exports `sha256Hex` and `sha256HexSync` for deterministic hashing.
