#!/bin/sh
# Tests of `any`: JIT, native, no leaks, and with several cores. Most of what the programs print is what
# Fogu 0.8.9 prints for the same program with its types written (`let x: any = ...`), except
# `options`, `cores`, `const_*`, `borrow`, `cycles_typed`, `deep_values` and `channels_in_any`, which test what
# 0.8 does not have or what 0.9 adds. `cerr_*` are refused, and `err_*` exit with 1 and the text in `.msg`.
dir=$(cd "$(dirname "$0")" && pwd)
fogu=${FOGU:-$dir/../../target/release/fogu}
fail=0
tmp=$(mktemp -d)
for f in "$dir"/*.fg; do
  name=$(basename "$f" .fg)
  case $name in
    cerr_*) modes="check" ;;
    err_*) modes="jit:-O0 build:run:-O2" ;;
    *) modes="jit:-O0 jit:-O2 build:run:-O2 build:run:--no-opt:-O0" ;;
  esac
  for mode in $modes; do
    FOGU_MEMCHECK=1 $fogu $(echo "$mode" | tr : ' ') "$f" >"$tmp/out" 2>"$tmp/err"; got=$?
    case $name in
      cerr_*|err_*) [ $got = 1 ] && grep -qF -- "$(cat "$dir/$name.msg")" "$tmp/err" ;;
      *) [ $got = 0 ] && cmp -s "$tmp/out" "$dir/$name.out" && grep -qx "fogu: 0 strings live" "$tmp/err" ;;
    esac || { echo "FAIL $name ($mode): exit $got"; diff "$dir/$name.out" "$tmp/out" 2>/dev/null | head -10; head -5 "$tmp/err"; fail=1; }
  done
  echo "done $name"
done
# what goes wrong with several cores depends on the moment
for name in tasks globals cores cycles const_cores const_race borrow_tasks; do
  $fogu build "$dir/$name.fg" -o "$tmp/$name" >/dev/null || fail=1
  for n in 2 4 4 4 16; do
    FOGU_CORES=$n FOGU_MEMCHECK=1 "$tmp/$name" >"$tmp/out" 2>"$tmp/err"; got=$?
    [ $got = 0 ] && cmp -s "$tmp/out" "$dir/$name.out" && grep -qx "fogu: 0 strings live" "$tmp/err" \
      || { echo "FAIL $name (FOGU_CORES=$n): exit $got"; diff "$dir/$name.out" "$tmp/out" | head -10; head -5 "$tmp/err"; fail=1; }
  done
done
# tasks that share a struct of an any stop with the error, on one core or several
for name in err_borrow_task err_borrow_task_reader_method err_borrow_task_method_vs_reader err_borrow_task_reader_first; do
  $fogu build "$dir/$name.fg" -o "$tmp/$name" >/dev/null || fail=1
  for n in 1 4; do
    FOGU_CORES=$n "$tmp/$name" >"$tmp/out" 2>"$tmp/err"; got=$?
    [ $got = 1 ] && grep -qF -- "$(cat "$dir/$name.msg")" "$tmp/err" \
      || { echo "FAIL $name (FOGU_CORES=$n): exit $got"; head -5 "$tmp/err"; fail=1; }
  done
done
echo "done cores"
# the time of checking grows about linearly with the variables that become `any`: 400 lists that are
# given a second name take 0.15 s (27 s before, 4.5 s in 0.9.0-beta.1); the bound is generous
{
  echo "fn main() {"
  i=0; while [ $i -lt 400 ]; do echo "    let l$i = [$i]"; echo "    l$i.push($i)"; i=$((i+1)); done
  i=0; while [ $i -lt 400 ]; do echo "    let m$i = l$i"; i=$((i+1)); done
  echo "}"
} >"$tmp/many.fg"
start=$(date +%s)
$fogu check "$tmp/many.fg" >"$tmp/out" 2>&1 || { echo "FAIL many: $(head -3 "$tmp/out")"; fail=1; }
took=$(($(date +%s) - start))
[ $took -le 10 ] || { echo "FAIL many: checking took ${took} s"; fail=1; }
echo "done many"
# each variable that a pass finds wrong is one more pass: their limit grows with the program, so that
# a correct program is never refused (1100 passes; before `any`, this program was an error)
{
  echo "fn main() {"
  i=0; while [ $i -lt 1100 ]; do echo "    let a$i = [$i]"; echo "    a$i.push(\"x\")"; i=$((i+1)); done
  echo "}"
} >"$tmp/passes.fg"
$fogu check "$tmp/passes.fg" >"$tmp/out" 2>&1 || { echo "FAIL passes: $(head -3 "$tmp/out")"; fail=1; }
echo "done passes"
rm -rf "$tmp"
exit $fail
