Implement a complete migration of ShadowDriver's browser-side JavaScript from hand-written `.js` to current strict TypeScript, using:

* the latest stable TypeScript 7.x release
* `oxfmt`
* `oxlint`
* Oxlint type-aware linting via the TypeScript 7-compatible `oxlint-tsgolint`
* npm with a committed `package-lock.json`
* plain JSON configuration files only

Do not use Biome, ESLint, Prettier, esbuild, Rollup, Vite, webpack, SWC, Babel, or another bundler/transpiler.

The finished repository should have TypeScript as the sole canonical source for ShadowDriver-owned browser programs and checked-in JavaScript compiler output consumed by Rust.

Before changing code, read `AGENTS.md` and inspect the current relevant Rust and JavaScript implementation. Follow repository conventions.

## Current architecture you must preserve

ShadowDriver is a Rust Chromium automation library driven directly through CDP.

The existing `js/` directory contains independent programs injected into Chromium at different execution points:

* `js/document_start.js`
* `js/dom_settle.js`
* `js/final_readiness.js`
* `js/force_lazy.js`
* `js/pre_capture.js`
* `js/preload.js`
* `js/chromium/scroll.js`
* `js/chromium/stealth.js`

Rust currently embeds these with `include_str!`.

Relevant code is primarily in:

* `src/lib.rs`
* `src/chromium.rs`

Do not treat these files as one browser application.

They are separate CDP execution units with different runtime contracts.

In particular:

* `document_start` is installed with `Page.addScriptToEvaluateOnNewDocument`.
* `stealth` is also document-start instrumentation.
* several other snippets are sent to `Runtime.evaluate`.
* `Runtime.evaluate` is generally invoked with:

  * `awaitPromise: true`
  * `returnByValue: true`

Several snippets intentionally evaluate to a Promise. The Promise is the completion value that the Rust caller waits for.

This is a critical architectural contract.

Examples include the current implementations of:

* `dom_settle`
* `scroll`
* `preload`
* `pre_capture`
* `final_readiness`

Do not accidentally wrap these in generated code which causes their completion value to become `undefined`.

For example, changing:

```js
(async () => {
    await work();
})()
```

into:

```js
(() => {
    (async () => {
        await work();
    })();
})();
```

would be a correctness bug because the outer IIFE evaluates to `undefined`, so CDP would no longer await the actual work.

Preserving this execution behavior is more important than preserving textual output.

## Primary goals

Deliver all of the following:

1. Every ShadowDriver-owned browser program is authored in `.ts`, not `.js`.
2. TypeScript runs at a genuinely strict configuration.
3. Browser globals and ShadowDriver's injected browser state are properly typed.
4. No `any` is used as a shortcut.
5. No `@ts-ignore` or `@ts-nocheck`.
6. Oxlint runs type-aware TypeScript rules.
7. Oxfmt is the only formatter.
8. All formatter/linter configuration is plain strict JSON.
9. TypeScript emits one independent JavaScript artifact for each existing browser program.
10. Rust embeds only the generated JS.
11. Generated JS is checked into Git.
12. `cargo build` does not require Node/npm.
13. No bundler is introduced.
14. Existing rendering behavior remains intact.
15. Tests specifically protect the CDP Promise/completion-value semantics.
16. Documentation and `AGENTS.md` describe the new workflow.

## Tool versions

At implementation time, check the latest stable releases before installing them.

As of this specification, TypeScript 7 is the current stable major line. Use the latest stable 7.x release available through the normal `typescript` npm package.

Use current stable releases of:

* `typescript`
* `oxlint`
* `oxfmt`

For Oxlint's type-aware engine, use the release compatible with the installed stable TypeScript 7 compiler. Currently that is the `oxlint-tsgolint` 7.x line.

Install them as exact dev dependency versions rather than loose ranges.

For example, conceptually:

```sh
cd js
npm install --save-dev --save-exact \
    typescript@latest \
    oxlint@latest \
    oxfmt@latest \
    oxlint-tsgolint@7
```

Do not blindly copy that command if package compatibility has changed. Verify the current stable releases first.

Commit `package-lock.json`.

Do not add unnecessary npm dependencies.

In particular, do not add:

* `@types/node`
* a bundler
* a test framework
* a second formatter
* a second linter
* a task runner

The TypeScript source is browser code, not Node code.

## Desired filesystem layout

Refactor `js/` approximately to:

