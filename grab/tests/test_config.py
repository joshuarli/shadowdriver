"""CLI parsing, config helpers, and dispatch contracts for ``grab.cli``.

Covers the user-visible argument grammar (flags, subcommands, ``--``),
output-root resolution, crawl-run provenance hashing, and the exit codes
:func:`grab.cli.main` reports for parse errors and subcommand dispatch.
"""

from __future__ import annotations

import sys
import types
from collections.abc import Sequence
from datetime import timedelta
from pathlib import Path

import pytest

from grab import cli, config
from grab.cli import (
    BrowserFlags,
    Check,
    Diff,
    Explain,
    Help,
    ParseEnvironment,
    Run,
    Status,
    UsageError,
    Verify,
    main,
    parse_config_from_with_env,
)
from grab.config import Config, ConfigError, SubdomainsAll, SubdomainsSome, Traversal
from grab.urlx import Url

TEST_ENV = ParseEnvironment(grab_home="/test/grab-home", home="/test/home")


def parse(args: Sequence[str]) -> cli.ParseResult:
    return parse_config_from_with_env(args, TEST_ENV)


def run(args: Sequence[str]) -> tuple[Url, Config, BrowserFlags, bool]:
    """Parse a single-website invocation and return its parts."""
    result = parse(args)
    assert isinstance(result, Run), f"expected a run config, got {result!r}"
    assert len(result.seeds) == 1, "single-site test helper"
    return result.seeds[0], result.cfg, result.browser, result.quiet


def parse_run(args: Sequence[str]) -> tuple[list[Url], Config]:
    result = parse(args)
    assert isinstance(result, Run), f"expected a run config, got {result!r}"
    return result.seeds, result.cfg


def usage_error(args: Sequence[str], env: ParseEnvironment | None = None) -> str:
    """Parse ``args`` and return the parse error message, failing if it parses.

    Both error types are parse-time failures reported by
    :func:`grab.cli.main` the same way.
    """
    with pytest.raises((UsageError, ConfigError)) as caught:
        parse_config_from_with_env(args, env if env is not None else TEST_ENV)
    return str(caught.value)


# ---------------------------------------------------------------------------
# Config defaults and helpers
# ---------------------------------------------------------------------------

def test_default_downloads_all_host_assets() -> None:
    cfg = Config()
    assert not cfg.asset_same_domain, (
        "asset_same_domain must default to false so external assets "
        "(e.g. CDN images) are downloaded and rewritten — otherwise "
        "the cloned site is not self-contained"
    )

def test_accept_and_media_extension_sets() -> None:
    exts = config.default_accept_exts()
    assert ".png" in exts
    assert ".CSS" in exts, "uppercase variants are pre-resolved for O(1) lookup"
    assert ".mp4" not in exts, "media is opt-in via --keep-media"
    # Media is opt-in, so the two sets must not overlap; `A <= B | A` would
    # hold for any value of either.
    assert set(config.media_exts()) & config.default_accept_exts() == set()
    assert ".mp4" in config.media_exts()
    assert ".MP4" in config.media_exts()


def test_output_root_reports_missing_or_empty_inputs() -> None:
    with pytest.raises(ConfigError) as grab_home_error:
        config.resolve_output_root(None, "", "/home")
    assert "GRAB_HOME" in str(grab_home_error.value)
    with pytest.raises(ConfigError) as missing_error:
        config.resolve_output_root(None, None, None)
    assert "no output root" in str(missing_error.value)
    with pytest.raises(ConfigError) as out_error:
        config.resolve_output_root("", "/grab-home", "/home")
    assert "--out directory must not be empty" in str(out_error.value)
    with pytest.raises(ConfigError) as home_error:
        config.resolve_output_root(None, None, "")
    assert "HOME is set but empty" in str(home_error.value)


def test_grab_home_is_not_shell_expanded() -> None:
    assert config.resolve_output_root(None, "~", "/home/user") == Path("~/.grab")
    assert config.resolve_output_root(None, "$HOME", None) == Path("$HOME/.grab")


def test_browser_cache_root_does_not_follow_mirror_output_root() -> None:
    assert config.resolve_browser_cache_root("/home/user", "/cwd") == Path("/home/user/.cache/grab")
    assert config.resolve_browser_cache_root(None, "/cwd") == Path("/cwd/.cache/grab")



def test_crawl_run_provenance_is_stable_and_never_records_cookie_path() -> None:
    left = Config(cookies=Path("/private/token-bearing-cookies.txt"))
    right = Config(cookies=Path("/private/token-bearing-cookies.txt"))
    snapshot = left.config_snapshot()
    assert snapshot == right.config_snapshot()
    assert left.config_hash() == right.config_hash()
    assert "cookies_configured=true" in snapshot
    assert "token-bearing-cookies" not in snapshot
    assert "schema=grab-config-v1" in snapshot
    assert "max_runtime_ms=0" in snapshot
    assert "settle_ms=1500" in snapshot
    assert "subdomains=all" in snapshot
    assert "ignored_target_url_prefixes=/accounts" in snapshot


