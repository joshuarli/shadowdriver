from __future__ import annotations

from pathlib import Path

from instagram.media import MEDIA_DIR
from instagram.site_builder import ThumbnailGenerationError, build


def _build_site(media_dir: str | Path = MEDIA_DIR) -> None:
    try:
        build(media_dir=media_dir)
    except ThumbnailGenerationError as exc:
        raise SystemExit(f"thumbnail generation failed: {exc}") from exc