```text
js/
├── package.json
├── package-lock.json
├── tsconfig.json
├── .oxlintrc.json
├── .oxfmtrc.json
├── src/
│   ├── globals.d.ts
│   ├── document_start.ts
│   ├── dom_settle.ts
│   ├── final_readiness.ts
│   ├── force_lazy.ts
│   ├── pre_capture.ts
│   ├── preload.ts
│   └── chromium/
│       ├── scroll.ts
│       └── stealth.ts
└── generated/
    ├── document_start.js
    ├── dom_settle.js
    ├── final_readiness.js
    ├── force_lazy.js
    ├── pre_capture.js
    ├── preload.js
    └── chromium/
        ├── scroll.js
        └── stealth.js
```

Minor variations are acceptable if they simplify the design, but retain the fundamental separation:

```text
canonical TypeScript source
        ↓
plain tsc emission
        ↓
checked-in standalone JS snippets
        ↓
Rust include_str!
        ↓
CDP
```

`js/generated/**` must never be hand-edited.

## Do not make the browser entry files modules

This is important.

The generated snippets are evaluated as classic browser scripts / expressions through CDP. They are not ESM modules.

Do not put runtime `import` or `export` statements into browser entry points.

Also avoid even type-only imports in the entry files if TypeScript's module treatment causes emitted module markers such as:

```js
export {};
```

Such output is unsuitable for `Runtime.evaluate` and document-start classic-script execution.

Instead, put shared browser-side types in an ambient declaration file such as:

```text
js/src/globals.d.ts
```

Use interface merging / ambient declarations there.

The actual `.ts` entry files should remain classic scripts.

Configure TypeScript intentionally so a `package.json` or compiler default does not unexpectedly turn every file into a module.

Do not add `"type": "module"` merely because this is TypeScript.

## TypeScript configuration

Use a strict, explicit `js/tsconfig.json`.

It must be valid plain JSON: no comments and no trailing commas.

Use the modern TypeScript 7 configuration surface. Do not carry deprecated TS5/TS6 compatibility flags.

The intended baseline is approximately:

```json
{
  "compilerOptions": {
    "target": "ES2025",
    "module": "ESNext",
    "moduleResolution": "Bundler",
    "lib": ["ES2025", "DOM", "DOM.Iterable"],
    "types": [],
    "rootDir": "src",
    "outDir": "generated",

    "strict": true,
    "noImplicitAny": true,
    "strictNullChecks": true,
    "strictFunctionTypes": true,
    "strictBindCallApply": true,
    "strictPropertyInitialization": true,
    "noImplicitThis": true,
    "useUnknownInCatchVariables": true,

    "exactOptionalPropertyTypes": true,
    "noUncheckedIndexedAccess": true,
    "noImplicitReturns": true,
    "noFallthroughCasesInSwitch": true,
    "noUnusedLocals": true,
    "noUnusedParameters": true,
    "noPropertyAccessFromIndexSignature": true,
    "noImplicitOverride": true,
    "noUncheckedSideEffectImports": true,

    "allowUnreachableCode": false,
    "allowUnusedLabels": false,
    "forceConsistentCasingInFileNames": true,

    "verbatimModuleSyntax": true,
    "isolatedModules": true,
    "erasableSyntaxOnly": true,
    "moduleDetection": "legacy",

    "skipLibCheck": false,
    "noEmitOnError": true,
    "declaration": false,
    "sourceMap": false,
    "removeComments": false
  },
  "include": ["src/**/*.ts", "src/**/*.d.ts"]
}
```

Do not cargo-cult this verbatim if TypeScript 7 rejects, removes, or supersedes an option. Verify against the installed stable compiler.

The intent is what matters:

* maximum practical static type safety
* no implicit `any`
* no unchecked indexed access
* exact optional properties
* unused code is an error
* unreachable code is an error
* fallthrough is an error
* no skipped lib checking
* TS syntax must be erasable
* output stays simple modern JS
* entry points stay classic scripts
* no floating target such as `ESNext`

Use `ES2025` rather than `ESNext` unless there is a concrete reason not to. ShadowDriver controls a modern Chromium target, and a fixed target makes compiler upgrades deterministic.

Do not weaken a compiler rule merely to make the migration easier. Fix the code or model its types accurately.

## Strict-mode behavior

TypeScript 7 assumes modern strict JavaScript semantics.

