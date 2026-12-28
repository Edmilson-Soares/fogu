#!/bin/sh
# The runtime in Rust with a race detector (ThreadSanitizer), on Linux x86_64/arm64 and macOS.
# usage: scripts/tsan.sh [times]        each test so many times (10)
# It needs a nightly Rust with its sources: rustup toolchain install nightly --profile minimal -c rust-src
#
# First it shows that the detector sees the tasks of Fogu: a race made on purpose, between two tasks on different
# cores, has to be reported every time, and the same with a lock, or with two tasks of one core, never. Without
# that, a run with no reports says nothing. A race may be missed in one run, so each test runs several times.
#
# Not covered: the code that the compiler makes from .fg files, `fogu:tls` with the C and assembly of `ring`, and
# what the tests do not reach. The build has two changes, only with `--cfg fogu_tsan`: the detector is told of each
# change of stack, and a fence that it does not follow is a read (runtime/channel.rs says why that is enough).
set -eu
cd "$(dirname "$0")/.."
times=${1:-10}
host=$(rustc +nightly -vV | sed -n 's/^host: //p')
out=$(mktemp -d)
trap 'rm -rf "$out"' EXIT
export RUSTFLAGS="-Zsanitizer=thread --cfg fogu_tsan"
export TSAN_OPTIONS="exitcode=66 abort_on_error=0"
tests() { cargo +nightly test -q -p fogu-std --no-default-features -Zbuild-std --target "$host" "$@"; }
tests --test race --test handles --test channels --test sync --no-run

bad=0
# <test> <what to say> <reports expected: 0 or 1>
check() {
    ran=0 reported=0 failed=0 i=0
    while [ $i -lt "$times" ]; do
        i=$((i + 1))
        tests --test "$1" -- --nocapture >"$out/$2" 2>&1 && ok=1 || ok=0
        races=$(grep -c 'WARNING: ThreadSanitizer' "$out/$2" || true)
        grep -q 'test result: ok. 1 passed' "$out/$2" && ran=$((ran + 1))
        [ "$races" = 0 ] || { reported=$((reported + 1)); cp "$out/$2" "$out/$2.report"; }
        [ "$ok" = 1 ] || [ "$races" != 0 ] || failed=$((failed + 1))
    done
    echo "$2: ran $ran of $times, reported in $reported"
    if [ $ran != "$times" ] || [ $failed != 0 ] || [ $reported != $(($3 * times)) ]; then
        bad=1
        echo "  NOT AS EXPECTED"
        [ "$3" = 1 ] || head -60 "$out/$2.report" 2>/dev/null || tail -30 "$out/$2"
    fi
}
for what in cores:1 locked:0 turns:0; do
    export FOGU_RACE="${what%:*}"
    check race "$FOGU_RACE" "${what#*:}"
done
unset FOGU_RACE
[ $bad = 0 ] || { echo "the detector does not see the tasks: what comes after would say nothing"; exit 1; }
check handles handles 0
check channels channels 0
check sync sync 0
[ $bad = 0 ] && echo "no race was detected in the parts in Rust, with these tests"
exit $bad
