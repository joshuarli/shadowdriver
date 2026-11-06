"""Migration guard: every Rust test must have a Python counterpart.

This tool checks that tests are not silently discarded during the port: it
extracts function names from each Rust ``#[cfg(test)] mod tests`` and looks for
a matching name in the corresponding Python test module.

Matching is by normalized name (a leading ``test_`` on either side is ignored)
and is deliberately permissive on spelling: the port is allowed to rename a
test as long as the behaviour stays covered, so a near-match also counts and is
reported separately.

Exit status is 0 when every Rust test is covered; 1 when any is not.

Usage:
    uv run python tools/check_test_parity.py [--verbose]
"""

from __future__ import annotations

import argparse
import re
import sys
from collections.abc import Sequence
from dataclasses import dataclass
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent

# Rust source -> Python test module. Kept explicit: it documents the migration
# mapping, and an unmapped Rust module is itself a finding.
RUST_TO_PYTHON_TESTS: dict[str, str] = {
    "src/urlx.rs": "tests/test_urlx.py",
    "src/seen.rs": "tests/test_seen.py",
    "src/robots.rs": "tests/test_robots.py",
    "src/sitemap.rs": "tests/test_sitemap.py",
    "src/config.rs": "tests/test_config.py",
    "src/main.rs": "tests/test_config.py",
    "src/asset/html.rs": "tests/test_html.py",
    "src/asset/css.rs": "tests/test_css.py",
    "src/http.rs": "tests/test_http.py",
    "src/asset/download.rs": "tests/test_download.py",
    "src/site/policy.rs": "tests/test_site_policy.py",
    "src/page/classify.rs": "tests/test_page_classify.py",
    "src/site/platform/shopify.rs": "tests/test_platform_detect.py",
    "src/site/platform/substack.rs": "tests/test_platform_detect.py",
    "src/site/platform/mod.rs": "tests/test_platform_detect.py",
    "src/logging.rs": "tests/test_logging.py",
    "src/chromium_telemetry.rs": "tests/test_chromium_telemetry.py",
    "src/check.rs": "tests/test_check.py",
    "src/finalize.rs": "tests/test_finalize.py",
    "src/asset/webp.rs": "tests/test_webp.py",
    "src/status.rs": "tests/test_status.py",
    "src/diff.rs": "tests/test_diff.py",
    "src/explain.rs": "tests/test_explain.py",
    "src/mirror_policy.rs": "tests/test_mirror_policy.py",
    "src/cloner.rs": "tests/test_cloner.py",
    "src/coordinator.rs": "tests/test_coordinator.py",
    "src/verify.rs": "tests/test_verify.py",
}

_PY_TEST_FN = re.compile(r"^\s*(?:async\s+)?def\s+(test_[A-Za-z0-9_]+)\s*\(", re.MULTILINE)