The existing snippets historically ran as hand-authored JavaScript, so pay attention to any behavior that changes under strict execution.

Do not disable strict TypeScript checking to preserve sloppy behavior.

Instead:

1. identify the specific problematic operation,
2. make it valid modern JavaScript,
3. preserve the intended browser behavior,
4. cover it with tests.

Browser monkeypatching is inherently unusual, but that is not a reason to abandon static typing.

## Browser global typings

Create a focused ambient declaration layer for ShadowDriver's browser instrumentation.

The existing JS establishes shared state through properties such as:

```text
window.__grabDocumentStart
window.__grabReadinessState
window.__grabClosedShadowRoots
window.__grabOriginalAttachShadow
window.__grabTemporaryMutations
window.__grabForceObservers
window._grabGBCR
window._grabImage
window._grabCanvases
window._grabSheetText
window._grabBlockStorage
```

Inspect the full implementation and enumerate the actual shared contract rather than relying only on this list.

Define real interfaces/types for these objects.

For example, introduce a strongly typed readiness-state interface covering the state shared across:

* document-start instrumentation
* lazy-load forcing
* scrolling
* pre-capture fixups
* final readiness

Model collections accurately:

* `Set<T>`
* arrays
* numeric counters
* optional values
* callback sets
* observer collections
* DOM nodes
* shadow roots
* style-sheet records
* whatever the code genuinely contains

Do not define a catch-all shape such as:

```ts
interface ReadinessState {
    [key: string]: any;
}
```

Do not replace `any` with `unknown` and immediately cast it away everywhere.

Use `unknown` at genuinely untrusted boundaries and narrow it.

Augment `Window` and other browser interfaces only where ShadowDriver actually installs additional fields.

Keep the ambient type surface small and understandable.

## `any` and type-system escape hatches

The migration should contain no explicit `any` unless there is an extraordinarily compelling browser API boundary that cannot be represented otherwise.

The expected result is zero `any`.

Prefer:

* exact structural interfaces
* generics
* `unknown` plus narrowing
* `Parameters<T>`
* `ReturnType<T>`
* `typeof`
* typed property descriptors
* narrow helper abstractions around monkeypatching

over:

* `any`
* massive union casts
* repeated `as unknown as Whatever`
* `@ts-ignore`
* `@ts-nocheck`

Avoid non-null assertions where ordinary control-flow narrowing can prove the condition.

A narrow type assertion is acceptable when bridging a deliberate runtime monkeypatch and the DOM library cannot express the altered shape, but make the assertion local and justified.

Do not create a generic "unsafe cast" helper that merely hides unsoundness.

## Monkeypatching browser APIs

A significant amount of this code deliberately patches browser APIs.

Examples include:

* `Object.defineProperty`
* viewport properties
* `IntersectionObserver`
* `MutationObserver`
* `Image`
* storage APIs
* canvas behavior
* shadow DOM behavior
* potentially navigator/chrome APIs
* prototype methods

Handle these carefully.

Do not loosen global browser interfaces merely to make assignments compile.

Where possible, patch through typed property descriptors or small helpers whose generic type parameters preserve the original callable signature.

If a function wraps a native method, preserve:

* argument tuple
* `this` type
* return type

For example, favor a generic wrapper shaped around:

```ts
type Method = (this: SomeType, ...args: SomeArgs) => SomeReturn;
```

rather than:

```ts
(...args: any[]) => any
```

Do not overengineer a generic monkeypatch framework if a few local strongly typed wrappers are clearer.

## Oxlint

Use:

```text
js/.oxlintrc.json
```

It must be plain strict JSON.

Include the local schema:

```json
"$schema": "./node_modules/oxlint/configuration_schema.json"
```

Enable browser globals.

Explicitly enable the built-in plugins used by the project rather than depending invisibly on defaults. A good baseline is:

```json
"plugins": ["eslint", "typescript", "unicorn", "oxc"]
```

Enable type-aware linting at the root:

```json
"options": {
  "typeAware": true,
  "typeCheck": true,
  "denyWarnings": true,
  "reportUnusedDisableDirectives": "error"
}
```

Use strict stable lint categories.

A good baseline is:

```json
"categories": {
  "correctness": "error",
  "suspicious": "error",
  "pedantic": "error",
  "perf": "error",
  "style": "error",
  "restriction": "off",
  "nursery": "off"
}
```

Do not blanket-enable `restriction`: many restriction rules encode arbitrary project policy rather than correctness.

