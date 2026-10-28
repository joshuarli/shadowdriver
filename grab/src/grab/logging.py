"""Per-site log multiplexing on the stdlib :mod:`logging` module.

Port of ``src/logging.rs``. One :class:`LogMultiplexer` owns one writer and
every site's file is written through it, so a batch of websites costs one
writer instead of one file descriptor per website. Sites register before their
first event, and closing a site is an acknowledged flush: when ``close_site``
returns, everything that site logged is on disk.

Two correspondences with the Rust implementation are worth spelling out:

* ``tracing::Dispatch`` scoped per site becomes :mod:`contextvars`. asyncio
  copies the current context into every task it creates, so a site context
  entered before spawning is inherited by nested page, asset, retry, and
  checkpoint tasks — the exact guarantee the Rust dispatch wrapper existed to
  provide. Nothing needs to thread a logger through a call chain.
* ``LogMultiplexer`` no longer owns a thread. It owns one asyncio task and an
  unbounded queue; the bound the Rust comment calls out is
  :data:`MAX_OPEN_SITE_LOG_WRITERS` — the number of *buffered writers* kept
  open. Older active sites are flushed and closed, then reopened lazily if
  they log again.

Log lines keep the Rust grammar because ``grab status`` parses them:

    ``+{seconds}.{millis:03}s {LEVEL:>5} {target}: {message}``

(``{LEVEL:>5}`` is preceded by the timestamp's own separator space, so an INFO
line reads ``+0.0s  INFO cloner::conn: ...`` with two spaces — the byte shape
tracing-subscriber produces; ``grab status`` greps for ``INFO cloner::conn:``).

where the target is the logger name with ``.`` standing in for Rust's ``::``
— ``logging.getLogger("cloner.progress")`` renders as ``cloner::progress``,
which is the literal ``status.rs`` looks for. Rust structured fields (``host =
%host``) have no Python equivalent here: emit them inside the message text.
Live events also go to stderr, prefixed once with ``[label] ``.

Two smaller differences from the Rust layer configuration are deliberate.
ANSI colouring of the level word is not reproduced (Rust sets
``.with_ansi(true)`` on the stderr layer only, ``src/logging.rs:451``):
stderr stays plain so it remains greppable, and the site *file* layer is
``.with_ansi(false)`` in Rust anyway. And error strings keep the Rust wording
verbatim, including the word "thread" for a writer that is now
:class:`asyncio.Task` named ``grab-log`` — the CLI prints these strings, so
matching the oracle byte for byte is worth more than renaming the mechanism.
"""

from __future__ import annotations

import asyncio
import contextlib
import contextvars
import logging
import os
import sys
import threading
import time
from collections import deque
from collections.abc import Mapping
from dataclasses import dataclass
from pathlib import Path
from typing import Protocol, TextIO

__all__ = [
    "DEFAULT_LOG_FILTER",
    "MAX_OPEN_SITE_LOG_WRITERS",
    "RUST_LOG_ENV",
    "TRACE",
    "EnvFilter",
    "GrabFormatter",
    "LogLevelSource",
    "LogMultiplexer",
    "LogMultiplexerError",
    "LogRecord",
    "MonotonicTimer",
    "SiteDispatch",
    "SiteLogContext",
    "current_site",
    "init_process",
    "site_dispatch",
]

# The log owner keeps this many buffered site writers open at once. Older
# active sites are flushed and closed, then reopened lazily if they log again.
# This preserves one writer without making file descriptor usage proportional
# to the number of websites in a batch.
MAX_OPEN_SITE_LOG_WRITERS = 32

# Matches the Rust `BufWriter::with_capacity(64 * 1024, file)`.
_WRITER_BUFFER_BYTES = 64 * 1024

RUST_LOG_ENV = "RUST_LOG"
DEFAULT_LOG_FILTER = "info"

# ``tracing`` has a fifth level below DEBUG; the stdlib has no name for it, and
# ``--log-level trace`` accepts it, so keep the number and the spelling local
# to this module rather than mutating the global level-name table.
TRACE = 5
_OFF = logging.CRITICAL + 10

