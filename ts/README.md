# ShadowDriver TypeScript SDK

The TypeScript SDK in this package drives Chromium through CDP. It requires
Node.js 26 and Chromium at runtime; Selenium is not required. pnpm 12.15.0
installs its dependencies.

From a checkout, install the locked dependencies:

```sh
cd ts
pnpm install --frozen-lockfile
```

Save this as `example.mjs` in `ts/` and run it with Node:

```ts
import { browser_session } from "shadowdriver";

await using session = browser_session({ headless: true });
const [browser, tab] = await session.enter();
await tab.navigate("https://example.com");
console.log(await tab.evaluate("document.title"));
await tab.close();
await browser.close();
```

```sh
pnpm run build
node example.mjs
```

`SHADOWDRIVER_CHROMIUM_BINARY` selects Chromium explicitly when discovery does
not find it. Duration options use seconds except `sleep(ms)`. The SDK exposes
browser sessions, tabs, utilities, and pooled rendering; see
[SDK behavior and parity limits](../docs/typescript.md).
