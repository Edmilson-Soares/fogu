#!/bin/sh
# The examples with Rust and C (`link`), in every mode; in the second one, C also calls the program. It needs cargo:  scripts/native.sh [fogu]
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
fogu=${1:-$root/bin/fogu}
case $fogu in /*|?:*) ;; *) fogu=$PWD/$fogu ;; esac
cd "$root/examples/native"
rm -rf build
for mode in "jit -O0" "jit -O2" "build run -O0" "build run -O2"; do
  # shellcheck disable=SC2086
  out=$("$fogu" $mode 2>/tmp/fogu-native.err | tr -d '\r') || { cat /tmp/fogu-native.err; echo "FAIL $mode"; exit 1; }
  [ "$out" = "5 707 fogu" ] || { echo "FAIL $mode: $out"; cat /tmp/fogu-native.err; exit 1; }
  echo "ok $mode"
done
"$fogu" test
cd "$root/examples/callbacks"
rm -rf build
for mode in "jit -O0" "jit -O2" "build run -O0" "build run -O2"; do
  # shellcheck disable=SC2086
  out=$("$fogu" $mode 2>/tmp/fogu-native.err | tr -d '\r') || { cat /tmp/fogu-native.err; echo "FAIL callbacks $mode"; exit 1; }
  [ "$out" = "$(tr -d '\r' < expected.txt)" ] || { echo "FAIL callbacks $mode: $out"; cat /tmp/fogu-native.err; exit 1; }
  echo "ok callbacks $mode"
done