Instead explicitly enable useful restrictions, including at minimum:

```text
typescript/no-explicit-any
```

Also ensure the type-aware safety rules relevant to this project are enabled, including the current equivalents of:

```text
typescript/no-floating-promises
typescript/no-misused-promises
typescript/no-unsafe-argument
typescript/no-unsafe-assignment
typescript/no-unsafe-call
typescript/no-unsafe-member-access
typescript/no-unsafe-return
typescript/no-unnecessary-type-assertion
```

Do not assume category membership without checking the installed Oxlint version. Use `oxlint --rules` / documentation if necessary.

Everything intentionally enabled should be an error, not a warning.

No warnings should remain in a successful lint run.

### Important exception: Promise-valued CDP entry expressions

Several files intentionally end in an async IIFE whose Promise is consumed externally by CDP's:

```text
Runtime.evaluate(awaitPromise=true)
```

A generic `no-floating-promises` rule does not know about that external consumer and may flag these entry expressions.

Do not "fix" this by adding `void`:

```ts
void (async () => { ... })();
```

That would change the script's completion value to `undefined` and break ShadowDriver's awaiting semantics.

Instead, use the narrowest Oxlint configuration necessary for exactly the affected entry-point files.

For example, a file override may configure `typescript/no-floating-promises` with `ignoreIIFE: true` only for the known CDP expression entry points.

Do not disable the rule globally.

Add a short explanatory comment in the JSON is not possible because the user explicitly wants plain JSON. Therefore explain this exception in `AGENTS.md`.

Do not use JSONC.

## Oxfmt

Use:

```text
js/.oxfmtrc.json
```

It must be plain strict JSON.

Include:

```json
"$schema": "./node_modules/oxfmt/configuration_schema.json"
```

Prefer Oxfmt's modern defaults rather than a large formatting policy.

Keep the config small.

Explicitly ensure:

* LF endings
* semicolons
* deterministic formatting
* generated output is ignored
* `node_modules` is ignored
* `package-lock.json` is not gratuitously reformatted

Use approximately a 100-column print width unless the repository provides a stronger convention.

Do not run Oxfmt over `js/generated/**`. Generated JS should be exactly TypeScript's emitted artifact, not a second transformed representation.

Do not lint generated JS either.

## package.json

Create a small private package under `js/`.

Do not turn it into a publishable npm package.

Use npm scripts along these lines:

```json
{
  "private": true,
  "scripts": {
    "format": "oxfmt .",
    "format:check": "oxfmt --check .",
    "lint": "oxlint src",
    "typecheck": "tsc --noEmit -p tsconfig.json",
    "build": "rm -rf generated && tsc -p tsconfig.json",
    "check": "npm run format:check && npm run lint && npm run typecheck"
  }
}
```

Adapt as needed, but preserve the separation:

* `format` mutates canonical source/config
* `format:check` is non-mutating
* `lint` is type-aware
* `typecheck` invokes the canonical compiler directly
* `build` emits generated JS
* `check` does not silently rewrite source

Although Oxlint's `typeCheck` mode also reports TypeScript compiler diagnostics, retain the explicit `tsc --noEmit` command. This repository uses `tsc` as the emitter, so a direct compiler validation target is valuable and unambiguous.

Do not add `tsx`, `ts-node`, or a package script framework.

## No bundling

Do not bundle these files.

There should remain exactly one browser-executable generated artifact corresponding to each current script.

Do not introduce shared runtime modules that require ESM loading.

Do not code-split.

Do not concatenate all browser scripts.

Do not add esbuild merely to erase TypeScript.

`tsc` is sufficient here because these entry points should remain independent self-contained scripts.

Shared **types** can live in ambient declarations.

If, during migration, you discover duplicated runtime helpers, leave small duplication in place rather than changing this architecture. Runtime code sharing/bundling can be evaluated separately in a future change.

## TypeScript source shape and completion-value contracts

Preserve the natural shape of every current script.

For scripts whose return value does not matter, a synchronous IIFE remains fine.

For scripts whose Promise is consumed by CDP, the final expression in generated JavaScript must itself evaluate to that Promise.

Prefer:

```ts
(async () => {
    await doWork();
})()
```

over an unnecessary Promise constructor.

In particular, the existing Chromium scroll script currently uses an async Promise executor pattern similar to:

```js
new Promise(async (resolve) => {
    ...
})
```