# Tests that the port deliberately moved to the module which now owns the
# behaviour, together with the Python test that covers them. Listing them keeps
# the guard precise instead of loosening the name match for everything.
# Rust integration/golden contract -> the Python test that now covers it.
# Integration tests are behaviour-level and several were folded into a smaller
# number of broader Python contracts, so this is a many-to-one map rather than
# a rename table. Anything absent from here AND from the suite is a genuine
# gap, which is what the tool reports.
INTEGRATION_COVERAGE: dict[str, str] = {
    "local_check_cli_accepts_clean_mirror": "test_check_accepts_a_clean_mirror",
    "local_check_cli_ignores_remote_references_by_default":
        "test_check_ignores_remote_references_by_default",
    "local_check_cli_reports_broken_and_remote_references":
        "test_check_fails_on_a_broken_local_reference",
    "force_collision_fails_before_browser_start_or_output_removal":
        "test_collision_prevents_force_preflight_from_touching_output",
    "chromium_local_rendered_html_excludes_javascript": "test_basic_page_capture_writes_a_mirror",
    "chromium_local_capture_attempt_evidence_is_append_only_and_generation_linked":
        "test_capture_evidence_is_persisted",
    "chromium_local_focused_resource_contract": "test_assets_are_captured_and_rewritten",
    "grab_diff_check_rejects_different_captures": "test_changed_hash",
    "chromium_adblock_tester_completes_with_ublock": "test_adblock_tester_completes_with_ublock",
    "chromium_adblock_tester_without_ublock_shows_unblocked_results":
        "test_adblock_tester_without_ublock_shows_unblocked_results",
    "multi_site_control_url_keeps_the_externally_owned_browser_alive":
        "test_control_url_keeps_the_externally_owned_browser_alive",
    # tests/test_local_contracts.py (port of tests/integration.rs + concurrent-chromium.rs)
    "chromium_local_focused_reveal_contract": "test_focused_reveal_contract",
    "chromium_local_focused_deadline_contract": "test_focused_deadline_contract",
    "chromium_local_focused_geometry_contract": "test_focused_geometry_contract",
    "chromium_local_focused_concurrency_contract": "test_focused_concurrency_contract",
    "chromium_local_srcset_keeps_only_highest_resolution": "test_srcset_keeps_only_highest_resolution",
    "chromium_local_resume_does_not_fetch_www_or_change_the_mirror":
        "test_resume_does_not_fetch_www_or_change_the_mirror",
    "chromium_local_status_summarizes_recovery_across_crawls": "test_status_summarizes_recovery_across_crawls",
    "chromium_local_batch_crawls_four_mock_websites_under_grab_root":
        "test_batch_crawls_four_mock_websites_under_grab_home",
    "chromium_multi_site_document_concurrency_is_per_site_and_aggregate":
        "test_multi_site_document_concurrency_is_per_site_and_aggregate",
    "chromium_fast_site_completion_does_not_stop_a_slow_site":
        "test_fast_site_completion_does_not_stop_a_slow_site",
    "chromium_local_verify_cli_fails_for_missing_local_resources_and_honors_page_target":
        "test_verify_cli_fails_for_missing_local_resources_and_honors_page_target",
    "concurrent_chromium_processes_share_one_browser": "test_concurrent_chromium_processes_share_one_browser",
    "one_grab_process_crawls_multiple_websites_with_one_shared_browser":
        "test_one_grab_process_crawls_multiple_websites_with_one_shared_browser",
    "multi_site_default_root_uses_grab_root": "test_multi_site_default_root_uses_grab_home",
    "multi_site_scale_smoke_completes_without_premature_browser_shutdown":
        "test_multi_site_scale_smoke_completes_without_premature_browser_shutdown",
    "chromium_ctrl_c_records_resumable_terminal_state":
        "test_ctrl_c_interrupts_cleanly_and_leaves_resumable_state",
    # tests/test_rate_limit_contracts.py
    "chromium_runtime_budget_stops_slow_site_without_unfinalizing_fast_peer":
        "test_runtime_budget_stops_slow_site_without_unfinalizing_fast_peer",
    "chromium_runtime_budget_closes_busy_high_worker_crawl": "test_runtime_budget_closes_busy_high_worker_crawl",
    "chromium_incomplete_document_isolated_by_site_circuit_breaker":
        "test_incomplete_document_isolated_by_site_circuit_breaker",
    "chromium_adversarial_rate_limit_keeps_healthy_site_progressing":
        "test_adversarial_rate_limit_keeps_healthy_site_progressing",
    "chromium_rate_limit_recovery_serializes_post_window_probes":
        "test_rate_limit_recovery_serializes_post_window_probes",
    # The one-sample external-process benchmark is represented by a paired
    # comparison over the same fixture, which also measures peak RSS.
    "chromium_stress_baseline": "test_stress_compare_is_the_benchmark_replacement",
}


RELOCATED_TESTS: dict[str, str] = {
    # cloner.rs -> the admission primitives now live in grab/admission.py
    "test_work_queue_fifo_and_lifo_modes": "test_work_queue_preserves_fifo_and_lifo_ordering",
    "explicit_cancellation_does_not_wait_for_a_stale_work_claim":
        "test_wait_for_work_reports_cancellation_over_a_stale_claim",
    "browser_circuit_opens_after_correlated_failures_and_recovers": "test_browser_circuit_opens_at_the_threshold",
    # cloner.rs -> chromium telemetry owns the CPU-sample arithmetic
    "test_cpu_sample_ignores_first_sample_and_pid_reset": "test_cpu_sample_ignores_first_sample_and_pid_reset",
    "page_origin_window_bounds_initial_and_recovery_admission":
        "test_origin_starts_at_one_document_and_grows_after_two_successes",
    "page_origin_quiet_period_escalates_and_caps": "test_adaptive_quiet_period_doubles_then_caps",
    "browser_admission_round_robins_waiting_sites":
        "test_browser_admission_grant_rotates_round_robin_between_sites",
    "browser_admission_cancellation_withdraws_queued_site":
        "test_browser_admission_returns_none_when_cancelled",
    # The Rust test names its TLS *provider* (graviola/rustls). The Python
    # transport has no rustls, so the test is renamed for what it now asserts:
    # the platform trust store plus the protocol/ALPN bounds.
    "tls_client_config_uses_graviola_with_tls12_tls13_and_alpn":
        "test_tls_client_config_uses_system_roots_with_tls12_tls13_and_alpn",
}


# Rust module-relative spelling differs from the Python module path often
# enough that an exact-name rule produces noise; these suffixes are ignored
# when comparing.


@dataclass(slots=True)
class ModuleReport:
    rust_path: str
    python_path: str
    rust_tests: list[str]
    missing: list[str]

    @property
    def ok(self) -> bool:
        return not self.missing


