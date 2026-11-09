"""Operator control channel for ``--control PATH``.

The coordinator owns the loop: a background thread reads newline-delimited
commands so a blocking FIFO read never stalls the crawl, and an asyncio task
dispatches them. ``resume`` releases an interaction pause; ``cancel`` asks the
shared :class:`~grab.admission.RuntimeBudget` to stop scheduling new pages and
leave resumable state.

:class:`InteractionGate` is the crawl-side half: a page worker announces a
challenge, waits for a resume, and every other worker waits at the same gate
before issuing a new navigation.
"""

from __future__ import annotations

import asyncio
import logging
import os
import stat
import threading
from pathlib import Path

from grab.events import EventWriter, InteractionReason

__all__ = ["ControlError", "ControlReader", "InteractionGate"]

_log = logging.getLogger("grab.control")

#: How long a regular-file tail waits between reads. A FIFO blocks in
#: ``readline`` instead, so this only bounds idle polling of a plain file.
_POLL_SECONDS = 0.1


class ControlError(Exception):
    """The control channel could not be opened."""


class ControlReader:
    """Read commands from a FIFO or a followed regular file.

    The reader thread is a daemon: a FIFO read may block forever after the
    coordinator has stopped, and shutdown must not wait for a command that will
    never arrive. Commands are handed to the event loop through the queue, so
    the crawl never blocks on I/O.
    """

    __slots__ = ("_is_fifo", "_path", "_queue", "_stop", "_thread")

    def __init__(self, path: str | Path) -> None:
        self._path = Path(path)
        try:
            mode = os.stat(self._path).st_mode
        except OSError as error:
            raise ControlError(f"control channel {self._path} is not readable: {error}") from error
        self._is_fifo = stat.S_ISFIFO(mode)
        self._queue: asyncio.Queue[str] = asyncio.Queue()
        self._stop = threading.Event()
        self._thread: threading.Thread | None = None

    @property
    def is_fifo(self) -> bool:
        return self._is_fifo

    def start(self) -> None:
        """Begin reading in a background daemon thread."""
        loop = asyncio.get_running_loop()
        self._thread = threading.Thread(
            target=self._read_loop, args=(loop,), name="grab-control", daemon=True
        )
        self._thread.start()

    async def next_command(self) -> str:
        """Wait for the next non-empty command line."""
        return await self._queue.get()

    def stop(self) -> None:
        """Ask the reader to exit. A blocked FIFO read is left to the daemon."""
        self._stop.set()

    def _read_loop(self, loop: asyncio.AbstractEventLoop) -> None:
        try:
            with self._path.open("r", encoding="utf-8", errors="replace") as handle:
                buffer = ""
                while not self._stop.is_set():
                    line = handle.readline()
                    if not line:
                        if self._stop.wait(_POLL_SECONDS):
                            return
                        continue
                    buffer += line
                    if not buffer.endswith("\n"):
                        continue
                    command = buffer.strip()
                    buffer = ""
                    if not command:
                        continue
                    try:
                        loop.call_soon_threadsafe(self._queue.put_nowait, command)
                    except RuntimeError:
                        return
        except OSError as error:
            _log.warning("control channel %s is unreadable: %s", self._path, error)


class InteractionGate:
    """A shared pause point for challenge and login interstitials.

    A pause is announced once per episode. Every worker that reaches the gate
    while it is paused waits for the same resume, which is what "stops issuing
    navigation for that site" means: in-flight renders finish, but no new one
    starts.
    """

    __slots__ = ("_events", "_paused", "_resumed")

    def __init__(self, events: EventWriter) -> None:
        self._events = events
        self._paused = False
        self._resumed = asyncio.Event()
        self._resumed.set()

    @property
    def paused(self) -> bool:
        return self._paused

    def request(self, reason: InteractionReason, url: str) -> None:
        """Announce one interaction need; idempotent while still paused."""
        if self._paused:
            return
        self._paused = True
        self._resumed.clear()
        self._events.needs_interaction(reason, url)

    async def wait_if_paused(self) -> None:
        """Block a worker that is about to navigate until a resume arrives."""
        while self._paused:
            await self._resumed.wait()

    async def wait_for_resume(self) -> None:
        """Wait out the pause that the caller has just requested."""
        while self._paused:
            await self._resumed.wait()

    def resume(self) -> bool:
        """Release the pause and emit ``resumed``; ``False`` when not paused."""
        if not self._paused:
            return False
        self._paused = False
        self._resumed.set()
        self._events.resumed()
        return True
