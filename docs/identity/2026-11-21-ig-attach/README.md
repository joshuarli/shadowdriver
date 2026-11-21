# IG controller attachment measurement, 2026-11-21

On macOS, one headless bctl Hydrogen session was measured before and after the
controller change. The base Shadowdriver revision was
`61301df43334c116ae6e7832eda404a530f056dd`. The bctl release binary SHA-256 was
`02a99fc918481a49650f803a1af7a6284aa6ec0215bcd77a7666163c2163faeb`;
the installed `nanos-hydrogen.img` SHA-256 was
`56ee115f4337cba54ae66e9955c06093f556d439864af980c41de521432e683b`.
No credentials, profile data, capability URL, or Instagram page was used.

A fresh `BCTL_HOME` under this worktree referenced the installed runtime and
image. The session `shd48` used its own fresh profile, with private loopback
allowed. A Python HTTP server bound to `127.0.0.1:18764`; the fixture was its
local directory listing. Each capture ran the unchanged IG `fingerprint.js`
after navigating there. Bare captures used a separate raw CDP target and
`Runtime.evaluate`; baseline attached captures used `connect_browser` with
`stealth=True`, then IG `_setup_tab`. After the change the capture used IG's
`ensure_browser` and `new_tab`, substituting only the already running session's
capability acquisition and revocation. Both attachments were disconnected and
reconnected before the final capture. The session was stopped afterward. See
`tools/shd48-capture-{raw.mjs,before.py,after.py}` for capture mechanics;
they use `.work/url`, which contains the uncommitted capability. The header
probe in the collector contacted httpbin.org; it did not contact Instagram.

`python3 tools/fingerprint_diff.py BEFORE AFTER` recursively reports added,
removed and changed JSON values, including headers, worker values, and getter
descriptors. The `before-*-diff.json` and `after-*-diff.json` files compare
each stage against that phase's bare capture. No captured field was redacted;
the local fixture address and public httpbin headers contain no credentials.

| Surface | Baseline observation and classification | After change |
| --- | --- | --- |
| Inner dimensions | 780×493 bare, 1920×1080 after attach, new tab and reconnect; unnecessary fixed viewport, while outer remains 780×580 and screen 800×600 | All three match bare 780×493 |
| UA, platform, language, timezone, worker, headers | Equal in all four captures; Linux UA and worker UA match the request header | Equal in all four captures |
| Navigator descriptors | Equal native getters, including `webdriver` (`false`) | Equal native getters |
| Canvas, audio, fonts, WebGL | Equal; renderer is ANGLE Vulkan SwiftShader | Equal |
| Capture instrumentation | Separate probe: `__grabDocumentStart` appears and `fetch`, `setTimeout`, and `Element.prototype.attachShadow` cease to stringify as native. Unnecessary for IG, which polls document readiness itself | The global is absent and those functions stringify as native in each stage |

The extra probe files use booleans `grab`, `fetch`, `timer`, and `shadow`:
`grab` means the global equals true; the other values mean the function's
`Function.prototype.toString` contains `[native code]`. The baseline extra
probe was measured on the initial attached tab only. The collector does not
examine all API surfaces, so equality here is limited to the collector and
this extra probe. Widevine was not tested. No retained identity override is
claimed to fix an inconsistency. IG's request blocking and network observation
remain intentional application behavior and were not exercised against
Instagram.

## Path trace

At the base revision `connect_browser` creates a crawler external connection
and a fresh tab, not a Chromium Pool. Crawler tab setup enables Page, Runtime,
and Network, installs `document_start.js` and the crawler stealth source, and
sends `Emulation.setDeviceMetricsOverride(1920,1080,1,false)` for each tab.
The crawler stealth generated file is only a function declaration: no call is
made by that preload source, which explains the native webdriver descriptor and
unchanged geometry apart from device metrics. Reconnect repeats this setup on a
new target. The external crawler path sends no `Network.setUserAgentOverride`,
`Emulation.setTimezoneOverride`, or `Emulation.setLocaleOverride`; neither
main frame nor worker gets those Pool child-target overrides. The separate
`chromium/stealth.js` is not on this path. In `chromium.rs`, the child setup
at line 415 installs that Pool script; line 1126 records its provenance and is
not itself an injection. Pool target setup separately installs it when enabled.

After the change, IG requests passive instrumentation and disables crawler
stealth, then clears the device metrics on its initial and subsequent bctl
tabs before navigation. Native IG and Grab retain their existing setup. The
Python API gains optional attachment instrumentation and `Tab.clear_viewport`;
existing attachment defaults are unchanged.