_TRACING_LEVELS: tuple[tuple[int, str], ...] = (
    (logging.ERROR, "ERROR"),
    (logging.WARNING, "WARN"),
    (logging.INFO, "INFO"),
    (logging.DEBUG, "DEBUG"),
)

#: ``LevelFilter``'s names by their number, which is also accepted in a filter
#: directive: `3` is INFO.
_TRACING_LEVEL_NAMES: tuple[tuple[str, int], ...] = (
    ("off", _OFF),
    ("error", logging.ERROR),
    ("warn", logging.WARNING),
    ("info", logging.INFO),
    ("debug", logging.DEBUG),
    ("trace", TRACE),
)


class LogMultiplexerError(Exception):
    """A site log could not be registered, closed, or flushed.

    The Rust side returns ``Result<_, String>``; the port raises this exception
    with the same message text.
    """


class LogLevelSource(Protocol):
    """Structural type for ``grab.config.Config``; only ``log_level`` is read."""

    log_level: str | None


@dataclass(slots=True)
class LogRecord:
    """One formatted site event on its way to a site log file."""

    path: Path
    text: str


class MonotonicTimer:
    """Timestamps relative to process start, using the monotonic clock."""

    __slots__ = ("_start",)

    def __init__(self) -> None:
        self._start = time.monotonic()

    def format(self) -> str:
        """``+{secs}.{millis:03}s``, exactly like ``MonotonicTimer::format_time``."""
        millis = int((time.monotonic() - self._start) * 1000)
        return f"+{millis // 1000}.{millis % 1000:03d}s"


# ---------------------------------------------------------------------------
# The writer owner
# ---------------------------------------------------------------------------


@dataclass(slots=True)
class _RegisterSite:
    path: Path
    ack: asyncio.Future[None]


@dataclass(slots=True)
class _WriteRecord:
    record: LogRecord


@dataclass(slots=True)
class _CloseSite:
    path: Path
    ack: asyncio.Future[None]


@dataclass(slots=True)
class _Shutdown:
    ack: asyncio.Future[None]


_Message = _RegisterSite | _WriteRecord | _CloseSite | _Shutdown


class _LogWriteError(Exception):
    """Internal: one writer-state operation failed (Rust's interior ``Err(String)``)."""


def _ack(ack: asyncio.Future[None], error: str | None) -> None:
    if ack.done():
        return
    if error is None:
        ack.set_result(None)
    else:
        ack.set_exception(LogMultiplexerError(error))


def _discard_exception(future: asyncio.Future[None]) -> None:
    """Observe a failure so an unawaited future is not reported as unhandled.

    Awaiters still receive the exception: observing it does not consume it.
    """
    if future.cancelled():
        return
    with contextlib.suppress(BaseException):
        future.exception()


