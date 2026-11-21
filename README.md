# shadowdriver

Headless Chromium automation for Rust, Python, and Node.js TypeScript callers. It drives Chromium directly through CDP; Selenium and a WebDriver server are not required.

## Browser backends

Sessions run in a bctl session by default: Hydrogen, the appliance Chromium, in a Reactor VM on macOS and Linux. Install bctl with `make setup`. The SDK starts a session with a fresh profile, allows `127.0.0.1/32` so pages can reach local servers, and stops and removes the session when the browser closes.

Native Chromium on the host stays fully supported. It is used when you supply a binary, set `SHADOWDRIVER_CHROMIUM_BINARY`, or select it explicitly, which needs no binary path and keeps native discovery:

- Rust: `ChromiumSessionOptions::native()`, or `backend: Some(BrowserBackend::Native)` in `ChromiumBackendOptions`.
- Python: `backend="native"` on `ensure_browser` and `browser_session`, or on `ChromiumBackendOptions`.
- TypeScript: `backend: "native"` in `Browser.connect` options or `ChromiumBackendOptions`.
- Grab: `--binary PATH` or `SHADOWDRIVER_CHROMIUM_BINARY`.

An explicit control URL attaches to an existing browser and never starts a session. Options bctl cannot serve fail before any session starts, naming the option; they are listed in [architecture](docs/architecture.md#browser-backends). Existing code that relied on automatic native discovery must now set `backend="native"` or `SHADOWDRIVER_CHROMIUM_BINARY`.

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
    ChromiumSessionOptions, CrawlerSession, TabOptions,
};

fn main() -> Result<(), Box<dyn Error>> {
    let session = CrawlerSession::ensure_chromium_blocking(
        ChromiumSessionOptions::default(),
    )?;
    let tab = session.new_tab_blocking(TabOptions::default())?;
    tab.navigate_blocking("https://example.com", "complete", Duration::from_secs(20))?;
    println!("{:?}", tab.evaluate_blocking("document.title")?);
    tab.close_blocking()?;
    session.close_blocking(true);
    Ok(())
}
```

## Python applications (default)

The default `grab` and `ig` commands are the Python applications in `grab/`
and `ig/`. They require Python 3.15 or newer, `uv`, and bctl. Installing
from this checkout also builds the Rust extension and installs the TypeScript
prototypes; use the Rust, Node.js, and pnpm versions in the
[development guide](docs/development.md). Run `make install` to install
dependencies and place the `grab`, `ig`,
`grab-ts`, and `ig-ts` commands under `~/.local/bin` (`-ts` are the
TypeScript prototypes). Set `PREFIX` to change the install prefix, or
`BIN_DIR` to choose another command directory. Add that directory to `PATH`
if needed.

```sh
make install
grab https://example.com
ig login
```

See [Grab](grab/README.md) and [IG](ig/README.md) for application details.
See the [Python SDK guide](py/README.md) for the `py/` API.

## Node.js TypeScript

The `ts/` package is the TypeScript SDK. `grab-ts/` and `ig-ts/` are
explicit prototypes; prefer the Python commands above.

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
pnpm --dir ts install --frozen-lockfile
pnpm --dir ts run build
node ts/example.mjs
```

See the [TypeScript user guide](ts/README.md) for SDK details.
See [rendering and capture](docs/rendering.md) for identity and capture policy.

## Supported platforms

macOS and Linux only. Windows is not supported.

## Help and license

Open an issue on the [GitHub repository](https://github.com/joshuarli/shadowdriver/issues). shadowdriver is licensed under [MIT](LICENSE).

For the focused root Python runtime, install uv and run `make setup`, then use
`uv run ig login` from this directory. Setup provisions the pinned Rust toolchain
locally when needed and installs the pinned bctl release. See the
[development guide](docs/development.md#root-runtime-setup) for prerequisites,
supported platforms, and persistent profile storage.
