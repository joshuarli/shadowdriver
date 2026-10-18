import { HELP, parse_config_from_with_env, resolve_keep_browser_extensions, UsageError } from "../src/cli.ts";
import { assert, equal, rejects } from "./support.ts";

Deno.test("CLI carries the run controls into crawl and browser configuration", () => {
  const parsed = parse_config_from_with_env([
    "--out", "/mirror", "--no-resume", "--refresh", "--max-runtime", "7.5",
    "--debug-trace", "/trace", "--log-level", "error", "-q", "example.test",
  ], { home: "/home/test" });
  assert(parsed.kind === "run");
  equal(parsed.cfg.resume, false);
  equal(parsed.cfg.refresh, true);
  equal(parsed.cfg.max_runtime, 7500);
  equal(parsed.cfg.log_level, "error");
  equal(parsed.quiet, true);
  equal(parsed.browser.debug_trace_dir, "/trace");
  equal(parsed.seeds.map((seed) => seed.toString()), ["https://example.test/"]);
});

Deno.test("CLI selects the Python-compatible GRAB_HOME mirror parent", async () => {
  const selected = parse_config_from_with_env(["example.test"], { grab_home: "/operator/data", home: "/ignored" });
  assert(selected.kind === "run");
  equal(selected.cfg.out_dir, "/operator/data/.grab");

  const explicit = parse_config_from_with_env(["--out", "/explicit", "example.test"], { grab_home: "/operator/data", home: "/ignored" });
  assert(explicit.kind === "run");
  equal(explicit.cfg.out_dir, "/explicit");

  await rejects(
    async () => parse_config_from_with_env(["example.test"], { grab_home: "", home: "/ignored" }),
    (error) => error instanceof Error && error.message.includes("GRAB_HOME is set but empty"),
  );
});

Deno.test("CLI validates the log levels and update combinations", async () => {
  for (const level of ["trace", "debug", "info", "warn", "error"]) {
    const parsed = parse_config_from_with_env(["--log-level", level, "example.test"], { home: "/home/test" });
    assert(parsed.kind === "run");
    equal(parsed.cfg.log_level, level);
  }
  await rejects(
    async () => parse_config_from_with_env(["--log-level", "verbose", "example.test"], { home: "/home/test" }),
    (error) => error instanceof UsageError && error.message.includes("trace, debug, info, warn, or error"),
  );
  for (const args of [
    ["--update", "--no-resume", "example.test"],
    ["--update", "--refresh", "example.test"],
    ["--update", "--force", "example.test"],
  ]) {
    await rejects(
      async () => parse_config_from_with_env(args, { home: "/home/test" }),
      (error) => error instanceof UsageError,
    );
  }
});

Deno.test("status CPU and verify page options accept either documented position", () => {
  equal(parse_config_from_with_env(["status", "/mirror", "--cpu"], { home: "/home/test" }), {
    kind: "status", root: "/mirror", cpu: true,
  });
  equal(parse_config_from_with_env(["status", "--cpu", "/mirror"], { home: "/home/test" }), {
    kind: "status", root: "/mirror", cpu: true,
  });
  equal(parse_config_from_with_env(["verify", "/mirror", "--page", "about/index.html"], { home: "/home/test" }), {
    kind: "verify", root: "/mirror", page: "about/index.html",
  });
  const help = parse_config_from_with_env(["--help"], { home: "/home/test" });
  assert(help.kind === "help");
  for (const option of ["--no-resume", "--refresh", "--max-runtime", "--debug-trace", "--quiet", "--log-level", "status <rootdir> [--cpu]"]) {
    assert(HELP.includes(option), `help omitted ${option}`);
  }
});