def test_config_hash_follows_output_affecting_options() -> None:
    base = Config()
    assert base.config_hash() != Config(workers=5).config_hash()
    assert base.config_hash() != Config(max_runtime=timedelta(seconds=1)).config_hash()
    assert base.config_hash() != Config(subdomains=SubdomainsSome(("a",))).config_hash()


def test_capture_policy_hash_excludes_scheduler_choices() -> None:
    base = Config()
    assert base.capture_policy_hash() == Config(workers=9, out_dir=Path("/elsewhere")).capture_policy_hash()
    assert base.capture_policy_hash() != Config(scroll=False).capture_policy_hash()
    assert base.capture_policy_hash() != Config(settle=timedelta(seconds=1)).capture_policy_hash()


def test_snapshot_escapes_newlines_and_backslashes() -> None:
    cfg = Config(user_agent="evil\nschema=forged\\path")
    snapshot = cfg.config_snapshot()
    assert "user_agent=evil\\nschema=forged\\\\path" in snapshot
    assert "\n" not in snapshot.split("user_agent=")[1].split("\n")[0]


# ---------------------------------------------------------------------------
# Parser: help, worker derivation, advertised options
# ---------------------------------------------------------------------------


def test_help_does_not_require_url() -> None:
    assert isinstance(parse(["--help"]), Help)
    assert isinstance(parse(["-h"]), Help)
    assert "-j, --jobs N" in cli.HELP
    assert "grab check [--all-references] [--include-remote-links] [-v|--verbose] <rootdir>" in cli.HELP


def test_jobs_sets_all_worker_counts() -> None:
    _, cfg, _, _ = run(["-j", "7", "https://example.com"])
    assert (cfg.workers, cfg.asset_workers, cfg.browser_pages) == (7, 28, 7)

    _, cfg, _, _ = run(["-j", "1", "https://example.com"])
    assert (cfg.workers, cfg.asset_workers, cfg.browser_pages) == (1, 4, 1)


def test_jobs_overflow_is_checked() -> None:
    assert usage_error(["-j", str(2**64 - 1), "https://example.com"]) == (
        "--jobs 18446744073709551615 makes per-website asset worker count overflow"
    )
    # usize itself is still bounded first.
    assert usage_error(["-j", str(2**64), "https://example.com"]) == (
        "--jobs: number too large to fit in target type"
    )


def test_specific_worker_flags_can_override_jobs() -> None:
    _, cfg, _, _ = run(
        ["-j", "7", "--workers", "3", "--asset-workers", "4", "--browser-pages", "2", "https://example.com"]
    )
    assert (cfg.workers, cfg.asset_workers, cfg.browser_pages) == (3, 4, 2)

    _, cfg, _, _ = run(["--page-workers", "3", "https://example.com"])
    assert cfg.workers == 3


def test_explicit_browser_pages_survives_later_jobs() -> None:
    _, cfg, _, _ = run(["--browser-pages", "5", "-j", "7", "https://example.com"])
    assert cfg.workers == 7
    assert cfg.browser_pages == 5


def test_explicit_asset_workers_survives_later_jobs() -> None:
    _, cfg, _, _ = run(["--asset-workers", "5", "-j", "7", "https://example.com"])
    assert cfg.workers == 7
    assert cfg.asset_workers == 5
    assert cfg.browser_pages == 7


def test_parse_advertised_options() -> None:
    seed, cfg, _, quiet = run(
        [
            "-o",
            "/tmp/grab-out",
            "-p",
            "12",
            "--max-runtime",
            "7.5",
            "-d",
            "3",
            "-f",
            "-q",
            "--workers",
            "5",
            "--asset-workers",
            "6",
            "--browser-pages",
            "4",
            "--traversal",
            "dfs",
            "--max-asset-mb",
            "9",
            "--keep-media",
            "--skip-ext",
            ".foo",
            "--all-asset-hosts",
            "--timeout",
            "2.5",
            "--settle",
            "0.25",
            "--render-timeout",
            "9",
            "--no-scroll",
            "--no-offline-reveal",
            "--no-cdp-assets",
            "--cookies",
            "/tmp/cookies.txt",
            "--user-agent",
            "grab-test",
            "--subdomains",
            "--scope-prefix",
            "/docs",
            "--exclude",
            "/private",
            "--robots",
            "--no-sitemap",
            "--headful",
            "--keep-noscript",
            "--no-resume",
            "--refresh",
            "example.com",
        ]
    )

    assert str(seed) == "https://example.com/"
    assert cfg.out_dir == Path("/tmp/grab-out")
    assert cfg.max_pages == 12
    assert cfg.max_runtime == timedelta(milliseconds=7500)
    assert cfg.max_depth == 3
    assert cfg.force
    assert quiet
    assert cfg.workers == 5
    assert cfg.asset_workers == 6
    assert cfg.browser_pages == 4
    assert cfg.traversal is Traversal.DFS
    assert cfg.max_asset_bytes == 9 * 1024 * 1024
    assert ".png" in cfg.accept_asset_exts
    assert ".mp4" in cfg.accept_asset_exts
    assert ".foo" not in cfg.accept_asset_exts
    assert not cfg.asset_same_domain
    assert cfg.timeout == timedelta(milliseconds=2500)
    assert cfg.settle == timedelta(milliseconds=250)
    assert cfg.render_timeout == timedelta(seconds=9)
    assert not cfg.scroll
    assert not cfg.offline_reveal
    assert cfg.no_cdp_assets
    assert cfg.cookies == Path("/tmp/cookies.txt")
    assert cfg.user_agent == "grab-test"
    assert cfg.subdomains == SubdomainsAll()
    assert cfg.scope_prefix == "/docs"
    assert cfg.exclude_paths == ["/private"]
    assert cfg.respect_robots
    assert not cfg.follow_sitemap
    assert not cfg.headless
    assert cfg.keep_noscript
    assert not cfg.resume
    assert cfg.refresh


