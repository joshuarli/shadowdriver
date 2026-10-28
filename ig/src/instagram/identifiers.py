from __future__ import annotations

import re

SHORTCODE_ALPHABET = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_"
SAVED_PROFILE_SUFFIX = "-saved"
_USERNAME = re.compile(r"[A-Za-z0-9._]+")
_SHORTCODE = re.compile(rf"[{re.escape(SHORTCODE_ALPHABET)}]+")


def validate_username(username: str) -> str:
    if (
        not isinstance(username, str)
        or len(username) > 30
        or username in {".", ".."}
        or not _USERNAME.fullmatch(username)
    ):
        raise ValueError(f"invalid Instagram username: {username!r}")
    return username


def validate_shortcode(shortcode: str) -> str:
    if not isinstance(shortcode, str) or not _SHORTCODE.fullmatch(shortcode):
        raise ValueError(f"invalid Instagram shortcode: {shortcode!r}")
    return shortcode


def validate_profile_key(key: str) -> str:
    if not isinstance(key, str):
        raise ValueError(f"invalid Instagram profile key: {key!r}")
    username = key.removesuffix(SAVED_PROFILE_SUFFIX)
    validate_username(username)
    return key


def profile_key(username: str, saved: bool | int | str = False) -> str:
    validate_username(username)
    is_saved = saved == "saved" if isinstance(saved, str) else bool(saved)
    return f"{username}{SAVED_PROFILE_SUFFIX}" if is_saved else username
