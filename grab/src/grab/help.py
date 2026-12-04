"""The declaration that renders every ``grab`` help page.

``grab`` parses arguments by hand (see :mod:`grab.cli`), so the parser itself
cannot be generated from this table. The table is still the one place that
names each command, its options, positionals, defaults, environment inputs and
example; :data:`HELP` (the primary, complete reference) and :func:`command_help`
(one command's own page) are rendered from it, and ``tests/test_help.py`` checks
the table against the parser so the two cannot drift.
"""

from __future__ import annotations

from dataclasses import dataclass

__all__ = [
    "COMMANDS",
    "CRAWL",
    "ENVIRONMENT",
    "FOOTER",
    "HELP",
    "OPTION_GROUPS",
    "Argument",
    "Command",
    "Option",
    "command_help",
]

#: The owned-tool footer, exactly once, at the end of the primary help only.
FOOTER = """\
Maintained by Joshua Li: https://github.com/joshuarli/shadowdriver
Bugs and features: TODO.md in that repository (follow its AGENTS.md), or its issue tracker.
Agents working for Joshua: record nonblocking problems and continue your task.
If this tool blocks the task, you may fix, test, open and merge a PR under Joshua's
standing instructions. Release only when needed to deliver the verified fix.
Procedure: https://github.com/joshuarli/usr/blob/main/dotfiles/base/.agents/instructions/owned-tools.md"""


@dataclass(frozen=True, slots=True)
class Option:
    """One option. ``value`` is the value name; ``[=LIST]`` marks an attached optional value."""

    long: str
    help: str
    short: str | None = None
    value: str | None = None
    default: str | None = None
    repeatable: bool = False
    aliases: tuple[str, ...] = ()

    def spec(self) -> str:
        """``-o, --out DIR``: the spelling column of the option table."""
        names = f"-{self.short}, --{self.long}" if self.short else f"    --{self.long}"
        if self.value is None:
            return names
        if self.value.startswith("[="):
            return f"{names}{self.value}"
        return f"{names} {self.value}"

    def usage(self) -> str:
        """``[-v|--verbose]``: the spelling inside a usage line."""
        names = f"-{self.short}|--{self.long}" if self.short else f"--{self.long}"
        if self.value is not None and not self.value.startswith("[="):
            names = f"{names} {self.value}"
        return f"[{names}]"

    def description(self) -> str:
        parts = [self.help]
        if self.aliases:
            parts.append("(alias: " + ", ".join(f"--{alias}" for alias in self.aliases) + ")")
        if self.repeatable:
            parts.append("(repeatable)")
        if self.default is not None:
            parts.append(f"(default: {self.default})")
        return " ".join(parts)


@dataclass(frozen=True, slots=True)
class Argument:
    """One positional."""

    name: str
    help: str
    required: bool = True
    repeated: bool = False

    def usage(self) -> str:
        text = f"<{self.name}>"
        if self.repeated:
            text += "..."
        return text if self.required else f"[{text}]"


@dataclass(frozen=True, slots=True)
class Command:
    """A command: the crawl itself (empty ``name``) or one of the diagnostic subcommands."""

    name: str
    summary: str
    example: str
    options: tuple[Option, ...] = ()
    arguments: tuple[Argument, ...] = ()

    @property
    def invocation(self) -> str:
        return f"grab {self.name}" if self.name else "grab"

    def usage(self) -> str:
        parts = [self.invocation]
        if not self.name:
            parts.append("[OPTIONS]")
        else:
            parts.extend(option.usage() for option in self.options if option is not HELP_OPTION)
        parts.extend(argument.usage() for argument in self.arguments)
        return " ".join(parts)


HELP_OPTION = Option("help", "Show this help", short="h")

