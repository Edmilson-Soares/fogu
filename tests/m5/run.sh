#!/bin/sh
# M5 tests (modules and `main`): each folder is a program with `main.fg`. JIT and native, no leaks;
# `cerr_*` are refused with the message in `main.msg`; `err_*` exit with 1 and print it. Every line of a
# `main.msg` must be in the errors; a missing, empty or blank `main.msg`, or a blank line inside it, fails.
dir=$(cd "$(dirname "$0")" && pwd)
fogu=${FOGU:-$dir/../../target/release/fogu}
fail=0
tmp=$(mktemp -d)
# a file that is missing, empty or only blanks: as a message it would match any error
blank() { [ -z "$( { tr -d '[:space:]' < "$1"; } 2>/dev/null)" ]; }
# every line of the message `$1` is in the errors `$2`; a blank line inside it is a mistake of the test (2)
says() {
  ok=0
  while IFS= read -r line || [ -n "$line" ]; do
    [ -n "$(printf '%s' "$line" | tr -d '[:space:]')" ] || return 2
    grep -qF -- "$line" "$2" || ok=1
  done < "$1"
  return $ok
}
for d in "$dir"/*/; do
  d=${d%/}
  name=$(basename "$d")
  case $name in
    cerr_*)
      $fogu jit "$d/main.fg" >"$tmp/out" 2>"$tmp/err"; got=$?
      { says "$d/main.msg" "$tmp/err"; } 2>/dev/null; said=$?
      if blank "$d/main.msg"; then
        echo "FAIL $name: no message in main.msg"; fail=1
      elif [ $said = 2 ]; then
        echo "FAIL $name: a blank line inside main.msg"; fail=1
      elif [ $got != 1 ] || [ $said != 0 ]; then
        echo "FAIL $name: exit $got"; head -5 "$tmp/err"; fail=1
      fi ;;
    err_*)
      for mode in "jit -O0" "build run -O2"; do
        $fogu $mode "$d/main.fg" >"$tmp/out" 2>"$tmp/err"; got=$?
        { says "$d/main.msg" "$tmp/err"; } 2>/dev/null; said=$?
        if blank "$d/main.msg"; then
          echo "FAIL $name: no message in main.msg"; fail=1
        elif [ $said = 2 ]; then
          echo "FAIL $name: a blank line inside main.msg"; fail=1
        elif [ $got != 1 ] || ! cmp -s "$tmp/out" "$d/main.out" || [ $said != 0 ]; then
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
