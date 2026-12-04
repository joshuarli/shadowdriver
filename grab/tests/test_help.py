"""The help contract: complete reference, examples, bare invocation, footer, usage errors.

``grab`` parses by hand, so ``grab.help`` is a declaration rendered into help
and checked here against the parser's own option spellings and against the real
parser (every documented example must parse). Process-level tests run the
command across a real process boundary.
"""

from __future__ import annotations

import re
import shlex
from pathlib import Path

import pytest

from grab import cli, help as help_text
from grab.cli import Check, Diff, Explain, ParseEnvironment, Run, Status, Verify, parse_config_from_with_env

SUBCOMMANDS = ("diff", "check", "status", "explain", "verify")
MAINTAINER = "Maintained by Joshua Li: https://github.com/joshuarli/shadowdriver"
ENV = ParseEnvironment(grab_home="/test/grab-home", home="/test/home")


def all_options() -> list[help_text.Option]:
    options = [option for _, group in help_text.OPTION_GROUPS for option in group]
    for command in help_text.COMMANDS:
        options.extend(command.options)
    return options


def parsed(command_line: str) -> cli.ParseResult:
    words = shlex.split(command_line)
    assert words[0] == "grab"
    return parse_config_from_with_env(words[1:], ENV)


# ---------------------------------------------------------------------------
# The declaration agrees with the parser
# ---------------------------------------------------------------------------


def test_every_example_parses_with_the_real_parser() -> None:
    expected = {"": Run, "diff": Diff, "check": Check, "status": Status, "explain": Explain, "verify": Verify}
    for command in (help_text.CRAWL, *help_text.COMMANDS):
        result = parsed(command.example)
        assert isinstance(result, expected[command.name]), command.example


def test_declared_options_are_exactly_the_options_the_parser_matches() -> None:
    source = Path(cli.__file__).read_text()
    parser_longs = set(re.findall(r'_Long\("([^"]+)"\)', source))
    parser_shorts = set(re.findall(r'_Short\("([^"]+)"\)', source))

    declared_longs: set[str] = set()
    declared_shorts: set[str] = set()
    for option in all_options():
        declared_longs.add(option.long)
        declared_longs.update(option.aliases)
        if option.short:
            declared_shorts.add(option.short)

    assert parser_longs == declared_longs
    assert parser_shorts == declared_shorts


def test_option_names_are_unique_within_each_scope() -> None:
    scopes = [options for _, options in help_text.OPTION_GROUPS]
    top_level = [option for options in scopes for option in options]
    for options in (top_level, *(list(command.options) for command in help_text.COMMANDS)):
        longs = [name for option in options for name in (option.long, *option.aliases)]
        shorts = [option.short for option in options if option.short]
        assert len(longs) == len(set(longs))
        assert len(shorts) == len(set(shorts))


def test_each_command_has_one_description_and_every_option_and_argument_has_help() -> None:
    for command in (help_text.CRAWL, *help_text.COMMANDS):
        assert command.summary.strip()
        assert command.example.startswith("grab")
        assert all(argument.help.strip() for argument in command.arguments)
    assert all(option.help.strip() for option in all_options())
    assert len({command.name for command in help_text.COMMANDS}) == len(help_text.COMMANDS)


def test_every_documented_option_is_accepted_by_the_parser() -> None:
    """Parse each top-level option with a plausible value; none may be rejected."""
    samples = {
        "N": "3",
        "SECS": "2",
        "DIR": "/tmp/x",
        "FILE": "/tmp/x",
        "PATH": "/tmp/x",
        "LEVEL": "info",
        "bfs|dfs": "dfs",
        "EXT": "iso",
        "UA": "agent",
        "LOCALE": "en-US",
        "ID": "UTC",
        "URL": "http://127.0.0.1:9222",
        "[=LIST]": "",
    }
    for _, group in help_text.OPTION_GROUPS:
        for option in group:
            if option.long == "help":
                continue
            args = [f"--{option.long}"]
            if option.value and not option.value.startswith("[="):
                args.append(samples[option.value])
            if option.long == "full-update":
                args.append("--update")
            result = parse_config_from_with_env([*args, "https://example.com"], ENV)
            assert isinstance(result, Run), option.long


# ---------------------------------------------------------------------------
# Primary help
# ---------------------------------------------------------------------------


