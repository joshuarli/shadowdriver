"""robots.txt parsing and matching, plus page-level ``<meta name="robots">``.

Port of ``src/robots.rs``, which is the behavioral spec. robots.txt handling is
opt-in via ``--robots`` and off by default. The built-in page disallow patterns
(``urlx.PAGE_DISALLOW``) are always enforced independently; they are not a
substitute for robots.txt.

This module is pure: it parses text and answers questions about paths. Fetching
``/robots.txt`` belongs to the orchestration layer, which decodes the body and
calls `parse` (mirroring ``cloner.rs:4718``), then replaces its stored
`Matcher` with the result.

The two page-level helpers at the bottom (`meta_robots_nofollow`,
`should_enqueue_page_links`) keep the ``--robots`` behavior explicit: a page
marked ``nofollow`` is still saved with its assets, but page links discovered
from it are not enqueued.
"""

from __future__ import annotations

import math
from dataclasses import dataclass
from datetime import timedelta

from grab import whitespace

__all__ = [
    "MAX_ROBOTS_BODY_BYTES",
    "Matcher",
    "Rule",
    "allow_all",
    "allowed",
    "match_pattern",
    "meta_robots_nofollow",
    "parse",
    "should_enqueue_page_links",
]

# The robots parser receives one origin policy document, capped to keep its
# line and directive allocations bounded.
MAX_ROBOTS_BODY_BYTES = 500 * 1024


@dataclass(frozen=True, slots=True)
class Rule:
    """One Allow or Disallow directive."""

    pattern: str
    allow: bool


@dataclass(frozen=True, slots=True)
class Matcher:
    """Answers whether a path may be crawled for one user-agent group.

    ``crawl_delay`` is a `datetime.timedelta` (the stdlib analogue of Rust's
    ``Duration``); ``timedelta(0)`` is ``Duration::ZERO``. ``sitemaps`` are
    collected globally, across every group in the file.
    """

    rules: tuple[Rule, ...] = ()
    sitemaps: tuple[str, ...] = ()
    crawl_delay: timedelta = timedelta(0)


def allow_all() -> Matcher:
    """Return a Matcher that permits every path."""
    return Matcher()


@dataclass(slots=True)
class _Group:
    """Accumulates the rules attached to a set of user-agent lines."""

    agents: list[str]
    rules: list[Rule]
    delay: timedelta


def parse(data: str, agent: str) -> Matcher:
    """Read robots.txt content and return a `Matcher` for ``agent`` (e.g. "grab").

    The most specific matching group is used, falling back to the ``*`` group.
    Sitemaps are collected globally, even outside any group.
    """
    wanted = agent.lower()
    groups: list[_Group] = []
    cur: _Group | None = None
    sitemaps: list[str] = []
    started_rules = False

    for line in _lines(data):
        field = _split_field(_strip_comment(line))
        if field is None:
            continue
        key, val = field
        key = key.lower()
        if key == "user-agent":
            # A user-agent line starts a new group unless it directly follows
            # another user-agent line (a shared agent list).
            if cur is None or started_rules:
                if cur is not None:
                    groups.append(cur)
                cur = _Group(agents=[], rules=[], delay=timedelta(0))
                started_rules = False
            cur.agents.append(val.lower())
        elif key == "allow" and cur is not None:
            cur.rules.append(Rule(pattern=val, allow=True))
            started_rules = True
        elif key == "disallow" and cur is not None:
            cur.rules.append(Rule(pattern=val, allow=False))
            started_rules = True
        elif key == "crawl-delay" and cur is not None:
            delay = _parse_delay(val)
            if delay is not None:
                cur.delay = delay
            started_rules = True
        elif key == "sitemap" and val != "":
            sitemaps.append(val)

    if cur is not None:
        groups.append(cur)

    collected = tuple(sitemaps)
    group = _select_group(groups, wanted)
    if group is None:
        return Matcher(sitemaps=collected)
    return Matcher(rules=tuple(group.rules), sitemaps=collected, crawl_delay=group.delay)


def _select_group(groups: list[_Group], agent: str) -> _Group | None:
    """Pick the group whose agent best matches: longest token wins, else ``*``."""
    star: _Group | None = None
    specific: _Group | None = None
    best_len = -1

    for group in groups:
        for candidate in group.agents:
            if candidate == "*":
                star = group
                continue
            if (agent.startswith(candidate) or candidate in agent) and len(candidate) > best_len:
                best_len = len(candidate)
                specific = group
    return specific if specific is not None else star