That pattern is undesirable and likely to trigger strict linting.

Refactor it to a straightforward async IIFE while preserving its externally observed completion value:

```ts
(async () => {
    ...
    return true;
})()
```

The generated JS must still evaluate to a Promise which resolves only after the scrolling work is finished.

Apply the same reasoning to every async snippet.

## Special handling for `dom_settle`

The current `js/dom_settle.js` is not ordinary standalone JavaScript. It is also a Rust `format!` template containing:

```text
{STABILITY}
{MAX}
```

and doubled JS braces to escape Rust formatting.

Eliminate this hybrid source format.

TypeScript should contain normal valid TypeScript with real typed numeric parameters.

A clean approach is:

```ts
const __shadowdriverDomSettle = (
    stabilityMs: number,
    maxMs: number,
): Promise<void> => {
    return new Promise<void>((resolve) => {
        ...
    });
};
```

Compile that normally to `generated/dom_settle.js`.

Then change Rust's `dom_settle_js(stability_ms, max_ms)` to construct one isolated evaluation expression by wrapping the generated implementation and calling it with the numeric values.

Conceptually:

```rust
fn dom_settle_js(stability_ms: u64, max_ms: u64) -> String {
    format!(
        "(() => {{\n{}\nreturn __shadowdriverDomSettle({}, {});\n}})()",
        include_str!("../js/generated/dom_settle.js"),
        stability_ms,
        max_ms,
    )
}
```

Adapt names/style to the repository.

Important properties:

* the compiled implementation is ordinary valid JS
* Rust no longer parses JavaScript braces through `format!`
* dynamic inputs stay dynamic
* the helper does not leak into page global state
* the resulting CDP expression evaluates to the Promise
* `awaitPromise: true` still waits for DOM settling

Add a test for this.

## Rust include changes

Change every Rust embedding location to consume `js/generated/**`.

Examples conceptually become:

```rust
include_str!("../js/generated/force_lazy.js")
```

and:

```rust
include_str!("../js/generated/chromium/stealth.js")
```

Find every browser script embed. Do not rely only on the obvious functions in `src/lib.rs`.

The current implementation includes browser scripts in both `src/lib.rs` and `src/chromium.rs`.

After migration, there should be no `include_str!` pointing at canonical `.ts` source.

Rust should embed only generated JS.

## Provenance

ShadowDriver hashes embedded browser components as part of capture provenance.

The TypeScript migration will naturally alter the exact JS bytes and therefore component hashes.

That is expected.

Do not attempt to preserve old hashes by mangling emitted output.

What must remain stable is behavior and provenance correctness: the hash must identify the exact new code actually executed.

Update tests if they incorrectly assume the old source bytes while preserving all meaningful provenance invariants.

## Generated artifacts

Commit all eight generated JS files.

They are release/build inputs for Rust.

This is intentional.

A user cloning ShadowDriver must still be able to run:

```sh
cargo build
```

without:

* Node
* npm
* TypeScript
* Oxlint
* Oxfmt

Node tooling is required only when modifying the browser-side TypeScript.

Add a header to generated output only if it can be done deterministically without a separate postprocessor. Do not add a custom build transformer just for a "generated file" banner.

Instead, document in `AGENTS.md` that `js/generated/**` is compiler output and must not be edited manually.

## Build determinism

Run a clean TypeScript build twice and verify generated output is byte-identical.

Do not embed timestamps, paths, hashes of the working directory, or other nondeterministic data.

The emitted file set must be exactly expected; deleting/renaming a source should not leave stale generated files behind.

The build command should therefore clean `generated/` before emitting.

## Makefile integration

Extend the current root `Makefile`.

Preserve the existing Rust/Python behavior.

Add convenient JS targets such as:

```text
js-format
js-check
js-build
```

and integrate browser-source validation into the normal lint workflow.

A sensible direction is:

```make
js-format:
	npm --prefix js run format

js-check:
	npm --prefix js run check

js-build:
	npm --prefix js run build
```

Then have `lint` format/fix the canonical JS/TS source consistently with the repository's existing mutating lint workflow and run the strict checks.

Do not make ordinary `cargo build` shell out to npm.

Do not add a Rust `build.rs` which invokes TypeScript.

Do not make `make test` require Node solely to use already generated scripts unless there is a compelling existing workflow reason.

## Git ignore

Ignore:

```text
js/node_modules/
```

Do not ignore:

