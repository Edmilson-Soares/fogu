#!/bin/sh
# Quick check of a compiler (bin/fogu, or the one given): runs all the examples in JIT and native and checks
# the `// expect-exit:` and `// expect-out:` of each one. Exits with an error if anything fails. usage: scripts/smoke.sh [fogu]
set -e
here=$(cd "$(dirname "$0")/.." && pwd)
fogu=${1:-$here/bin/fogu}
case $fogu in /*) ;; *) fogu=$(pwd)/$fogu ;; esac
cd "$here"
tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
fail=0; n=0
for f in examples/*.fg; do
    exp=$(sed -n 's|^// expect-exit: *||p' "$f" | head -1)
    sed -n 's|^// expect-out: ||p' "$f" >"$tmp/exp"
    for mode in run "build run"; do
        n=$((n+1))
        set +e
        "$fogu" $mode "$f" -O2 >"$tmp/out" 2>"$tmp/err"
        code=$?
        set -e
        [ -n "$exp" ] && [ "$code" -ne "$exp" ] && { echo "FAIL $mode $f: exit $code, expected $exp"; fail=1; }
        if ! cmp -s "$tmp/out" "$tmp/exp"; then echo "FAIL $mode $f: unexpected output"; head -5 "$tmp/err"; fail=1; fi
    done
done
echo "smoke: $n runs ($(ls examples/*.fg | wc -l) examples x JIT/native), failures=$fail"
[ "$fail" -eq 0 ]
