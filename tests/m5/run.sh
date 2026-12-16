#!/bin/sh
# M5 tests (modules and `main`): each folder is a program with `main.fg`. JIT and native, no leaks;
# `cerr_*` are refused with the message in `main.msg`; `err_*` exit with 1 and print it.
dir=$(cd "$(dirname "$0")" && pwd)
fogu=${FOGU:-$dir/../../target/release/fogu}
fail=0
tmp=$(mktemp -d)
for d in "$dir"/*/; do
  d=${d%/}
  name=$(basename "$d")
  case $name in
    cerr_*)
      $fogu jit "$d/main.fg" >"$tmp/out" 2>"$tmp/err"; got=$?
      if [ $got != 1 ] || ! grep -qF -- "$(cat "$d/main.msg")" "$tmp/err"; then
        echo "FAIL $name: exit $got"; head -5 "$tmp/err"; fail=1
      fi ;;
    err_*)
      for mode in "jit -O0" "build run -O2"; do
        $fogu $mode "$d/main.fg" >"$tmp/out" 2>"$tmp/err"; got=$?
        if [ $got != 1 ] || ! cmp -s "$tmp/out" "$d/main.out" || ! grep -qF -- "$(cat "$d/main.msg")" "$tmp/err"; then
          echo "FAIL $name ($mode): exit $got"; head -5 "$tmp/out" "$tmp/err"; fail=1
        fi
      done ;;
    *)
      for mode in "jit -O0" "jit -O2" "build run -O0" "build run -O2" "build run --gvn --sccp -O2" "build run --no-opt -O0"; do
        FOGU_MEMCHECK=1 $fogu $mode "$d/main.fg" >"$tmp/out" 2>"$tmp/err"; got=$?
        if [ $got != 0 ] || ! cmp -s "$tmp/out" "$d/main.out" || ! grep -qx "fogu: 0 strings live" "$tmp/err"; then
          echo "FAIL $name ($mode): exit $got"; diff "$d/main.out" "$tmp/out" | head -10; head -5 "$tmp/err"; fail=1
        fi
      done ;;
  esac
  echo "done $name"
done
rm -rf "$tmp"
exit $fail
