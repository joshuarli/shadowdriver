# ig-ts

- Deno bootstraps the pinned pnpm CLI and owns runtime permissions.
- pnpm owns dependencies, scripts, and the lockfile.
- Use strict TypeScript and Effect 4 for browser lifetime and fallible asynchronous boundaries.
- Shadowdriver is the generic browser SDK; Instagram selectors and policy belong here.
- Never use personal browser profiles. The default profile is isolated for ig-ts.
- Preserve SQLite compatibility, collection scope, inferred media paths, atomic saves, and global rate-limit shutdown.
- Browser snippets in src/browser_scripts run as classic scripts through Tab.evaluate.
- Do not add dependencies or run formatters, linters, tests, or stress gates without an explicit request.
- Do not commit or push unless explicitly requested.
- Read [README.md](README.md) for user commands and archive behavior.
- Find package test and check commands in [the repository testing guide](../docs/testing.md).
