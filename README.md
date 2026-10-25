# shadowdriver

Headless Chromium automation for Rust, Python, and Node.js TypeScript callers. It drives Chromium directly through CDP; Selenium and a WebDriver server are not required.

Chromium is installed separately. Set `SHADOWDRIVER_CHROMIUM_BINARY` to its executable path when it is not found automatically.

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

## Node.js TypeScript

Install Node.js 26, pnpm 12.15.0, and Chromium. Run `make install` to install
the package dependencies and the `ig` and `grab` commands under `~/.local/bin`.
Set `PREFIX` to change the install prefix, or `BIN_DIR` to choose another
command directory. Add that directory to `PATH` if needed. The SDK is in the
`ts/` package:

```sh
make install
grab https://example.com
ig login
```

```ts
import { browser_session } from "shadowdriver";

await using session = browser_session({ headless: true });
const [browser, tab] = await session.enter();
await tab.navigate("https://example.com");
console.log(await tab.evaluate("document.title"));
await tab.close();
await browser.close();
```

Save the example as `example.mjs` in `ts/` and run it with:

```sh
pnpm --dir ts run build
node ts/example.mjs
```

See the [TypeScript user guide](ts/README.md) for SDK details.
See [rendering and capture](docs/rendering.md) for identity and capture policy.

## Python

The PyO3 package in `py/` requires Python 3.15 or newer. See the
[Python SDK guide](py/README.md) for installation and API details.

## Supported platforms

macOS and Linux only. Windows is not supported.

## Help and license

Open an issue on the [GitHub repository](https://github.com/joshuarli/shadowdriver/issues). shadowdriver is licensed under [MIT](LICENSE).