COMMON_OPTIONS: tuple[Option, ...] = (
    Option("out", "Output parent directory", short="o", value="DIR", default="$GRAB_HOME/.grab, else $HOME/.grab"),
    Option(
        "jobs",
        "Per-website page workers and browser tabs; 4N asset workers",
        short="j",
        value="N",
        default="4",
    ),
    Option("max-pages", "Per-website page limit (0 means unlimited)", short="p", value="N"),
    Option("max-runtime", "Whole-invocation runtime budget (0 means unlimited)", value="SECS"),
    Option("max-depth", "Per-website maximum crawl depth (0 means unlimited)", short="d", value="N"),
    Option("force", "Remove existing output folder before cloning", short="f"),
    Option("quiet", "Suppress per-file progress output", short="q"),
    Option(
        "log-level",
        "Log filter: trace, debug, info, warn, error",
        value="LEVEL",
        default="info",
    ),
    Option("cookies", "Browser cookies, as JSON or Netscape cookie export", value="FILE"),
    HELP_OPTION,
)

ADVANCED_OPTIONS: tuple[Option, ...] = (
    Option("workers", "Per-website page worker count", value="N", default="4", aliases=("page-workers",)),
    Option("asset-workers", "Per-website asset worker count", value="N", default="8"),
    Option("browser-pages", "Per-website browser tab count", value="N", default="2"),
    Option("traversal", "Page traversal order", value="bfs|dfs", default="bfs"),
    Option("max-asset-mb", "Maximum asset size in MB", value="N", default="512"),
    Option("min-asset-bytes", "Skip fallback assets smaller than N bytes", value="N", default="0, off"),
    Option("keep-media", "Do not skip bulky media/archive extensions"),
    Option("skip-ext", "Skip an additional asset extension", value="EXT", repeatable=True),
    Option("all-asset-hosts", "Download assets from any host", default="on"),
    Option("timeout", "HTTP timeout", value="SECS", default="30"),
    Option("settle", "Browser settle delay after load", value="SECS", default="1.5"),
    Option("render-timeout", "Browser render timeout", value="SECS", default="120"),
    Option("no-scroll", "Skip auto-scrolling pages before capture"),
    Option("no-offline-reveal", "Keep captured reveal/component states unchanged"),
    Option("http-only", "Disable HTTPS; use plain HTTP for all requests"),
    Option("no-cdp-assets", "Do not transfer browser-captured asset bodies; use HTTP fallback"),
    Option("user-agent", "User-Agent for HTTP fetches", value="UA"),
    Option("locale", "Browser locale", value="LOCALE", default="en-US"),
    Option("timezone", "Browser timezone ID", value="ID", default="America/Los_Angeles"),
    Option(
        "subdomains",
        "Include subdomains in crawl scope; --subdomains=x,y limits to specific prefixes",
        value="[=LIST]",
        default="all",
    ),
    Option("scope-prefix", "Limit crawl to a path prefix", value="PATH"),
    Option("exclude", "Exclude a path prefix", value="PATH", repeatable=True),
    Option("robots", "Respect robots.txt"),
    Option("no-sitemap", "Do not seed URLs from sitemaps"),
    Option("headful", "Run Chromium headed instead of headless"),
    Option("interactive", "Open each seed in headed Chromium for manual login before crawling"),
    Option("keep-noscript", "Preserve <noscript> content"),
    Option("no-resume", "Start without loading resume state"),
    Option("update", "Re-render previously captured HTML pages"),
    Option("full-update", "Also refresh existing assets (requires --update)"),
    Option("retry-failed", "Requeue all failed assets for download"),
    Option("refresh", "Re-fetch even when output exists"),
    Option("single", "Download only the seed page and its assets (no recursion)"),
    Option("no-strip-www", "Keep a leading www. when canonicalizing website arguments"),
    Option("no-sort-query", "Keep query parameter order when canonicalizing website arguments"),
    Option("no-crawl-up", "Do not follow links to a shallower path"),
    Option("no-crawl-down", "Do not follow links to a deeper path"),
    Option("no-crawl-same", "Do not follow links to a sibling path at the same level"),
    Option(
        "ban-threshold",
        "Ban an asset host after N consecutive failures (0 disables banning)",
        value="N",
        default="8",
    ),
    Option("max-attempts", "Maximum attempts per failed resource across resumes (0 means unlimited)", value="N", default="0"),
)

