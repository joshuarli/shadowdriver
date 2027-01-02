# CDP protocol generation

The Rust bindings in `crates/shadowdriver-cdp-protocol/src/generated/` are
emitted by `shadowdriver-cdp-codegen` from the pinned snapshots in
`crates/shadowdriver-cdp-codegen/protocol/`. Do not edit the generated Rust
files by hand: `cargo run -p shadowdriver-cdp-codegen -- check` detects drift,
and `crates/shadowdriver-cdp-codegen/tests/checked_in_bindings.rs` checks them
in CI.

## Provenance

| | |
| --- | --- |
| Protocol source | [ChromeDevTools/devtools-protocol](https://github.com/ChromeDevTools/devtools-protocol) |
| Protocol revision | `f8bae521a2574e3e414b4268d2b9be2b2a633ecf` (immutable commit) |
| Protocol version | 1.3 (`CDP_VERSION`) |
| Snapshot digests | `crates/shadowdriver-cdp-codegen/protocol/SHA256SUMS` |
| Generator | `crates/shadowdriver-cdp-codegen` (workspace-local, `publish = false`) |
| Generator origin | `cdpkit_codegen` from [yie1d/cdpkit-rs](https://github.com/yie1d/cdpkit-rs), tag `v0.7.2`, commit `4515e3f6fd235c6765bfbd8885516691d78b744c` |
| Generator license | MIT OR Apache-2.0 (see `crates/shadowdriver-cdp-codegen/LICENSE-*`) |

## What was adopted, and what was changed

Adopted from `cdpkit_codegen` unchanged: `crates/shadowdriver-cdp-codegen/src/parser.rs`,
`crates/shadowdriver-cdp-codegen/src/semantic.rs`,
`crates/shadowdriver-cdp-codegen/src/ident.rs`, the protocol fixtures and
golden corpora, and the identifier and semantic test suites. Those files
determine wire names, Rust identifiers, open-versus-closed enums, and inline
type naming; keeping them byte-identical keeps the generated surface
reviewable against upstream.

Changed for Shadowdriver:

- **Runtime neutrality.** The generator's network and async coupling was
  removed: `reqwest` and `tokio` are gone from its dependency list, so the
  generator is not in any runtime dependency closure. Snapshot refresh
  (`update <commit>`) shells out to the system `curl` with an argument-safe,
  HTTPS-only, time-bounded invocation in
  `crates/shadowdriver-cdp-codegen/src/fetch.rs`.
- **No external formatter.** `crates/shadowdriver-cdp-codegen/src/output.rs`
  does not invoke `rustfmt` or `rustup`.
  The emitter produces final formatting directly and rejects carriage returns,
  so publication is deterministic and requires no toolchain beyond `rustc`.
- **Multi-file emission.** `crates/shadowdriver-cdp-codegen/src/generator.rs`
  splits each domain into `<domain>.rs` and writes a `mod.rs` module root with
  provenance constants.
  Each domain file is the body of the upstream `pub mod <domain> { ... }`
  block de-indented by one level, so `use super::*` / `use super::super::*`
  resolve exactly as in the upstream single-file layout.
- **Shadowdriver's typed boundary.** Generated code refers to
  `crate::Method`, `crate::Event`, `crate::Sender`, `crate::EventStream`, and
  `crate::CdpError` from `shadowdriver-cdp-protocol`, not to cdpkit's runtime.
  Commands gain `impl Method { type Response; const METHOD; fn validate }`,
  events gain `impl Event` plus a `subscribe` helper, and every `*Id` /
  `*Identifier` schema type becomes a `#[deser(transparent)]` newtype with
  `Display`, `FromStr`, `AsRef<str>`, and `From` conversions.
- **Transactional publication.**
  `crates/shadowdriver-cdp-codegen/src/update.rs` stages the protocol snapshots
  and every generated file in a single transaction (lock, staging, backup,
  rollback, recovery-artifact detection) and prunes stale `.rs` files only
  after a fully successful commit.

## Regenerating

```console
# Offline: re-emit from the pinned snapshot. Never downloads.
cargo run -p shadowdriver-cdp-codegen -- generate

# Verify the committed tree without writing to it.
cargo run -p shadowdriver-cdp-codegen -- check

# Maintainer-only: publish snapshots and bindings from a new upstream commit.
cargo run -p shadowdriver-cdp-codegen -- update <immutable-commit>
```

After `update`, set `PROTOCOL_REVISION` in
`crates/shadowdriver-cdp-codegen/src/snapshot.rs` and this guide's provenance
revision to the new immutable commit. Re-record and verify snapshot digests:

```console
cd crates/shadowdriver-cdp-codegen/protocol
shasum -a 256 browser_protocol.json js_protocol.json > SHA256SUMS
shasum -a 256 -c SHA256SUMS
```

From the repository root, regenerate again after editing the revision constant
so the emitted Rust provenance matches the new snapshots, then check the output:

```console
cargo run -p shadowdriver-cdp-codegen -- generate
cargo run -p shadowdriver-cdp-codegen -- check
```

## XSH bindings

`tools/cdp.xsh` writes `xsh/cdp.xsh` from the same snapshots, for the calls
listed in `tools/cdp-calls.json`. To use another command or event, add its name
there and run:

```console
sh tools/xsh tools/cdp.xsh -- build
```

`make cdp-xsh-check`, which `make test` includes, fails when the file is stale
and runs the tests in `xsh/`. `xsh/tests/fixtures/messages.json` holds
messages that both languages must read and write the same way.

- A command is a function with named, optional arguments. It returns the method
  name and the parameters, without those left unset.
- A result or event has a record type and a reader. Use the reader: Chromium
  writes whole numbers as integers, which XSH does not accept as `Float`.
- Identifiers and enums are plain strings. XSH has no recursive records, so a type
  that contains itself has `Any` at that point.
- A keyword parameter has a trailing underscore, such as `type_`.

The module does not send messages. The `command` operation of
`shadowdriver-tab` sends such a call and returns its result.

## Generated layout

- `crates/shadowdriver-cdp-protocol/src/generated/mod.rs` — lint posture,
  deser prelude, protocol revision constants, and one module per domain.
- `crates/shadowdriver-cdp-protocol/src/generated/<domain>.rs` — types,
  commands, responses, and events for one CDP domain.

Review generated changes carefully: the generated directory is the public
surface of the protocol layer, a regeneration can touch hundreds of files, and
the protocol revision should be clear in the review.

The runtime crate marks the generated module as a rustfmt skip boundary. The emitter owns its formatting and emits exactly one final newline; the byte-for-byte freshness check remains the authority for generated files.
