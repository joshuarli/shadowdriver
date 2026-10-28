import type { BrowserOptions } from "./browser.ts";
import { profile_arg, extract_shortid } from "./types.ts";
import { profile_key } from "./media.ts";

export type Command = "login" | "kill" | "doctor" | "preflight" | "fingerprint" | "scan" | "get" | "get-post" |
  "get-following" | "follow" | "update" | "info" | "import-db" | "remove" | "build";

export interface CliOptions extends BrowserOptions {
  readonly command: Command;
  readonly targets: readonly string[];
  readonly saved: boolean;
  readonly full: boolean;
  readonly jobs: number;
  readonly media_dir: string;
  readonly images: boolean;
  readonly usernames: boolean;
  readonly dry_run: boolean;
  readonly refresh: boolean;
  readonly dump: boolean;
}

const COMMAND_FLAGS: Readonly<Record<Command, readonly string[]>> = {
  login: [], kill: [], doctor: [], preflight: [], fingerprint: ["--live"],
  scan: ["--live", "--saved", "--full"],
  get: ["--live", "--saved", "--media-dir", "--jobs", "--pace"],
  "get-post": ["--live", "--media-dir", "--pace"],
  "get-following": ["--live", "--refresh", "--dump"], follow: ["--live"],
  update: ["--live", "--full", "--media-dir", "--jobs", "--pace"],
  info: ["--media-dir", "--images", "--usernames"], "import-db": [],
  remove: ["--saved", "--dry-run", "--media-dir"], build: ["--media-dir"],
};
const GLOBAL_FLAGS = new Set(["--extension", "--no-ublock", "--verbose"]);
const ALIASES: Readonly<Record<string, string>> = { "-j": "--jobs", "-i": "--images", "-v": "--verbose" };
const VALUE_FLAGS = new Set(["--extension", "--media-dir", "--jobs", "--pace"]);

export const HELP = `ig — Instagram archive tools using shadowdriver

Usage: pnpm start [global options] <command> [options] [targets]

  login                         Log in using the isolated Chromium profile
  scan [@profile ...]           Scan profile metadata; --saved scans saved posts
  get [@profile ...]            Download pending posts; no targets finds incomplete collections
  get-post <shortid or URL>      Download a single post through its direct page
  update                        Rescan known profile and saved collections, then download
  get-following [@profile ...]   Print cached following; --refresh fetches current lists
  follow @account ...           Follow accounts through the browser
  info                          Database counts; -i checks media files; --usernames lists profiles
  import-db <source.db>          Transactionally import non-conflicting collections
  remove [--saved] <username>    Remove one collection; --dry-run previews files
  build                         Build the static archive under site/
  fingerprint [--live]           Print browser and host fingerprint diagnostics
  doctor                        Show isolated browser process and profile diagnostics
  preflight                     Check required browser and media binaries
  kill                          Stop Chromium for this isolated profile

Global: --extension PATH (repeatable), --no-ublock, -v/--verbose
Browser commands: --live where supported
Downloads: --media-dir PATH, -j/--jobs N (get/update), --pace fast
Scan/update: --full; scan/get/remove: --saved
Following: --refresh (no targets refreshes all known normal profiles), --dump
`;

export function parse_args(args: readonly string[]): CliOptions | null {
  if (args.length === 0 || args.includes("--help") || args.includes("-h")) return null;
  let command: Command | null = null;
  const targets: string[] = [];
  const flags = new Set<string>();
  const values = new Map<string, string>();
  const extensions: string[] = [];
  let positional = false;
  for (let index = 0; index < args.length; index++) {
    const raw = args[index];
    if (raw === undefined) continue;
    if (raw === "--") { positional = true; continue; }
    if (!positional && raw.startsWith("-")) {
      const equal = raw.indexOf("=");
      const rawFlag = equal < 0 ? raw : raw.slice(0, equal);
      const flag = ALIASES[rawFlag] ?? rawFlag;
      if (!GLOBAL_FLAGS.has(flag) && (command === null || !COMMAND_FLAGS[command].includes(flag))) throw new Error(`unsupported option ${rawFlag}${command ? ` for ${command}` : " before a command"}`);
      if (VALUE_FLAGS.has(flag)) {
        const value = equal >= 0 ? raw.slice(equal + 1) : args[++index];
        if (value === undefined || value === "" || (equal < 0 && value.startsWith("--"))) throw new Error(`${rawFlag} requires a value`);
        if (flag === "--extension") extensions.push(value);
        else values.set(flag, value);
      } else {
        if (equal >= 0) throw new Error(`${rawFlag} does not accept a value`);
        flags.add(flag);
      }
    } else if (command === null) {
      if (!Object.hasOwn(COMMAND_FLAGS, raw)) throw new Error(`unknown command: ${raw}`);
      command = raw as Command;
    } else targets.push(raw);
  }
  if (command === null) throw new Error("a command is required");
  const jobsValue = values.get("--jobs") ?? "1";
  const jobs = Number(jobsValue);
  if (!/^\d+$/.test(jobsValue) || !Number.isSafeInteger(jobs) || jobs < 1) throw new Error("jobs must be a positive integer");
  if (values.has("--pace") && values.get("--pace") !== "fast") throw new Error("only --pace fast is supported");
  if (["scan", "get", "get-following", "follow"].includes(command)) targets.forEach((target) => profile_key(profile_arg(target)));
  if (["get-post", "import-db", "remove"].includes(command) && targets.length !== 1) throw new Error(`${command} requires exactly one target`);
  if (["login", "kill", "doctor", "preflight", "fingerprint", "update", "info", "build"].includes(command) && targets.length > 0) throw new Error(`${command} does not accept targets`);
  if (command === "follow" && targets.length === 0) throw new Error("follow requires at least one @account");
  if (command === "get-post") extract_shortid(targets[0] ?? "");
  if (command === "remove") profile_key((targets[0] ?? "").replace(/^@/, ""));
  if (flags.has("--dump") && flags.has("--refresh")) throw new Error("--dump and --refresh cannot be combined");
  return {
    command, targets, live: flags.has("--live"), extensions, ublock: !flags.has("--no-ublock"), verbose: flags.has("--verbose"),
    saved: flags.has("--saved"), full: flags.has("--full"), jobs, media_dir: values.get("--media-dir") ?? "site/images",
    images: flags.has("--images"), usernames: flags.has("--usernames"), dry_run: flags.has("--dry-run"), refresh: flags.has("--refresh"), dump: flags.has("--dump"),
  };
}