class _LogWriterState:
    """Port of ``LogWriterState``: the writer owner's private bookkeeping.

    ``str``-valued failures are returned to callers (Rust's ``Result<_, String>``);
    the internal plumbing uses :class:`_LogWriteError` because Python has no
    ``?`` operator.
    """

    __slots__ = ("active", "failures", "lru", "writers")

    def __init__(self) -> None:
        self.active: set[Path] = set()
        self.writers: dict[Path, TextIO] = {}
        self.lru: deque[Path] = deque()
        self.failures: dict[Path, str] = {}

    def register(self, path: Path) -> str | None:
        """Create the site's log file and mark it active."""
        parent = path.parent
        try:
            parent.mkdir(parents=True, exist_ok=True)
        except OSError as error:
            return f"could not create site log directory {parent}: {error}"
        try:
            with open(path, "a", encoding="utf-8", newline=""):
                pass
        except OSError as error:
            return f"could not create site log {path}: {error}"
        self.failures.pop(path, None)
        self.active.add(path)
        return None

    def write(self, record: LogRecord) -> None:
        """Append one record; a late write for a closed site is ignored."""
        if record.path not in self.active:
            return
        try:
            self._writer_for(record.path).write(record.text)
        except (_LogWriteError, OSError, ValueError) as error:
            self.record_failure(record.path, str(error))

    def close(self, path: Path) -> str | None:
        """Flush and release a site's buffered writer.

        A flush failure is reported the same way a write failure is, and then
        returned, so a crawl that could not persist its tail says so.
        """
        self.active.discard(path)
        self.lru = deque(candidate for candidate in self.lru if candidate != path)
        writer = self.writers.pop(path, None)
        if writer is not None:
            try:
                writer.flush()
            except OSError as error:
                self.record_failure(path, str(error))
            with contextlib.suppress(OSError):
                writer.close()
        return self.failures.pop(path, None)

    def shutdown(self) -> str | None:
        """Flush every buffered writer and report every deferred failure."""
        errors: list[str] = []
        for path, writer in list(self.writers.items()):
            try:
                writer.flush()
            except OSError as error:
                errors.append(f"{path}: {error}")
            with contextlib.suppress(OSError):
                writer.close()
        self.writers.clear()
        self.lru.clear()
        self.active.clear()
        errors.extend(f"{path}: {error}" for path, error in self.failures.items())
        self.failures.clear()
        if not errors:
            return None
        return f"site log writer errors: {'; '.join(errors)}"

    def _writer_for(self, path: Path) -> TextIO:
        writer = self.writers.get(path)
        if writer is None:
            self._evict_if_needed()
            try:
                # Not a `with` block on purpose: this is the buffered writer the
                # cache keeps open across writes, closed by `close`/`shutdown`.
                writer = open(  # noqa: SIM115
                    path, "a", encoding="utf-8", newline="", buffering=_WRITER_BUFFER_BYTES
                )
            except OSError as error:
                raise _LogWriteError(f"could not open site log {path}: {error}") from error
            self.writers[path] = writer
        self._touch(path)
        return writer

    def _evict_if_needed(self) -> None:
        while len(self.writers) >= MAX_OPEN_SITE_LOG_WRITERS:
            if not self.lru:
                raise _LogWriteError("site log writer cache lost its LRU state")
            path = self.lru.popleft()
            writer = self.writers.pop(path, None)
            if writer is None:
                continue
            try:
                writer.flush()
                writer.close()
            except OSError as error:
                raise _LogWriteError(f"could not flush evicted site log {path}: {error}") from error

    def _touch(self, path: Path) -> None:
        self.lru = deque(candidate for candidate in self.lru if candidate != path)
        self.lru.append(path)

    def record_failure(self, path: Path, error: str) -> None:
        """Report a write failure once, and stop buffering that site."""
        print(f"grab: error writing site log {path}: {error}", file=sys.stderr)
        writer = self.writers.pop(path, None)
        if writer is not None:
            with contextlib.suppress(OSError):
                writer.flush()
                writer.close()
        self.lru = deque(candidate for candidate in self.lru if candidate != path)
        self.failures[path] = error

    def open_writer_count(self) -> int:
        """How many buffered writers are currently open (the bound's witness)."""
        return len(self.writers)


