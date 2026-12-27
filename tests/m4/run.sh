#!/bin/sh
# M4 tests: like those of M2 (JIT, native, no leaks; `cerr_*` refused).
dir=$(cd "$(dirname "$0")" && pwd)
fogu=${FOGU:-$dir/../../target/release/fogu}
fail=0
tmp=$(mktemp -d)
for f in "$dir"/*.fg; do
  name=$(basename "$f" .fg)
  case $name in
    cerr_*)
      $fogu jit "$f" >"$tmp/out" 2>"$tmp/err"; got=$?
      if [ $got != 1 ] || ! grep -qF -- "$(cat "${f%.fg}.msg")" "$tmp/err"; then
        echo "FAIL $name: exit $got"; head -5 "$tmp/err"; fail=1
      fi ;;
    err_*)
      # `.msg`: text on stderr; `.has`: line that stdout must have
      for mode in jit "build run -O2"; do
        $fogu $mode "$f" >"$tmp/out" 2>"$tmp/err"; got=$?
        [ $got = 1 ] || { echo "FAIL $name ($mode): exit $got"; head -5 "$tmp/err"; fail=1; }
        if [ -f "${f%.fg}.msg" ] && ! grep -qxF -- "$(cat "${f%.fg}.msg")" "$tmp/err"; then
          echo "FAIL $name ($mode): message"; head -5 "$tmp/err"; fail=1
        fi
        if [ -f "${f%.fg}.has" ] && ! grep -qxF -- "$(cat "${f%.fg}.has")" "$tmp/out"; then
          echo "FAIL $name ($mode): missing output"; fail=1
        fi
      done ;;
    *)
      for mode in "jit -O0" "jit -O2" "build run -O0" "build run -O2" "build run --gvn --sccp -O2" "build run --no-opt -O0"; do
        FOGU_MEMCHECK=1 $fogu $mode "$f" >"$tmp/out" 2>"$tmp/err"; got=$?
        if [ $got != 0 ] || ! cmp -s "$tmp/out" "${f%.fg}.out" || ! grep -qx "fogu: 0 strings live" "$tmp/err"; then
          echo "FAIL $name ($mode): exit $got"; diff "${f%.fg}.out" "$tmp/out" | head -10; head -5 "$tmp/err"; fail=1
        fi
        # `.err`: the errors of the tasks that nobody received, in any order
        if [ -f "${f%.fg}.err" ] && ! grep '^error in task' "$tmp/err" | sed 's#at .*/#at #' | sort | cmp -s - "${f%.fg}.err"; then
          echo "FAIL $name ($mode): errors of tasks"; head -10 "$tmp/err"; fail=1
        fi
      done ;;
  esac
  echo "done $name"
done
# the same with several cores, many times: what could go wrong depends on the moment
for name in cores deep_cores results results_cores; do
  $fogu build "$dir/$name.fg" -o "$tmp/$name" >/dev/null || fail=1
  for n in 2 3 4 8 32; do
    for i in 1 2 3 4 5 6; do
      FOGU_CORES=$n FOGU_MEMCHECK=1 "$tmp/$name" >"$tmp/out" 2>"$tmp/err"; got=$?
      if [ $got != 0 ] || ! cmp -s "$tmp/out" "$dir/$name.out" || ! grep -qx "fogu: 0 strings live" "$tmp/err"; then
        echo "FAIL $name (FOGU_CORES=$n): exit $got"; diff "$dir/$name.out" "$tmp/out" | head -10; head -5 "$tmp/err"; fail=1
      fi
      # `.count`: how many errors of tasks nobody received: none is lost, and none comes twice
      if [ -f "$dir/$name.count" ] && [ "$(grep -c '^error in task' "$tmp/err")" != "$(cat "$dir/$name.count")" ]; then
        echo "FAIL $name (FOGU_CORES=$n): $(grep -c '^error in task' "$tmp/err") errors of tasks"; fail=1
      fi
    done
  done
done
for i in 1 2 3 4 5; do
  FOGU_CORES=4 $fogu jit "$dir/shared.fg" >"$tmp/out" 2>"$tmp/err"; got=$?
  if [ $got != 0 ] || grep -qvxE "fogu: (0 strings live|reclaimed [0-9]+ values of [0-9]+ discarded tasks)" "$tmp/err" || ! cmp -s "$tmp/out" "$dir/shared.out"; then
    echo "FAIL shared (FOGU_CORES=4): exit $got"; diff "$dir/shared.out" "$tmp/out" | head -5; head -5 "$tmp/err"; fail=1
  fi
done
for name in err_deadlock err_deadlock_tasks err_deadlock_results err_send_closed err_select_closed err_close_blocked; do
  FOGU_CORES=4 $fogu jit "$dir/$name.fg" >"$tmp/out" 2>"$tmp/err"; got=$?
  if [ $got != 1 ] || ! grep -qxF -- "$(cat "$dir/$name.msg")" "$tmp/err"; then
    echo "FAIL $name (FOGU_CORES=4): exit $got"; head -5 "$tmp/err"; fail=1
  fi
done
echo "done cores"
rm -rf "$tmp"
exit $fail
