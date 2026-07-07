# Async Runtime Notes

shadowdriver currently uses a small local runtime facade in `src/rt.rs` rather
than exposing a runtime dependency through most of the codebase. That makes
async dependency changes feasible, because most browser code talks to local
helpers such as `rt::spawn`, `rt::timeout`, `rt::sync::oneshot`, and
`rt::sync::mpsc`.

## Current `futures` Usage

Direct `futures` usage is mostly concentrated in `src/rt.rs`:

- `futures::executor::block_on`
- `futures::io::{AsyncRead, AsyncWrite}`
- `futures::lock::Mutex`
- `futures::channel::{mpsc, oneshot}`
- `futures::future::select`
- `futures::join!`
- `futures::StreamExt`

The vendored `crates/fastwebsockets-futures` crate also depends on
`futures::io::{AsyncRead, AsyncWrite}` and their extension traits. That crate is
adapted around `futures::io`, so it must move with the runtime facade if the IO
trait source changes.

The Python bindings currently use `futures::channel::oneshot` directly for a
couple of cross-thread handoffs. Those call sites should either move behind
`shadowdriver::rt` or switch to the same replacement channel chosen for the core
crate.

## `futures-lite` Fit

`futures-lite` is a good fit for:

- `block_on` via `futures_lite::future::block_on`
- `AsyncRead` and `AsyncWrite` via `futures_lite::io`
- IO extension traits such as `read_exact` and `write_all`
- stream extension methods used by simple receiver wrappers
- simple two-way concurrency via `future::race`, `future::zip`, and
  `future::try_zip`

It is not a drop-in replacement for the full `futures` crate. Its intentionally
excluded surface includes:

- channels
- async mutexes
- executors beyond `block_on`
- broad fixed-arity or dynamic concurrency helpers like `join!`,
  `FuturesUnordered`, and `for_each_concurrent`
- the `Sink` trait

For shadowdriver, that means a full migration would need either small local
replacements or extra focused crates.

## Likely Replacement Set

A complete move away from `futures` would probably need:

- `futures-lite` for `block_on`, IO traits, IO extensions, streams, and simple
  future combinators.
- `async-channel` for the unbounded writer queues, or a small local unbounded
  channel if the usage remains this narrow.
- `oneshot` for one-shot response and wakeup channels, or a tiny local oneshot
  built around `Arc<Mutex<State>>` plus `Waker`.
- `async-lock` for `AsyncMutex`, unless the current lock usage can be replaced
  with a local mutex primitive.
- Optional: `futures-concurrency` if fixed-arity joins become more common.
  The current `try_join3` and `try_join4` helpers are small enough to rewrite
  locally or with nested `try_zip`.

This replacement set avoids losing meaningful behavior, but it may increase the
number of direct dependencies. If the main goal is dependency simplicity,
keeping `futures` may still be the simpler correct choice.

## Migration Shape

A low-risk migration would be staged:

1. Hide all direct `futures` usage behind `src/rt.rs`.
2. Move Python binding oneshot handoffs behind the same facade or a shared
   channel choice.
3. Port `crates/fastwebsockets-futures` from `futures::io` to
   `futures_lite::io`.
4. Replace `rt::timeout`, `rt::try_join3`, and `rt::try_join4` with local
   implementations based on the selected primitives.
5. Remove `futures` only after `cargo tree -i futures` shows no remaining
   required user inside the workspace.

The most important behavior to preserve is wakeup correctness for
`rt::sleep`, response oneshots, writer task channels, and the background
reader/writer threads. The existing `block_on` regression test in `src/rt.rs`
should be kept and updated to name the active executor.

## Recommendation

Switching to `futures-lite` is feasible and should not cost important runtime
capability for shadowdriver. It is not obviously better unless compile time,
dependency audit surface, or smol ecosystem alignment is a priority.

If the goal is the fewest moving parts, keep `futures` for now. If the goal is a
leaner async core with explicit primitives, migrate through `src/rt.rs` first
and accept a small set of focused companion crates.
