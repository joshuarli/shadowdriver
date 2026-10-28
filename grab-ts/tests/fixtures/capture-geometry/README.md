# Capture geometry fixture

This page isolates runtime carousel positioning. The mirror contract is that
the selected slide remains visible and capture-only displacement does not
leave the offline page empty.

The checked-in baselines use the screenshot helper's fixed 1280×1000 viewport
and shadowdriver Chromium startup flags. Byte identity holds only for one font
stack and rasterizer, so each platform has its own: `baseline.png` was rendered
on macOS (Apple's Times), `baseline-linux.png` by the bundled musl Chromium from
`chromium-build`, whose Noto-only font set has no Times-metric face and so
renders the default family in Noto Sans. Regenerate the current platform's file
only after an intentional visual review with `GRAB_UPDATE_VISUAL_BASELINE=1`.
