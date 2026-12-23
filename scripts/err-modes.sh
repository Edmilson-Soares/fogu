#!/bin/sh
# The same failure in every way of running: each `err_*` program of tests/m1 to m5 and tests/std runs as
# `jit -O0`, `jit -O2`, `build run -O0` and `build run -O2`, each with FOGU_CORES=1 and FOGU_CORES=4, and the
# eight runs must agree on the exit code, on what goes to stderr (every byte) and on what goes to stdout.
#
# usage: FOGU=/path/to/fogu scripts/err-modes.sh            every suite
#        FOGU=/path/to/fogu scripts/err-modes.sh m3         one suite: m1 m2 m3 m4 m5 std
#        FOGU=/path/to/fogu scripts/err-modes.sh m1 std     several
#        FOGU=/path/to/fogu scripts/err-modes.sh tests/m4/err_stack.fg    one program
#
# One line per program:
#   OK       the eight runs are equal, the exit code is 1 and stderr has the text of the `.msg`, if there is one
#   DIFF     the runs are not equal: each different result is shown with the runs that gave it
#   WRONG    the runs are equal, but the exit code is not 1 or the text of the `.msg` is missing
#   TIMEOUT  a run did not end in FOGU_ERR_LIMIT seconds (60): not a pass, and not a difference either
# The exit code is 0 only if every line is OK. Nothing is taken out of the outputs before they are compared, and
# no program is left out: one whose result depends on the moment shows as DIFF (docs/VALIDATION.md lists them).
set -u
fogu=${FOGU:-}
[ -n "$fogu" ] || { echo "err-modes: set FOGU to the fogu executable to test" >&2; exit 2; }
case $fogu in /*|?:*) ;; *) fogu=$(pwd)/$fogu ;; esac
[ -x "$fogu" ] || { echo "err-modes: $fogu is not an executable" >&2; exit 2; }
root=$(cd "$(dirname "$0")/.." && pwd)
limit=${FOGU_ERR_LIMIT:-60}
unset FOGU_MEMCHECK # it would add its own lines to stderr

# `limited cmd...` runs it and gives 124 if it had to be stopped; with perl, what it started is stopped too
if command -v timeout >/dev/null 2>&1; then
  limited() { timeout "$limit" "$@"; }
elif command -v perl >/dev/null 2>&1; then
  limited() {
    perl -e '
      my $limit = shift;
      my $pid = fork;
      if (!$pid) { setpgrp(0, 0); exec @ARGV; exit 127 }
      $SIG{ALRM} = sub { kill "TERM", -$pid; sleep 1; kill "KILL", -$pid; waitpid $pid, 0; exit 124 };
      alarm $limit;
      waitpid $pid, 0;
      exit($? & 127 ? 128 + ($? & 127) : $? >> 8);
    ' "$limit" "$@"
  }
else
  echo "err-modes: neither timeout nor perl: a program that does not end stops this script" >&2
  limited() { "$@"; }
fi

# the programs: tests/<suite>/err_*.fg, and in m5 each folder err_* with its main.fg
programs() {
  for f in "$root/tests/$1"/err_*.fg "$root/tests/$1"/err_*/main.fg; do
    [ -f "$f" ] && echo "$f"
  done
}
[ $# -gt 0 ] || set -- m1 m2 m3 m4 m5 std
list=$(mktemp)
for a in "$@"; do
  case $a in
    *.fg) [ -f "$a" ] || { echo "err-modes: no file $a" >&2; exit 2; }
          case $a in /*|?:*) echo "$a" ;; *) echo "$(pwd)/$a" ;; esac ;;
    *) [ -d "$root/tests/$a" ] || { echo "err-modes: no suite tests/$a" >&2; exit 2; }
       [ -n "$(programs "$a")" ] || echo "err-modes: tests/$a has no err_* program" >&2
       programs "$a" ;;
  esac
done > "$list"

tmp=$(mktemp -d)
trap 'rm -rf "$tmp" "$list"' EXIT
echo "err-modes: $("$fogu" --version 2>&1 | head -1) ($fogu), limit ${limit}s"

runs="jit:-O0:1 jit:-O2:1 build:run:-O0:1 build:run:-O2:1 jit:-O0:4 jit:-O2:4 build:run:-O0:4 build:run:-O2:4"
label() { echo "$1" | sed 's/:\([0-9]*\)$/@\1/; s/:/ /g'; } # jit:-O0:4 -> "jit -O0@4"
first_line() { head -1 "$1" | cut -c1-120; }

total=0 ok=0 diff=0 only_stdout=0 wrong=0 timeout=0
while IFS= read -r f; do
  name=${f#"$root"/tests/}
  name=${name%.fg}
  case $name in */main) name=${name%/main} ;; esac
  msg=${f%.fg}.msg
  total=$((total + 1))
  rm -rf "$tmp"/r.*
  slow=
  for r in $runs; do
    cores=${r##*:}
    mode=$(echo "${r%:*}" | tr : ' ')
    FOGU_CORES=$cores
    export FOGU_CORES # not before `limited`: what a shell does with a variable before a function is not the same in all
    # shellcheck disable=SC2086
    limited "$fogu" $mode "$f" </dev/null >"$tmp/r.$r.out" 2>"$tmp/r.$r.err"
    code=$?
    echo "$code" > "$tmp/r.$r.code"
    [ "$code" != 124 ] || slow="$slow [$(label "$r")]"
  done
  if [ -n "$slow" ]; then
    echo "TIMEOUT $name: no end after ${limit}s in$slow"
    timeout=$((timeout + 1))
    continue
  fi
  # the runs in groups of equal results: `groups` has the first run of each
  groups=
  for r in $runs; do
    found=
    for g in $groups; do
      if cmp -s "$tmp/r.$r.code" "$tmp/r.$g.code" && cmp -s "$tmp/r.$r.err" "$tmp/r.$g.err" && cmp -s "$tmp/r.$r.out" "$tmp/r.$g.out"; then
        found=$g
        break
      fi
    done
    if [ -z "$found" ]; then
      groups="$groups $r"
      found=$r
    fi
    printf '[%s] ' "$(label "$r")" >> "$tmp/r.$found.members"
  done
  set -- $groups
  one=$1
  if [ $# -gt 1 ]; then
    what=
    for part in code err out; do
      for g in $groups; do
        cmp -s "$tmp/r.$g.$part" "$tmp/r.$one.$part" || { what="$what $part"; break; }
      done
    done
    echo "DIFF $name: $# different results; they differ in:$(echo "$what" | sed 's/code/exit-code/; s/err/stderr/; s/out/stdout/')"
    for g in $groups; do
      echo "    exit $(cat "$tmp/r.$g.code"), stderr $(wc -l < "$tmp/r.$g.err" | tr -d ' ') lines \"$(first_line "$tmp/r.$g.err")\", stdout $(wc -l < "$tmp/r.$g.out" | tr -d ' ') lines: $(cat "$tmp/r.$g.members")"
    done
    diff=$((diff + 1))
    [ "$what" != " out" ] || only_stdout=$((only_stdout + 1))
    continue
  fi
  code=$(cat "$tmp/r.$one.code")
  problem=
  [ "$code" = 1 ] || problem="exit code $code, and not 1"
  if [ -f "$msg" ] && ! grep -qF -- "$(cat "$msg")" "$tmp/r.$one.err"; then
    problem="${problem:+$problem; }stderr has not the text of $(basename "$msg")"
  fi
  if [ -n "$problem" ]; then
    echo "WRONG $name: $problem (the same in the 8 runs): \"$(first_line "$tmp/r.$one.err")\""
    wrong=$((wrong + 1))
  else
    echo "OK $name: exit 1, \"$(first_line "$tmp/r.$one.err")\""
    ok=$((ok + 1))
  fi
done < "$list"

echo "err-modes: $total programs x 8 runs: ok=$ok diff=$diff (exit code or stderr: $((diff - only_stdout)), stdout only: $only_stdout) wrong=$wrong timeout=$timeout"
[ "$ok" = "$total" ]