```text
js/generated/
js/package-lock.json
```

Do not leave compiler scratch directories behind.

## Testing strategy

This migration needs behavioral tests, not merely `tsc` success.

At minimum cover the following contracts.

### 1. Every generated artifact is valid Chromium JavaScript

Exercise all generated snippets through the appropriate existing ShadowDriver path against a controlled local page.

Do not add a general-purpose JavaScript runtime dependency just for syntax tests if Chromium integration already provides the true runtime environment.

### 2. Promise completion is actually awaited

This is critical.

Add tests capable of distinguishing:

```text
script dispatched
```

from:

```text
script's asynchronous work actually completed
```

At minimum protect:

* scroll
* preload
* pre-capture
* final-readiness
* DOM settle

The test should fail if someone later wraps a Promise-valued entry point in an outer function that returns `undefined`.

Use observable state or timing/event ordering, not a brittle string inspection of generated code.

### 3. DOM settle parameters

Verify the Rust-generated `dom_settle_js(stability_ms, max_ms)`:

* contains no old `{STABILITY}` / `{MAX}` placeholders
* evaluates successfully
* does not leak its implementation helper into normal page global state
* returns a Promise to CDP
* respects its requested settling behavior

### 4. Document-start instrumentation

Verify the TypeScript-generated document-start program still runs early enough to establish its instrumentation before ordinary page execution where that matters.

### 5. Shared readiness state

Exercise enough of the pipeline to ensure that:

```text
document_start
→ force_lazy / scroll
→ preload
→ pre_capture
→ final_readiness
```

still interoperates through the typed shared state.

### 6. Stealth instrumentation

Existing stealth tests or smoke coverage must continue to pass after the TS emission and strict-mode changes.

Do not weaken stealth behavior solely to satisfy typings.

### 7. Normal rendering

Run existing Rust integration tests and Python tests.

At the end run at minimum:

```sh
npm --prefix js ci
npm --prefix js run check
npm --prefix js run build
cargo fmt --all --check
cargo clippy --all-targets --all-features -- --deny warnings
cargo test
uv --directory py run ruff check
uv --directory py run ty check
uv --directory py run pytest
```

Also run the repository's normal `make lint` / `make test` workflows after updating them.

If Chromium-dependent ignored tests are relevant and runnable in the environment, run the targeted ones required to validate these browser execution contracts.

## Oxlint cleanup requirements

Do not "win" by suppressing the linter.

The finished TypeScript should have very few, ideally zero, `oxlint-disable` directives.

Every remaining disable must be:

* narrow
* attached to the exact statement
* required because Oxlint cannot model a genuine browser/CDP boundary
* explained with a nearby comment

Unused disable directives must fail lint.

Do not globally turn off a strong rule because two lines need special handling.

Do not enable experimental `nursery` rules solely to claim a higher lint count. Stable high-signal strictness is preferable.

## Formatting

Run Oxfmt on canonical TypeScript and JSON config.

Do not manually fight formatter output.

Do not format generated JavaScript after `tsc`.

The generated JS should be an exact compiler product.

## Migration methodology

Do this as a real migration, not a mechanical rename.

Suggested order:

1. Inspect every current JS file and every Rust injection site.
2. Write down the runtime contract of each entry point:

   * document-start script
   * synchronous evaluate expression
   * Promise-valued evaluate expression
   * parameterized evaluate expression
3. Add `js/package.json`, lockfile, TypeScript config, Oxlint config, and Oxfmt config.
4. Establish ambient browser/shared-state types.
5. Migrate one script at a time.
6. Get each script individually type-clean.
7. Refactor obviously unsafe JS idioms exposed by strict TypeScript:

   * async Promise executors
   * untyped monkeypatch callbacks
   * unchecked nullable DOM lookups
   * accidental implicit coercions
   * unsafe arbitrary property access
8. Keep intentional browser quirks intact.
9. Compile all TS to `generated/`.
10. Change Rust `include_str!` paths.
11. Replace the Rust-template form of DOM settle.
12. Add/strengthen behavioral tests.
13. Run strict Oxfmt/Oxlint/TypeScript checks.
14. Run full Rust and Python validation.
15. Update `AGENTS.md`.
16. Review the final diff specifically for semantic changes.

Do not do a giant automatic `.js → .ts` rename followed by broad casts.

## Refactoring boundaries

This task is allowed to clean up browser-side code where strict typing exposes poor structure.

