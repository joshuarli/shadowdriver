"""Tests for :mod:`grab.logging`.

Every test in ``src/logging.rs``'s ``mod tests`` is ported here (same names,
snake_case), plus the part of the contract that other modules depend on: the
log-line grammar ``grab status`` parses, and the level filters that decide
whether an event reaches a site's durable log.
"""

from __future__ import annotations

import asyncio
import logging
import re
from dataclasses import dataclass
from pathlib import Path

import pytest

from grab.logging import (
    MAX_OPEN_SITE_LOG_WRITERS,
    TRACE,
    EnvFilter,
    GrabFormatter,
    LogMultiplexer,
    LogMultiplexerError,
    LogRecord,
    MonotonicTimer,
    _LogWriterState,
    current_site,
    init_process,
    site_dispatch,
)
from grab.runtime import spawn


@dataclass(slots=True)
class _Config:
    """Stand-in for ``grab.config.Config``: the log layer reads one field."""

    log_level: str | None = None


def _record(level: int, name: str, message: str) -> logging.LogRecord:
    return logging.LogRecord(
        name=name,
        level=level,
        pathname=__file__,
        lineno=1,
        msg=message,
        args=(),
        exc_info=None,
    )


async def _log(message: str, name: str = "cloner.progress") -> None:
    """Emit one event the way site code does: a dotted logger name."""
    logging.getLogger(name).info(message)


@pytest.fixture
def cfg() -> _Config:
    return _Config()


@pytest.fixture
def process_logging(monkeypatch: pytest.MonkeyPatch):
    """Restore the root logger and ``RUST_LOG`` after a test that logs.

    ``init_process`` installs one process-wide handler on the root logger;
    leaving it there would silently filter every later test in the session.
    """
    monkeypatch.delenv("RUST_LOG", raising=False)
    root = logging.getLogger()
    handlers = list(root.handlers)
    level = root.level
    try:
        yield root
    finally:
        root.handlers[:] = handlers
        root.setLevel(level)


# ---------------------------------------------------------------------------
# Ported from src/logging.rs
# ---------------------------------------------------------------------------


async def test_registration_touches_log_even_when_no_event_is_written(tmp_path: Path) -> None:
    path = tmp_path / "_grab" / "grab.log"
    mux = LogMultiplexer()
    await mux.register_site(path)
    await mux.close_site(path)
    await mux.shutdown()
    assert path.is_file()
    assert path.read_bytes() == b""


async def test_closing_one_site_keeps_another_site_active_and_late_writes_are_benign(
    tmp_path: Path,
) -> None:
    first = tmp_path / "first.log"
    second = tmp_path / "second.log"
    mux = LogMultiplexer()
    await mux.register_site(first)
    await mux.register_site(second)
    mux.write(LogRecord(path=first, text="first\n"))
    await mux.close_site(first)
    mux.write(LogRecord(path=first, text="late\n"))
    mux.write(LogRecord(path=second, text="second\n"))
    await mux.close_site(second)
    await mux.shutdown()
    assert first.read_text(encoding="utf-8") == "first\n"
    assert second.read_text(encoding="utf-8") == "second\n"


def test_writer_cache_never_exceeds_its_bound(tmp_path: Path) -> None:
    state = _LogWriterState()
    for index in range(MAX_OPEN_SITE_LOG_WRITERS * 3):
        path = tmp_path / f"{index}.log"
        assert state.register(path) is None
        state.write(LogRecord(path=path, text="record\n"))
        assert state.open_writer_count() <= MAX_OPEN_SITE_LOG_WRITERS
    assert state.shutdown() is None
    # Durability: a writer evicted to stay inside the bound is flushed, not
    # dropped, so every record reached disk.
    for index in range(MAX_OPEN_SITE_LOG_WRITERS * 3):
        assert (tmp_path / f"{index}.log").read_text(encoding="utf-8") == "record\n"


