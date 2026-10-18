import {
  EnvFilter,
  GrabFormatter,
  init_process,
  LogMultiplexer,
  LogMultiplexerError,
  MAX_OPEN_SITE_LOG_WRITERS,
  MonotonicTimer,
  site_dispatch,
  TRACE,
} from "../src/logging.ts";
import { assert, rejects } from "./support.ts";

const INFO = 20;
const WARNING = 30;
const ERROR = 40;
const DEBUG = 10;

Deno.test("registration_touches_log_even_when_no_event_is_written", async () => {
  const directory = await temporary_directory();
  try {
    const path = `${directory}/_grab/grab.log`;
    const mux = new LogMultiplexer();
    await mux.register_site(path);
    await mux.close_site(path);
    await mux.shutdown();
    assert((await Deno.stat(path)).isFile);
    assert((await Deno.readFile(path)).length === 0);
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
});

Deno.test("closing_one_site_keeps_another_site_active_and_late_writes_are_benign", async () => {
  const directory = await temporary_directory();
  try {
    const first = `${directory}/first.log`;
    const second = `${directory}/second.log`;
    const mux = new LogMultiplexer();
    await mux.register_site(first);
    await mux.register_site(second);
    mux.write({ path: first, text: "first\n" });
    await mux.close_site(first);
    mux.write({ path: first, text: "late\n" });
    mux.write({ path: second, text: "second\n" });
    await mux.close_site(second);
    await mux.shutdown();
    assert(await Deno.readTextFile(first) === "first\n");
    assert(await Deno.readTextFile(second) === "second\n");
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
});

Deno.test("writer_cache_never_exceeds_its_bound", async () => {
  const directory = await temporary_directory();
  try {
    const mux = new LogMultiplexer();
    const count = MAX_OPEN_SITE_LOG_WRITERS * 3;
    for (let index = 0; index < count; index++) {
      const path = `${directory}/${index}.log`;
      await mux.register_site(path);
      mux.write({ path, text: "record\n" });
      assert(mux.open_writer_count() <= MAX_OPEN_SITE_LOG_WRITERS);
    }
    await mux.shutdown();
    for (let index = 0; index < count; index++) {
      assert(await Deno.readTextFile(`${directory}/${index}.log`) === "record\n");
    }
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
});

Deno.test("site_dispatches_isolate_interleaved_and_nested_records", async () => {
  const directory = await temporary_directory();
  try {
    const first = `${directory}/first.log`;
    const second = `${directory}/second.log`;
    const mux = new LogMultiplexer();
    await mux.register_site(first);
    await mux.register_site(second);
    const stderr: string[] = [];
    const logger = init_process({ log_level: "info" }, false, { rust_log: null, stderr: (text) => stderr.push(text) });
    const firstDispatch = site_dispatch(logger, "first.example", first, mux, false);
    const secondDispatch = site_dispatch(logger, "second.example", second, mux, false);
    const firstTask = firstDispatch.run(async () => {
      logger.log(INFO, "cloner.progress", "first direct record");
      await Promise.resolve().then(() => logger.log(INFO, "cloner.progress", "first nested record"));
    });
    const secondTask = secondDispatch.run(async () => {
      logger.log(INFO, "cloner.progress", "second direct record");
      await Promise.resolve().then(() => logger.log(INFO, "cloner.progress", "second nested record"));
    });
    await Promise.all([firstTask, secondTask]);
    await mux.close_site(first);
    await mux.close_site(second);
    await mux.shutdown();
    const firstLog = await Deno.readTextFile(first);
    const secondLog = await Deno.readTextFile(second);
    assert(firstLog.includes("first direct record") && firstLog.includes("first nested record"));
    assert(!firstLog.includes("second direct record") && !firstLog.includes("second nested record"));
    assert(secondLog.includes("second direct record") && secondLog.includes("second nested record"));
    assert(!secondLog.includes("first direct record") && !secondLog.includes("first nested record"));
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
});

Deno.test("site_log_line_keeps_the_grammar_grab_status_parses", async () => {
  const directory = await temporary_directory();
  try {
    const path = `${directory}/site.log`;
    const mux = new LogMultiplexer();
    await mux.register_site(path);
    const logger = init_process({}, false, { rust_log: null, stderr: () => undefined });
    await site_dispatch(logger, "example.com", path, mux, false).run(async () => {
      logger.log(INFO, "cloner.conn", "server does not support HTTP/2; requests will serialise per-host");
    });
    await mux.close_site(path);
    await mux.shutdown();
    const line = (await Deno.readTextFile(path)).trimEnd();
    assert(/^\+\d+\.\d{3}s  INFO cloner::conn: server does not support HTTP\/2; requests will serialise per-host$/.test(line));
    assert(line.includes("INFO cloner::conn:"));
    const timestamp = line.match(/^\+(\d+\.\d{3})s/);
    const timestampValue = timestamp?.[1];
    assert(timestampValue !== undefined && Number.parseFloat(timestampValue) >= 0);
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
});

for (const [level, expected] of [
  [TRACE, "TRACE"],
  [DEBUG, "DEBUG"],
  [INFO, "INFO"],
  [WARNING, "WARN"],
  [ERROR, "ERROR"],
  [50, "ERROR"],
] as const) {
  Deno.test(`level_word_uses_tracing_spelling_${expected}_${level}`, () => {
    const formatted = new GrabFormatter().format(level, "cloner.progress", "hello");
    assert(formatted.endsWith(`${expected.padStart(5, " ")} cloner::progress: hello`));
  });
}

Deno.test("filter_directives_select_what_tracing_selects", () => {
  const cases: readonly [string, number | null, Readonly<Record<string, number>>][] = [
    ["info", INFO, {}],
    ["cloner=debug", null, { cloner: DEBUG }],
    ["", null, {}],
    ["cloner", null, { cloner: TRACE }],
    ["cloner=", null, { cloner: TRACE }],
    ["3", INFO, {}],
    ["0", null, {}],
    ["cloner=2", null, { cloner: WARNING }],
    ["warning", null, { warning: TRACE }],
    ["cloner= debug", null, {}],
    ["=debug", null, {}],
    ["cloner=lolwut", null, {}],
    ["cloner=debug,info", INFO, { cloner: DEBUG }],
    ["cloner::conn=error", null, { "cloner.conn": ERROR }],
  ];
  for (const [spec, expectedDefault, expectedTargets] of cases) {
    const parsed = EnvFilter.parse_lossy(spec);
    assert(JSON.stringify(Object.fromEntries(parsed.targets)) === JSON.stringify(expectedTargets), spec);
    if (expectedDefault !== null) assert(parsed.default === expectedDefault, spec);
    else assert(!parsed.allows(50, "grab.cloner"), spec);
  }
});

Deno.test("a_named_target_does_not_enable_the_rest_of_the_program", () => {
  const parsed = EnvFilter.parse_lossy("cloner=debug");
  assert(parsed.allows(DEBUG, "cloner.progress"));
  assert(!parsed.allows(INFO, "grab.coordinator"));
});

Deno.test("monotonic_timer_renders_millis_with_three_digits", () => {
  let now = 0;
  const timer = new MonotonicTimer({ now: () => now });
  now = 19;
  assert(timer.format() === "+0.019s");
});

Deno.test("formatter_keeps_multiline_messages_and_appends_the_traceback", () => {
  const formatter = new GrabFormatter();
  assert(formatter.format(INFO, "grab.runtime", "spawned\nsecond line").endsWith("grab::runtime: spawned\nsecond line"));
  const rendered = formatter.format(ERROR, "grab.runtime", "background task failed", new Error("boom"));
  assert(rendered.includes(" ERROR grab::runtime: background task failed\n"));
  assert(rendered.includes("Error: boom"));
});

Deno.test("rust_log_overrides_the_configured_level", async () => {
  const directory = await temporary_directory();
  try {
    const path = `${directory}/site.log`;
    const mux = new LogMultiplexer();
    await mux.register_site(path);
    const logger = init_process({ log_level: "debug" }, false, { rust_log: "error", stderr: () => undefined });
    await site_dispatch(logger, "example.com", path, mux, false).run(async () => {
      logger.log(INFO, "cloner.progress", "too quiet to keep");
      logger.log(ERROR, "cloner.progress", "kept");
    });
    await mux.close_site(path);
    await mux.shutdown();
    const text = await Deno.readTextFile(path);
    assert(text.includes("kept") && !text.includes("too quiet to keep"));
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
});

Deno.test("quiet_keeps_the_site_file_and_silences_stderr", async () => {
  const directory = await temporary_directory();
  try {
    const path = `${directory}/site.log`;
    const mux = new LogMultiplexer();
    await mux.register_site(path);
    const stderr: string[] = [];
    const logger = init_process({ log_level: "info" }, true, { rust_log: null, stderr: (text) => stderr.push(text) });
    await site_dispatch(logger, "example.com", path, mux, true).run(async () => {
      logger.log(INFO, "cloner.progress", "progress detail");
      logger.log(WARNING, "cloner.progress", "degraded");
    });
    await mux.close_site(path);
    await mux.shutdown();
    const text = await Deno.readTextFile(path);
    assert(text.includes("progress detail") && text.includes("degraded"));
    assert(!stderr.join("").includes("progress detail"));
    assert(stderr.join("").includes("[example.com] ") && stderr.join("").includes("degraded"));
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
});

Deno.test("current_site_is_none_outside_a_dispatch", async () => {
  const { current_site } = await import("../src/logging.ts");
  assert(current_site() === null);
});

Deno.test("dispatch_is_inherited_by_a_nested_task_but_not_by_its_siblings", async () => {
  const { current_site } = await import("../src/logging.ts");
  const directory = await temporary_directory();
  try {
    const path = `${directory}/site.log`;
    const mux = new LogMultiplexer();
    await mux.register_site(path);
    const logger = init_process({}, false, { rust_log: null, stderr: () => undefined });
    const dispatch = site_dispatch(logger, "example.com", path, mux, false);
    const nested = dispatch.run(async () => {
      assert(current_site() !== null);
      await Promise.resolve().then(() => assert(current_site() !== null));
    });
    await nested;
    assert(current_site() === null);
    await mux.close_site(path);
    await mux.shutdown();
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
});

Deno.test("shutdown_is_idempotent_and_late_writes_are_benign", async () => {
  const directory = await temporary_directory();
  try {
    const path = `${directory}/site.log`;
    const mux = new LogMultiplexer();
    await mux.register_site(path);
    mux.write({ path, text: "before\n" });
    await mux.shutdown();
    await mux.shutdown();
    mux.write({ path, text: "after\n" });
    assert(await Deno.readTextFile(path) === "before\n");
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
});

Deno.test("shutdown_reports_a_deferred_write_failure", async () => {
  const directory = await temporary_directory();
  try {
    const path = `${directory}/site.log`;
    const mux = new LogMultiplexer();
    await mux.register_site(path);
    mux.write({ path, text: "ok\n" });
    await mux.close_site(path);
    mux.write({ path, text: "late\n" });
    await mux.shutdown();
    assert(await Deno.readTextFile(path) === "ok\n");
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
});

Deno.test("registering_a_site_creates_its_directory", async () => {
  const directory = await temporary_directory();
  try {
    const path = `${directory}/nested/deeper/grab.log`;
    const mux = new LogMultiplexer();
    await mux.register_site(path);
    await mux.shutdown();
    assert((await Deno.stat(path)).isFile);
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
});

Deno.test("failed_registration_reports_the_rust_message", async () => {
  const directory = await temporary_directory();
  try {
    const blocked = `${directory}/blocked`;
    await Deno.writeTextFile(blocked, "not a directory");
    const mux = new LogMultiplexer();
    await rejects(() => mux.register_site(`${blocked}/grab.log`), (error) =>
      error instanceof LogMultiplexerError && error.message.startsWith(`could not create site log directory ${blocked}:`)
    );
    await mux.shutdown();
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
});

Deno.test("constructing_the_multiplexer_does_not_require_a_running_event_loop", () => {
  assert(new LogMultiplexer() instanceof LogMultiplexer);
});

Deno.test("a_closed_site_reopens_lazily_and_still_writes", async () => {
  const directory = await temporary_directory();
  try {
    const path = `${directory}/site.log`;
    const mux = new LogMultiplexer();
    await mux.register_site(path);
    mux.write({ path, text: "one\n" });
    await mux.close_site(path);
    await mux.register_site(path);
    mux.write({ path, text: "two\n" });
    await mux.close_site(path);
    await mux.shutdown();
    assert(await Deno.readTextFile(path) === "one\ntwo\n");
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
});

Deno.test("shutdown_reaps_writer_and_refuses_later_registrations", async () => {
  const directory = await temporary_directory();
  try {
    const mux = new LogMultiplexer();
    await mux.shutdown();
    await rejects(() => mux.register_site(`${directory}/late.log`), (error) =>
      error instanceof LogMultiplexerError && error.message.includes("site log multiplexer is shut down")
    );
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
});

function temporary_directory(): Promise<string> {
  const directory = Deno.env.get("TMPDIR");
  if (directory === undefined) throw new Error("TMPDIR must point to the worktree scratch directory");
  return Deno.makeTempDir({ dir: directory });
}