def test_primary_help_is_a_complete_reference_in_a_fixed_order() -> None:
    text = help_text.HELP
    markers = [
        "Usage: grab [OPTIONS] <WEBSITE>...",
        "\nArguments:\n",
        "\nOptions:\n",
        "\nAdvanced:\n",
        "\nBrowser options:\n",
        "\nCommands:\n",
        "\nEnvironment:\n",
        "\nExit codes:",
        "\nExamples:\n",
        MAINTAINER,
    ]
    positions = [text.index(marker) for marker in markers]
    assert positions == sorted(positions)

    for option in all_options():
        assert f"--{option.long}" in text, option.long
    for command in help_text.COMMANDS:
        assert command.usage() in text
        assert command.summary in text
        assert command.example in text
        for argument in command.arguments:
            assert argument.usage() in text
    assert help_text.CRAWL.example in text
    for name, _ in help_text.ENVIRONMENT:
        assert name in text


def test_primary_help_ends_with_the_footer_exactly_once() -> None:
    text = help_text.HELP
    assert text.endswith(help_text.FOOTER)
    assert text.count(MAINTAINER) == 1
    assert text.count("Procedure: ") == 1
    assert "or its issue tracker." in text


def test_help_lists_each_common_option_once_not_per_command() -> None:
    assert help_text.HELP.count("Show this help") == 1


# ---------------------------------------------------------------------------
# Process-level behaviour
# ---------------------------------------------------------------------------


@pytest.mark.parametrize("flag", ["-h", "--help"])
def test_primary_help_prints_to_stdout(run_grab, tmp_path: Path, flag: str) -> None:
    result = run_grab(flag)

    assert result.returncode == 0
    assert result.stdout == help_text.HELP + "\n"
    assert result.stderr == ""
    assert not (tmp_path / "home").exists(), "help must not create the mirror parent"


def test_bare_invocation_prints_the_same_help_as_dash_h(run_grab) -> None:
    bare = run_grab()
    flagged = run_grab("-h")

    assert bare.returncode == 0
    assert bare.stdout == flagged.stdout
    assert bare.stderr == ""


@pytest.mark.parametrize("flag", ["-h", "--help"])
@pytest.mark.parametrize("subcommand", SUBCOMMANDS)
def test_every_subcommand_help_works_without_arguments_state_or_browser(
    run_grab, tmp_path: Path, subcommand: str, flag: str
) -> None:
    result = run_grab(subcommand, flag)

    assert result.returncode == 0, result.stderr
    assert result.stdout == help_text.command_help(subcommand) + "\n"
    assert result.stdout.startswith(f"Usage: grab {subcommand}")
    assert "Example:" in result.stdout
    assert "grab --help" in result.stdout, "a command page names the full reference"
    assert "-h, --help" in result.stdout
    assert MAINTAINER not in result.stdout, "the footer belongs to the primary help only"
    assert result.stderr == ""
    assert not (tmp_path / "home").exists()


@pytest.mark.parametrize("subcommand", SUBCOMMANDS)
def test_subcommand_help_wins_over_missing_and_extra_arguments(run_grab, subcommand: str) -> None:
    result = run_grab(subcommand, "-h", "extra", "more", "operands")

    assert result.returncode == 0
    assert result.stdout.startswith(f"Usage: grab {subcommand}")


def test_help_after_a_website_still_prints_help(run_grab) -> None:
    result = run_grab("https://example.com", "--help")

    assert result.returncode == 0
    assert result.stdout == help_text.HELP + "\n"


def test_footer_appears_only_in_primary_help(run_grab, tmp_path: Path) -> None:
    from test_cli_subcommands import build_mirror

    mirror = build_mirror(tmp_path)

    check = run_grab("check", str(mirror))
    usage_error = run_grab("--no-such-option")

    assert check.returncode == 0
    assert MAINTAINER not in check.stdout + check.stderr
    assert MAINTAINER not in usage_error.stdout + usage_error.stderr
    for subcommand in SUBCOMMANDS:
        assert MAINTAINER not in help_text.command_help(subcommand)


@pytest.mark.parametrize(
    ("args", "needle"),
    [
        (("--no-such-option", "https://example.com"), "--no-such-option"),
        (("--jobs", "zero", "https://example.com"), "--jobs"),
        (("--quiet",), "WEBSITE"),
        (("diff", "only-one-root"), "diff"),
        (("check",), "check"),
        (("status", "root", "--bogus"), "status"),
    ],
)
def test_usage_errors_name_the_argument_suggest_help_and_exit_one(run_grab, args: tuple[str, ...], needle: str) -> None:
    result = run_grab(*args)

    # grab has always exited 1 for usage errors; scripts rely on it.
    assert result.returncode == 1
    assert result.stdout == ""
    assert needle in result.stderr
    assert "grab --help" in result.stderr
    assert "Traceback" not in result.stderr
