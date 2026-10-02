# TypeScript SDK

The TypeScript SDK lives in `ts/` and runs on Deno. It talks to Chromium
directly through CDP and does not load the private `shadowdriver._native`
Python extension. Chromium is the only browser backend.

## Public API

Import the public surface from `ts/mod.ts`. It mirrors the Python API names for
browser startup, sessions, tabs, pooled rendering, errors, policies, capture
results, provenance, and browser statistics. I/O operations return
`Promise` values, including when Effect 4 is used internally to own browser,
tab, and request lifetimes.

The API surface and result shapes match the Python package. Readiness signals,
browser-generation provenance, and telemetry are implemented directly in
TypeScript and currently provide a smaller evidence set than the Rust driver.
Applications that depend on a particular diagnostic field should check that
field's runtime behavior before switching SDKs.

## Runtime and validation

The SDK uses Deno process, filesystem, environment, network, and WebSocket
APIs. Browser launch needs process, filesystem, and local network permissions;
uBlock Origin setup also needs outbound network access. The `ts/deno.json`
import map pins Effect 4 and compiler tooling in `ts/deno.lock`.

Run the strict Deno and TypeScript 7 checks from the package directory:

```sh
cd ts
deno install
deno task typecheck
```

CI runs `deno ci` before typechecking to install only from the committed lock.

The committed browser scripts in `js/generated/` remain generated from
`js/src/` and are embedded by the Rust library. The TypeScript SDK uses its own
CDP implementation and does not depend on those generated capture programs.
