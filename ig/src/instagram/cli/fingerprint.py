from __future__ import annotations

import json
import platform
import re
import sys

from instagram import bctl
from instagram.browser import browser_session
from instagram.scraper import read_js

_FINGERPRINT_JS = read_js("fingerprint.js")


def _host_fingerprint() -> dict:
    return {"system": platform.system(), "machine": platform.machine(), "release": platform.release()}


def _fingerprint_report(fp: dict, backend: str, host: dict) -> dict:
    results = {}

    def record(name, category, detail):
        results[name] = {"category": category, "detail": detail}

    def check(name, keys, predicate, detail):
        if any(key not in fp or fp[key] is None for key in keys):
            record(name, "not_measured", "required capture field missing")
        else:
            record(name, "expected" if predicate() else "unexpectedly_inconsistent", detail)

    check("webdriver", ["webdriver"], lambda: fp["webdriver"] is False,
          "navigator.webdriver should be false")
    for prop in ("webdriver", "language", "languages", "platform", "hardwareConcurrency", "deviceMemory", "plugins", "mimeTypes"):
        descriptor = fp.get("descriptors", {}).get(prop)
        if not isinstance(descriptor, dict) or descriptor.get("getterNative") is None:
            record("descriptor." + prop, "not_measured", "getter descriptor unavailable")
        else:
            record("descriptor." + prop, "expected" if descriptor["getterNative"] else "unexpectedly_inconsistent", "native getter")

    system = "Linux" if backend == "bctl" else host.get("system")
    def identity_matches():
        ua, nav, ch = fp["userAgent"], fp["platform"], fp["userAgentData"]
        expected = {"Linux": ("Linux", "Linux", "Linux"), "Darwin": ("Macintosh", "MacIntel", "macOS"), "Windows": ("Windows", "Win", "Windows")}.get(system)
        version = re.search(r"(?:Chrome|Chromium)/(\d+)", ua)
        brands = ch.get("brands", [])
        chromium = [item.get("version") for item in brands if item.get("brand") == "Chromium"]
        return bool(expected and expected[0] in ua and nav.startswith(expected[1]) and ch.get("platform") == expected[2] and version and version.group(1) in chromium)
    check("identity", ["userAgent", "platform", "userAgentData"], identity_matches, f"UA, platform and UA-CH agree with {system}")
    ch = fp.get("userAgentData")
    arch = ch.get("architecture") if isinstance(ch, dict) else None
    bits = ch.get("bitness") if isinstance(ch, dict) else None
    machine = host.get("machine", "").lower()
    expected_arch = "arm" if machine in {"arm64", "aarch64"} else "x86" if machine in {"x86_64", "amd64"} else None
    if not arch or not bits or not expected_arch:
        record("architecture", "not_measured", "UA-CH architecture or host architecture unavailable")
    else:
        record("architecture", "expected" if arch == expected_arch and bits == "64" else "unexpectedly_inconsistent", "UA-CH architecture agrees with backend host")
    check("language", ["language", "languages"], lambda: bool(fp["languages"]) and fp["language"] == fp["languages"][0], "language is first navigator language")
    check("geometry", ["inner", "outer", "screen", "devicePixelRatio"],
          lambda: len(fp["inner"]) >= 2 and len(fp["outer"]) >= 2 and len(fp["screen"]) >= 2 and all(x > 0 for x in fp["inner"][:2] + fp["screen"][:2]) and all(a >= b for a, b in zip(fp["outer"][:2], fp["inner"][:2])) and fp["devicePixelRatio"] > 0,
          "positive dimensions and outer window contains viewport")
    check("automationGlobals", ["automationGlobals"], lambda: not fp["automationGlobals"], "automation globals absent")
    check("visibility", ["hidden", "visibilityState"], lambda: fp["hidden"] is False and fp["visibilityState"] == "visible", "document is visible")
    worker = fp.get("worker")
    for key in ("userAgent", "platform", "language", "languages", "hardwareConcurrency", "deviceMemory", "maxTouchPoints"):
        name = "worker." + key
        if not isinstance(worker, dict) or worker.get("error") or key not in worker or key not in fp:
            record(name, "not_measured", "page or worker value unavailable")
        else:
            record(name, "expected" if worker[key] == fp[key] else "unexpectedly_inconsistent", "worker agrees with page")
    headers = fp.get("headers", {})
    headers = headers.get("headers", {}) if isinstance(headers, dict) else {}
    headers = {k.lower(): v for k, v in headers.items()} if isinstance(headers, dict) else {}
    for key, field in (("user-agent", "userAgent"), ("accept-language", "languages")):
        name = "headers." + key
        if key not in headers or field not in fp or not fp[field]:
            record(name, "not_measured", "request header or navigator value unavailable")
        else:
            actual = headers[key]
            matches = actual == fp[field] if key == "user-agent" else [v.split(";", 1)[0].strip().lower() for v in actual.split(",")] == [v.lower() for v in fp[field]]
            record(name, "expected" if matches else "unexpectedly_inconsistent", "request agrees with navigator")
    for prop, cls in (("plugins", "[object PluginArray]"), ("mimeTypes", "[object MimeTypeArray]")):
        check(prop + ".structure", [prop + "Class", prop + "Instance"],
              lambda prop=prop, cls=cls: fp[prop + "Class"] == cls and fp[prop + "Instance"] is True,
              "native array structure")
    webgl = fp.get("webgl")
    if not isinstance(webgl, dict):
        record("webgl", "not_measured", "WebGL probe unavailable")
    elif webgl.get("error") or not webgl.get("renderer"):
        record("webgl", "unsupported", "WebGL renderer unavailable")
    elif backend == "bctl":
        renderer = webgl["renderer"].lower()
        record("webgl", "expected" if "angle" in renderer and "swiftshader" in renderer else "unexpectedly_inconsistent", "Hydrogen uses ANGLE and SwiftShader")
    else:
        record("webgl", "expected", "renderer observed")
    for key in ("canvas", "audio", "mediaDevices", "fonts", "plugins", "mimeTypes", "hardwareConcurrency", "deviceMemory", "maxTouchPoints", "notificationPermission", "timezone", "timezoneOffset"):
        value = fp.get(key)
        if key not in fp:
            record(key, "not_measured", "capture field missing")
        elif value is None or isinstance(value, dict) and value.get("error"):
            record(key, "unsupported", "surface unavailable")
        else:
            record(key, "expected", "surface observed; no fixed fingerprint assumed")
    return {"backend": backend, "host": host, "surfaces": results}


def _fingerprint_warnings(fp: dict, host: dict | None = None) -> list[str]:
    report = _fingerprint_report(fp, "native" if host else "bctl", host or {})
    return [f"{name}: {result['detail']}" for name, result in report["surfaces"].items() if result["category"] == "unexpectedly_inconsistent"]


async def _fingerprint(*, live: bool = False, extensions: list[str] | None = None, ublock: bool = True, url: str = "https://example.com/") -> None:
    async with browser_session(headless=not live, extensions=extensions, ublock=ublock) as (_browser, tab):
        await tab.activate()
        await tab.navigate(url, wait="complete")
        fingerprint = await tab.evaluate(_FINGERPRINT_JS)
        host = _host_fingerprint()
        backend = bctl.backend.get().value
        fingerprint["host"] = host
        fingerprint["backend"] = backend
        fingerprint["mode"] = "headful" if live or backend == "bctl" else "headless"
        fingerprint["report"] = _fingerprint_report(fingerprint, backend, host)
        print(json.dumps(fingerprint, indent=2, sort_keys=True))
        for name, result in fingerprint["report"]["surfaces"].items():
            if result["category"] == "unexpectedly_inconsistent":
                print(f"warning: {name}: {result['detail']}", file=sys.stderr)
