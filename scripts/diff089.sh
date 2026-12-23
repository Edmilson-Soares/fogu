#!/bin/sh
# Differential check against Fogu 0.8.9 (a local tool: CI has no 0.8.9).
#
# For each program NAME.fg in the given folders that has a 0.8.9 twin (o89/NAME.fg, or NAME_089.fg next to
# it), run the twin with 0.8.9 and the program with 0.9. 0.9 must print the same output (and succeed or fail as
# 0.8.9 does), or refuse the program when it compiles (`fogu check` exits 1). Anything else fails.
#
# usage: scripts/diff089.sh [folder...]     FOGU=0.9 binary (default bin/fogu), FOGU89=0.8.9 binary
#                                           (default ~/.fogu/bin/fogu), DIFF089_TIMEOUT=seconds (default 60)
# Prints one line per program: SAME, REFUSED (refused with one of the messages of THE RULE of docs/DYNAMIC.md,
# listed below), ALLOWED (a difference that THE RULE asks for, listed below with its reason), NO089 (0.8.9 cannot
# compile its twin), FAIL (refused for another reason: a gap of the parser or of the checker), or DIFF (and why),
# then a summary; exits 1 if any DIFF or FAIL.
here=$(cd "$(dirname "$0")/.." && pwd)
fogu=${FOGU:-$here/bin/fogu}
fogu89=${FOGU89:-$HOME/.fogu/bin/fogu}
t=${DIFF089_TIMEOUT:-60}
if [ $# -eq 0 ]; then
  wt=$(cd "$here/.." && pwd)
  set -- "$wt/rev6c-tests" "$wt/rev6e-tests" "$wt/rev6f-tests" "$wt/rev6g-tests"
fi
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
run() { perl -e 'alarm shift; exec @ARGV' "$t" "$@"; }
# the arguments that a program needs to do what its twin does (the twin has them written in)
args() {
  case $1 in
    rev6f-tests/gc_xcore) echo 8000 ;;
  esac
}
# the differences that THE RULE asks for: a copy where the program wrote a type
allowed() {
  case $1 in
    rev6e-tests/n02_method_returns_field_push) echo "all() has the written return type list<int>: it returns a copy of the field" ;;
    rev6c-tests/d05_elem_copy) echo "grid: list<list<int>> has a written type: row = grid[0] is a copy, and the copy is read after its change" ;;
    rev6c-tests/d06_map_of_lists_typed) echo "m: map<str, list<int>> has a written type: l = m[\"a\"] is a copy, and the copy is read after its change" ;;
    rev6e-tests/n14_typed_let_alias) echo "let b: list<int> = a has a written type: b is a copy (the review asks for it)" ;;
  esac
}
# the messages with which THE RULE refuses a program (the first line of the error); any other refusal is a FAIL
rule() {
  grep -qE "so this change is lost|is used after it was given to|shares its (list|map) with|whose type was not written|a task cannot get|is used after it was sent to another task|use of moved value '[^']*': |would be copied, but|through a read-only reference|references cannot be returned|changes its parameter|is a copy that is changed|cannot get a part of|is only borrowed here, and an any keeps what it has: write|cannot move out of a variable that functions use" "$1"
}
same=0; refused=0; diff=0; allow=0; no89=0; failed=0
for d in "$@"; do
  for f in "$d"/*.fg; do
    name=$(basename "$f" .fg)
    case $name in *_089) continue ;; esac
    if [ -f "$d/o89/$name.fg" ]; then twin="$d/o89/$name.fg"
    elif [ -f "$d/${name}_089.fg" ]; then twin="$d/${name}_089.fg"
    else continue; fi
    (cd "$(dirname "$twin")" && run "$fogu89" run "$twin" >"$tmp/o89" 2>"$tmp/e89"); s89=$?
    label="$(basename "$d")/$name"
    # a twin that 0.8.9 cannot compile says nothing about 0.9
    if [ $s89 != 0 ] && grep -qE '^error(\[E[0-9]+\])?:' "$tmp/e89" && grep -q -- '-->' "$tmp/e89" && [ ! -s "$tmp/o89" ]; then
      echo "NO089   $label: 0.8.9 cannot compile its twin: $(grep -m1 '^error' "$tmp/e89" | cut -c1-100)"; no89=$((no89 + 1)); continue
    fi
    run "$fogu" check "$f" >"$tmp/o" 2>"$tmp/e"; c=$?
    if [ $c = 1 ]; then
      if grep -m1 '^error' "$tmp/e" > "$tmp/first" && rule "$tmp/first"; then
        echo "REFUSED $label: $(cut -c1-150 "$tmp/first")"; refused=$((refused + 1))
      else
        echo "FAIL    $label: refused, but not by a rule: $(grep -m1 error "$tmp/e" | cut -c1-150)"; failed=$((failed + 1))
      fi
      continue
    elif [ $c != 0 ]; then
      echo "DIFF    $label: fogu check exit $c: $(head -1 "$tmp/e" | cut -c1-120)"; diff=$((diff + 1)); continue
    fi
    # shellcheck disable=SC2046
    (cd "$d" && run "$fogu" run "$f" -- $(args "$label") >"$tmp/o" 2>"$tmp/e"); s=$?
    ok89=$([ $s89 = 0 ] && echo 0 || echo 1); ok=$([ $s = 0 ] && echo 0 || echo 1)
    if [ $ok89 = $ok ] && cmp -s "$tmp/o89" "$tmp/o"; then
      echo "SAME    $label"; same=$((same + 1))
    elif [ $s89 != 0 ] && grep -q 'error\[E' "$tmp/e89"; then
      echo "NO089   $label: 0.8.9 cannot compile its twin: $(grep -m1 'error\[E' "$tmp/e89" | cut -c1-100)"; no89=$((no89 + 1))
    elif [ -n "$(allowed "$label")" ]; then
      echo "ALLOWED $label: $(allowed "$label")"; allow=$((allow + 1))
    else
      echo "DIFF    $label: 0.8.9 exit $s89 [$(head -c 100 "$tmp/o89" | tr '\n' '|')] 0.9 exit $s [$(head -c 100 "$tmp/o" | tr '\n' '|')] $(grep -m1 error "$tmp/e" "$tmp/e89" | cut -c1-120)"
      diff=$((diff + 1))
    fi
  done
done
echo "diff089: $same same, $refused refused, $allow allowed, $no89 not compiled by 0.8.9, $failed failed, $diff different"
[ $diff = 0 ] && [ $failed = 0 ]