class LogMultiplexer:
    """One writer for every site log, owned by one asyncio task.

    All file I/O is serialized on that task. Site dispatches never hold a file
    handle, and a write that arrives after a site's close is intentionally
    ignored. Construct from a running event loop.
    """

    __slots__ = (
        "_join_handle",
        "_loop",
        "_loop_thread",
        "_pending",
        "_queue",
        "_sender",
        "_task",
    )

    def __init__(self) -> None:
        try:
            self._loop = asyncio.get_running_loop()
        except RuntimeError as error:
            raise LogMultiplexerError(f"failed to spawn log writer thread: {error}") from error
        self._queue: asyncio.Queue[_Message] = asyncio.Queue()
        self._sender: asyncio.Queue[_Message] | None = self._queue
        self._loop_thread = threading.current_thread()
        # Acknowledgements that must not be left pending if the writer stops.
        self._pending: dict[asyncio.Future[None], str] = {}
        self._task: asyncio.Task[None] = self._loop.create_task(self._writer(), name="grab-log")
        self._join_handle: asyncio.Task[None] | None = self._task
        self._task.add_done_callback(_discard_exception)

    async def register_site(self, path: Path) -> None:
        """Touch a site's durable log before its dispatch can emit an event.

        This makes ``grab.log`` a reliable per-site artifact even under
        ``--log-level error`` or for an otherwise silent crawl.
        """
        ack = self._new_ack("site log writer stopped before registration")
        failure = self._send(_RegisterSite(path, ack))
        if failure is not None:
            self._pending.pop(ack, None)
            raise LogMultiplexerError(failure)
        await ack

    async def close_site(self, path: Path) -> None:
        """Flush and release a site's buffered writer.

        A late event for a closed site is a benign no-op rather than a process
        failure. A write failure recorded for this site is raised here.
        """
        ack = self._new_ack("site log writer stopped before site close")
        failure = self._send(_CloseSite(path, ack))
        if failure is not None:
            self._pending.pop(ack, None)
            raise LogMultiplexerError(failure)
        await ack

    def write(self, record: LogRecord) -> None:
        """Queue one already-formatted record, best effort.

        Formatting happens on arbitrary worker threads. Shutdown, or a late
        worker, must never turn that best-effort write into an exception: this
        is the port of ``LogMultiplexer::write``, whose ``Result`` is discarded.
        """
        if self._sender is None or self._task.done():
            return
        if threading.current_thread() is self._loop_thread:
            self._queue.put_nowait(_WriteRecord(record))
            return
        # A foreign thread must not touch the queue directly; hop onto the
        # writer's loop thread. Ordering is preserved per producing thread.
        with contextlib.suppress(RuntimeError):
            self._loop.call_soon_threadsafe(self._queue.put_nowait, _WriteRecord(record))

    async def shutdown(self) -> None:
        """Flush all remaining records and stop the writer task."""
        ack = self._new_ack("site log writer stopped before shutdown")
        sender, self._sender = self._sender, None
        if sender is None:
            # The sender was already taken; still reap the writer.
            await self._join_writer()
            return
        # The sender can fail if the writer has already stopped. It is still
        # important to reap that writer before returning: every non-signal
        # coordinator exit owns a joined writer, even on this failure path.
        # The writer flushes its remaining state when it stops.
        failure = self._enqueue(_Shutdown(ack))
        if failure is not None:
            self._pending.pop(ack, None)
            writer_result: str | None = failure
        else:
            try:
                await ack
            except LogMultiplexerError as error:
                writer_result = str(error)
            else:
                writer_result = None
        join_result = await self._join_writer()
        errors = [result for result in (writer_result, join_result) if result is not None]
        if errors:
            raise LogMultiplexerError("; ".join(errors))

    async def _join_writer(self) -> str | None:
        """Rust's ``join_writer``: ``Err`` means the writer died, not returned."""
        handle = self._join_handle
        self._join_handle = None
        if handle is None:
            return None
        try:
            await handle
        except asyncio.CancelledError:
            raise
        except Exception:
            return "site log writer thread panicked"
        return None

    def _new_ack(self, stopped_message: str) -> asyncio.Future[None]:
        ack: asyncio.Future[None] = self._loop.create_future()
        self._pending[ack] = stopped_message
        ack.add_done_callback(self._forget)
        return ack

    def _forget(self, ack: asyncio.Future[None]) -> None:
        """Drop a settled acknowledgement, and observe its failure."""
        self._pending.pop(ack, None)
        _discard_exception(ack)

    def _fail_pending(self) -> None:
        """Resolve acknowledgements the writer never processed.

        Rust resolves them by dropping their ``oneshot::Sender``; leaving a
        future to raise here instead keeps ``await ack`` from hanging.
        """
        pending, self._pending = self._pending, {}
        for ack, message in pending.items():
            if not ack.done():
                ack.set_exception(LogMultiplexerError(message))

    def _send(self, message: _Message) -> str | None:
        """Rust's ``LogMultiplexer::send``: an error string, or ``None``."""
        if self._sender is None:
            return "site log multiplexer is shut down"
        return self._enqueue(message)

    def _enqueue(self, message: _Message) -> str | None:
        if self._task.done():
            return "site log writer thread is unavailable"
        try:
            self._queue.put_nowait(message)
        except asyncio.QueueShutDown:  # pragma: no cover - defensive
            return "site log writer thread is unavailable"
        return None

    async def _writer(self) -> None:
        """The one writer. Port of the ``grab-log`` thread body."""
        state = _LogWriterState()
        try:
            while True:
                message = await self._queue.get()
                if isinstance(message, _RegisterSite):
                    _ack(message.ack, state.register(message.path))
                elif isinstance(message, _WriteRecord):
                    state.write(message.record)
                elif isinstance(message, _CloseSite):
                    _ack(message.ack, state.close(message.path))
                else:
                    _ack(message.ack, state.shutdown())
                    return
        finally:
            # Dropping all senders without a Shutdown is exceptional but still
            # must not lose buffered bytes, and nobody may be left waiting.
            with contextlib.suppress(Exception):
                state.shutdown()
            self._fail_pending()


