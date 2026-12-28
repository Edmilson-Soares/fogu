#!/bin/sh
# Runs the test programs and looks for memory that nobody points to at the end: with `leaks` on macOS and with valgrind
# on Linux. FOGU_MEMCHECK counts only the values of the language, not the blocks of the runtime.
# usage: scripts/leaks.sh [program.fg]...   (without any: those of tests/ that have to end well)
here=$(cd "$(dirname "$0")/.." && pwd)
fogu=${FOGU:-$here/bin/fogu}
case "$(uname -s)" in
  # watch_stacks: the stack of the signals, one for each core, which lasts as long as the program
  Darwin)
    leaks() {
      stacks=$(nm "$1" | sed -n 's/.* _\(.*watch_stacks\)$/\1/p')
      FOGU_MALLOC=system command leaks ${stacks:+"--exclude=$stacks"} --atExit -- "$1"
    } ;;
  Linux)
    command -v valgrind >/dev/null || { echo "leaks: valgrind is not installed"; exit 2; }
    leaks() { FOGU_MALLOC=system valgrind -q --leak-check=full --errors-for-leak-kinds=definite --error-exitcode=1 "$1"; } ;;
  *) echo "leaks: only on macOS and Linux"; exit 2 ;;
esac
[ $# -gt 0 ] || set -- "$here"/tests/m[1-4]/*.fg "$here"/tests/m5/*/main.fg "$here"/tests/any/*.fg "$here"/tests/std/*.fg
tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
n=0; fail=0
for f; do
  case $f in */cerr_*|*/err_*) continue ;; esac
  if ! "$fogu" build -O0 "$f" -o "$tmp/program" >"$tmp/out" 2>&1; then
    echo "FAIL $f: does not compile"; head -5 "$tmp/out"; fail=1; continue
  fi
  # what the tasks that did not end keep is not freed: the program ends
  FOGU_MEMCHECK=1 "$tmp/program" </dev/null 2>&1 | grep -q "discarded tasks" && continue
  n=$((n+1))
  if ! FOGU_MEMCHECK=1 leaks "$tmp/program" </dev/null >"$tmp/out" 2>&1; then
    # a task that only ends in some of the runs: this time it had not
    grep -q "discarded tasks" "$tmp/out" && { n=$((n-1)); continue; }
    echo "FAIL $f"; grep -E "leaks for|ROOT LEAK|lost|by 0x" "$tmp/out" | head -8; fail=1
  fi
done
echo "leaks: $n programs, failures=$fail"
exit $fail