def test_remaining_documented_options() -> None:
    seed, cfg, _, _ = run(
        [
            "--max-attempts",
            "4",
            "--ban-threshold",
            "0",
            "--single",
            "--retry-failed",
            "--http-only",
            "--no-strip-www",
            "--no-sort-query",
            "--no-crawl-up",
            "--no-crawl-down",
            "--no-crawl-same",
            "--min-asset-bytes",
            "64",
            "--locale",
            "de-DE",
            "--timezone",
            "Europe/Berlin",
            "--log-level",
            "warn",
            "example.com",
        ]
    )
    assert str(seed) == "http://example.com/", "--http-only selects the http seed scheme"
    assert cfg.max_attempts == 4
    assert cfg.ban_threshold == 0
    assert cfg.single
    assert cfg.retry_failed
    assert cfg.http_only
    assert cfg.strip_www is False
    assert cfg.sort_query is False
    assert cfg.crawl_up is False
    assert cfg.crawl_down is False
    assert cfg.crawl_same is False
    assert cfg.min_asset_bytes == 64
    assert cfg.browser_locale == "de-DE"
    assert cfg.browser_timezone == "Europe/Berlin"
    assert cfg.log_level == "warn"


def test_log_level_is_validated() -> None:
    for level in ("trace", "debug", "info", "warn", "error"):
        _, cfg, _, _ = run(["--log-level", level, "https://example.com"])
        assert cfg.log_level == level
    assert usage_error(["--log-level", "verbose", "https://example.com"]) == (
        "--log-level must be trace, debug, info, warn, or error, got verbose"
    )


def test_exclude_and_extension_are_repeatable_and_ordered() -> None:
    _, cfg, flags, _ = run(
        [
            "--exclude",
            "/a",
            "--exclude",
            "/b",
            "--extension",
            "/tmp/a",
            "--extension",
            "/tmp/b",
            "https://example.com",
        ]
    )
    assert cfg.exclude_paths == ["/a", "/b"]
    assert flags.extensions == [Path("/tmp/a"), Path("/tmp/b")]


def test_keep_media_and_skip_ext_edit_the_accept_set() -> None:
    _, cfg, _, _ = run(["--keep-media", "https://example.com"])
    assert {".mp4", ".MP4", ".mp3"} <= cfg.accept_asset_exts

    _, cfg, _, _ = run(["--skip-ext", ".png", "https://example.com"])
    assert ".png" not in cfg.accept_asset_exts
    assert ".PNG" not in cfg.accept_asset_exts, "--skip-ext drops the uppercase variant too"

    _, cfg, _, _ = run(["--skip-ext", ".PNG", "https://example.com"])
    assert ".PNG" not in cfg.accept_asset_exts
    assert ".png" in cfg.accept_asset_exts, "only the raw spelling is removed"


# ---------------------------------------------------------------------------
# Parser: update/resume cross-option rules
# ---------------------------------------------------------------------------


def test_update_options() -> None:
    _, cfg, _, _ = run(["--update", "--full-update", "https://example.com"])
    assert cfg.update
    assert cfg.full_update


@pytest.mark.parametrize(
    "args",
    [
        ["--full-update", "https://example.com"],
        ["--update", "--no-resume", "https://example.com"],
        ["--update", "--refresh", "https://example.com"],
        ["--update", "--force", "https://example.com"],
        ["--full-update", "--refresh", "https://example.com"],
        ["--full-update", "--force", "https://example.com"],
        ["--full-update", "--no-resume", "https://example.com"],
    ],
)
def test_update_options_reject_invalid_combinations(args: list[str]) -> None:
    with pytest.raises(UsageError):
        parse(args)


