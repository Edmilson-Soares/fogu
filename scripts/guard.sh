#!/bin/sh
# Runs the test programs where reading or writing freed memory ends them: with Guard Malloc on macOS and with
# valgrind on Linux. FOGU_MEMCHECK only counts the values, and cannot see it.
# usage: scripts/guard.sh [program.fg]...   (without any: those of tests/ that have to end well)
here=$(cd "$(dirname "$0")/.." && pwd)
fogu=${FOGU:-$here/bin/fogu}
case "$(uname -s)" in
  Darwin) guard() { FOGU_MALLOC=system DYLD_INSERT_LIBRARIES=/usr/lib/libgmalloc.dylib "$@"; } ;;
  Linux)
    command -v valgrind >/dev/null || { echo "guard: valgrind is not installed"; exit 2; }
    guard() { FOGU_MALLOC=system valgrind -q --error-exitcode=97 "$@"; } ;;
  *) echo "guard: only on macOS and Linux"; exit 2 ;;
esac
export FOGU_GUARDED=1 # for a test that also has a limit of time
[ $# -gt 0 ] || set -- "$here"/tests/m[1-4]/*.fg "$here"/tests/m5/*/main.fg "$here"/tests/any/*.fg "$here"/tests/std/*.fg
tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
n=0; fail=0
for f; do
  case $f in */cerr_*|*/err_*) continue ;; esac
  head -1 "$f" | grep -q "guard: no" && continue
  n=$((n+1))
  # -O0 keeps every read that the program has
  if ! "$fogu" build -O0 "$f" -o "$tmp/program" >"$tmp/err" 2>&1; then
    echo "FAIL $f: does not compile"; head -5 "$tmp/err"; fail=1; continue
  fi
  guard "$tmp/program" </dev/null >"$tmp/out" 2>"$tmp/err"; got=$?
  if [ $got != 0 ] || { [ -f "${f%.fg}.out" ] && ! cmp -s "$tmp/out" "${f%.fg}.out"; }; then
    echo "FAIL $f: exit $got"; diff "${f%.fg}.out" "$tmp/out" | head -5; grep -v GuardMalloc "$tmp/err" | head -20; fail=1
  fi
done
echo "guard: $n programs, failures=$fail"
exit $fail
