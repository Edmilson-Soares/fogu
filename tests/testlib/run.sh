#!/bin/sh
# Tests of `fogu:test` and `fogu test`. Each file runs with `fogu test`, which prints `*.expected` (without
# the times) and exits with 0, or 1 for `failures` and `crash/`; the files that pass also run alone, in
# JIT and native, with no leaks, and print `*.out`. With FOGU08 (a `fogu` 0.8.9), the files that 0.8 can
# run (all but `crash/`) give the same results and messages in both.
dir=$(cd "$(dirname "$0")" && pwd)
fogu=${FOGU:-$dir/../../target/release/fogu}
case $fogu in /*) ;; *) fogu=$(pwd)/$fogu ;; esac
fail=0
tmp=$(mktemp -d)
untimed() { sed -e 's/ ([0-9]* ms)$//' -e 's/ \[[0-9]* ms\]$//'; }
# `fogu test args...` in the folder of the suite: exit code and output
check() {
  want=$1; expected=$2; shift 2
  (cd "$dir" && $fogu test "$@") >"$tmp/out" 2>&1; got=$?
  untimed <"$tmp/out" >"$tmp/clean"
  if [ $got != "$want" ] || ! cmp -s "$tmp/clean" "$dir/$expected"; then
    echo "FAIL fogu test $* (exit $got)"; diff "$dir/$expected" "$tmp/clean" | head -20; fail=1
  fi
}
for name in matchers hooks modes only; do
  check 0 "$name.expected" "$name.test.fg"
  for mode in "jit -O0" "jit -O2" "build run -O2" "build run --no-opt -O0"; do
    FOGU_MEMCHECK=1 $fogu $mode "$dir/$name.test.fg" </dev/null >"$tmp/out" 2>"$tmp/err"; got=$?
    if [ $got != 0 ] || ! cmp -s "$tmp/out" "$dir/$name.out" || ! grep -qx "fogu: 0 strings live" "$tmp/err"; then
      echo "FAIL $name ($mode): exit $got"; diff "$dir/$name.out" "$tmp/out" | head -10; head -5 "$tmp/err"; fail=1
    fi
  done
  echo "done $name"
done
check 1 failures.expected failures.test.fg
# alone, the first failure that ends the program ends it
$fogu jit "$dir/failures.test.fg" >"$tmp/out" 2>"$tmp/err"; got=$?
[ $got = 1 ] && grep -qx "error: .*failures.test.fg:5: expected 1 to be 2" "$tmp/err" || { echo "FAIL failures alone: exit $got"; head -3 "$tmp/err"; fail=1; }
echo "done failures"
ms() { perl -MTime::HiRes=time -e 'printf "%d\n", time * 1000'; }
# the programs that crash/functions.test.fg starts (sleep 61 and 62; it writes their pids) end with its
# runs, and so does the run: well before them
export FOGU_TESTLIB_PIDS="$tmp/pids"
left() {
  [ "$(grep -c . "$tmp/pids")" = 2 ] || { echo "FAIL crash/functions.test.fg did not start its programs ($1)"; fail=1; }
  for pid in $(cat "$tmp/pids"); do
    case $(ps -o command= -p "$pid") in "sleep 6"[12]) echo "FAIL a program of crash/functions.test.fg is left ($1)"; kill "$pid"; fail=1 ;; esac
  done
  rm -f "$tmp/pids"
}
# the cleanup of the processes that ended, in order: crash/cleanup.test.fg writes it, and
# crash/interrupted.test.fg the hooks that ran again
export FOGU_TESTLIB_LOG="$tmp/log" FOGU_TESTLIB_HOOKS="$tmp/hooks"
t0=$(ms)
check 1 crash.expected crash --timeout 1s
t1=$(ms)
unset FOGU_TESTLIB_LOG FOGU_TESTLIB_HOOKS
cmp -s "$tmp/log" "$dir/cleanup.log" || { echo "FAIL the cleanup of crash/cleanup.test.fg"; diff "$dir/cleanup.log" "$tmp/log" | head -20; fail=1; }
cmp -s "$tmp/hooks" "$dir/interrupted.log" || { echo "FAIL the hooks of crash/interrupted.test.fg"; diff "$dir/interrupted.log" "$tmp/hooks" | head -20; fail=1; }
[ $((t1 - t0)) -lt 50000 ] || { echo "FAIL crash/ took $((t1 - t0)) ms"; fail=1; }
left fork
# the same with a new `fogu jit` for each process, as on Windows
export FOGU_TEST_NO_FORK=1
check 1 crash.expected crash --timeout 1s
unset FOGU_TEST_NO_FORK
left "a new fogu jit"
unset FOGU_TESTLIB_PIDS
echo "done crash"
# a signal to `fogu test` (Ctrl-C) ends the tests that are running, which are in groups of their own, and
# what they started; if it is killed, they end at their next event
for mode in fork fresh; do for name in "a test" test_function; do for signal in INT TERM; do
  rm -f "$tmp/pids"
  [ $mode = fresh ] && export FOGU_TEST_NO_FORK=1
  FOGU_TESTLIB_PIDS="$tmp/pids" perl -e '$SIG{INT} = "DEFAULT"; exec @ARGV' $fogu test "$dir/once/endless.test.fg" -t "$name" >/dev/null 2>&1 &
  runner=$!
  unset FOGU_TEST_NO_FORK
  n=0; until grep -q "^end" "$tmp/pids" 2>/dev/null || [ $n = 600 ]; do sleep 0.1; n=$((n + 1)); done
  kill -$signal $runner; wait $runner 2>/dev/null
  sleep 0.5
  [ "$(grep -c . "$tmp/pids")" = 3 ] || { echo "FAIL once/endless.test.fg -t '$name' ($mode) did not start"; fail=1; }
  for pid in $(grep -v end "$tmp/pids"); do
    ps -p "$pid" >/dev/null && { echo "FAIL $signal to fogu test left a process of '$name' ($mode)"; kill -9 "$pid"; fail=1; }
  done
done; done; done
echo "done signals"
# a task that ends the process on another core, while the main one waits for answers: it ends, and it is
# blamed, with one core and with four
for cores in 1 4; do
  (cd "$dir" && FOGU_CORES=$cores $fogu test once/cores.test.fg --timeout 5s) >"$tmp/out" 2>&1
  grep -q "^  FAIL  starts a task that overflows later" "$tmp/out" && grep -qx "        error: stack overflow in a task" "$tmp/out" \
    && grep -q "^20000 passed, 1 failed" "$tmp/out" || { echo "FAIL once/cores.test.fg with $cores cores"; grep -v "^  ok" "$tmp/out" | head -8; fail=1; }
done
# answers that nobody read, and then fogu test stopped for a second (once/freeze.sh): the next process waits
# for its own answers, and its output stays with its test
(cd "$dir" && $fogu test once/stale.test.fg) >"$tmp/out" 2>&1
grep -A1 "^  FAIL  writes and fails" "$tmp/out" | grep -qx "        mine" || { echo "FAIL once/stale.test.fg"; cat "$tmp/out"; fail=1; }
# a test that says the pid of another process: fogu test does not end that one
perl -e 'setpgrp(0, 0); exec "sleep", "64"' &
other=$!
sleep 0.2
(cd "$dir" && FOGU_TESTLIB_OTHER=$other $fogu test once/pid.test.fg) >"$tmp/out" 2>&1; got=$?
ps -p $other >/dev/null && [ $got = 0 ] || { echo "FAIL once/pid.test.fg ended another process (exit $got)"; cat "$tmp/out"; fail=1; }
kill $other 2>/dev/null; wait $other 2>/dev/null
(cd "$dir" && $fogu test --help) >"$tmp/out" 2>&1 && grep -q "^usage: fogu test" "$tmp/out" || { echo "FAIL fogu test --help"; fail=1; }
# the file is compiled once for all its processes: twenty that end take less than ten times one `fogu jit`
t0=$(ms); (cd "$dir" && $fogu jit once/many.test.fg) >/dev/null 2>&1; t1=$(ms)
(cd "$dir" && $fogu test once/many.test.fg) >"$tmp/out" 2>&1; got=$?; t2=$(ms)
if [ $got != 1 ] || ! grep -q "^0 passed, 20 failed" "$tmp/out" || [ $((t2 - t1)) -gt $((10 * (t1 - t0))) ]; then
  echo "FAIL once/many.test.fg: exit $got, $((t2 - t1)) ms, and one fogu jit $((t1 - t0)) ms"; tail -3 "$tmp/out"; fail=1
fi
echo "done once"
# -t: the full name, with the groups
check 0 filter.expected hooks.test.fg modes.test.fg -t "group 2 >" --timeout 30
check 0 filter_nested.expected matchers.test.fg hooks.test.fg modes.test.fg only.test.fg -t "outer > inner"
check 2 nothing.expected matchers.test.fg hooks.test.fg -t "no such test"
echo "done filters"
# the same files in Fogu 0.8.9: the results and the messages, without the places
if [ -n "${FOGU08:-}" ]; then
  # 0.8: "  ✓ name (0ms)", "  ✗ name", "  ○ name (skipped)", "    error: message"
  old() { sed -n -e 's/^  ✓ \(.*\) ([0-9]*ms)$/ok \1/p' -e 's/^  ✗ \(.*\)$/FAIL \1/p' -e 's/^  ○ \(.*\) (skipped)$/skip \1/p' -e 's/^    error: /  /p'; }
  # 0.9: "  ok    name", "  FAIL  name", "  skip  name", "  todo  name" (0.8: "name (todo)"), "        error: file:line: message"
  new() { untimed | sed -n -e 's/^  ok    \(.*\)$/ok \1/p' -e 's/^  FAIL  \(.*\)$/FAIL \1/p' -e 's/^  skip  \(.*\)$/skip \1/p' -e 's/^  todo  \(.*\)$/skip \1 (todo)/p' \
    -e 's/^        error: [^ ]*\.fg:[0-9]*: /  /p' -e 's/^        error: /  /p'; }
  for name in matchers failures hooks modes only; do
    (cd "$dir" && "$FOGU08" test "$name.test.fg") 2>&1 | old >"$tmp/old"
    (cd "$dir" && $fogu test "$name.test.fg") 2>&1 | new >"$tmp/new"
    cmp -s "$tmp/old" "$tmp/new" || { echo "FAIL $name differs from 0.8"; diff "$tmp/old" "$tmp/new" | head -20; fail=1; }
  done
  echo "done 0.8"
fi
rm -rf "$tmp"
exit $fail
