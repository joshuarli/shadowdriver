# Testing

Run these commands from the repository root:

```sh
pnpm run typecheck
pnpm run test
pnpm run test:browser
```

`typecheck` checks the Deno entrypoint and test graphs, then runs TypeScript's
project check. `test` runs the Deno suite while excluding `tests/browser/`.
`test:browser` runs the CLI against a local site in Chromium. Set
`SHADOWDRIVER_CHROMIUM_BINARY` if the SDK cannot find the browser.

Run lint, test, and stress gates only when explicitly requested.

URL and robots contract cases live in `tests/fixtures/`; the fixture README
describes which test files consume them.
