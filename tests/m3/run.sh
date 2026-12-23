#!/bin/sh
# M3 tests: like those of M2 (JIT, native, no leaks; `cerr_*` refused; `err_*` exit 1, and print their `.out` and `.msg` if they have them).
dir=$(cd "$(dirname "$0")" && pwd)
fogu=${FOGU:-$dir/../../target/release/fogu}
fail=0
tmp=$(mktemp -d)
# a file that is missing, empty or only blanks: as a message it would match any error
blank() { [ -z "$( { tr -d '[:space:]' < "$1"; } 2>/dev/null)" ]; }
for f in "$dir"/*.fg; do
  name=$(basename "$f" .fg)
  case $name in
    cerr_*)
      # the message is required
      $fogu jit "$f" >"$tmp/out" 2>"$tmp/err"; got=$?
      if blank "${f%.fg}.msg"; then
        echo "FAIL $name: no message in ${name}.msg"; fail=1
      elif [ $got != 1 ] || ! grep -qF -- "$(cat "${f%.fg}.msg")" "$tmp/err"; then
        echo "FAIL $name: exit $got"; head -5 "$tmp/err"; fail=1
      fi ;;
    err_*)
      # exit 1; and, when they exist, what it printed before (`.out`) and the message (`.msg`)
      $fogu jit "$f" >"$tmp/out" 2>"$tmp/err"; got=$?
      if [ -f "${f%.fg}.msg" ] && blank "${f%.fg}.msg"; then
        echo "FAIL $name: ${name}.msg is empty"; fail=1
      elif [ $got != 1 ] || { [ -f "${f%.fg}.out" ] && ! cmp -s "$tmp/out" "${f%.fg}.out"; } \
        || { [ -f "${f%.fg}.msg" ] && ! grep -qF -- "$(cat "${f%.fg}.msg")" "$tmp/err"; }; then
        echo "FAIL $name: exit $got"; head -5 "$tmp/out" "$tmp/err"; fail=1
      fi ;;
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
