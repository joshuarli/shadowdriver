import os
from pathlib import Path
from urllib.parse import quote

import pytest
from conftest import requires_staged_chromium

import shadowdriver


@pytest.mark.asyncio
@requires_staged_chromium
async def test_passive_native_policy_preserves_first_script_surfaces(tmp_path: Path) -> None:
    binary = Path(os.environ["SHADOWDRIVER_CHROMIUM_BINARY"]).resolve(strict=True)
    browser_work = Path(__file__).resolve().parents[3] / "chromium-build" / ".work"
    assert binary.is_relative_to(browser_work.resolve(strict=True))
    script = """<script>
window.firstObservation = {
  webdriver: navigator.webdriver,
  userAgent: navigator.userAgent,
  globals: Object.getOwnPropertyNames(window).filter(key => /^__(grab|shadowdriver)/.test(key)),
  attachShadow: String(Element.prototype.attachShadow)
};
</script>"""
    browser, tab = await shadowdriver.ensure_browser(
        backend="native",
        binary=binary,
        profile_dir=tmp_path / "profile",
        persistent=False,
        identity_mode=shadowdriver.BrowserIdentityMode.BROWSER_NATIVE,
        instrumentation=shadowdriver.BrowserInstrumentation.PASSIVE,
        native_compatibility=shadowdriver.NativeCompatibilityMode.ENABLED,
    )
    try:
        await tab.navigate(f"data:text/html,{quote(script)}", wait="complete")
        await tab.document_ready()
        observed = await tab.evaluate("window.firstObservation")
        assert observed["webdriver"] is False
        assert "Headless" not in observed["userAgent"]
        assert observed["globals"] == []
        assert observed["attachShadow"] == "function attachShadow() { [native code] }"
        with pytest.raises(shadowdriver.BackendError, match="instrumented capture"):
            await tab.ready()
        provenance = await browser.provenance()
        assert provenance["instrumentation"] == "passive"
        assert provenance["native_compatibility"] == "enabled"
        assert provenance["launch_policy_verified"] is True
        assert provenance["capture_components"] == []
    finally:
        await tab.close()
        await browser.close(terminate=True)
