#!/bin/sh
# Programs compiled on one system to run on another (`fogu build --target`):
#   scripts/cross.sh build <target> <folder>     compiles the tests of the standard modules, with $FOGU
#   scripts/cross.sh run <folder>                on the other system: runs them and compares
# FOGU_RUNNER is a program that runs them, such as qemu-arm.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
names="math bytes io json net http tls https signal time toml regex events crypto password jwt log csv sync"
case "${1:-}" in
  build)
    mkdir -p "$3"
    for name in $names; do
      for level in O0 O2; do "${FOGU:-$root/bin/fogu}" build "$root/tests/std/$name.fg" --target "$2" -$level -o "$3/$name-$level"; done
    done ;;
  run)
    fail=0
    out=$(mktemp)
    for name in $names; do
      for level in O0 O2; do
        program=$2/$name-$level
        [ -f "$program.exe" ] && program=$program.exe
        chmod +x "$program"
        if ${FOGU_RUNNER:-} "$program" </dev/null >"$out" && cmp -s "$out" "$root/tests/std/$name.out"; then
          echo "ok $name-$level"
        else
          echo "FAIL $name-$level"; diff "$root/tests/std/$name.out" "$out" | head -10 || true; fail=1
        fi
      done
    done
    rm -f "$out"
    exit $fail ;;
  *) sed -n 2,5p "$0"; exit 2 ;;
esac
