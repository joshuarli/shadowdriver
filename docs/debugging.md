# Debugging hung browser operations

## Find the parked thread

A stall usually appears as a test or blocking API call that never returns.
Blocking I/O on the executor thread starves other ready futures, so first
identify the thread parked in the kernel rather than increasing a timeout.
The runtime's blocking process, DevTools discovery, and WebSocket handshakes
are intended to run through `rt::spawn_blocking`.

On macOS, `sample` is the default tool for inspecting a process you own.
`lldb` and `dtrace` may require host security changes and are not the first
choice for this repository.

## Workflow

Keep diagnostic files under the repository's ignored `.work/` directory. Start
the suspected test in the background, then sample the test process (not Cargo
or Chromium):

```bash
grep -qxF '/.work/' .git/info/exclude || printf '/.work/\n' >> .git/info/exclude
mkdir -p .work/tmp
export TMPDIR="$PWD/.work/tmp"
nohup cargo test --test chromium_persistence -- --ignored --nocapture \
  > .work/tmp/chromium_persistence.log 2>&1 &
echo "launcher pid: $!"
sleep 8
TESTPID=$(pgrep -f 'target/debug/deps/chromium_persistence' | head -1)
sample "$TESTPID" 5 -mayDie -file .work/tmp/shadowdriver-sample.txt
rg -n 'shadowdriver|recvfrom|read|park|semaphore_timedwait|__ps' \
  .work/tmp/shadowdriver-sample.txt | head -60
```

After collecting evidence, stop the test and clean only the managed test
processes and their disposable profiles:

```bash
kill "$TESTPID" 2>/dev/null || true
pkill -f chromium_persistence 2>/dev/null || true
```

Use the cleanup guidance in `docs/testing.md` for leftover managed Chromium
profiles. Do not use broad process-name kills against unrelated browsers.

## Interpretation

- `__recvfrom`, `read`, or `__psynch_cvwait` on the test's main thread can be
  the actual blockage; walk up the stack to the shadowdriver call site.
- `semaphore_timedwait_trap` on a libtest helper thread is normally Cargo's
  test harness waiting for the test and is not itself the bug.
- A timer future not waking is usually evidence that the executor thread is
  blocked elsewhere, not that `rt::sleep` needs a larger duration.
- A synchronous DevTools `/json/version` or WebSocket handshake must not run on
  the executor thread. The implementation keeps those operations in
  `rt::spawn_blocking` and bounds their socket reads.