def test_update_validation_messages_and_order() -> None:
    assert usage_error(["--full-update", "https://example.com"]) == "--full-update requires --update"
    assert (
        usage_error(["--full-update", "--refresh", "https://example.com"])
        == "--full-update requires --update"
    ), "the full-update check runs first"
    assert (
        usage_error(["--update", "--no-resume", "https://example.com"])
        == "--update requires resume state; remove --no-resume"
    )
    assert (
        usage_error(["--update", "--refresh", "https://example.com"])
        == "--update cannot be combined with --refresh"
    )
    assert (
        usage_error(["--update", "--force", "https://example.com"])
        == "--update cannot be combined with --force"
    )


def test_output_root_errors_precede_update_validation() -> None:
    missing_env = ParseEnvironment()
    assert usage_error(["--full-update", "https://example.com"], missing_env) == (
        "no output root: use --out, set GRAB_HOME, or set HOME"
    )
    assert usage_error(["--full-update", "-o", "", "https://example.com"]) == (
        "--out directory must not be empty"
    )


def test_out_precedence_in_the_parser() -> None:
    _, cfg, _, _ = run(["-o", "/explicit", "https://example.com"])
    assert cfg.out_dir == Path("/explicit"), "--out beats GRAB_HOME"
    _, cfg, _, _ = run(["https://example.com"])
    assert cfg.out_dir == Path("/test/grab-home/.grab"), "GRAB_HOME/.grab beats $HOME/.grab"
    fresh_env = ParseEnvironment(home="/home/user")
    result = parse_config_from_with_env(["https://example.com"], fresh_env)
    assert isinstance(result, Run)
    assert result.cfg.out_dir == Path("/home/user/.grab")


def test_website_required_before_output_root_is_resolved() -> None:
    assert usage_error(["--quiet"]) == "at least one WEBSITE is required (try 'grab --help')"
    assert usage_error(["--quiet"], ParseEnvironment()) == "at least one WEBSITE is required (try 'grab --help')"


def test_bare_invocation_is_help() -> None:
    assert parse([]) == Help()
    assert parse_config_from_with_env([], ParseEnvironment()) == Help()


# ---------------------------------------------------------------------------
# Parser: subdomains
# ---------------------------------------------------------------------------


def test_subdomains_csv_list() -> None:
    _, cfg, _, _ = run(["--subdomains=foo,bar,baz.qux", "https://example.com"])
    assert cfg.subdomains == SubdomainsSome(("foo", "bar", "baz.qux"))


def test_subdomains_no_args_is_all() -> None:
    # --subdomains with no value means all subdomains.
    _, cfg, _, _ = run(["--subdomains", "https://example.com"])
    assert cfg.subdomains == SubdomainsAll()

    # Default (no --subdomains flag) is also All.
    _, cfg, _, _ = run(["https://example.com"])
    assert cfg.subdomains == SubdomainsAll()


def test_subdomains_trims_and_drops_empty_entries() -> None:
    _, cfg, _, _ = run(["--subdomains=a, b ,,c", "https://example.com"])
    assert cfg.subdomains == SubdomainsSome(("a", "b", "c"))
    _, cfg, _, _ = run(["--subdomains=", "https://example.com"])
    assert cfg.subdomains == SubdomainsAll()
    _, cfg, _, _ = run(["--subdomains=,", "https://example.com"])
    assert cfg.subdomains == SubdomainsAll()


# ---------------------------------------------------------------------------
# Parser: invalid values
# ---------------------------------------------------------------------------


@pytest.mark.parametrize(
    ("args", "needle"),
    [
        (["-j", "0", "https://example.com"], "--jobs"),
        (["--jobs", "0", "https://example.com"], "--jobs"),
        (["--workers", "0", "https://example.com"], "--workers"),
        (["--page-workers", "0", "https://example.com"], "--page-workers"),
        (["--asset-workers", "0", "https://example.com"], "--asset-workers"),
        (["--browser-pages", "0", "https://example.com"], "--browser-pages"),
        (["--timeout=-1", "https://example.com"], "--timeout"),
        (["--max-runtime=-1", "https://example.com"], "--max-runtime"),
        (["--traversal", "sideways", "https://example.com"], "--traversal"),
        (["-p", "x", "https://example.com"], "--max-pages"),
        (["-d", "-1", "https://example.com"], "--max-depth"),
        (["--max-asset-mb", "x", "https://example.com"], "--max-asset-mb"),
        (["--min-asset-bytes", "x", "https://example.com"], "--min-asset-bytes"),
        (["--ban-threshold", "x", "https://example.com"], "--ban-threshold"),
        (["--max-attempts", "x", "https://example.com"], "--max-attempts"),
    ],
)
def test_rejects_invalid_cli_values(args: list[str], needle: str) -> None:
    assert needle in usage_error(args)

def test_seconds_options_reject_non_finite_and_negative_values() -> None:
    for option in ("--timeout", "--settle", "--render-timeout", "--max-runtime"):
        for bad in ("nan", "inf", "-inf", "1e400"):
            assert "finite non-negative" in usage_error([option, bad, "https://example.com"]), (option, bad)
        assert "finite non-negative" in usage_error([option, "-0.5", "https://example.com"])
    # Scientific notation and fractions parse as seconds.
    for value, expected in [
        ("1e3", timedelta(seconds=1000)),
        (".5", timedelta(milliseconds=500)),
    ]:
        _, cfg, _, _ = run(["--timeout", value, "https://example.com"])
        assert cfg.timeout == expected


