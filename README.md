# shadowdriver

Headless Chromium automation for Python and Rust, plus a Deno TypeScript SDK. It drives Chromium directly through CDP; Selenium and a WebDriver server are not required.

Chromium is installed separately. Set `SHADOWDRIVER_CHROMIUM_BINARY` to its executable path when it is not found automatically.

## Python

Install from [PyPI](https://pypi.org/project/shadowdriver/) with Python 3.13 or newer:

```sh
python -m pip install shadowdriver
```

The published wheels support GIL-enabled CPython on macOS 11 or newer, for arm64 and x86_64.

```python
import asyncio
import shadowdriver


async def main():
    async with shadowdriver.browser_session(headless=True) as (browser, tab):
        await tab.navigate("https://example.com")
        print(await tab.evaluate("document.title"))


asyncio.run(main())
```

See the [Python API guide](py/README.md) for sessions, tabs, request events, extensions, and pooled rendering.

## Rust

Add the repository crate to a Cargo application:

```toml
[dependencies]
shadowdriver = { git = "https://github.com/joshuarli/shadowdriver" }
```

The blocking API can be used without adding an async runtime:

```rust
use std::{error::Error, time::Duration};
use shadowdriver::{
    ChromiumSessionOptions, CrawlerSession, TabOptions, default_chromium_binary,
};

fn main() -> Result<(), Box<dyn Error>> {
    let session = CrawlerSession::ensure_chromium_blocking(
        ChromiumSessionOptions::new(
            default_chromium_binary(),
            std::env::temp_dir().join("shadowdriver-profile"),
        ),
    )?;
    let tab = session.new_tab_blocking(TabOptions::default())?;
    tab.navigate_blocking("https://example.com", "complete", Duration::from_secs(20))?;
    println!("{:?}", tab.evaluate_blocking("document.title")?);
    tab.close_blocking()?;
    session.close_blocking(true);
    Ok(())
}
```

## Deno TypeScript

Install Deno 2 and pnpm 11.0.2 separately. The TypeScript SDK is source in this repository.
From a checkout, install its dependencies and import `./mod.ts` from a file in
`ts/`:

```sh
cd ts
pnpm install --frozen-lockfile
```

```ts
import { browser_session } from "./mod.ts";

await using session = browser_session({ headless: true });
const [browser, tab] = await session.enter();
await tab.navigate("https://example.com");
console.log(await tab.evaluate("document.title"));
await tab.close();
await browser.close();
```

Save the example as `example.ts` in `ts/` and run it with:

```sh
deno run --allow-run --allow-env --allow-read --allow-write --allow-net example.ts
```

See the [TypeScript user guide](ts/README.md) for SDK details.

## Help and license

Open an issue on the [GitHub repository](https://github.com/joshuarli/shadowdriver/issues). shadowdriver is licensed under [MIT](LICENSE).