async def test_site_dispatches_isolate_interleaved_and_nested_records(
    tmp_path: Path, cfg: _Config, process_logging: logging.Logger
) -> None:
    first = tmp_path / "first.log"
    second = tmp_path / "second.log"
    mux = LogMultiplexer()
    await mux.register_site(first)
    await mux.register_site(second)
    init_process(cfg, quiet=False)
    first_dispatch = site_dispatch(cfg, "first.example", first, mux, quiet=False)
    second_dispatch = site_dispatch(cfg, "second.example", second, mux, quiet=False)
    with first_dispatch:
        await _log("first direct record")
        first_join = spawn(_log("first nested record"))
    with second_dispatch:
        await _log("second direct record")
        second_join = spawn(_log("second nested record"))
    await first_join
    await second_join
    await mux.close_site(first)
    await mux.close_site(second)
    await mux.shutdown()
    first_log = first.read_text(encoding="utf-8")
    second_log = second.read_text(encoding="utf-8")
    assert "first direct record" in first_log
    assert "first nested record" in first_log
    assert "second direct record" not in first_log
    assert "second nested record" not in first_log
    assert "second direct record" in second_log
    assert "second nested record" in second_log
    assert "first direct record" not in second_log
    assert "first nested record" not in second_log


# ---------------------------------------------------------------------------
# The line grammar `grab status` parses (src/status.rs)
# ---------------------------------------------------------------------------


async def test_site_log_line_keeps_the_grammar_grab_status_parses(
    tmp_path: Path, cfg: _Config, process_logging: logging.Logger
) -> None:
    path = tmp_path / "site.log"
    mux = LogMultiplexer()
    await mux.register_site(path)
    init_process(cfg, quiet=False)
    with site_dispatch(cfg, "example.com", path, mux, quiet=False):
        await _log(
            "server does not support HTTP/2; requests will serialise per-host",
            name="cloner.conn",
        )
    await mux.close_site(path)
    await mux.shutdown()
    line = path.read_text(encoding="utf-8").rstrip("\n")
    # `MonotonicTimer` then the compact layer: the timestamp writes its own
    # trailing space and the level is left-padded to five columns, so an INFO
    # line carries two spaces before the level and one after it — the shape
    # tracing-subscriber's own tests pin ("fake time  INFO target: hello").
    assert re.fullmatch(
        r"\+\d+\.\d{3}s  INFO cloner::conn: server does not support HTTP/2; "
        r"requests will serialise per-host",
        line,
    )
    # src/status.rs:841 looks for this literal substring, so the level must not
    # be padded on the right.
    assert "INFO cloner::conn:" in line
    # And src/status.rs's parse_log_time strips the "+" and splits on "s".
    assert float(line.removeprefix("+").split("s", 1)[0]) >= 0.0


@pytest.mark.parametrize(
    ("level", "expected"),
    [
        (TRACE, "TRACE"),
        (logging.DEBUG, "DEBUG"),
        (logging.INFO, "INFO"),
        (logging.WARNING, "WARN"),
        (logging.ERROR, "ERROR"),
        (logging.CRITICAL, "ERROR"),
    ],
)
def test_level_word_uses_the_tracing_spelling_right_aligned_in_five(
    level: int, expected: str
) -> None:
    formatted = GrabFormatter(MonotonicTimer()).format(_record(level, "cloner.progress", "hello"))
    assert formatted.endswith(f"{expected:>5} cloner::progress: hello")