# ---------------------------------------------------------------------------
# Level filtering
# ---------------------------------------------------------------------------


def _parse_level(text: str) -> int | None:
    """``LevelFilter::from_str``: one of the six names, or the number 0-5.

    ``warning`` is not a tracing spelling, and neither side trims: a level
    with a space in front of it is not a level, which is why ``cloner= debug``
    is an invalid directive rather than a debug override.
    """
    lowered = text.lower()
    for name, level in _TRACING_LEVEL_NAMES:
        if lowered == name:
            return level
    if text.isascii() and text.isdigit() and int(text) < len(_TRACING_LEVEL_NAMES):
        return _TRACING_LEVEL_NAMES[int(text)][1]
    return None


class EnvFilter:
    """The subset of ``tracing_subscriber::EnvFilter`` that grab relies on.

    A filter is a default level plus per-target overrides. Directives are
    ``level`` or ``target=level``; targets match a logger name by module-path
    prefix, and ``::`` is accepted as the separator on input so a Rust filter
    string can be reused verbatim.
    """

    __slots__ = ("default", "targets")

    def __init__(self, default: int, targets: Mapping[str, int] | None = None) -> None:
        self.default = default
        self.targets: dict[str, int] = dict(targets or {})

    @classmethod
    def parse_lossy(cls, text: str) -> EnvFilter:
        """Parse a filter string the way ``EnvFilter::parse_lossy`` does.

        Nothing is enabled by default: tracing installs no default directive,
        so a target no directive names is *off*. A plain run still logs at INFO
        because the filter *string* is ``info`` (see :func:`_filter_text`), not
        because the parser supplies a floor. A bare word that is no level is a
        target at TRACE — tracing reads ``cloner`` as ``cloner=trace`` — and a
        directive that is neither is dropped, as tracing drops it (it also
        prints a warning; this parser is silent).

        Directives beyond the subset grab uses (span and field filters) are
        dropped here where tracing would apply them.
        """
        default = _OFF
        targets: dict[str, int] = {}
        for directive in text.split(","):
            directive = directive.strip()
            if not directive:
                continue
            target, separator, level_text = directive.partition("=")
            if not separator:
                # A bare word is a target (`cloner` is `cloner=trace`), and a
                # bare level is the default that applies to every target.
                level = _parse_level(directive)
                if level is None:
                    target, level = directive, TRACE
                else:
                    target = ""
            elif target == "":
                continue  # `=debug` names nothing to enable.
            else:
                level = _parse_level(level_text)
                if level is None:
                    if level_text != "":
                        continue  # `cloner=lolwut` is not a level.
                    level = TRACE  # `cloner=` is `cloner=trace`.
            if target:
                targets[target.replace("::", ".")] = level
            else:
                default = level
        return cls(default, targets)

    def level_for(self, name: str) -> int:
        """The threshold for a logger name, longest matching target first."""
        normalised = name.replace("::", ".")
        best_length = -1
        level = self.default
        for target, candidate in self.targets.items():
            matches = normalised == target or normalised.startswith(f"{target}.")
            if matches and len(target) > best_length:
                best_length = len(target)
                level = candidate
        return level

    def allows(self, record: logging.LogRecord) -> bool:
        return record.levelno >= self.level_for(record.name)


