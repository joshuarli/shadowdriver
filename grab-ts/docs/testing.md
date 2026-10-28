# Testing

Run these commands from the repository root:

```sh
pnpm --dir grab-ts run typecheck
pnpm --dir grab-ts run test
pnpm --dir grab-ts run test:browser
```

`typecheck` checks the TypeScript project. `test` builds the CLI and runs the
Vitest Node suite, excluding `tests/browser/`. `test:browser` runs the CLI
against a local site in Chromium. Set
`SHADOWDRIVER_CHROMIUM_BINARY` if the SDK cannot find the browser.

Run lint, test, and stress gates only when explicitly requested.

URL and robots contract cases live in `tests/fixtures/`; the fixture README
describes which test files consume them.