Deno.test("CLI keeps batch seed order while applying interspersed options", () => {
  const parsed = parse_config_from_with_env([
    "-j4", "https://a.example", "--max-pages", "50", "https://b.example", "--max-depth", "3", "https://c.example",
  ], { home: "/home/test" });
  assert(parsed.kind === "run");
  equal(parsed.seeds.map((seed) => seed.toString()), [
    "https://a.example/", "https://b.example/", "https://c.example/",
  ]);
  equal([parsed.cfg.workers, parsed.cfg.browser_pages, parsed.cfg.asset_workers, parsed.cfg.max_pages, parsed.cfg.max_depth], [4, 4, 16, 50, 3]);

  const before = parse_config_from_with_env(["--no-strip-www", "https://www.example.com", "https://example.com"], { home: "/home/test" });
  const after = parse_config_from_with_env(["https://www.example.com", "https://example.com", "--no-strip-www"], { home: "/home/test" });
  assert(before.kind === "run" && after.kind === "run");
  equal(before.seeds.map((seed) => seed.toString()), ["https://www.example.com/", "https://example.com/"]);
  equal(after.seeds.map((seed) => seed.toString()), before.seeds.map((seed) => seed.toString()));
});

Deno.test("CLI accepts attached values and clustered short flags", () => {
  for (const args of [["-j4"], ["-j=4"]]) {
    const parsed = parse_config_from_with_env([...args, "example.test"], { home: "/home/test" });
    assert(parsed.kind === "run");
    equal(parsed.cfg.workers, 4);
  }
  for (const args of [["-o/tmp/out"], ["-o=/tmp/out"], ["--out=/tmp/out"], ["--out", "/tmp/out"]]) {
    const parsed = parse_config_from_with_env([...args, "example.test"], { home: "/home/test" });
    assert(parsed.kind === "run");
    equal(parsed.cfg.out_dir, "/tmp/out");
  }
  for (const args of [["-fq"], ["-qf"]]) {
    const parsed = parse_config_from_with_env([...args, "example.test"], { home: "/home/test" });
    assert(parsed.kind === "run");
    equal([parsed.cfg.force, parsed.quiet], [true, true]);
  }
});

Deno.test("CLI consumes option values that look like flags and honors --", () => {
  const value = parse_config_from_with_env(["--user-agent", "--force", "example.test"], { home: "/home/test" });
  assert(value.kind === "run");
  equal([value.cfg.user_agent, value.cfg.force], ["--force", false]);

  const terminated = parse_config_from_with_env(["--", "--force", "https://example.test"], { home: "/home/test" });
  assert(terminated.kind === "run");
  equal(terminated.cfg.force, false);
  equal(terminated.seeds.length, 2);
});

Deno.test("CLI seconds options follow Rust float parsing and validation", async () => {
  for (const [value, milliseconds] of [["+1.5", 1500], ["1e3", 1_000_000], ["1.", 1000], [".5", 500]] as const) {
    const parsed = parse_config_from_with_env(["--timeout", value, "example.test"], { home: "/home/test" });
    assert(parsed.kind === "run");
    equal(parsed.cfg.timeout, milliseconds);
  }
  for (const [value, message] of [
    ["abc", "invalid float literal"],
    ["", "cannot parse float from empty string"],
    [" 1.5", "invalid float literal"],
    ["٣", "invalid float literal"],
    ["nan", "finite non-negative number"],
    ["inf", "finite non-negative number"],
    ["1e400", "finite non-negative number"],
  ] as const) {
    await rejects(
      async () => parse_config_from_with_env(["--timeout", value, "example.test"], { home: "/home/test" }),
      (error) => error instanceof UsageError && error.message.includes(message),
    );
  }
});

Deno.test("browser-owned extensions are preserved for Helium only when uBlock is enabled", () => {
  const flags = {
    binary: null,
    profile_root: null,
    control_url: null,
    stealth: true,
    debug_trace_dir: null,
    extensions: [],
    ublock: true,
    preserve_native_extensions: false,
  };
  equal(resolve_keep_browser_extensions(flags), false);
  equal(resolve_keep_browser_extensions({ ...flags, binary: "/Applications/Helium.app/Contents/MacOS/Helium" }), true);
  equal(resolve_keep_browser_extensions({ ...flags, binary: "/tmp/helium" }), true);
  equal(resolve_keep_browser_extensions({ ...flags, binary: "/Applications/Chromium.app/Contents/MacOS/Chromium" }), false);
  equal(resolve_keep_browser_extensions({ ...flags, preserve_native_extensions: true }), true);
  equal(resolve_keep_browser_extensions({ ...flags, ublock: false, preserve_native_extensions: true }), false);
});