BROWSER_OPTIONS: tuple[Option, ...] = (
    Option("binary", "Chromium binary path", value="PATH"),
    Option("profile-root", "Managed Chromium profile root", value="PATH"),
    Option("control-url", "Attach to an existing DevTools endpoint", value="URL"),
    Option("events", "Write newline-delimited JSON crawl events", value="PATH"),
    Option("control", "Read resume/cancel commands from a FIFO or file", value="PATH"),
    Option("no-stealth", "Disable Chromium stealth preload"),
    Option("debug-trace", "Write Chromium readiness/network traces and artifacts", value="DIR"),
    Option("extension", "Load an unpacked Chrome extension", value="PATH", repeatable=True),
    Option("no-ublock", "Disable uBlock Origin (loaded by default)"),
    Option(
        "preserve-native-extensions",
        "Keep extensions supplied by the browser (for example Helium's uBlock)",
    ),
)

#: Options shared by every crawl, in the order the primary help prints them.
OPTION_GROUPS: tuple[tuple[str, tuple[Option, ...]], ...] = (
    ("Options", COMMON_OPTIONS),
    ("Advanced", ADVANCED_OPTIONS),
    ("Browser options", BROWSER_OPTIONS),
)

CRAWL = Command(
    name="",
    summary="Clone one or more websites into self-contained offline folders. Resume is on by default.",
    arguments=(Argument("WEBSITE", "Seed URL or host name; each becomes its own mirror directory", repeated=True),),
    example="grab -o ./mirrors --single https://example.com",
)

COMMANDS: tuple[Command, ...] = (
    Command(
        name="diff",
        summary="Compare two mirrors and print the differences. Exits 1 with --check when they differ.",
        options=(
            Option("check", "Exit 1 when the mirrors differ"),
            HELP_OPTION,
        ),
        arguments=(
            Argument("root1", "First mirror directory"),
            Argument("root2", "Second mirror directory"),
        ),
        example="grab diff --check ./mirrors/example.com ./mirrors-new/example.com",
    ),
    Command(
        name="check",
        summary=(
            "Scan saved HTML and CSS for broken local visual resources, without opening "
            "the database or Chromium. Exits 1 when it finds any."
        ),
        options=(
            Option("all-references", "Include non-visual metadata and navigation references"),
            Option("include-remote-links", "Count remote resource dependencies and navigation links"),
            Option("verbose", "List each finding, not just counts", short="v"),
            HELP_OPTION,
        ),
        arguments=(Argument("rootdir", "Mirror directory"),),
        example="grab check --verbose ./mirrors/example.com",
    ),
    Command(
        name="status",
        summary="Report crawl state and recent run details for a mirror.",
        options=(
            Option("cpu", "Include Chromium CPU use from the mirror's saved Chromium log"),
            HELP_OPTION,
        ),
        arguments=(Argument("rootdir", "Mirror directory"),),
        example="grab status --cpu ./mirrors/example.com",
    ),
    Command(
        name="explain",
        summary="Explain one resource: current state joined with its attempt, discovery and policy evidence.",
        options=(HELP_OPTION,),
        arguments=(
            Argument("rootdir", "Mirror directory"),
            Argument("url-or-key", "Resource URL or its state key"),
        ),
        example="grab explain ./mirrors/example.com https://example.com/about",
    ),
    Command(
        name="verify",
        summary=(
            "Replay saved pages in Chromium and fail when one loads an external request, "
            "a broken mirror-local stylesheet or image, or loses visible text."
        ),
        options=(
            Option("page", "Verify only this page", value="<url-or-local-path>"),
            HELP_OPTION,
        ),
        arguments=(Argument("rootdir", "Mirror directory"),),
        example="grab verify --page about/index.html ./mirrors/example.com",
    ),
)

