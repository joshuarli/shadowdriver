"""Archive code must not change account state; `ig follow` is the only command that does."""

import re
from pathlib import Path

SOURCE = Path(__file__).resolve().parent.parent / "src" / "instagram"
INPUT = re.compile(r"\.click\(|dispatchMouseEvent|Input\.dispatch|new MouseEvent|\.submit\(\)")
ALLOWED = {
    ("scraper.py", "article button[aria-label=\\\"Next\\\"]"),
    ("cli/follow.py", "el.click();"),
}


def test_every_synthetic_input_is_an_allowed_read_navigation_or_the_follow_command():
    found = set()
    for path in sorted(SOURCE.rglob("*")):
        if path.suffix not in {".py", ".js"}:
            continue
        for line in path.read_text().splitlines():
            if INPUT.search(line):
                relative = path.relative_to(SOURCE).as_posix()
                match = next((needle for name, needle in ALLOWED if name == relative and needle in line), None)
                assert match is not None, f"unreviewed synthetic input in {relative}: {line.strip()}"
                found.add((relative, match))
    assert found == ALLOWED
