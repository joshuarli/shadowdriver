"""Regression tests for the standard-library wheel verifier."""

import importlib.util
from pathlib import Path
from typing import Any
from zipfile import ZipFile

import pytest

_VERIFY_WHEEL_PATH = Path(__file__).parents[1] / "tools" / "verify_wheel.py"
_VERIFY_WHEEL_SPEC = importlib.util.spec_from_file_location("shadowdriver_verify_wheel", _VERIFY_WHEEL_PATH)
if _VERIFY_WHEEL_SPEC is None or _VERIFY_WHEEL_SPEC.loader is None:
    raise AssertionError(f"unable to load {_VERIFY_WHEEL_PATH}")
_VERIFY_WHEEL_MODULE = importlib.util.module_from_spec(_VERIFY_WHEEL_SPEC)
_VERIFY_WHEEL_SPEC.loader.exec_module(_VERIFY_WHEEL_MODULE)
verify_wheel: Any = _VERIFY_WHEEL_MODULE.verify_wheel


def make_wheel(
    directory: Path,
    *,
    version: str = "0.1.0",
    filename_version: str | None = None,
    tag: str = "cp315-abi3-macosx_11_0_arm64",
    requires_python: str = ">=3.15",
    license_file: bool = True,
    extra_files: tuple[str, ...] = (),
) -> Path:
    filename_version = filename_version or version
    path = directory / f"shadowdriver-{filename_version}-{tag}.whl"
    dist_info = f"shadowdriver-{version}.dist-info"
    metadata = "\n".join(
        [
            "Metadata-Version: 2.4",
            "Name: shadowdriver",
            f"Version: {version}",
            f"Requires-Python: {requires_python}",
            "License-Expression: MIT",
            *(["License-File: LICENSE"] if license_file else []),
            "",
        ]
    ).encode()
    wheel = f"Wheel-Version: 1.0\nGenerator: test\nTag: {tag}\n".encode()
    names = [
        "shadowdriver/__init__.py",
        "shadowdriver/_native.abi3.so",
        "shadowdriver/_native.pyi",
        "shadowdriver/py.typed",
        f"{dist_info}/METADATA",
        f"{dist_info}/WHEEL",
        f"{dist_info}/RECORD",
        *extra_files,
    ]
    if license_file:
        names.append(f"{dist_info}/licenses/LICENSE")
    with ZipFile(path, "w") as archive:
        for name in names:
            content = metadata if name.endswith("/METADATA") else wheel if name.endswith("/WHEEL") else b""
            archive.writestr(name, content)
    return path


def test_valid_wheel_passes(tmp_path: Path) -> None:
    assert verify_wheel(make_wheel(tmp_path), None) == 0


@pytest.mark.parametrize(
    ("kwargs", "expected"),
    [
        ({"tag": "cp314-abi3-macosx_11_0_arm64"}, "cp315-abi3"),
        ({"requires_python": ">=3.14"}, "Requires-Python"),
        ({"extra_files": ("Cargo.toml",)}, "forbidden"),
        ({"extra_files": ("target/junk",)}, "forbidden"),
        ({"extra_files": ("shadowdriver.abi3.so",)}, "unexpected native"),
        ({"filename_version": "0.2.0"}, "filename version"),
        ({"tag": "cp315-abi3-win_amd64"}, "unsupported platform"),
        ({"license_file": False}, "License-File"),
    ],
)
def test_invalid_wheels_fail(
    tmp_path: Path, kwargs: dict[str, Any], expected: str, capsys: pytest.CaptureFixture[str]
) -> None:
    assert verify_wheel(make_wheel(tmp_path, **kwargs), None) == 1
    assert expected in capsys.readouterr().err
