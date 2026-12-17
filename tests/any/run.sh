#!/bin/sh
# Tests of `any`: JIT, native, no leaks, and with several cores. What the programs print is what
# Fogu 0.8.9 prints for the same program (with `this` for `self`, and calling `main()`), except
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
for name in tasks globals cores cycles const_cores const_race; do
  $fogu build "$dir/$name.fg" -o "$tmp/$name" >/dev/null || fail=1
  for n in 2 4 4 4 16; do
    FOGU_CORES=$n FOGU_MEMCHECK=1 "$tmp/$name" >"$tmp/out" 2>"$tmp/err"; got=$?
    [ $got = 0 ] && cmp -s "$tmp/out" "$dir/$name.out" && grep -qx "fogu: 0 strings live" "$tmp/err" \
      || { echo "FAIL $name (FOGU_CORES=$n): exit $got"; diff "$dir/$name.out" "$tmp/out" | head -10; head -5 "$tmp/err"; fail=1; }
  done
done
echo "done cores"
rm -rf "$tmp"
exit $fail
