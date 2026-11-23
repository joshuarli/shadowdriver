from __future__ import annotations

import os
from pathlib import Path

IG_ROOT = Path(__file__).resolve().parents[2]
DATA_ROOT = Path(os.environ["IG_DATA_DIR"]).expanduser() if "IG_DATA_DIR" in os.environ else IG_ROOT
DEFAULT_DB_PATH = DATA_ROOT / "instagram.db"
DEFAULT_MEDIA_DIR = DATA_ROOT / "site" / "images"
DEFAULT_SITE_DIR = DATA_ROOT / "site"


def confined_path(root: str | Path, relative: str | Path, *, follow_leaf: bool = True) -> Path:
    """Return a path under root, rejecting parent traversal and escaping symlinks."""
    relative_path = Path(relative)
    if relative_path.is_absolute() or ".." in relative_path.parts:
        raise ValueError(f"path escapes root: {relative_path}")

    root_path = Path(root)
    candidate = root_path / relative_path
    try:
        resolved_root = root_path.resolve()
        resolved_candidate = (
            candidate.resolve(strict=False)
            if follow_leaf
            else candidate.parent.resolve(strict=False) / candidate.name
        )
        resolved_candidate.relative_to(resolved_root)
    except (OSError, RuntimeError, ValueError) as exc:
        raise ValueError(f"path escapes root: {relative_path}") from exc
    return candidate
