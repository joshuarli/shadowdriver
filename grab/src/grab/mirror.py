"""Root-relative filesystem operations for mirror artifacts."""

from __future__ import annotations

import hashlib
import logging
import os
import secrets
import stat
from collections.abc import Callable
from pathlib import Path, PurePosixPath
from typing import BinaryIO

_log = logging.getLogger(__name__)


class MirrorPublicationError(OSError):
    """A mirror publication failed at a named filesystem operation."""

    def __init__(self, operation: str, cause: OSError) -> None:
        self.operation = operation
        self.cause = cause
        super().__init__(f"{operation}: {cause}")


class CopyLimitExceededError(Exception):
    """A streamed source grew beyond the limit before it could be published."""

    def __init__(self, limit: int) -> None:
        self.limit = limit
        super().__init__(f"source exceeds the {limit}-byte limit")


def atomic_write(root: Path, relative: str, data: bytes) -> None:
    """Replace one mirror file without following child-directory symlinks."""
    digest = hashlib.sha256(data).hexdigest()

    def write(handle: BinaryIO) -> tuple[int, str]:
        if handle.write(data) != len(data):
            raise OSError("short write")
        return len(data), digest

    _atomic_publish(root, relative, write)


def atomic_copy(
    root: Path,
    relative: str,
    source: Path,
    *,
    max_bytes: int = 0,
) -> tuple[int, str]:
    """Copy a streamed body into a staged mirror file and atomically publish it."""

    def write(handle: BinaryIO) -> tuple[int, str]:
        digest = hashlib.sha256()
        size = 0
        with source.open("rb") as input_:
            while chunk := input_.read(64 * 1024):
                if max_bytes > 0 and size + len(chunk) > max_bytes:
                    raise CopyLimitExceededError(max_bytes)
                if handle.write(chunk) != len(chunk):
                    raise OSError("short write")
                digest.update(chunk)
                size += len(chunk)
        return size, digest.hexdigest()

    return _atomic_publish(root, relative, write)


def file_info(root: Path, relative: str) -> tuple[int, str]:
    """Return the size and digest of a regular file reached without symlinks."""
    directory_fd, name = _open_parent(root, relative, create=False)
    flags = os.O_RDONLY | os.O_NOFOLLOW
    try:
        descriptor = os.open(name, flags, dir_fd=directory_fd)
        try:
            if not stat.S_ISREG(os.fstat(descriptor).st_mode):
                raise OSError("mirror artifact is not a regular file")
            digest = hashlib.sha256()
            size = 0
            with os.fdopen(descriptor, "rb") as handle:
                while chunk := handle.read(64 * 1024):
                    digest.update(chunk)
                    size += len(chunk)
            return size, digest.hexdigest()
        except BaseException:
            # fdopen takes ownership only after it succeeds.
            try:
                os.close(descriptor)
            except OSError:
                pass
            raise
    finally:
        os.close(directory_fd)


def is_file(root: Path, relative: str) -> bool:
    """Whether a mirror-relative path names a regular file without symlinks."""
    try:
        file_info(root, relative)
    except FileNotFoundError:
        return False
    return True


def read_bytes(root: Path, relative: str) -> bytes:
    """Read a regular mirror file without traversing a child symlink."""
    directory_fd, name = _open_parent(root, relative, create=False)
    try:
        descriptor = os.open(name, os.O_RDONLY | os.O_NOFOLLOW, dir_fd=directory_fd)
        try:
            if not stat.S_ISREG(os.fstat(descriptor).st_mode):
                raise OSError("mirror artifact is not a regular file")
            with os.fdopen(descriptor, "rb") as handle:
                return handle.read()
        except BaseException:
            try:
                os.close(descriptor)
            except OSError:
                pass
            raise
    finally:
        os.close(directory_fd)


def unlink(root: Path, relative: str) -> None:
    """Unlink one mirror entry without following parent-directory symlinks."""
    directory_fd, name = _open_parent(root, relative, create=False)
    try:
        os.unlink(name, dir_fd=directory_fd)
        os.fsync(directory_fd)
    finally:
        os.close(directory_fd)


def _atomic_publish[T](
    root: Path,
    relative: str,
    write: Callable[[BinaryIO], T],
) -> T:
    try:
        directory_fd, name = _open_parent(root, relative, create=True)
    except OSError as cause:
        raise MirrorPublicationError("open parent", cause) from cause
    temporary_name: str | None = None
    descriptor: int | None = None
    operation = "stage"
    try:
        descriptor, temporary_name = _create_staging_file(directory_fd, name)
        handle = os.fdopen(descriptor, "wb")
        descriptor = None
        with handle:
            operation = "write"
            result = write(handle)
            operation = "sync file"
            handle.flush()
            os.fsync(handle.fileno())
        operation = "rename"
        os.replace(temporary_name, name, src_dir_fd=directory_fd, dst_dir_fd=directory_fd)
        temporary_name = None
        operation = "sync directory"
        os.fsync(directory_fd)
        return result
    except OSError as cause:
        raise MirrorPublicationError(operation, cause) from cause
    finally:
        if descriptor is not None:
            try:
                os.close(descriptor)
            except OSError as error:
                _log.warning("could not close mirror staging descriptor: %s", error)
        if temporary_name is not None:
            try:
                os.unlink(temporary_name, dir_fd=directory_fd)
            except OSError as error:
                # The staged file is unreferenced; keep the publication error primary.
                _log.warning("could not remove mirror staging file %s: %s", temporary_name, error)
        try:
            os.close(directory_fd)
        except OSError as error:
            _log.warning("could not close mirror parent directory: %s", error)


def _open_parent(root: Path, relative: str, *, create: bool) -> tuple[int, str]:
    parts = PurePosixPath(relative).parts
    if (
        not relative
        or relative.startswith("/")
        or not parts
        or any(part in ("", ".", "..") for part in parts)
    ):
        raise ValueError(f"refusing to write outside mirror root: {relative}")

    resolved_root = root.resolve()
    if create:
        resolved_root.mkdir(parents=True, exist_ok=True)
    flags = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW
    directory_fd = os.open(resolved_root, flags)
    try:
        for part in parts[:-1]:
            try:
                child_fd = os.open(part, flags, dir_fd=directory_fd)
            except FileNotFoundError:
                if not create:
                    raise
                os.mkdir(part, dir_fd=directory_fd)
                os.fsync(directory_fd)
                child_fd = os.open(part, flags, dir_fd=directory_fd)
            os.close(directory_fd)
            directory_fd = child_fd
    except BaseException:
        os.close(directory_fd)
        raise
    return directory_fd, parts[-1]


def _create_staging_file(directory_fd: int, destination_name: str) -> tuple[int, str]:
    flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW
    for _ in range(10):
        name = f".{destination_name}.{secrets.token_hex(8)}.tmp"
        try:
            return os.open(name, flags, 0o666, dir_fd=directory_fd), name
        except FileExistsError:
            continue
    raise FileExistsError("could not allocate a unique mirror staging file")