def test_max_asset_mb_is_bytes() -> None:
    _, cfg, _, _ = run(["--max-asset-mb", "0", "https://example.com"])
    assert cfg.max_asset_bytes == 0
    _, cfg, _, _ = run(["--max-asset-mb", "1", "https://example.com"])
    assert cfg.max_asset_bytes == 1024 * 1024


def test_user_agent_flag_tracking() -> None:
    _, cfg, _, _ = run(["https://example.com"])
    assert cfg.user_agent == config.DEFAULT_USER_AGENT
    _, cfg, _, _ = run(["--user-agent", "grab-test", "https://example.com"])
    assert cfg.user_agent == "grab-test"
    _, cfg, _, _ = run(["--user-agent", "", "https://example.com"])
    assert cfg.user_agent == "", "an explicitly empty UA is the only way to clear it"


# ---------------------------------------------------------------------------
# Parser: positional websites
# ---------------------------------------------------------------------------


def test_multi_website_parser_retains_order_and_applies_interspersed_options_once() -> None:
    result = parse(
        [
            "-j4",
            "https://a.example",
            "--max-pages",
            "50",
            "https://b.example",
            "--max-depth",
            "3",
            "https://c.example",
        ]
    )
    assert isinstance(result, Run), f"expected crawl parse result, got {result!r}"
    assert [str(seed) for seed in result.seeds] == [
        "https://a.example/",
        "https://b.example/",
        "https://c.example/",
    ]
    assert result.cfg.workers == 4
    assert result.cfg.browser_pages == 4
    assert result.cfg.asset_workers == 16
    assert result.cfg.max_pages == 50
    assert result.cfg.max_depth == 3


def test_multi_website_parser_reports_a_later_invalid_value_and_requires_one_site() -> None:
    message = usage_error(["https://a.example", "not a website"])
    assert "not a website" in message
    assert "invalid website" in message
    assert "at least one WEBSITE" in usage_error(["--quiet"])


@pytest.mark.parametrize(
    ("before", "after"),
    [
        (["--http-only", "a.example", "b.example"], ["a.example", "b.example", "--http-only"]),
        (
            ["--no-strip-www", "https://www.example.com", "https://example.com"],
            ["https://www.example.com", "https://example.com", "--no-strip-www"],
        ),
        (["--no-sort-query", "a.example/?b=2&a=1", "b.example"], ["a.example/?b=2&a=1", "b.example", "--no-sort-query"]),
    ],
)
def test_parsing_affecting_options_apply_after_every_website_argument(
    before: list[str], after: list[str]
) -> None:
    before_seeds, before_cfg = parse_run(before)
    after_seeds, after_cfg = parse_run(after)
    assert before_seeds == after_seeds, "option position changed parsed seeds"
    assert before_cfg.http_only == after_cfg.http_only
    assert before_cfg.strip_www == after_cfg.strip_www
    assert before_cfg.sort_query == after_cfg.sort_query


def test_website_canonicalization_follows_the_final_flags() -> None:
    seeds, _ = parse_run(["--no-strip-www", "https://www.example.com", "https://example.com"])
    assert [str(seed) for seed in seeds] == ["https://www.example.com/", "https://example.com/"]
    # --strip-www is the default: both seeds canonicalize to the same URL. The
    # parser does not deduplicate; that is the batch plan's job.
    seeds, _ = parse_run(["https://www.example.com", "https://example.com"])
    assert [str(seed) for seed in seeds] == ["https://example.com/", "https://example.com/"]



def test_parse_browser_flags() -> None:
    _, _, flags, _ = run(
        [
            "--binary",
            "/tmp/chromium",
            "--profile-root",
            "/tmp/grab-profile",
            "--control-url",
            "http://127.0.0.1:9222",
            "--no-stealth",
            "--debug-trace",
            "/tmp/grab-trace",
            "--extension",
            "/tmp/ext-a",
            "--extension",
            "/tmp/ext-b",
            "--no-ublock",
            "--preserve-native-extensions",
            "https://example.com",
        ]
    )
    assert flags.binary == Path("/tmp/chromium")
    assert flags.profile_root == Path("/tmp/grab-profile")
    assert flags.control_url == "http://127.0.0.1:9222"
    assert not flags.stealth
    assert flags.debug_trace_dir == Path("/tmp/grab-trace")
    assert flags.extensions == [Path("/tmp/ext-a"), Path("/tmp/ext-b")]
    assert not flags.ublock
    assert flags.preserve_native_extensions



def test_unknown_option_is_rejected() -> None:
    assert usage_error(["--no-such-flag", "https://example.com"]) == "unexpected argument '--no-such-flag'"
    assert usage_error(["-Z", "https://example.com"]) == "unexpected argument '-Z'"


