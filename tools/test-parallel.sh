#!/bin/sh
# Run the `make test` suites in parallel without interleaving their output.
#
# Lanes:
#   rust  `make rust-test`  (cargo workspace tests + codegen check)
#   py    `make py-test`    (Python SDK maturin develop + pytest, plus Python
#                            grab and ig suites)
#   node  `make test-node`  (ts, grab-ts, ig-ts checks, kept sequential:
#                            grab-ts and ig-ts rebuild the shared ts/dist, so
#                            running them side by side races concurrent tsc emits)
#
# Each lane streams to .work/tmp/test-<lane>.log. While lanes run, the
# terminal shows only this script's own lines. Afterwards, failing lanes
# print their full log sequentially, followed by a PASS/FAIL summary. The
# exit status is nonzero when any lane fails.
#
# A log-file fan-out is used instead of `make -j --output-sync` because the
# stock macOS make (3.81) predates --output-sync, and per-lane logs remain
# available for inspection after the run.
set -u

ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
LOG_DIR="$ROOT/.work/tmp"
MAKE_BIN=${MAKE:-make}

mkdir -p "$LOG_DIR"

lane() {
  name=$1
  shift
  log="$LOG_DIR/test-$name.log"
  result="$LOG_DIR/test-$name.result"
  rm -f "$log" "$result"
  start=$(date +%s)
  "$@" >"$log" 2>&1
  code=$?
  printf '%s %s\n' "$code" "$(( $(date +%s) - start ))" >"$result"
}

printf 'test lanes running in parallel: rust py node\n'
printf 'lane logs: .work/tmp/test-<lane>.log\n'

lane rust "$MAKE_BIN" -C "$ROOT" rust-test &
lane py "$MAKE_BIN" -C "$ROOT" py-test &
lane node "$MAKE_BIN" -C "$ROOT" test-node &
wait

fail=0
for name in rust py node; do
  result="$LOG_DIR/test-$name.result"
  if [ ! -f "$result" ]; then
    printf 'FAIL %s (no result recorded)\n' "$name"
    fail=1
    continue
  fi
  code=$(cut -d ' ' -f 1 <"$result")
  duration=$(cut -d ' ' -f 2 <"$result")
  if [ "$code" -eq 0 ]; then
    printf 'PASS %s (%ss)\n' "$name" "$duration"
  else
    printf 'FAIL %s (%ss, exit %s): see .work/tmp/test-%s.log\n' "$name" "$duration" "$code" "$name"
    fail=1
  fi
done

for name in rust py node; do
  result="$LOG_DIR/test-$name.result"
  code=1
  if [ -f "$result" ]; then
    code=$(cut -d ' ' -f 1 <"$result")
  fi
  if [ "$code" -ne 0 ]; then
    printf '\n===== test-%s.log =====\n' "$name"
    if [ -f "$LOG_DIR/test-$name.log" ]; then
      cat "$LOG_DIR/test-$name.log"
    else
      printf '(no log file)\n'
    fi
  fi
done

exit "$fail"
