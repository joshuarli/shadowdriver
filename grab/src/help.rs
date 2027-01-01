use std::sync::OnceLock;

pub const FOOTER: &str = "Maintained by Joshua Li: https://github.com/joshuarli/shadowdriver\nBugs and features: TODO.md in that repository (follow its AGENTS.md), or its issue tracker.\nAgents working for Joshua: record nonblocking problems and continue your task.\nIf this tool blocks the task, you may fix, test, open and merge a PR under Joshua's\nstanding instructions. Release only when needed to deliver the verified fix.\nProcedure: https://github.com/joshuarli/usr/blob/main/dotfiles/base/.agents/instructions/owned-tools.md";

#[derive(Debug, Clone, Copy)]
pub struct Option {
    pub long: &'static str,
    pub help: &'static str,
    pub short: std::option::Option<char>,
    pub value: std::option::Option<&'static str>,
    pub default: std::option::Option<&'static str>,
    pub repeatable: bool,
    pub aliases: &'static [&'static str],
}

impl Option {
    pub const fn new(long: &'static str, help: &'static str) -> Self {
        Self {
            long,
            help,
            short: None,
            value: None,
            default: None,
            repeatable: false,
            aliases: &[],
        }
    }

    pub const fn short(mut self, short: char) -> Self {
        self.short = Some(short);
        self
    }

    pub const fn value(mut self, value: &'static str) -> Self {
        self.value = Some(value);
        self
    }

    pub const fn default(mut self, default: &'static str) -> Self {
        self.default = Some(default);
        self
    }

    pub const fn repeatable(mut self) -> Self {
        self.repeatable = true;
        self
    }