def test_attached_and_clustered_values() -> None:
    _, cfg, _, _ = run(["-j4", "https://example.com"])
    assert cfg.workers == 4
    _, cfg, _, _ = run(["-j=4", "https://example.com"])
    assert cfg.workers == 4
    _, cfg, _, _ = run(["-o/tmp/out", "https://example.com"])
    assert cfg.out_dir == Path("/tmp/out")
    _, cfg, _, _ = run(["-o=/tmp/out", "https://example.com"])
    assert cfg.out_dir == Path("/tmp/out")
    _, cfg, _, _ = run(["--out=/tmp/out", "https://example.com"])
    assert cfg.out_dir == Path("/tmp/out")
    _, cfg, _, _ = run(["--out", "/tmp/out", "https://example.com"])
    assert cfg.out_dir == Path("/tmp/out")


def test_clustered_short_flags() -> None:
    _, cfg, _, quiet = run(["-fq", "https://example.com"])
    assert cfg.force
    assert quiet
    _, cfg, _, quiet = run(["-qf", "https://example.com"])
    assert cfg.force
    assert quiet


def test_values_are_taken_even_when_they_look_like_options() -> None:
    # lexopt's Parser::value() consumes the next raw argument, so a value that
    # looks like a flag is still a value (and is then rejected on its merits).
    assert usage_error(["--timeout", "-1", "https://example.com"]) == (
        "--timeout must be a finite non-negative number"
    )
    _, cfg, _, _ = run(["--user-agent", "--force", "https://example.com"])
    assert cfg.user_agent == "--force", "the flag is swallowed as the option's value"
    assert not cfg.force


def test_double_dash_ends_option_parsing() -> None:
    seed, cfg, _, _ = run(["-q", "--", "https://example.com"])
    assert str(seed) == "https://example.com/"
    assert not cfg.respect_robots
    # After -- every token is positional, so a flag-looking argument becomes a
    # website instead of setting an option.
    result = parse(["--", "--force", "https://example.com"])
    assert isinstance(result, Run)
    assert not result.cfg.force
    assert len(result.seeds) == 2


def test_missing_values_and_unexpected_values() -> None:
    assert usage_error(["--out"]) == "missing argument for option '--out'"
    assert usage_error(["-o"]) == "missing argument for option '-o'"
    assert usage_error(["-j"]) == "missing argument for option '-j'"
    # The rejected value is quoted for the error message.
    assert usage_error(["--force=x", "https://example.com"]) == (
        'unexpected argument for option \'--force\': "x"'
    )
    assert usage_error(["-f=x", "https://example.com"]) == 'unexpected argument for option \'-f\': "x"'
    assert usage_error(["-f=a\nb", "https://example.com"]) == (
        'unexpected argument for option \'-f\': "a\\nb"'
    )

def test_bare_dash_is_a_value() -> None:
    # lexopt yields a lone '-' as a value, never as a short-option group.
    assert isinstance(parse(["-"]), Run)
    assert "invalid website ''" in usage_error([""])


def test_help_short_circuits_the_rest_of_the_command_line() -> None:
    # --help returns as soon as it is read, so later (even invalid) arguments
    # are never examined; earlier ones are parsed normally.
    assert isinstance(parse(["--help", "--force", "not a website"]), Help)
    assert isinstance(parse(["-h", "extra"]), Help)
    assert usage_error(["--bogus", "--help"]) == "unexpected argument '--bogus'"


# ---------------------------------------------------------------------------
# Parser: subcommands
# ---------------------------------------------------------------------------


def test_diff_parsing() -> None:
    result = parse(["diff", "/tmp/a", "/tmp/b"])
    assert result == Diff(root1=Path("/tmp/a"), root2=Path("/tmp/b"), check=False)


def test_diff_check_parsing() -> None:
    result = parse(["diff", "--check", "/tmp/a", "/tmp/b"])
    assert result == Diff(root1=Path("/tmp/a"), root2=Path("/tmp/b"), check=True)


def test_diff_rejects_missing_or_extra_args() -> None:
    assert usage_error(["diff", "/tmp/a"]) == "diff: expected <root2> path"
    assert usage_error(["diff"]) == "diff: expected <root1> path"
    message = usage_error(["diff", "/tmp/a", "/tmp/b", "/tmp/c"])
    assert message == "diff: expected exactly two root paths"


def test_diff_rejects_options_it_does_not_know() -> None:
    assert usage_error(["diff", "--verbose", "/tmp/a", "/tmp/b"]) == (
        "unexpected diff argument '--verbose'"
    )


def test_check_parsing() -> None:
    result = parse(["check", "/tmp/site"])
    assert result == Check(root=Path("/tmp/site"), verbose=False, include_remote_links=False)
    assert usage_error(["check"]) == "check: expected <rootdir> path"
    assert usage_error(["check", "/tmp/site", "/tmp/other"]) == (
        "unexpected check argument '/tmp/other'"
    )
    expected = Check(root=Path("/tmp/site"), verbose=True, include_remote_links=False)
    assert parse(["check", "-v", "/tmp/site"]) == expected
    assert parse(["check", "--verbose", "/tmp/site"]) == expected
    assert parse(["check", "--include-remote-links", "/tmp/site"]) == Check(
        root=Path("/tmp/site"), verbose=False, include_remote_links=True
    )
    assert parse(["check", "--all-references", "/tmp/site"]) == Check(
        root=Path("/tmp/site"), verbose=False, include_remote_links=False, visual_only=False
    )


