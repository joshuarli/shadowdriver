"""The whitespace rules the port shares with the Rust string methods.

Python's ``str.strip``/``str.split`` and regex ``\\s`` call U+001C..U+001F
whitespace; Unicode does not, and neither do ``str::trim`` and
``str::split_whitespace``. Every mirrored call site is asserted here for the
byte that tells them apart, and the asset tests below cover the observable
consequence: a ``srcset`` or ``style`` value that carried one of those bytes
was split into several fields, so a reference could be mirrored where the
oracle keeps it whole.
"""

from __future__ import annotations

import pytest

from grab.asset import html
from grab.whitespace import is_whitespace, split_whitespace, trim

#: U+001C INFORMATION SEPARATOR FOUR: whitespace to Python, not to Unicode.
SEPARATOR = "\x1c"

#: The Unicode White_Space property, spelled out so a Python version that
#: changes `str.isspace` cannot quietly change what this module means.
WHITE_SPACE_CODEPOINTS = [
    0x09, 0x0A, 0x0B, 0x0C, 0x0D, 0x20, 0x85, 0xA0, 0x1680,
    0x2000, 0x2001, 0x2002, 0x2003, 0x2004, 0x2005, 0x2006, 0x2007, 0x2008, 0x2009, 0x200A,
    0x2028, 0x2029, 0x202F, 0x205F, 0x3000,
]


def test_the_property_is_unicode_white_space_and_nothing_else() -> None:
    for codepoint in WHITE_SPACE_CODEPOINTS:
        assert is_whitespace(chr(codepoint)), hex(codepoint)
    for codepoint in (0x1C, 0x1D, 0x1E, 0x1F, 0x200B, 0xFEFF, 0x00):
        assert not is_whitespace(chr(codepoint)), hex(codepoint)


def test_trim_stops_at_bytes_python_would_strip() -> None:
    assert trim(f"{SEPARATOR} padded {SEPARATOR}") == f"{SEPARATOR} padded {SEPARATOR}"
    assert trim(" \t padded \n ") == "padded"
    assert trim(SEPARATOR) == SEPARATOR
    assert trim("") == ""


def test_split_whitespace_keeps_runs_python_would_split_on() -> None:
    assert split_whitespace("one two") == ["one", "two"]
    assert split_whitespace("  one \n two  ") == ["one", "two"]
    assert split_whitespace(f"one{SEPARATOR}two") == [f"one{SEPARATOR}two"]
    assert split_whitespace("") == []
    assert split_whitespace(SEPARATOR) == [SEPARATOR]


@pytest.mark.parametrize("separator", ["\x1c", "\x1d", "\x1e", "\x1f"])
def test_a_srcset_entry_holding_a_separator_is_one_field(separator: str) -> None:
    """The separator is part of the reference, not a field break.

    Split on it, `photo.png<sep>2x` becomes a reference plus a descriptor, and
    the reference is rewritten (or fetched) as a different path.
    """
    entry = f"photo.png{separator}2x"
    assert html.merge_srcset_entries(entry) == [entry]
    # One field, so the entry carries no descriptor: it scores 0 and loses to a
    # plain-space entry that scores 1. Split on the separator it would score 2
    # and win, and `photo.png` would be mirrored as the high-resolution source.
    assert html.highest_resolution_srcset_entry([entry, "other.png 1x"]) == "other.png 1x"


def test_a_hidden_style_holding_a_separator_is_not_compacted_away() -> None:
    assert html.is_hiding_style("display:none") is True
    assert html.is_hiding_style("display:\x1cnone") is False