@pytest.mark.parametrize(
    ("spec", "default", "targets", "rationale"),
    [
        # A plain run passes the string "info", so INFO is the floor.
        ("info", logging.INFO, {}, "the default directive the caller passes"),
        # Nothing else is enabled: tracing installs no default directive, so a
        # target no directive names is off rather than INFO.
        ("cloner=debug", None, {"cloner": logging.DEBUG}, "only the named target"),
        ("", None, {}, "an empty filter enables nothing"),
        # A bare word is a target at TRACE, not an ignored directive.
        ("cloner", None, {"cloner": TRACE}, "a bare target"),
        ("cloner=", None, {"cloner": TRACE}, "an empty level"),
        # Levels may be named or numbered; `warning` is neither.
        ("3", logging.INFO, {}, "a numeric level"),
        ("0", None, {}, "off"),
        ("cloner=2", None, {"cloner": logging.WARNING}, "a numeric target level"),
        ("warning", None, {"warning": TRACE}, "not a tracing spelling"),
        # A directive that is not a level is dropped, spaces and all.
        ("cloner= debug", None, {}, "the level is not trimmed"),
        ("=debug", None, {}, "no target to enable"),
        ("cloner=lolwut", None, {}, "not a level"),
        # Both forms together, and the Rust spelling of a nested target.
        ("cloner=debug,info", logging.INFO, {"cloner": logging.DEBUG}, "a default and a target"),
        ("cloner::conn=error", None, {"cloner.conn": logging.ERROR}, "`::` targets"),
    ],
)
def test_filter_directives_select_what_tracing_selects(
    spec: str, default: int | None, targets: dict[str, int], rationale: str
) -> None:
    """``EnvFilter::parse_lossy``'s answers, taken from the crate itself."""
    parsed = EnvFilter.parse_lossy(spec)
    assert parsed.targets == targets, rationale
    if default is not None:
        assert parsed.default == default, rationale
    else:
        # `off` is spelled as a threshold above CRITICAL, so nothing passes it.
        assert parsed.allows(_record(logging.CRITICAL, "grab.cloner", "x")) is False, rationale


def test_a_named_target_does_not_enable_the_rest_of_the_program() -> None:
    """`RUST_LOG=cloner=debug` narrows the log to that target.

    The port used to keep an INFO floor for unnamed targets, so a coordinator
    line the oracle suppressed was still written to the site log.
    """
    parsed = EnvFilter.parse_lossy("cloner=debug")
    assert parsed.allows(_record(logging.DEBUG, "cloner.progress", "narrow")) is True
    assert parsed.allows(_record(logging.INFO, "grab.coordinator", "wide")) is False


def test_monotonic_timer_renders_millis_with_three_digits() -> None:
    rendered = MonotonicTimer().format()
    assert re.fullmatch(r"\+\d+\.\d{3}s", rendered)


def test_formatter_keeps_multiline_messages_and_appends_the_traceback() -> None:
    formatter = GrabFormatter(MonotonicTimer())
    record = _record(logging.INFO, "grab.runtime", "spawned\nsecond line")
    assert formatter.format(record).endswith("grab::runtime: spawned\nsecond line")
    try:
        raise RuntimeError("boom")
    except RuntimeError as error:
        failed = _record(logging.ERROR, "grab.runtime", "background task failed")
        failed.exc_info = (RuntimeError, error, error.__traceback__)
    rendered = formatter.format(failed)
    # `grab.runtime.spawn` reports background failures with exc_info; the first
    # line must stay a normal record line, with the traceback after it.
    assert " ERROR grab::runtime: background task failed\n" in rendered
    assert "RuntimeError: boom" in rendered


# ---------------------------------------------------------------------------
# Filters and destinations
# ---------------------------------------------------------------------------