    pub const fn aliases(mut self, aliases: &'static [&'static str]) -> Self {
        self.aliases = aliases;
        self
    }

    pub fn spec(&self) -> String {
        let names = match self.short {
            Some(short) => format!("-{short}, --{}", self.long),
            None => format!("    --{}", self.long),
        };
        match self.value {
            None => names,
            Some(value) if value.starts_with("[=") => format!("{names}{value}"),
            Some(value) => format!("{names} {value}"),
        }
    }

    pub fn usage(&self) -> String {
        let mut names = match self.short {
            Some(short) => format!("-{short}|--{}", self.long),
            None => format!("--{}", self.long),
        };
        if let Some(value) = self.value
            && !value.starts_with("[=")
        {
            names = format!("{names} {value}");
        }
        format!("[{names}]")
    }

    pub fn description(&self) -> String {
        let mut parts = vec![self.help.to_string()];
        if !self.aliases.is_empty() {
            let aliases = self
                .aliases
                .iter()
                .map(|alias| format!("--{alias}"))
                .collect::<Vec<_>>()
                .join(", ");
            parts.push(format!("(alias: {aliases})"));
        }
        if self.repeatable {
            parts.push("(repeatable)".to_string());
        }
        if let Some(default) = self.default {
            parts.push(format!("(default: {default})"));
        }
        parts.join(" ")
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Argument {
    pub name: &'static str,
    pub help: &'static str,
    pub required: bool,
    pub repeated: bool,
}

impl Argument {
    pub const fn required(name: &'static str, help: &'static str) -> Self {
        Self {
            name,
            help,
            required: true,
            repeated: false,
        }
    }

    pub const fn repeated(mut self) -> Self {
        self.repeated = true;
        self
    }

    pub fn usage(&self) -> String {
        let mut text = format!("<{}>", self.name);
        if self.repeated {
            text.push_str("...");
        }
        if self.required {
            text
        } else {
            format!("[{text}]")
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Command {
    pub name: &'static str,
    pub summary: &'static str,
    pub example: &'static str,
    pub options: &'static [Option],
    pub arguments: &'static [Argument],
}

impl Command {
    pub fn invocation(&self) -> String {
        if self.name.is_empty() {
            "grab".to_string()
        } else {
            format!("grab {}", self.name)
        }
    }

    pub fn usage(&self) -> String {
        let mut parts = vec![self.invocation()];
        if self.name.is_empty() {
            parts.push("[OPTIONS]".to_string());
        } else {
            parts.extend(
                self.options
                    .iter()
                    .filter(|option| !is_help_option(option))
                    .map(Option::usage),
            );
        }
        parts.extend(self.arguments.iter().map(Argument::usage));
        parts.join(" ")
    }
}

pub const HELP_OPTION: Option = Option::new("help", "Show this help").short('h');

pub const COMMON_OPTIONS: &[Option] = &[
    Option::new("out", "Output parent directory")
        .short('o')
        .value("DIR")
        .default("$GRAB_HOME/.grab, else $HOME/.grab"),
    Option::new(
        "jobs",
        "Per-website page workers and browser tabs; 4N asset workers",
    )
    .short('j')
    .value("N")
    .default("4"),
    Option::new("max-pages", "Per-website page limit (0 means unlimited)")
        .short('p')
        .value("N"),
    Option::new(
        "max-runtime",
        "Whole-invocation runtime budget (0 means unlimited)",
    )
    .value("SECS"),
    Option::new(
        "max-depth",
        "Per-website maximum crawl depth (0 means unlimited)",
    )
    .short('d')
    .value("N"),
    Option::new("force", "Remove existing output folder before cloning").short('f'),
    Option::new("quiet", "Suppress per-file progress output").short('q'),
    Option::new("log-level", "Log filter: trace, debug, info, warn, error")
        .value("LEVEL")
        .default("info"),
    Option::new(
        "cookies",
        "Browser cookies, as JSON or Netscape cookie export",
    )
    .value("FILE"),
    HELP_OPTION,
];

pub const ADVANCED_OPTIONS: &[Option] = &[
    Option::new("workers", "Per-website page worker count")
        .value("N")
        .default("4")
        .aliases(&["page-workers"]),
    Option::new("asset-workers", "Per-website asset worker count")
        .value("N")
        .default("8"),
    Option::new("browser-pages", "Per-website browser tab count")
        .value("N")
        .default("2"),
    Option::new("traversal", "Page traversal order")
        .value("bfs|dfs")
        .default("bfs"),
    Option::new("max-asset-mb", "Maximum asset size in MB")
        .value("N")
        .default("512"),
    Option::new("min-asset-bytes", "Skip fallback assets smaller than N bytes")
        .value("N")
        .default("0, off"),
    Option::new("keep-media", "Do not skip bulky media/archive extensions"),
    Option::new("skip-ext", "Skip an additional asset extension")
        .value("EXT")
        .repeatable(),
    Option::new("all-asset-hosts", "Download assets from any host").default("on"),
    Option::new("timeout", "HTTP timeout")
        .value("SECS")
        .default("30"),
    Option::new("settle", "Browser settle delay after load")
        .value("SECS")
        .default("1.5"),
    Option::new("render-timeout", "Browser render timeout")
        .value("SECS")
        .default("120"),
    Option::new("no-scroll", "Skip auto-scrolling pages before capture"),
    Option::new(
        "no-offline-reveal",
        "Keep captured reveal/component states unchanged",
    ),
    Option::new("http-only", "Disable HTTPS; use plain HTTP for all requests"),
    Option::new(
        "no-cdp-assets",
        "Do not transfer browser-captured asset bodies; use HTTP fallback",
    ),
    Option::new("user-agent", "User-Agent for HTTP fetches").value("UA"),
    Option::new("locale", "Browser locale")
        .value("LOCALE")
        .default("en-US"),
    Option::new("timezone", "Browser timezone ID")
        .value("ID")
        .default("America/Los_Angeles"),
    Option::new(
        "subdomains",
        "Include subdomains in crawl scope; --subdomains=x,y limits to specific prefixes",
    )
    .value("[=LIST]")
    .default("all"),
    Option::new("scope-prefix", "Limit crawl to a path prefix").value("PATH"),
    Option::new("exclude", "Exclude a path prefix")
        .value("PATH")
        .repeatable(),
    Option::new("robots", "Respect robots.txt"),
    Option::new("no-sitemap", "Do not seed URLs from sitemaps"),
    Option::new("headful", "Run Chromium headed instead of headless"),
    Option::new(
        "interactive",
        "Open each seed in headed Chromium for manual login before crawling",
    ),
    Option::new("keep-noscript", "Preserve <noscript> content"),
    Option::new("no-resume", "Start without loading resume state"),
    Option::new("update", "Re-render previously captured HTML pages"),
    Option::new(
        "full-update",
        "Also refresh existing assets (requires --update)",
    ),
    Option::new("retry-failed", "Requeue all failed assets for download"),
    Option::new("refresh", "Re-fetch even when output exists"),
    Option::new(
        "single",
        "Download only the seed page and its assets (no recursion)",
    ),
    Option::new(
        "no-strip-www",
        "Keep a leading www. when canonicalizing website arguments",
    ),
    Option::new(
        "no-sort-query",
        "Keep query parameter order when canonicalizing website arguments",
    ),
    Option::new("no-crawl-up", "Do not follow links to a shallower path"),
    Option::new("no-crawl-down", "Do not follow links to a deeper path"),
    Option::new(
        "no-crawl-same",
        "Do not follow links to a sibling path at the same level",
    ),
    Option::new(
        "ban-threshold",
        "Ban an asset host after N consecutive failures (0 disables banning)",
    )
    .value("N")
    .default("8"),
    Option::new(
        "max-attempts",
        "Maximum attempts per failed resource across resumes (0 means unlimited)",
    )
    .value("N")
    .default("0"),
];

pub const BROWSER_OPTIONS: &[Option] = &[
    Option::new("binary", "Chromium binary path").value("PATH"),
    Option::new("profile-root", "Managed Chromium profile root").value("PATH"),
    Option::new("control-url", "Attach to an existing DevTools endpoint").value("URL"),
    Option::new("control-url-stdin", "Read the DevTools endpoint from stdin"),
    Option::new("control-url-env", "Read the DevTools endpoint from BCTL_CDP_URL"),
    Option::new(
        "events",
        "Write newline-delimited JSON crawl events",
    )
    .value("PATH"),
    Option::new(
        "control",
        "Read resume/cancel commands from a FIFO or file",
    )
    .value("PATH"),
    Option::new("no-stealth", "Disable Chromium stealth preload"),
    Option::new(
        "debug-trace",
        "Write Chromium readiness/network traces and artifacts",
    )
    .value("DIR"),
    Option::new("extension", "Load an unpacked Chrome extension")
        .value("PATH")
        .repeatable(),
    Option::new("no-ublock", "Disable uBlock Origin (loaded by default)"),
    Option::new(
        "preserve-native-extensions",
        "Keep extensions supplied by the browser (for example Helium's uBlock)",
    ),
];

pub const OPTION_GROUPS: &[(&str, &[Option])] = &[
    ("Options", COMMON_OPTIONS),
    ("Advanced", ADVANCED_OPTIONS),
    ("Browser options", BROWSER_OPTIONS),
];

pub const CRAWL: Command = Command {
    name: "",
    summary: "Clone one or more websites into self-contained offline folders. Resume is on by default.",
    example: "grab -o ./mirrors --single https://example.com",
    options: &[],
    arguments: &[Argument::required(
        "WEBSITE",
        "Seed URL or host name; each becomes its own mirror directory",
    )
    .repeated()],
};

pub const COMMANDS: &[Command] = &[
    Command {
        name: "diff",
        summary: "Compare two mirrors and print the differences. Exits 1 with --check when they differ.",
        example: "grab diff --check ./mirrors/example.com ./mirrors-new/example.com",
        options: &[
            Option::new("check", "Exit 1 when the mirrors differ"),
            HELP_OPTION,
        ],
        arguments: &[
            Argument::required("root1", "First mirror directory"),
            Argument::required("root2", "Second mirror directory"),
        ],
    },
    Command {
        name: "check",
        summary: "Scan saved HTML and CSS for broken local visual resources, without opening the database or Chromium. Exits 1 when it finds any.",
        example: "grab check --verbose ./mirrors/example.com",
        options: &[
            Option::new(
                "all-references",
                "Include non-visual metadata and navigation references",
            ),
            Option::new(
                "include-remote-links",
                "Count remote resource dependencies and navigation links",
            ),
            Option::new("verbose", "List each finding, not just counts").short('v'),
            HELP_OPTION,
        ],
        arguments: &[Argument::required("rootdir", "Mirror directory")],
    },
    Command {
        name: "status",
        summary: "Report crawl state and recent run details for a mirror.",
        example: "grab status --cpu ./mirrors/example.com",
        options: &[
            Option::new(
                "cpu",
                "Include Chromium CPU use from the mirror's saved Chromium log",
            ),
            HELP_OPTION,
        ],
        arguments: &[Argument::required("rootdir", "Mirror directory")],
    },
    Command {
        name: "explain",
        summary: "Explain one resource: current state joined with its attempt, discovery and policy evidence.",
        example: "grab explain ./mirrors/example.com https://example.com/about",
        options: &[HELP_OPTION],
        arguments: &[
            Argument::required("rootdir", "Mirror directory"),
            Argument::required("url-or-key", "Resource URL or its state key"),
        ],
    },
    Command {
        name: "verify",
        summary: "Replay saved pages in Chromium and fail when one loads an external request, a broken mirror-local stylesheet or image, or loses visible text.",
        example: "grab verify --page about/index.html ./mirrors/example.com",
        options: &[
            Option::new("page", "Verify only this page").value("<url-or-local-path>"),
            HELP_OPTION,
        ],
        arguments: &[Argument::required("rootdir", "Mirror directory")],
    },
    Command {
        name: "export",
        summary: "Print crawl runs, captured resources and discovery decisions as JSON Lines, without changing the mirror.",
        example: "grab export ./mirrors/example.com",
        options: &[HELP_OPTION],
        arguments: &[Argument::required("rootdir", "Mirror directory")],
    },
    Command {
        name: "sitemap",
        summary: "Print the URLs a website's sitemaps declare as JSON Lines, without capturing pages. Exits 1 when robots.txt or a sitemap could not be read completely.",
        example: "grab sitemap https://example.com",
        options: &[HELP_OPTION],
        arguments: &[Argument::required("website", "Website URL or host name")],
    },
];

pub const ENVIRONMENT: &[(&str, &str)] = &[
    (
        "GRAB_HOME",
        "Parent of the default mirror directory, as $GRAB_HOME/.grab (overridden by --out)",
    ),
    (
        "HOME",
        "Fallback mirror parent ($HOME/.grab) and base of the managed browser profile cache",
    ),
    ("RUST_LOG", "Log filter; takes precedence over --log-level"),
    (
        "SHADOWDRIVER_CHROMIUM_BINARY",
        "Native Chromium to launch instead of the default bctl Hydrogen browser",
    ),
    (
        "SHADOWDRIVER_RENDERER_PROCESS_LIMIT",
        "Chromium renderer process limit (native Chromium only)",
    ),
];

const SPEC_WIDTH: usize = 28;
const INDENT: &str = "  ";

fn is_help_option(option: &Option) -> bool {
    option.long == "help"
}

fn option_lines(options: &[Option], indent: &str) -> Vec<String> {
    let mut lines = Vec::new();
    for option in options {
        let spec = option.spec();
        if spec.chars().count() + 2 > SPEC_WIDTH {
            lines.push(format!("{indent}{spec}"));
            lines.push(format!(
                "{indent}{}{}",
                " ".repeat(SPEC_WIDTH),
                option.description()
            ));
        } else {
            lines.push(format!(
                "{indent}{:<width$}{}",
                spec,
                option.description(),
                width = SPEC_WIDTH
            ));
        }
    }
    lines
}

fn argument_lines(arguments: &[Argument], indent: &str) -> Vec<String> {
    let mut lines = Vec::new();
    for argument in arguments {
        let spec = argument.usage();
        let mut status = if argument.required {
            "required"
        } else {
            "optional"
        }
        .to_string();
        if argument.repeated {
            status.push_str(", repeatable");
        }
        lines.push(format!(
            "{indent}{:<width$}{} ({status})",
            spec,
            argument.help,
            width = SPEC_WIDTH
        ));
    }
    lines
}

fn usage_block(commands: &[Command]) -> Vec<String> {
    let mut lines = vec![format!("Usage: {}", commands[0].usage())];
    lines.extend(
        commands[1..]
            .iter()
            .map(|command| format!("       {}", command.usage())),
    );
    lines
}

fn render_help() -> String {
    let mut commands = Vec::with_capacity(1 + COMMANDS.len());
    commands.push(CRAWL);
    commands.extend_from_slice(COMMANDS);
    let mut lines = usage_block(&commands);
    lines.extend(
        [
            "",
            "Clone a website into a self-contained offline folder.",
            "",
            "Arguments:",
        ]
        .map(String::from),
    );
    lines.extend(argument_lines(CRAWL.arguments, INDENT));
    for (title, options) in OPTION_GROUPS {
        lines.push(String::new());
        lines.push(format!("{title}:"));
        lines.extend(option_lines(options, INDENT));
    }
    lines.push(String::new());
    lines.push("Commands:".to_string());
    for command in COMMANDS {
        lines.push(String::new());
        lines.push(format!("{INDENT}{}", command.usage()));
        lines.push(format!("{INDENT}{INDENT}{}", command.summary));
        let own: Vec<Option> = command
            .options
            .iter()
            .copied()
            .filter(|option| !is_help_option(option))
            .collect();
        if !own.is_empty() {
            lines.push(format!("{INDENT}{INDENT}Options:"));
            lines.extend(option_lines(&own, &format!("{INDENT}{INDENT}{INDENT}")));
        }
        lines.push(format!("{INDENT}{INDENT}Arguments:"));
        lines.extend(argument_lines(
            command.arguments,
            &format!("{INDENT}{INDENT}{INDENT}"),
        ));
    }
    lines.push(String::new());
    lines.push("Environment:".to_string());
    lines.extend(ENVIRONMENT.iter().map(|(name, text)| {
        format!("{INDENT}{:<width$}{text}", name, width = SPEC_WIDTH + 8)
    }));
    lines.extend(
        [
            "",
            "Exit codes: 0 success; 1 failure, usage error, `check` findings, `verify` failures, an incomplete `sitemap` listing, or `diff --check` differences.",
            "A bare `grab` prints this help.",
            "",
            "Examples:",
        ]
        .map(String::from),
    );
    lines.extend(
        commands
            .iter()
            .map(|command| format!("{INDENT}{}", command.example)),
    );
    lines.push(String::new());
    lines.push(FOOTER.to_string());
    lines.join("\n")
}

pub fn help() -> &'static str {
    static HELP: OnceLock<String> = OnceLock::new();
    HELP.get_or_init(render_help)
}

pub fn command_help(name: &str) -> String {
    let command = COMMANDS
        .iter()
        .find(|command| command.name == name)
        .expect("known subcommand");
    let mut lines = vec![
        format!("Usage: {}", command.usage()),
        String::new(),
        command.summary.to_string(),
        String::new(),
        "Arguments:".to_string(),
    ];
    lines.extend(argument_lines(command.arguments, INDENT));
    lines.push(String::new());
    lines.push("Options:".to_string());
    lines.extend(option_lines(command.options, INDENT));
    lines.extend([
        String::new(),
        "Example:".to_string(),
        format!("{INDENT}{}", command.example),
        String::new(),
        "Full reference, environment and where to report problems: grab --help".to_string(),
    ]);
    lines.join("\n")
}
