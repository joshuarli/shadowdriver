# ShadowDriver TypeScript SDK

The Deno SDK source lives in this repository's `ts/` directory. It drives
Chromium through CDP and does not need Node.js or Selenium at runtime. Install
Deno 2 and Chromium separately; use pnpm 11.0.2 to install dependencies.

From a checkout, install the locked dependencies:

```sh
cd ts
pnpm install --frozen-lockfile
```

Save this as `example.ts` in `ts/` and run it with Deno:

```ts
import { browser_session } from "./mod.ts";

await using session = browser_session({ headless: true });
const [browser, tab] = await session.enter();
await tab.navigate("https://example.com");
console.log(await tab.evaluate("document.title"));
await tab.close();
await browser.close();
```

```sh
deno run --allow-run --allow-env --allow-read --allow-write --allow-net example.ts
```

`SHADOWDRIVER_CHROMIUM_BINARY` selects Chromium explicitly when discovery does
not find it. Duration options use seconds except `sleep(ms)`. The SDK exposes
browser sessions, tabs, utilities, and pooled rendering; see
[SDK behavior and parity limits](../docs/typescript.md).