Good refactors include:

* replacing async Promise executors with async functions/IIFEs
* naming non-trivial shared state types
* extracting a tiny typed helper for repeated property patching
* replacing deprecated `__defineGetter__` use with `Object.defineProperty` where behavior is equivalent
* using `catch {}` where the caught error is deliberately ignored
* replacing sloppy truthiness with explicit nullable handling where appropriate

Avoid unrelated architectural changes.

Do not:

* redesign the rendering pipeline
* alter network policy
* change readiness policy
* redesign the public Rust API
* add another browser backend
* bundle scripts
* create a JavaScript framework
* move browser behavior into Node
* introduce site-specific logic

## Comments

Preserve the repository convention:

* comments explain why, not what
* no banner/separator comments
* retain existing useful provenance/workaround comments
* do not delete comments merely because Oxfmt reflows code

Type declarations should make obvious mechanics self-documenting.

## Documentation

Update `AGENTS.md` so future coding agents know:

* browser-side canonical source is `js/src/**/*.ts`
* `js/generated/**/*.js` is generated and committed
* never hand-edit generated JS
* run `npm --prefix js run build` after changing TS
* run `npm --prefix js run check`
* `cargo build` intentionally has no Node dependency
* browser entry files must stay non-module classic scripts
* no bundler is used
* several entries intentionally return a Promise as the top-level completion value because CDP awaits it
* wrapping these entries carelessly is a correctness bug
* `dom_settle` has a special Rust invocation wrapper for dynamic timing arguments
* Oxlint's narrow Promise-IIFE exception exists specifically because CDP is the external Promise consumer

If other build documentation references `js/*.js` as canonical source, update it too.

## Definition of done

The work is complete only when all of these are true:

* [ ] No canonical hand-authored `.js` remains under the old `js/` locations.
* [ ] All eight browser programs have canonical TypeScript sources.
* [ ] `js/generated/` contains the corresponding eight generated JS artifacts.
* [ ] Generated JS is committed.
* [ ] Rust embeds generated JS exclusively.
* [ ] No bundler exists in the dependency graph.
* [ ] No ESLint, Prettier, or Biome exists in the dependency graph.
* [ ] `.oxlintrc.json` is plain JSON.
* [ ] `.oxfmtrc.json` is plain JSON.
* [ ] `tsconfig.json` is plain JSON.
* [ ] TypeScript 7 strict checking passes.
* [ ] `exactOptionalPropertyTypes` passes.
* [ ] `noUncheckedIndexedAccess` passes.
* [ ] unused locals/parameters checks pass.
* [ ] Oxlint type-aware linting passes with zero warnings.
* [ ] Oxfmt check passes.
* [ ] There is no explicit `any`.
* [ ] There is no `@ts-ignore`.
* [ ] There is no `@ts-nocheck`.
* [ ] Remaining type assertions are narrow and justified.
* [ ] Promise-valued CDP entry points still return their Promise as the top-level completion value.
* [ ] `dom_settle` no longer uses a Rust-format-template JS file.
* [ ] document-start behavior still works.
* [ ] lazy loading / scrolling still works.
* [ ] preloading still works.
* [ ] pre-capture fixups still work.
* [ ] final-readiness still works.
* [ ] stealth behavior still works.
* [ ] provenance continues to hash the actual generated browser components.
* [ ] clean TS builds are deterministic.
* [ ] `cargo build` succeeds without requiring npm during the build.
* [ ] Rust tests pass.
* [ ] Python tests pass.
* [ ] `AGENTS.md` describes the new architecture.
* [ ] no unrelated refactor is mixed into the change.

## Final review

Before declaring completion, inspect the emitted JavaScript directly.

For each generated file answer:

1. Is it a classic script and not an ES module?
2. Did TypeScript emit an unexpected `export {}`?
3. Did it emit an import?
4. Did it inject a wrapper that alters the completion value?
5. For Promise-valued entries, is the Promise still the final evaluated expression?
6. Are there unexpected downlevel helpers?
7. Are browser globals being written exactly as before?
8. Did strict-mode semantics alter any monkeypatch?
9. Is the output deterministic?
10. Is this exact artifact what Rust embeds and provenance hashes?

Then run the complete validation suite.

Do not stop at "TypeScript compiles." The success criterion is:

**strictly typed canonical source, minimal Oxc tooling, generated standalone browser programs, and behaviorally identical CDP execution semantics.**
