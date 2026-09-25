# CDP concurrency performance report

Date: 2026-08-29

## Environment

| Field | Value |
| --- | --- |
| Hardware | Apple M1 Pro, 32 GiB RAM |
| OS | macOS 26.5.2 (25F84) |
| Chromium | 150.0.7871.46 |
| Shadowdriver baseline commit | `9b571cab125dec1bc3309a5c7bad1154cfee6935` |
| Grab commit | `3b85d324c9d5c15ce07bb5ddfc33c6ffc8982a33` |
| Optimized revision | Uncommitted working tree containing this transport implementation |
| Workload | 128 query-distinct browser-rendered pages, two SVG responses per page, 32 workers/tabs, release build |

## Status

No before/after throughput comparison is reported yet. The optimized 32-tab
acceptance workload must complete without a browser or capture failure before
a baseline comparison is meaningful.

The first attempts found these concrete blockers:

| Attempt | Result |
| --- | --- |
| Ungated dedicated-tab startup | `Resource temporarily unavailable` while upgrading a tab CDP WebSocket after 95.37 s |
| Upgrade retry only | Render timeout after 95.02 s |
| Per-tab body limit 2 | A page returned zero of its two required captured SVG bodies after 182.70 s |
| Per-tab body limit 1 and 60 s body drain | Chromium reported no document network response after 175.35 s |
| Full target-startup gate | Same missing document response after 146.90 s |

These are failures, not performance results. The transport metrics and stress
harness are deliberately retained so the next investigation can distinguish
browser target startup, document navigation, and response-body capture rather
than relying on wall-clock time alone.

## Required next measurement

After the 32-tab acceptance test is clean, run alternating release samples
against the baseline commit and the optimized tree at 1, 8, 32, and 64 tabs.
At 32 tabs also sweep per-tab body limits 1, 2, 4, and 8. Record median
elapsed time, pages/second, CDP lock wait, queue high-water, body high-water,
JSON parse cost, peak RSS, and zero timeout/drop/late-response counts.

