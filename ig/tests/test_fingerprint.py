import json
from pathlib import Path

from instagram.cli.fingerprint import _fingerprint_report, _fingerprint_warnings

FIXTURES = Path(__file__).parent / "fixtures" / "fingerprint"


def capture(name):
    return json.loads((FIXTURES / f"{name}.json").read_text())


def test_hydrogen_false_webdriver_and_native_descriptor():
    fp = capture("hydrogen")
    report = _fingerprint_report(fp, "bctl", {"system": "Darwin", "machine": "arm64"})
    assert report["surfaces"]["webdriver"]["category"] == "expected"
    assert report["surfaces"]["architecture"]["category"] == "expected"
    assert report["surfaces"]["webgl"]["category"] == "expected"
    assert not any("webdriver" in warning for warning in _fingerprint_warnings(fp))
    fp["webdriver"] = True
    fp["descriptors"]["webdriver"]["getterNative"] = False
    warnings = _fingerprint_warnings(fp)
    assert any(w.startswith("webdriver:") for w in warnings)
    assert any(w.startswith("descriptor.webdriver:") for w in warnings)


def test_native_macos_and_linux_identity():
    mac = capture("macos")
    assert _fingerprint_report(mac, "native", {"system": "Darwin", "machine": "arm64"})["surfaces"]["identity"]["category"] == "expected"
    linux = capture("hydrogen")
    linux.update(inner=[1024, 768], outer=[1024, 768], screen=[1024, 768, 1024, 768, 24, 24], devicePixelRatio=2, plugins=[], mimeTypes=[])
    report = _fingerprint_report(linux, "native", {"system": "Linux", "machine": "aarch64"})
    assert report["surfaces"]["identity"]["category"] == "expected"
    assert report["surfaces"]["geometry"]["category"] == "expected"
    assert report["surfaces"]["plugins"]["category"] == "expected"


def test_missing_and_inconsistent_fields_are_categorized():
    fp = capture("hydrogen")
    del fp["canvas"]
    fp["pluginsInstance"] = False
    fp["worker"]["language"] = "fr"
    fp["headers"]["headers"]["Accept-Language"] = "fr"
    surfaces = _fingerprint_report(fp, "bctl", {"machine": "arm64"})["surfaces"]
    assert surfaces["canvas"]["category"] == "not_measured"
    assert surfaces["plugins.structure"]["category"] == "unexpectedly_inconsistent"
    assert surfaces["worker.language"]["category"] == "unexpectedly_inconsistent"
    assert surfaces["headers.accept-language"]["category"] == "unexpectedly_inconsistent"
    assert all(set(result) == {"category", "detail"} and result["category"] in {"expected", "unsupported", "intentionally_altered", "unexpectedly_inconsistent", "not_measured"} for result in surfaces.values())
