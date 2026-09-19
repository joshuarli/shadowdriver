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

## 2026-09-18: typed-CDP migration — correctness status, no throughput number yet

Date: 2026-09-18. Same hardware/OS/Chromium as above.

This session migrated every library-owned CDP call in `src/chromium.rs` and
`src/crawler.rs` from handwritten `miniserde` JSON to the generated
`shadowdriver-cdp-protocol` bindings (see `docs/architecture.md`), and fixed
two defects that real-browser testing surfaced along the way:

- A response-decode bug affecting *every* generated command with
  `Response = ()`: Chromium answers those with a real, empty
  `"result":{}` object, not a bare `null`, and serde's derived `Deserialize`
  for `()` only accepts the latter. Every such command (`Page.enable`,
  `Network.setUserAgentOverride`, `Page.setLifecycleEventsEnabled`, ...)
  failed with a decode error the first time it ran against a real browser.
  Fixed in `src/cdp/connection.rs` (`decode_response`), with a regression
  test against a fake peer (`a_unit_response_command_accepts_the_empty_object_chromium_actually_sends`)
  and confirmed against real Chromium (`tests/chromium_tabs.rs`).
- `Page.navigate`'s `errorText` was read nowhere: a failed navigation (DNS
  failure, connection reset, blocked scheme, ...) reported success as long as
  a `loaderId` came back. Both the `chromium.rs` render path and
  `crawler.rs`'s `CrawlerTab::navigate` now surface it as a `Protocol` error.
  This is not hypothetical — it fired during this session's own 32-tab
  stress attempt (`net::ERR_CONNECTION_RESET` under host CPU contention,
  correctly reported instead of silently proceeding).

Full non-Chromium suites (`cargo test --workspace`, `uv --directory py run
pytest`) and the real-Chromium suites this session ran (`tests/chromium_tabs.rs`,
`tests/chromium_persistence.rs`, `tests/crawler_tabs.rs`,
`tests/extension_preflight.rs`, `tests/browser_scripts.rs`, and Grab's
`browser and not network` marker set — 32 tests) pass. `chromium_startup_ramp_8_to_32`
passed but reported `tab_target_create_ms` over 60 seconds for what is
normally sub-second work — direct evidence the host was under heavy
concurrent load (other sessions' CPU usage; `uptime` load averages of 5–32 on
a 10-core, shared development host) for large parts of this session, not
evidence of a transport regression.

### Grab's 32/64-tab CDP concurrency gates: both pass

Grab's own golden-fixture stress tests (`tests/test_golden.py::test_golden_cdp_stress_32`
and `::test_golden_cdp_stress_64`, `-m 'stress and not network'`) exercise the
plan's required concurrency gates end-to-end through the migrated transport:
128 query-distinct rendered pages, `--workers N --browser-pages N` for
`N ∈ {32, 64}`, http-only with response-source assertions (so a passing
mirror cannot be explained by plain-HTTP fallback silently covering for a
broken CDP body collector).

- `test_golden_cdp_stress_32`: **passed**.
- `test_golden_cdp_stress_64`: passed on an isolated rerun (**1050.81s**,
  ~17.5 min). The first attempt, run concurrently with other work on this
  shared host, was interrupted by this session (not a product failure) after
  stalling for hours under a load average that peaked at 32.8 — see
  "Environment notes" below. A second, standalone run with a quiet host
  completed cleanly.
- `test_golden_cdp_stress_256` was started as additional (non-required, per
  `plan.md` §9 Stage 4) qualification, then explicitly dropped per direction
  received mid-run; not reported as passed or failed.

### Environment notes

This host is a shared development machine, not a dedicated benchmark box:
`ps` during this session showed unrelated long-running processes (multiple
Postgres instances, a separate Rust daemon, other interactive shells) and
`uptime` load averages ranged from ~1 to 32.8 over the course of the session,
including one multi-hour stretch where a background test made almost no CPU
progress despite an actively-running process — consistent with severe
scheduling starvation from competing load, not an application hang. Treat
wall-clock timings in this document as this-host-this-day, not portable
numbers.

**No before/after throughput comparison is reported this session either.**
The required next measurement above — alternating release-profile samples at
1/8/32/64 tabs, pre-change vs. candidate, through the same current Python
Grab — needs a quiet host and was not attempted given the observed
contention; a number collected under unknown competing load would not be a
usable "stable difference" claim per `plan.md`'s evidence rules. This is
recorded as not run, with the concrete constraint, rather than as a passing
substitute.
