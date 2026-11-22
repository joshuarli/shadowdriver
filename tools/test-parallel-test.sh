#!/bin/sh
set -eu

mkdir -p .work/tmp
scratch=$(mktemp -d "$PWD/.work/tmp/test-runner.XXXXXX")
first_pid=
cleanup() {
  if [ -n "$first_pid" ]; then
    touch "$scratch/release-first"
    wait "$first_pid" || :
  fi
  rm -rf -- "$scratch"
}
trap cleanup EXIT
mkdir -p "$scratch/tools"
cp tools/test-parallel.sh "$scratch/tools/"
runner=$scratch/tools/test-parallel.sh

cat > "$scratch/fixture-make" <<'STUB'
#!/bin/sh
case "$FIXTURE_RUN:$3" in
  first:rust-test) exit 37 ;;
  first:test-node)
    attempt=0
    while [ "$attempt" -lt 200 ]; do
      attempt=$((attempt + 1))
      [ ! -e "$FIXTURE_BARRIER" ] || exit 0
      sleep 0.05
    done
    exit 38 ;;
esac
STUB
chmod +x "$scratch/fixture-make"
export MAKE="$scratch/fixture-make"
export FIXTURE_BARRIER="$scratch/release-first"
FIXTURE_RUN=first sh "$runner" > "$scratch/first.log" 2>&1 &
first_pid=$!

observed_result() {
  for result in "$scratch/.work/tmp"/test.*/test-rust.result "$scratch/.work/tmp/test-rust.result"; do
    if [ -s "$result" ]; then return 0; fi
  done
  return 1
}
attempt=0
while [ "$attempt" -lt 200 ]; do
  attempt=$((attempt + 1))
  if observed_result; then break; fi
  sleep 0.05
done
if ! observed_result; then
  printf '%s\n' 'the first invocation did not record its Rust result' >&2
  exit 1
fi

FIXTURE_RUN=second sh "$runner" > "$scratch/second.log" 2>&1
touch "$FIXTURE_BARRIER"
status=0
wait "$first_pid" || status=$?
first_pid=
case "$status:$(cat "$scratch/first.log")" in
  '1:'*'FAIL rust'*'exit 37'*) ;;
  *) printf '%s\n' 'the first invocation lost its failing Rust result' >&2; cat "$scratch/first.log" >&2; exit 1 ;;
esac
