"""Rust's string whitespace rules, for the places the port mirrors them.

``str::trim``, ``str::split_whitespace`` and ``char::is_whitespace`` all ask
the Unicode ``White_Space`` property; :func:`trim`, :func:`split_whitespace`
and :func:`is_whitespace` here ask exactly that.

Python's own ``str.strip``/``str.split``/``re``-``\\s`` answer a slightly
different question — they also call U+001C..U+001F whitespace, which Unicode
does not. A ``srcset`` entry, a ``style`` declaration or a ``rel`` token
carrying one of those four bytes is therefore one field to the Rust and
several here, and a reference can be split, trimmed or mirrored differently
from the oracle. Every port site that mirrors one of those Rust calls goes
through this module.
"""

from __future__ import annotations

from typing import Final

__all__ = ["is_whitespace", "split_whitespace", "trim", "trim_start"]

#: The Unicode White_Space property, written as escapes because most of it is
#: invisible: tab through return, space, NEL, no-break space, ogham space mark,
#: the en-quad..hair-space run, the line and paragraph separators, the two
#: narrow spaces and ideographic space. Note what is *absent* — U+001C
#: INFORMATION SEPARATOR FOUR through U+001F, U+200B ZERO WIDTH SPACE, U+FEFF —
#: which is exactly what `str.isspace` disagrees about.
_WHITE_SPACE: Final[frozenset[str]] = frozenset(
    "\t\n\x0b\x0c\r\u0020\u0085\u00a0\u1680"
    + "".join(chr(code) for code in range(0x2000, 0x200B))
    + "\u2028\u2029\u202f\u205f\u3000"
)


def is_whitespace(character: str) -> bool:
    """``char::is_whitespace``."""
    return character in _WHITE_SPACE


def trim(text: str) -> str:
    """``str::trim``."""
    start = 0
    end = len(text)
    while start < end and text[start] in _WHITE_SPACE:
        start += 1
    while end > start and text[end - 1] in _WHITE_SPACE:
        end -= 1
    return text[start:end]


def trim_start(text: str) -> str:
    """``str::trim_start``."""
    start = 0
    end = len(text)
    while start < end and text[start] in _WHITE_SPACE:
        start += 1
    return text[start:]


def split_whitespace(text: str) -> list[str]:
    """``str::split_whitespace``: maximal runs of non-whitespace, no empties."""
    fields: list[str] = []
    current: list[str] = []
    for character in text:
        if character in _WHITE_SPACE:
            if current:
                fields.append("".join(current))
                current = []
            continue
        current.append(character)
    if current:
        fields.append("".join(current))
    return fields