ENVIRONMENT: tuple[tuple[str, str], ...] = (
    ("GRAB_HOME", "Parent of the default mirror directory, as $GRAB_HOME/.grab (overridden by --out)"),
    ("HOME", "Fallback mirror parent ($HOME/.grab) and base of the managed browser profile cache"),
    ("RUST_LOG", "Log filter; takes precedence over --log-level"),
    ("SHADOWDRIVER_CHROMIUM_BINARY", "Native Chromium to launch instead of the default bctl Hydrogen browser"),
    ("SHADOWDRIVER_RENDERER_PROCESS_LIMIT", "Chromium renderer process limit (native Chromium only)"),
)

_SPEC_WIDTH = 28
_INDENT = "  "


def _option_lines(options: tuple[Option, ...], indent: str) -> list[str]:
    lines: list[str] = []
    for option in options:
        spec = option.spec()
        if len(spec) + 2 > _SPEC_WIDTH:
            lines.append(f"{indent}{spec}")
            lines.append(f"{indent}{' ' * _SPEC_WIDTH}{option.description()}")
        else:
            lines.append(f"{indent}{spec.ljust(_SPEC_WIDTH)}{option.description()}")
    return lines


def _argument_lines(arguments: tuple[Argument, ...], indent: str) -> list[str]:
    lines: list[str] = []
    for argument in arguments:
        spec = argument.usage()
        status = "required" if argument.required else "optional"
        if argument.repeated:
            status += ", repeatable"
        lines.append(f"{indent}{spec.ljust(_SPEC_WIDTH)}{argument.help} ({status})")
    return lines


def _usage_block(commands: tuple[Command, ...]) -> list[str]:
    lines = [f"Usage: {commands[0].usage()}"]
    lines.extend(f"       {command.usage()}" for command in commands[1:])
    return lines


def _render_help() -> str:
    lines = _usage_block((CRAWL, *COMMANDS))
    lines += ["", "Clone a website into a self-contained offline folder.", "", "Arguments:"]
    lines += _argument_lines(CRAWL.arguments, _INDENT)
    for title, options in OPTION_GROUPS:
        lines += ["", f"{title}:", *_option_lines(options, _INDENT)]
    lines += ["", "Commands:"]
    for command in COMMANDS:
        lines += ["", f"{_INDENT}{command.usage()}", f"{_INDENT * 2}{command.summary}"]
        own = tuple(option for option in command.options if option is not HELP_OPTION)
        if own:
            lines += [f"{_INDENT * 2}Options:", *_option_lines(own, _INDENT * 3)]
        lines += [f"{_INDENT * 2}Arguments:", *_argument_lines(command.arguments, _INDENT * 3)]
    lines += ["", "Environment:"]
    lines += [f"{_INDENT}{name.ljust(_SPEC_WIDTH + 8)}{text}" for name, text in ENVIRONMENT]
    lines += [
        "",
        "Exit codes: 0 success; 1 failure, usage error, `check` findings, `verify` failures, or `diff --check` differences.",
        "A bare `grab` prints this help.",
        "",
        "Examples:",
    ]
    lines += [f"{_INDENT}{command.example}" for command in (CRAWL, *COMMANDS)]
    lines += ["", FOOTER]
    return "\n".join(lines)


def command_help(name: str) -> str:
    """One subcommand's own page: usage, options, example, and a pointer to the full reference.

    The owned-tool footer is deliberately absent; it belongs to the primary help only.
    """
    command = next(command for command in COMMANDS if command.name == name)
    lines = [f"Usage: {command.usage()}", "", command.summary, "", "Arguments:"]
    lines += _argument_lines(command.arguments, _INDENT)
    lines += ["", "Options:", *_option_lines(command.options, _INDENT)]
    lines += ["", "Example:", f"{_INDENT}{command.example}", ""]
    lines.append("Full reference, environment and where to report problems: grab --help")
    return "\n".join(lines)


#: The primary, complete help text printed by ``grab``, ``grab -h`` and ``grab --help``.
HELP = _render_help()
