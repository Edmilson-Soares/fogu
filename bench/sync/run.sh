#!/bin/sh
# Does a program with fogu:sync use several cores? On a quiet machine: bench/sync/run.sh [cores...]
# The time of the program, and the processor time of all its threads, for each number of cores.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
fogu=${FOGU:-$here/../../bin/fogu}
tmp=$(mktemp -d)
"$fogu" build "$here/primes.fg" -O2 -o "$tmp/primes" >/dev/null
[ $# -gt 0 ] || set -- 1 2 4 8
for cores in "$@"; do
  echo "FOGU_CORES=$cores"
  FOGU_CORES=$cores /bin/sh -c 'time "$0"' "$tmp/primes"
done
rm -rf "$tmp"