def test_status_cpu_option() -> None:
    assert parse(["status", "/tmp/site", "--cpu"]) == Status(root=Path("/tmp/site"), cpu=True)
    assert parse(["status", "--cpu", "/tmp/site"]) == Status(root=Path("/tmp/site"), cpu=True)
    assert parse(["status", "/tmp/site"]) == Status(root=Path("/tmp/site"), cpu=False)
    assert usage_error(["status"]) == "status: expected <rootdir> path"
    assert usage_error(["status", "/tmp/a", "/tmp/b"]) == "unexpected status argument '/tmp/b'"


def test_explain_parsing() -> None:
    result = parse(["explain", "/tmp/site", "https://example.test/path?b=2&a=1"])
    assert result == Explain(root=Path("/tmp/site"), target="https://example.test/path?b=2&a=1")
    assert usage_error(["explain", "/tmp/site"]) == "explain: expected <rootdir> <url-or-key>"
    assert usage_error(["explain", "/tmp/site", "a", "b"]) == (
        "explain: expected <rootdir> <url-or-key>"
    )
    assert usage_error(["explain", "--page", "/tmp/site", "key"]) == (
        "unexpected explain argument '--page'"
    )


def test_verify_parsing_with_page_target() -> None:
    result = parse(["verify", "/tmp/site", "--page", "about/index.html"])
    assert result == Verify(root=Path("/tmp/site"), page="about/index.html")
    assert parse(["verify", "/tmp/site"]) == Verify(root=Path("/tmp/site"), page=None)
    assert usage_error(["verify"]) == "verify: expected <rootdir> path"
    assert usage_error(["verify", "--page", "a", "--page", "b"]) == (
        "unexpected verify argument '--page'"
    )


def test_subcommand_names_only_dispatch_as_the_first_positional() -> None:
    # The subcommand match is guarded on an empty website list,
    # so the same word after a website is an ordinary seed.
    result = parse(["https://example.com", "diff"])
    assert isinstance(result, Run), "a later 'diff' must not dispatch as a subcommand"
    assert len(result.seeds) == 2
    assert usage_error(["https://example.com", "not a website"]).startswith("invalid website")


def test_subcommand_trailing_options_are_rejected() -> None:
    assert usage_error(["status", "/tmp/site", "--verbose"]) == (
        "unexpected status argument '--verbose'"
    )
    assert usage_error(["status", "-q", "/tmp/site"]) == "unexpected status argument '-q'"
    assert usage_error(["check", "--cpu", "/tmp/site"]) == "unexpected check argument '--cpu'"
    assert usage_error(["diff", "-q", "/tmp/a", "/tmp/b"]) == "unexpected diff argument '-q'"
    assert usage_error(["verify", "/tmp/site", "--force"]) == "unexpected verify argument '--force'"


# ---------------------------------------------------------------------------
# Entry point: exit codes and dispatch
# ---------------------------------------------------------------------------


def test_main_prints_help_and_exits_zero(capsys: pytest.CaptureFixture[str]) -> None:
    assert main(["--help"]) == 0
    captured = capsys.readouterr()
    assert captured.out == cli.HELP + "\n"
    assert captured.err == ""


def test_main_reports_parse_errors_and_exits_one(capsys: pytest.CaptureFixture[str]) -> None:
    assert main(["--quiet"]) == 1
    captured = capsys.readouterr()
    assert captured.out == ""
    assert captured.err == (
        "grab: at least one WEBSITE is required (try 'grab --help')\nTry 'grab --help' for usage.\n"
    )
    assert main(["--no-such-flag", "https://example.com"]) == 1
    assert capsys.readouterr().err.startswith("grab: unexpected argument '--no-such-flag'\n")


def test_main_with_no_arguments_prints_help_and_exits_zero(capsys: pytest.CaptureFixture[str]) -> None:
    assert main([]) == 0
    assert capsys.readouterr().out == cli.HELP + "\n"


