# shadowdriver

Headless Chromium automation for Rust and Python callers. It drives Chromium directly through CDP; Selenium and a WebDriver server are not required.

## Browser backends

Sessions run in a bctl session by default: Hydrogen, the appliance Chromium, in a Reactor VM on macOS and Linux. Install bctl with `make setup`. The SDK starts a session with a fresh profile, allows `127.0.0.1/32` so pages can reach local servers, and stops and removes the session when the browser closes.

Native Chromium on the host stays fully supported. It is used when you supply a binary, set `SHADOWDRIVER_CHROMIUM_BINARY`, or select it explicitly, which needs no binary path and keeps native discovery:

- Rust: `ChromiumSessionOptions::native()`, or `backend: Some(BrowserBackend::Native)` in `ChromiumBackendOptions`.
- Python: `backend="native"` on `ensure_browser` and `browser_session`, or on `ChromiumBackendOptions`.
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

## Python application

`grab` is the Python application in `grab/`. It requires Python 3.15 or newer,
`uv`, and bctl. Installing from this checkout also builds the Rust extension;
use the Rust, Node.js, and pnpm versions in the
[development guide](docs/development.md). Run `make install` to install
dependencies and place the `grab` command under `~/.local/bin`. Set `PREFIX` to change the install prefix, or
`BIN_DIR` to choose another command directory. Add that directory to `PATH`
if needed.

```sh
make install
grab https://example.com
```

See [Grab](grab/README.md) for application details.
See the [Python SDK guide](py/README.md) for the `py/` API.

## Embedded browser programs

The `ts/` package holds only the browser-side TypeScript programs that the Rust
driver compiles and embeds. It is not a Node SDK. Build and check them with
`make ts-browser-build` and `make ts-check`. See
[rendering and capture](docs/rendering.md) for identity and capture policy.

## Supported platforms

macOS and Linux only. Windows is not supported.

## Help and license

Open an issue on the [GitHub repository](https://github.com/joshuarli/shadowdriver/issues). shadowdriver is licensed under [MIT](LICENSE).

Run `make setup` to provision the pinned Rust toolchain locally when needed and
install the pinned bctl release. See the
[development guide](docs/development.md#root-runtime-setup) for prerequisites
and supported platforms.

## Evaluate a page from XSH

Build the native example with `cargo build --locked --example evaluate`.
With XSH 5490e600 and local Chromium, run the following from this checkout.
Set `SHADOWDRIVER_CHROMIUM_BINARY` to select the browser executable.

```sh
mkdir -p .work/tmp
printf '%s\n' '({title: document.title, url: location.href})' >.work/tmp/page.js
TMPDIR="$PWD/.work/tmp" xsh examples/evaluate.xsh -- target/debug/examples/evaluate about:blank .work/tmp/page.js
```

The caller supplies a trusted JavaScript expression. The example writes its JSON
result to stdout and closes the browser. XSH owns a fresh temporary profile for
each invocation. This example opts into native Chromium so it can open local files.

## Drive one tab from another process

`shadowdriver-tab CONTROL ORIGIN` attaches to an existing trusted CDP endpoint,
opens one hidden tab and reads one JSON command per line from stdin. It writes
one line when the tab is ready and one per command, either
`{"ok":true,"value":...}` or `{"ok":false,"error":"...","timed_out":false}`. Wait for each reply
before sending the next command. Close stdin to cancel the running command and
close the tab.

```sh
cargo install --locked --path . --bin shadowdriver-tab
shadowdriver-tab http://127.0.0.1:9222 https://example.com
```

Pass `-` as CONTROL to send the endpoint as the first input line, which keeps a
secret endpoint out of the process list. Bad arguments exit 2 and a failed attach
exits 1, each with a message on stderr.

| Command | Effect |
| --- | --- |
| `{"op":"navigate","url":U,"paths":[...],"headers":[...]}` | Opens `U` and returns the final URL. Requests and responses are recorded when their path ends with one of `paths`. A request is held only when it carries every named header. |
| `{"op":"evaluate","function":F,"path":P}` | Waits for a held request for `P`, then calls the trusted JavaScript function `F` with it as `{url, headers}`. Without `path`, calls `F` with `null`. Returns its awaited JSON result. |
| `{"op":"response","path":P,"headers":[...]}` | Waits for the next response for `P` and returns its `url`, `status`, `body` and the named headers it carries. With `"request_body":true` it also returns the text body of the request, or `null`; that body can hold secrets. |
| `{"op":"show","url":U}` | Opens `U` in a visible tab in front of the user, for something only a person can do, such as a sign-in or a bot check. The driver does not attach to that tab. It shares the profile, so the hidden tab sees the result. |
| `{"op":"hide"}` | Closes the tab that `show` opened. Closing stdin does the same. |

Every command accepts `timeout_ms`, which defaults to 30000. Held header values
stay in the driver and the page; they reach stdout only if the function returns
them. `evaluate` refuses to run once the tab has left `ORIGIN`. A response body
is limited to 16 MiB of UTF-8 and an output line to 40 MiB.
