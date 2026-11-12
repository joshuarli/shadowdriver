# ShadowDriver TypeScript SDK

The TypeScript SDK drives Chromium through CDP. Install Chromium and the Node.js
and pnpm versions declared in [package.json](package.json).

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