def _level_name(levelno: int) -> str:
    """``tracing`` spells WARNING as WARN and has no CRITICAL."""
    for threshold, name in _TRACING_LEVELS:
        if levelno >= threshold:
            return name
    return "TRACE"


def _filter_text(cfg: LogLevelSource) -> str:
    """Port of ``base_filter``: ``RUST_LOG`` wins over ``cfg.log_level``."""
    environment = os.environ.get(RUST_LOG_ENV)
    if environment is not None:
        return environment
    return cfg.log_level or DEFAULT_LOG_FILTER


# ---------------------------------------------------------------------------
# Formatting and site routing
# ---------------------------------------------------------------------------


class GrabFormatter(logging.Formatter):
    """The Rust compact layer's line grammar, plus a Python traceback tail.

    One line per record keeps ``grab status``'s line-oriented parser working;
    an exception is appended on its own lines after the record, where the
    parser's timestamp check ignores it.
    """

    def __init__(self, timer: MonotonicTimer) -> None:
        super().__init__()
        self._timer = timer

    def format(self, record: logging.LogRecord) -> str:
        target = record.name.replace(".", "::") if record.name else "grab"
        # The level is *right* aligned in five columns and followed by one
        # space (tracing-subscriber's `FmtLevel` writes " INFO" and the caller
        # adds the separator), so an INFO line reads "+0.0s INFO target: text".
        # `grab status` greps for the literal "INFO cloner::conn:", so the
        # single space between level and target is load-bearing.
        line = f"{self._timer.format()} {_level_name(record.levelno):>5} {target}: {record.getMessage()}"
        if record.exc_info and not record.exc_text:
            record.exc_text = self.formatException(record.exc_info)
        if record.exc_text:
            line = f"{line}\n{record.exc_text}"
        if record.stack_info:
            line = f"{line}\n{self.formatStack(record.stack_info)}"
        return line


@dataclass(frozen=True, slots=True)
class SiteLogContext:
    """Where one site's records go: its file, its stderr prefix, its filters."""

    label: str
    log_path: Path
    mux: LogMultiplexer
    formatter: GrabFormatter
    file_filter: EnvFilter
    stderr_filter: EnvFilter


_SITE_CONTEXT: contextvars.ContextVar[SiteLogContext | None] = contextvars.ContextVar(
    "grab_site_log", default=None
)


def current_site() -> SiteLogContext | None:
    """The site context of the running task, or ``None`` for process scope."""
    return _SITE_CONTEXT.get()


class SiteDispatch:
    """One crawl's dispatches: a durable site log and prefixed stderr.

    Used as a context manager. asyncio copies the current context into every
    task created inside the block, so nested workers keep the site's
    destination without passing anything explicitly — the port of
    ``tracing::dispatcher::with_default`` plus ``runtime::spawn`` capturing the
    dispatch.
    """

    __slots__ = ("_context", "_tokens")

    def __init__(self, context: SiteLogContext) -> None:
        self._context = context
        self._tokens: list[contextvars.Token[SiteLogContext | None]] = []

    @property
    def context(self) -> SiteLogContext:
        return self._context

    def __enter__(self) -> SiteDispatch:
        self._tokens.append(_SITE_CONTEXT.set(self._context))
        return self

    def __exit__(self, *exc_info: object) -> None:
        if self._tokens:
            _SITE_CONTEXT.reset(self._tokens.pop())

    async def __aenter__(self) -> SiteDispatch:
        return self.__enter__()

    async def __aexit__(self, *exc_info: object) -> None:
        self.__exit__(*exc_info)


