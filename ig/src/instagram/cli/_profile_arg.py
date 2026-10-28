from __future__ import annotations

from instagram.identifiers import validate_username


def profile_arg(value: str, *, command: str) -> str:
    if not value.startswith("@") or len(value) == 1:
        raise ValueError(f"{command} expects @profile")
    username = value[1:]
    try:
        validate_username(username)
    except ValueError:
        raise ValueError(f"{command} expects @profile") from None
    return username