def test_main_reports_output_root_errors_the_same_way(
    monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    monkeypatch.delenv("GRAB_HOME", raising=False)
    monkeypatch.delenv("HOME", raising=False)
    assert main(["--full-update", "https://example.com"]) == 1
    assert capsys.readouterr().err == (
        "grab: no output root: use --out, set GRAB_HOME, or set HOME\n"
        "Try 'grab --help' for usage.\n"
    )


def test_main_reads_sys_argv_by_default(
    monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    monkeypatch.setattr(sys, "argv", ["grab", "--help"])
    assert main() == 0
    assert capsys.readouterr().out == cli.HELP + "\n"


def _stub_module(name: str, **attributes: object) -> types.ModuleType:
    module = types.ModuleType(name)
    for key, value in attributes.items():
        setattr(module, key, value)
    return module


def _install_stub(monkeypatch: pytest.MonkeyPatch, name: str, module: types.ModuleType) -> None:
    """Make ``from grab import <name>`` resolve to ``module``."""
    import grab

    monkeypatch.setitem(sys.modules, f"grab.{name}", module)
    monkeypatch.setattr(grab, name, module, raising=False)


def test_diff_dispatch_exit_codes(monkeypatch: pytest.MonkeyPatch) -> None:
    calls: list[object] = []
    differences = False

    class Report:
        def is_empty(self) -> bool:
            return not differences

    def diff(root1: Path, root2: Path) -> Report:
        calls.append(f"{root1}|{root2}")
        return Report()

    stub = _stub_module(
        "grab.diff", diff=diff, print_diff=lambda report: calls.append(("printed", type(report).__name__))
    )
    _install_stub(monkeypatch, "diff", stub)
    assert main(["diff", "/tmp/a", "/tmp/b"]) == 0
    assert calls == ["/tmp/a|/tmp/b", ("printed", "Report")]
    assert main(["diff", "--check", "/tmp/a", "/tmp/b"]) == 0, "an empty diff is a pass"

    differences = True
    assert main(["diff", "--check", "/tmp/a", "/tmp/b"]) == 1, "--check fails on any difference"
    assert main(["diff", "/tmp/a", "/tmp/b"]) == 0, "plain diff reports differences but passes"


def test_subcommand_failure_exit_codes(monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]) -> None:
    def boom(*args: object) -> None:
        raise RuntimeError("state.db missing")

    _install_stub(monkeypatch, "status", _stub_module("grab.status", status=boom, print_status=lambda report: None))
    assert main(["status", "/tmp/site"]) == 1
    assert capsys.readouterr().err == "grab status: state.db missing\n"

    _install_stub(monkeypatch, "explain", _stub_module("grab.explain", explain=boom, print_explain=lambda report: None))
    assert main(["explain", "/tmp/site", "key"]) == 1
    assert capsys.readouterr().err == "grab explain: state.db missing\n"


def test_check_dispatch_findings_exit_one(monkeypatch: pytest.MonkeyPatch) -> None:
    printed: list[tuple[str, bool]] = []

    class Report:
        def __init__(self, findings: bool) -> None:
            self._findings = findings

        def has_findings(self) -> bool:
            return self._findings

    findings = True
    stub = _stub_module(
        "grab.check",
        check_with_options=lambda root, include_remote_links, visual_only: Report(findings),
        print_check=lambda report, verbose: printed.append((str(report.has_findings()), verbose)),
    )
    _install_stub(monkeypatch, "check", stub)
    assert main(["check", "-v", "/tmp/site"]) == 1
    assert printed == [("True", True)]
    findings = False
    assert main(["check", "/tmp/site"]) == 0


def test_verify_dispatch_is_awaited_and_reports_failed_pages(monkeypatch: pytest.MonkeyPatch) -> None:
    seen: list[tuple[Path, str | None]] = []

    class Report:
        pages_failed = 2

    async def verify(root: Path, page: str | None) -> Report:
        seen.append((root, page))
        return Report()

    _install_stub(monkeypatch, "verify", _stub_module("grab.verify", verify=verify, print_verification=lambda report: None))
    assert main(["verify", "/tmp/site", "--page", "about/index.html"]) == 1
    assert seen == [(Path("/tmp/site"), "about/index.html")]

    Report.pages_failed = 0
    assert main(["verify", "/tmp/site"]) == 0


def test_run_dispatch_builds_a_plan_and_runs_the_coordinator(monkeypatch: pytest.MonkeyPatch) -> None:
    calls: list[object] = []

    class BatchPlan:
        @staticmethod
        def build(seeds: list[Url], cfg: Config) -> str:
            calls.append(("build", [str(seed) for seed in seeds], cfg.workers))
            return "plan"

    async def run(plan: str, flags: BrowserFlags, quiet: bool) -> None:
        calls.append(("run", plan, flags.stealth, quiet))

    _install_stub(monkeypatch, "coordinator", _stub_module("grab.coordinator", BatchPlan=BatchPlan, run=run))
    assert main(["-j", "2", "-q", "https://example.com"]) == 0
    assert calls == [("build", ["https://example.com/"], 2), ("run", "plan", True, True)]


def test_run_dispatch_reports_coordinator_errors(monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]) -> None:
    class BatchPlan:
        @staticmethod
        def build(seeds: list[Url], cfg: Config) -> str:
            raise RuntimeError("two seeds share a host directory")

    _install_stub(monkeypatch, "coordinator", _stub_module("grab.coordinator", BatchPlan=BatchPlan))
    assert main(["https://example.com"]) == 1
    assert capsys.readouterr().err == "grab: two seeds share a host directory\n"

