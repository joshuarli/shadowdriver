from __future__ import annotations

import urllib.parse
from pathlib import Path

from instagram.identifiers import profile_key as make_profile_key
from instagram.identifiers import validate_profile_key, validate_shortcode
from instagram.paths import DEFAULT_MEDIA_DIR, confined_path

MEDIA_DIR = DEFAULT_MEDIA_DIR


def media_ext(post_type: str | None) -> str:
    return ".mp4" if post_type == "video" else ".jpg"


def media_url_ext(post_type: str | None, url: str | None = None) -> str:
    """Extension for a media file, refining the post-type default with the URL path."""
    if post_type == "video":
        return ".mp4"
    if url:
        suffix = Path(urllib.parse.urlparse(url).path).suffix.lower()
        if suffix in {".mp4", ".mov", ".m4v", ".webm"}:
            return ".mp4"
    return media_ext(post_type)


def dest_path(
    shortid: str,
    idx: int,
    total: int,
    ext: str,
    media_dir: str | Path = MEDIA_DIR,
    profile: str | None = None,
) -> Path:
    validate_shortcode(shortid)
    if profile is not None:
        validate_profile_key(profile)
    name = f"{shortid}{ext}" if total == 1 else f"{shortid}_{idx + 1}{ext}"
    base = Path(media_dir)
    if profile:
        relative = Path("by-profile") / profile / name
    else:
        relative = Path(shortid[-2:].lower()) / name
    return confined_path(base, relative)


def media_path(
    shortid: str,
    post_type: str | None,
    idx: int,
    total: int,
    media_dir: str | Path = MEDIA_DIR,
    url: str | None = None,
    profile: str | None = None,
) -> Path:
    return dest_path(shortid, idx, total, media_url_ext(post_type, url), media_dir=media_dir, profile=profile)


def profile_key(username: str, saved: bool | str = False) -> str:
    """Archive key for a profile's media directory (e.g. 'alice' or 'alice-saved')."""
    return make_profile_key(username, saved)