class _ProcessHandler(logging.Handler):
    """Routes every record: process scope to stderr, site scope to file+stderr.

    One handler serves both scopes because the Rust subscriber installs one
    stderr layer for the process and one *dispatch* per site; exactly one
    destination set ever sees an event, which the context variable preserves.
    """

    def __init__(self) -> None:
        super().__init__()
        self._filter = EnvFilter.parse_lossy(DEFAULT_LOG_FILTER)
        self._formatter = GrabFormatter(MonotonicTimer())

    def set_env_filter(self, filter_: EnvFilter) -> None:
        self._filter = filter_

    def emit(self, record: logging.LogRecord) -> None:
        try:
            site = _SITE_CONTEXT.get()
            if site is None:
                if self._filter.allows(record):
                    self._write_stderr(None, self._formatter, record)
                return
            # The site file is the durable artifact and is filtered by the
            # site's own level; quiet only silences its stderr copy.
            if site.file_filter.allows(record):
                site.mux.write(
                    LogRecord(path=site.log_path, text=site.formatter.format(record) + "\n")
                )
            if site.stderr_filter.allows(record):
                self._write_stderr(site.label, site.formatter, record)
        except Exception:
            self.handleError(record)

    def _write_stderr(self, label: str | None, formatter: GrabFormatter, record: logging.LogRecord) -> None:
        prefix = f"[{label}] " if label is not None else ""
        stream = sys.stderr
        stream.write(f"{prefix}{formatter.format(record)}\n")
        stream.flush()


_PROCESS_HANDLER: _ProcessHandler | None = None


# Loggers owned by third-party libraries that would otherwise write into the
# durable per-site log. The Rust dependencies (hyper, h2, rustls) emit nothing
# at INFO, so an INFO-level filter surfaced no third-party lines; httpx2 logs
# one line per request at INFO, which would put transport chatter the Rust
# never produced into `_grab/grab.log` — evidence that `grab status` and the
# golden snapshots read. They are raised to WARNING unless the caller's filter
# names them explicitly (e.g. `RUST_LOG=httpx2=debug`).
_DEPENDENCY_LOGGERS = ("httpx2", "httpcore2", "h2", "hpack", "asyncio")


def _silence_dependency_loggers(filter_: EnvFilter) -> None:
    """Keep third-party INFO chatter out of grab's own logs."""
    for name in _DEPENDENCY_LOGGERS:
        if any(target == name or target.startswith(name + ".") for target in filter_.targets):
            continue
        logging.getLogger(name).setLevel(logging.WARNING)


def init_process(cfg: LogLevelSource, quiet: bool) -> None:
    """Install process-scoped stderr logging.

    Site futures receive their own dispatches, so a record from site A is never
    written to site B's log. A second call re-targets the existing handler
    rather than adding another one.
    """
    global _PROCESS_HANDLER
    filter_ = EnvFilter.parse_lossy("warn" if quiet else _filter_text(cfg))
    handler = _PROCESS_HANDLER
    if handler is None:
        handler = _ProcessHandler()
        _PROCESS_HANDLER = handler
    handler.set_env_filter(filter_)
    root = logging.getLogger()
    if handler not in root.handlers:
        root.addHandler(handler)
    # Every level must reach the handler so the per-target filter can decide;
    # a logger's own level still applies before records get here.
    root.setLevel(logging.NOTSET)
    _silence_dependency_loggers(filter_)


def site_dispatch(
    cfg: LogLevelSource,
    label: str,
    log_path: Path,
    mux: LogMultiplexer,
    quiet: bool,
) -> SiteDispatch:
    """Build the dispatch for a single crawl (Rust's ``site_dispatch``)."""
    text = _filter_text(cfg)
    context = SiteLogContext(
        label=label,
        log_path=log_path,
        mux=mux,
        # A fresh timer per dispatch: site log timestamps start at that site's
        # own beginning, exactly as the Rust per-layer MonotonicTimer does.
        formatter=GrabFormatter(MonotonicTimer()),
        file_filter=EnvFilter.parse_lossy(text),
        stderr_filter=EnvFilter.parse_lossy("warn" if quiet else text),
    )
    return SiteDispatch(context)