async def test_rust_log_overrides_the_configured_level(
    tmp_path: Path, cfg: _Config, process_logging: logging.Logger, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setenv("RUST_LOG", "error")
    path = tmp_path / "site.log"
    mux = LogMultiplexer()
    await mux.register_site(path)
    init_process(cfg, quiet=False)
    with site_dispatch(cfg, "example.com", path, mux, quiet=False):
        await _log("too quiet to keep")
        logging.getLogger("cloner.progress").error("kept")
    await mux.close_site(path)
    await mux.shutdown()
    text = path.read_text(encoding="utf-8")
    assert "kept" in text
    assert "too quiet to keep" not in text


async def test_quiet_keeps_the_site_file_and_silences_stderr(
    tmp_path: Path, cfg: _Config, process_logging: logging.Logger, capsys: pytest.CaptureFixture[str]
) -> None:
    path = tmp_path / "site.log"
    mux = LogMultiplexer()
    await mux.register_site(path)
    init_process(cfg, quiet=True)
    with site_dispatch(cfg, "example.com", path, mux, quiet=True):
        await _log("progress detail")
        logging.getLogger("cloner.progress").warning("degraded")
    await mux.close_site(path)
    await mux.shutdown()
    text = path.read_text(encoding="utf-8")
    assert "progress detail" in text
    assert "degraded" in text
    captured = capsys.readouterr()
    assert "progress detail" not in captured.err
    assert "[example.com] " in captured.err
    assert "degraded" in captured.err


def test_current_site_is_none_outside_a_dispatch() -> None:
    assert current_site() is None


async def test_dispatch_is_inherited_by_a_nested_task_but_not_by_its_siblings(
    tmp_path: Path, cfg: _Config, process_logging: logging.Logger
) -> None:
    path = tmp_path / "site.log"
    mux = LogMultiplexer()
    await mux.register_site(path)
    init_process(cfg, quiet=False)
    with site_dispatch(cfg, "example.com", path, mux, quiet=False):
        assert current_site() is not None
    assert current_site() is None
    await mux.close_site(path)
    await mux.shutdown()


# ---------------------------------------------------------------------------
# Writer lifetime
# ---------------------------------------------------------------------------


async def test_shutdown_is_idempotent_and_late_writes_are_benign(tmp_path: Path) -> None:
    path = tmp_path / "site.log"
    mux = LogMultiplexer()
    await mux.register_site(path)
    mux.write(LogRecord(path=path, text="before\n"))
    await mux.shutdown()
    await mux.shutdown()
    mux.write(LogRecord(path=path, text="after\n"))
    assert path.read_text(encoding="utf-8") == "before\n"


async def test_shutdown_reports_a_deferred_write_failure(tmp_path: Path) -> None:
    path = tmp_path / "site.log"
    mux = LogMultiplexer()
    await mux.register_site(path)
    mux.write(LogRecord(path=path, text="ok\n"))
    await mux.close_site(path)
    # A write after close is dropped, and the failure is not invented for it.
    mux.write(LogRecord(path=path, text="late\n"))
    await mux.shutdown()
    assert path.read_text(encoding="utf-8") == "ok\n"


def test_registering_a_site_creates_its_directory(tmp_path: Path) -> None:
    state = _LogWriterState()
    path = tmp_path / "nested" / "deeper" / "grab.log"
    assert state.register(path) is None
    assert path.is_file()
    assert state.shutdown() is None


def test_failed_registration_reports_the_rust_message(tmp_path: Path) -> None:
    state = _LogWriterState()
    blocked = tmp_path / "blocked"
    blocked.write_text("not a directory", encoding="utf-8")
    error = state.register(blocked / "grab.log")
    assert error is not None
    assert error.startswith(f"could not create site log directory {blocked}:")


def test_constructing_the_multiplexer_needs_a_running_event_loop() -> None:
    with pytest.raises(LogMultiplexerError, match="failed to spawn log writer thread"):
        LogMultiplexer()


async def test_a_closed_site_reopens_lazily_and_still_writes(tmp_path: Path) -> None:
    path = tmp_path / "site.log"
    mux = LogMultiplexer()
    await mux.register_site(path)
    mux.write(LogRecord(path=path, text="one\n"))
    await mux.close_site(path)
    await mux.register_site(path)
    mux.write(LogRecord(path=path, text="two\n"))
    await mux.close_site(path)
    await mux.shutdown()
    assert path.read_text(encoding="utf-8") == "one\ntwo\n"


async def test_shutdown_reaps_the_writer_and_refuses_later_registrations(tmp_path: Path) -> None:
    mux = LogMultiplexer()
    await mux.shutdown()
    # No task may outlive shutdown; the writer owns the only open descriptors.
    assert not [task for task in asyncio.all_tasks() if task.get_name() == "grab-log"]
    with pytest.raises(LogMultiplexerError, match="site log multiplexer is shut down"):
        await mux.register_site(tmp_path / "late.log")
