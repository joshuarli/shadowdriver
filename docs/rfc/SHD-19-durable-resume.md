# SHD-19: Keep pending crawl work durable during resume

Status: draft

## Summary

Keep every pending page and asset in SQLite while rebuilding the in-memory
queues. Opening or restoring state must not consume durable work. Processing
commits the existing terminal status when it finishes.

## Motivation

Python and TypeScript `Seen.open` currently select pending rows, delete them,
and return them for later admission. A process exit after open loses those
discoveries. Completed parent pages remain visited, so the next resume does
not render them again to recover their children. Real SQLite interruption
probes reproduce the loss in both implementations.

Simply removing the deletes is insufficient: normal discovery admission uses
the durable record to suppress duplicate work. Restoring an existing pending
record must be a distinct operation from discovering a new key.

## Design

### SQLite owns unfinished work

Keep the existing schema and statuses. A `seen` row means work remains
unfinished, whether it is waiting in SQLite, queued, or active in this process.
Opening state reads these rows without deleting or completing them. Existing
terminal status transitions remain responsible for completion and failure.

Preserve the current single-process ownership model. This change does not add
cross-process workers, leases, new retry policy, or a second persistent queue.

### Restore persisted keys directly

Provide a restoration path for pages and assets that validates and enqueues an
existing pending key without requiring a new discovery insert. Reuse canonical
URL parsing, scope checks, and scheduling policy. Within one synchronous
admission operation, reserve the key in a per-invocation set before enqueueing
so restore and discovery cannot schedule it twice. Reuse TS's existing seen
sets and make Python restoration explicitly idempotent. Repeated restoration
in one process must leave queue and outstanding-work counts unchanged.

Keep a pending row when queue admission fails or the process is interrupted.
Scope or budget exclusions must not erase it merely because this invocation
cannot schedule it. If an existing policy deliberately records a rejection,
perform that explicit transition with its evidence instead of deleting the
discovery as part of open. Preserve existing completed-page behavior when
update scope narrows and later widens.

### Completion and restart

Publish output before committing completion. Keep existing asset and TS page
completion transactions; Python's missing page transaction is tracked
separately in SHD-22. A crash before terminal commit can repeat processing on
resume. Existing deterministic paths and staged publication must tolerate that
repeat without losing the previous durable record.

Do not infer missing work by scanning output files or rerendering completed
parents. SQLite remains the authoritative inventory.

### Acceptance cases

- Persist a completed parent, pending child, and pending asset. Exit after
  open but before restoration; reopening must return both pending records.
- Interrupt after some records are restored and after one becomes active.
  Every unfinished key must still be returned on the next open.
- Restore twice and interleave an ordinary discovery of the same key. Each
  key must be queued at most once, with balanced outstanding-work counts.
- Fail queue admission, then reopen. The pending key must remain recoverable.
- Complete one item, then reopen. Completed work must stay complete while the
  remaining pending work is restored; narrow scope must not silently erase it.

Replace the TS test that expects the second open to be empty. Exercise these
cases in both implementations with local SQLite and explicit interruption
points; Chromium is unnecessary for this ownership contract.

## Alternatives considered

- **Delete, return, and reinsert:** preserves the current crash window, even
  when the interval is shortened or hidden behind a helper.
- **Hold a transaction while queues are rebuilt:** couples SQLite locks to
  admission and still needs a durable representation for active work.
- **Add leased work records:** introduces time and multi-process recovery
  policy without solving a requirement of the current single-owner crawler.
- **Rediscover from completed parents:** repeats browser work and can never
  guarantee the same remote content or discoveries.

## Open questions

Choose the smallest explicit restoration API after checking the existing
Python bulk restore and TS pending-admission helpers. No schema or CLI change
is expected. Keep key reservation and admission synchronous; an implementation
that introduces an await between them would need an explicit ownership rule.

## Decision

Proposed; not accepted or implemented by this review. Acceptance requires the
durability and deduplication contract above. After implementation, move its
lasting invariants into the two architecture guides and delete this RFC.