def allowed(matcher: Matcher, path: str) -> bool:
    """Report whether ``path`` may be crawled.

    The longest matching rule wins; on a tie, Allow beats Disallow. An empty
    directive value means "allow everything".
    """
    if not path:
        path = "/"
    best_len = -1
    best_allow = True

    for rule in matcher.rules:
        if not rule.pattern:
            # Empty Disallow = allow all; empty Allow is a no-op.
            continue
        if match_pattern(rule.pattern, path):
            length = len(rule.pattern)
            if length > best_len or (length == best_len and rule.allow):
                best_len = length
                best_allow = rule.allow
    if best_len < 0:
        return True
    return best_allow


def match_pattern(pattern: str, path: str) -> bool:
    """Match a robots path pattern against ``path``.

    ``*`` matches any run of characters, and a trailing ``$`` anchors the match
    to the end of the path. Unanchored patterns are prefixes, which is why
    ``/private`` also disallows ``/private/more``.

    Rust slices ``&str`` by byte offset here; this port indexes by code point,
    which differs only for non-ASCII patterns whose byte length is not their
    character length.
    """
    anchored = pattern.endswith("$")
    if anchored:
        pattern = pattern[:-1]
    segs = pattern.split("*")
    pos = 0

    for i, seg in enumerate(segs):
        if not seg:
            continue
        if i == 0:
            if not path.startswith(seg, pos):
                return False
            pos += len(seg)
            continue
        idx = path.find(seg, pos)
        if idx < 0:
            return False
        pos = idx + len(seg)

    if anchored:
        last = next((seg for seg in reversed(segs) if seg), None)
        if last is not None and not path.endswith(last):
            return False
        # A pattern with no trailing wildcard must consume the whole path.
        if not pattern.endswith("*") and pos != len(path):
            return False
    return True


def meta_robots_nofollow(name: str, content: str) -> bool:
    """Report whether a ``<meta name=... content=...>`` pair requests nofollow.

    Mirrors ``src/asset/html.rs:566-581``: only ``name="robots"`` is considered
    and ``content`` is a comma-separated token list, each token trimmed. The
    caller gates this on ``--robots`` (``respect_meta_robots``), exactly as the
    Rust gates the element handler.
    """
    if name.lower() != "robots":
        return False
    return any(whitespace.trim(token).lower() == "nofollow" for token in content.split(","))


def should_enqueue_page_links(*, respect_robots: bool, meta_robots_nofollow: bool) -> bool:
    """Report whether page links discovered on a page may be enqueued.

    With ``--robots``, a page whose ``<meta name="robots">`` says ``nofollow``
    is still saved along with its assets, but page links discovered from that
    page are not enqueued.
    """
    return not (respect_robots and meta_robots_nofollow)


def _lines(data: str) -> list[str]:
    """Split like Rust's ``str::lines``: on ``\\n``, dropping a trailing ``\\r``.

    ``str.splitlines`` would also split on ``\\v``, ``\\f``, ``\\x1c``-``\\x1e``,
    ``\\x85``, ``\\u2028`` and ``\\u2029``, which Rust does not.
    """
    out = data.split("\n")
    if out and out[-1] == "":
        out.pop()
    return [line.removesuffix("\r") for line in out]


def _strip_comment(line: str) -> str:
    idx = line.find("#")
    return line if idx < 0 else line[:idx]


def _split_field(line: str) -> tuple[str, str] | None:
    """Split ``key: value`` at the first colon; None when there is no key."""
    line = whitespace.trim(line)
    key, sep, val = line.partition(":")
    if not sep:
        return None
    key = whitespace.trim(key)
    val = whitespace.trim(val)
    if not key:
        return None
    return key, val


def _parse_delay(val: str) -> timedelta | None:
    """Parse a Crawl-delay directive; None when invalid or non-positive.

    Rust would panic building a ``Duration`` from a non-finite value
    (``robots.rs:233``); this port treats NaN and infinity as invalid instead,
    since a hostile ``Crawl-delay`` line must not abort a crawl. A finite value
    too large for a ``timedelta`` is the same kind of unruly line — it used to
    raise ``OverflowError`` out of :func:`parse` and fail the whole site — so it
    is invalid here for the same reason.
    """
    try:
        secs = float(whitespace.trim(val))
    except ValueError:
        return None
    if not math.isfinite(secs) or secs <= 0.0 or secs > timedelta.max.total_seconds():
        return None
    return timedelta(seconds=secs)
