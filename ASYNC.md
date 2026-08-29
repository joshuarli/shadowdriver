# Async Runtime Notes

shadowdriver uses a small local runtime facade in `src/rt.rs` rather than
exposing runtime details through most of the browser code. The public helpers
are `rt::spawn`, `rt::timeout`, `rt::sync::oneshot`, and `rt::sync::mpsc`.

## Current async stack

The runtime is `smol`, with `futures-lite` providing async I/O, streams,
executor entry points, and basic future combinators. The channel and mutex
wrappers use `async-channel` and `async-lock` from the smol ecosystem.

The vendored `crates/fastwebsockets-futures` crate uses `futures-lite::io`, so
WebSocket streams and browser sockets share the same I/O traits. The vendored
HTTP crates retain the lower-level `futures-core`, `futures-sink`, and
`futures-io` protocol traits they expose; these are traits, not an executor or
runtime dependency.

`futures-lite` is intentionally smaller than the full `futures` crate. It does
not provide channels, async mutexes, dynamic task collections, or the `Sink`
trait. Shadowdriver supplies the few missing adapters locally and uses focused
smol ecosystem crates for the mutex and channels.

## Migration status

The migration is complete for shadowdriver and its WebSocket adapter:

1. `smol::spawn` and `smol::block_on` drive tasks and blocking entry points.
2. `futures-lite` supplies I/O, streams, timers, and simple combinators.
3. `async-channel` backs the writer queues and local oneshot adapter.
4. `async-lock` backs `AsyncMutex`.
5. `try_join3`, `try_join4`, and dynamic `join_all` remain small local helpers.

## Runtime invariants

The wakeup regression test in `src/rt.rs` verifies that a `smol::block_on`
caller is woken by the timer used by background shadowdriver tasks. Response
oneshots and reader/writer queues remain behind the local facade so their
cancellation and channel-closed behavior stays consistent.

## CDP transport invariants

One Chromium process has one browser-control CDP transport. Each active page
render opens its own dedicated tab transport, so browser page concurrency and
CDP transport concurrency are related but deliberately not identical. Command
IDs are unique only within their `CdpConnection`.

Pending command state is sharded and the shard lock is released before its
waiter is woken. A response that arrives after its command timeout is an
expected late response; it is never delivered to another command. Valid CDP
responses and events are never discarded because an application mutex is
contended. Event callbacks run after a snapshot of the matching handlers has
been taken, outside the handler-registry lock.

`Network.getResponseBody` is constrained by the pool-wide body limiter and a
small tab-local limiter. This keeps bulk response traffic from a single tab
from monopolizing the global budget shared by unrelated renders.