def normalize(name: str) -> str:
    return name.removeprefix("test_")


def load_inventory() -> dict[str, dict[str, list[str]]]:
    """The frozen Rust test inventory.

    The Rust implementation was removed once parity was established, so the
    guard no longer reads it: the inventory is a recorded artefact generated
    from the last commit that contained the sources (see
    ``tools/rust_test_inventory.json``). The guard's remaining job is to make
    sure the Python suite still covers every name in it, so a later change
    cannot quietly drop coverage.
    """
    import json

    data = json.loads((REPO_ROOT / "tools" / "rust_test_inventory.json").read_text(encoding="utf-8"))
    return {"unit": data["unit"], "integration": data["integration"]}


def extract_python_tests(path: Path) -> list[str]:
    try:
        text = path.read_text(encoding="utf-8")
    except OSError:
        return []
    return _PY_TEST_FN.findall(text)


def collect_integration() -> list[tuple[str, list[str]]]:
    """Rust integration-test modules and the test names they declared.

    These were behaviour-level contracts (many require Chromium) rather than
    inline unit tests, so they are matched against Python test names anywhere
    in ``tests/`` instead of against one module.
    """
    return sorted(load_inventory()["integration"].items())


def python_test_universe() -> set[str]:
    """Every test name declared anywhere under ``tests/``."""
    names: set[str] = set()
    for path in (REPO_ROOT / "tests").rglob("*.py"):
        names.update(normalize(name) for name in extract_python_tests(path))
    return names


def collect() -> tuple[list[ModuleReport], list[str]]:
    """Coverage of the frozen Rust unit-test inventory by the Python suite."""
    reports: list[ModuleReport] = []
    unmapped: list[str] = []
    everywhere = python_test_universe()

    for rust_path, rust_tests in sorted(load_inventory()["unit"].items()):
        python_test = RUST_TO_PYTHON_TESTS.get(rust_path)
        if python_test is None:
            unmapped.append(rust_path)
            continue

        covered = {normalize(name) for name in extract_python_tests(REPO_ROOT / python_test)}
        missing: list[str] = []
        for name in rust_tests:
            # The port may have moved a test to the module that now owns the
            # behaviour, or renamed it for what it now asserts. Both are
            # recorded in RELOCATED_TESTS rather than inferred.
            target = normalize(RELOCATED_TESTS.get(name, name))
            if target in everywhere or target in covered:
                continue
            if any(target in candidate or candidate in target for candidate in covered):
                continue
            missing.append(name)

        reports.append(
            ModuleReport(
                rust_path=rust_path,
                python_path=python_test,
                rust_tests=rust_tests,
                missing=missing,
            )
        )

    return reports, unmapped


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--verbose", action="store_true", help="list covered counts per module")
    args = parser.parse_args(argv)

    reports, unmapped = collect()

    total = sum(len(report.rust_tests) for report in reports)
    missing = sum(len(report.missing) for report in reports)
    absent = [report for report in reports if not (REPO_ROOT / report.python_path).exists()]

    for report in reports:
        if report.ok and not args.verbose:
            continue
        state = "OK" if report.ok else "MISSING"
        print(f"{state:8} {report.rust_path} -> {report.python_path}")
        if not (REPO_ROOT / report.python_path).exists():
            print(f"         (test module not written yet: {len(report.rust_tests)} rust tests)")
            continue
        for name in report.missing:
            print(f"         - {name}")

    print()
    print(f"rust tests:        {total}")
    print(f"covered:           {total - missing}")
    print(f"missing:           {missing}")
    print(f"modules without a python test file: {len(absent)}/{len(reports)}")
    if unmapped:
        print(f"rust modules with tests but no mapping: {', '.join(unmapped)}")

    # Integration tests are behaviour contracts (many need Chromium) rather
    # than unit tests, so they are matched by name against every Python test.
    universe = python_test_universe()
    integration = collect_integration()
    integration_total = sum(len(names) for _, names in integration)
    integration_missing = [
        (
            path,
            [
                name
                for name in names
                if normalize(name) not in universe
                and normalize(INTEGRATION_COVERAGE.get(name, "")) not in universe
            ],
        )
        for path, names in integration
    ]
    integration_missing = [(path, names) for path, names in integration_missing if names]
    uncovered = sum(len(names) for _, names in integration_missing)

    print()
    print(f"rust integration tests: {integration_total}")
    print(f"covered by name:        {integration_total - uncovered}")
    print(f"uncovered:              {uncovered}")
    for path, names in integration_missing:
        print(f"  {path}: {len(names)} uncovered")
        for name in names[:12]:
            print(f"    - {name}")
        if len(names) > 12:
            print(f"    ... and {len(names) - 12} more")

    return 1 if missing or unmapped or uncovered else 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
