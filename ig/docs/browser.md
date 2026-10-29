# Browser

Shadowdriver launches and owns the persistent isolated Chromium profile at `~/.cache/shadowdriver/ig-chromium-profile`. The scraper must not use or stop a personal browser profile. `ig kill` delegates to Shadowdriver's managed-browser shutdown.

Browser operations default to headless mode. Use `--live` on supported commands or `ig login` to show the managed browser while interacting with Instagram. `ig doctor` reports the managed profile, process, port, and log state.

## Fingerprint

The expected baseline is a macOS ARM desktop running Chrome. `ig fingerprint` reports the browser and host surfaces and warns when they differ from the expected baseline; `ig fingerprint --live` probes a visible browser.

The probe checks page and worker consistency, automation exposure, language, platform, viewport and screen, request headers, touch support, plugins, permissions, fonts, media devices, canvas, audio, and WebGL. Expected page values include `MacIntel`, `en-US`/`en`, a 1920×1080 viewport, device-pixel ratio 1, and no touch points. On a non-ARM host, the macOS baseline is not considered trusted.

When browser setup changes, keep its persona and the probe aligned and check both headless and visible modes. Prefer native platform behavior; JavaScript overrides are only a compatibility layer.
