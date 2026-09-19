# Generated CDP bindings

Everything in this directory except this file is emitted by
`shadowdriver-cdp-codegen` from the protocol snapshot pinned in
`crates/shadowdriver-cdp-codegen/protocol/`. **Do not edit generated files by
hand**: `cargo run -p shadowdriver-cdp-codegen -- check` fails when the
committed bytes differ from what the emitter produces, and
`crates/shadowdriver-cdp-codegen/tests/checked_in_bindings.rs` runs that check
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

Adopted from `cdpkit_codegen` unchanged: `parser.rs`, `semantic.rs`,
`ident.rs`, the protocol fixtures and golden corpora, and the identifier and
semantic test suites. Those files carry the upstream behaviour that decides
wire names, Rust identifiers, open-versus-closed enums, and inline type
naming; keeping them byte-identical keeps the generated surface reviewable
against upstream.

Changed for Shadowdriver:

- **Runtime neutrality.** The generator's network and async coupling was
  removed: `reqwest` and `tokio` are gone from its dependency list, so the
  generator is not in any runtime dependency closure. Snapshot refresh
  (`update <commit>`) shells out to the system `curl` with an argument-safe,
  HTTPS-only, time-bounded invocation (`fetch.rs`).
- **No external formatter.** `output.rs` no longer invokes `rustfmt`/`rustup`.
  The emitter produces final formatting directly and rejects carriage returns,
  so publication is deterministic and requires no toolchain beyond `rustc`.
- **Multi-file emission.** `generator.rs` splits each domain into
  `<domain>.rs` and writes a `mod.rs` module root with provenance constants.
  Each domain file is the body of the upstream `pub mod <domain> { ... }`
  block de-indented by one level, so `use super::*` / `use super::super::*`
  resolve exactly as in the upstream single-file layout.
- **Shadowdriver's typed boundary.** Generated code refers to
  `crate::Method`, `crate::Event`, `crate::Sender`, `crate::EventStream`, and
  `crate::CdpError` from `shadowdriver-cdp-protocol`, not to cdpkit's runtime.
  Commands gain `impl Method { type Response; const METHOD; fn validate }`,
  events gain `impl Event` plus a `subscribe` helper, and every `*Id` /
  `*Identifier` schema type becomes a `#[serde(transparent)]` newtype with
  `Display`, `FromStr`, `AsRef<str>`, and `From` conversions.
- **Transactional publication.** `update.rs` stages the protocol snapshots and
  every generated file in a single transaction (lock, staging, backup,
  rollback, recovery-artifact detection) and prunes stale `.rs` files only
  after a fully successful commit.

## Regenerating

```console
# Offline: re-emit from the pinned snapshot. Never downloads.
cargo run -p shadowdriver-cdp-codegen -- generate

# Verify the committed tree without writing to it.
cargo run -p shadowdriver-cdp-codegen -- check

# Maintainer-only: move to a new upstream commit, then update
# `PROTOCOL_REVISION` in crates/shadowdriver-cdp-codegen/src/snapshot.rs and
# re-record digests with `shasum -a 256 browser_protocol.json js_protocol.json`.
cargo run -p shadowdriver-cdp-codegen -- update <immutable-commit>
```

After `update`, verify the digests:

```console
cd crates/shadowdriver-cdp-codegen/protocol && shasum -a 256 -c SHA256SUMS
```

## Layout

- `mod.rs` — lint posture, serde prelude, `CDP_VERSION`, `CDP_PROTOCOL_REVISION`,
  and one `pub mod <domain>;` per domain.
- `<domain>.rs` — `types`, `commands` (as `methods`), `responses`, and `events`
  for one CDP domain.

A generation change is reviewed like any other source change: the diff of this
directory is the public surface of the protocol layer, so a regeneration that
touches hundreds of files should be its own reviewed commit with the protocol
revision noted in the message.
