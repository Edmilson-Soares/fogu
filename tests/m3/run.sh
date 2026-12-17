#!/bin/sh
# M3 tests: like those of M2 (JIT, native, no leaks; `cerr_*` refused).
dir=$(cd "$(dirname "$0")" && pwd)
fogu=${FOGU:-$dir/../../target/release/fogu}
fail=0
tmp=$(mktemp -d)
for f in "$dir"/*.fg; do
  name=$(basename "$f" .fg)
  case $name in
    cerr_*)
      # refused when it compiles: `check` runs nothing
      $fogu check "$f" >"$tmp/out" 2>"$tmp/err"; got=$?
      if [ $got != 1 ] || ! grep -qF -- "$(cat "${f%.fg}.msg")" "$tmp/err"; then
        echo "FAIL $name: exit $got"; head -5 "$tmp/err"; fail=1
      fi ;;
    err_*)
      $fogu jit "$f" >"$tmp/out" 2>"$tmp/err"; got=$?
      [ $got = 1 ] || { echo "FAIL $name: exit $got"; head -5 "$tmp/err"; fail=1; } ;;
    *)
      for mode in "jit -O0" "jit -O2" "build run -O0" "build run -O2" "build run --gvn --sccp -O2" "build run --no-opt -O0"; do
        FOGU_MEMCHECK=1 $fogu $mode "$f" >"$tmp/out" 2>"$tmp/err"; got=$?
        if [ $got != 0 ] || ! cmp -s "$tmp/out" "${f%.fg}.out" || ! grep -qx "fogu: 0 strings live" "$tmp/err"; then
          echo "FAIL $name ($mode): exit $got"; diff "${f%.fg}.out" "$tmp/out" | head -10; head -5 "$tmp/err"; fail=1
        fi
      done ;;
  esac
  echo "done $name"
done
rm -rf "$tmp"
exit $fail
