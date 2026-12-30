#!/bin/sh
# M3 tests: like those of M2 (JIT, native, no leaks; `cerr_*` refused; `err_*` exit 1, and print their `.out` and `.msg` if they have them).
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
for f in "$dir"/*.fg; do
  name=$(basename "$f" .fg)
  case $name in
    cerr_*)
      # the message is required
      $fogu jit "$f" >"$tmp/out" 2>"$tmp/err"; got=$?
      { says "${f%.fg}.msg" "$tmp/err"; } 2>/dev/null; said=$?
      if blank "${f%.fg}.msg"; then
        echo "FAIL $name: no message in ${name}.msg"; fail=1
      elif [ $said = 2 ]; then
        echo "FAIL $name: a blank line inside ${name}.msg"; fail=1
      elif [ $got != 1 ] || [ $said != 0 ]; then
        echo "FAIL $name: exit $got"; head -5 "$tmp/err"; fail=1
      fi ;;
    err_*)
      # exit 1; and, when they exist, what it printed before (`.out`) and the message (`.msg`)
      $fogu jit "$f" >"$tmp/out" 2>"$tmp/err"; got=$?
      said=0; [ -f "${f%.fg}.msg" ] && { says "${f%.fg}.msg" "$tmp/err"; said=$?; }
      if [ -f "${f%.fg}.msg" ] && blank "${f%.fg}.msg"; then
        echo "FAIL $name: ${name}.msg is empty"; fail=1
      elif [ $said = 2 ]; then
        echo "FAIL $name: a blank line inside ${name}.msg"; fail=1
      elif [ $got != 1 ] || { [ -f "${f%.fg}.out" ] && ! cmp -s "$tmp/out" "${f%.fg}.out"; } \
        || [ $said != 0 ]; then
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
# loops made at random, with and without optimization
if command -v python3 >/dev/null; then
  python3 "$dir/loops.py" --fogu "$fogu" --count 100 --jobs 4 >"$tmp/out" 2>&1 || { echo "FAIL loops"; tail -80 "$tmp/out"; fail=1; }
  echo "done loops: $(tail -1 "$tmp/out")"
fi
rm -rf "$tmp"
exit $fail
