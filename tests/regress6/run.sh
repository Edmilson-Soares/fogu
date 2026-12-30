#!/bin/sh
# Regression tests of PR #6 (`any`, objects and maps of 0.8, reference counting, the cycle collector).
# The prefix of a test is its class of defect:
#   alias_     &P and &mut P (or a `str` view) of the same struct, reached by two paths through an `any`
#   const_     what a `const any` holds is frozen; read exactly from 8 tasks at FOGU_CORES=8
#   callback_  a user `equals` or compare function changes the list or map being walked
#   depth_     chains of 200000 structs, functions, lists, maps (gen_depth.py writes them)
#   cycle_     the collector: memory stays bounded (rss) and what is still held survives
#   compat_    an object (`any`) next to a typed map<K, V>
#   json_      200 levels are read, 201 are `too many levels`; invalid UTF-8 is an error
#   borrow_    a struct in an `any` borrowed by a task that waits while another task uses it (gen_borrow.py)
#   nil_       nil into a written non-optional type is refused when it compiles; nil_allowed: where it is not
#   fncycle_   cycles through typed fn fields of a struct in an `any`: reclaimed (memcheck), and fast
#   shape_     every typed field shape of a struct placed in an `any` compiles, prints and runs
#   gc_        garbage cycles do not cost memory in proportion to the live data; memcheck tells the truth
#   equals_    contains/index_of call the argument's equals, in order, and stop at the first equal element
# Bounds of `rss` in cycle_*: max RSS with N=1000000 at most 3 x that with N=100000, and at most 100 MB.
# A collector that works keeps it flat: 0.8.9 keeps 7 MB at both sizes for a map that contains itself,
# and b9f1d55 keeps 14 MB -> 18 MB for structs with an untyped field; what is not collected grows 10x.
# Each `name.fg` has a `name.expect`: what results are accepted, one per line, any of them is enough.
#
#   out [suffix]     exit 0 and stdout is exactly `name.out<suffix>` (`out` -> name.out, `out 2` -> name.out2)
#   outsha <sha256>  exit 0 and the sha256 of stdout is this (for outputs too big to keep)
#   error [text]     a clear run-time error: exit 1, a line `error: ...` on stderr, containing `text` if given
#   refuse [text]    refused when it compiles: `fogu check` exits 1, stderr containing `text` if given
#   noerror text     an `error` that contains `text` is not accepted (e.g. `stack overflow`: a limit that
#                    the program ran into, not one the runtime chose)
#
# and options:
#
#   memcheck         with an `out`, stderr must also say `fogu: 0 strings live` (FOGU_MEMCHECK=1 is always set)
#   args a b ...     arguments of the program (`$dir` is this folder)
#   timeout S        seconds for each run (default 60); a run that takes longer fails as `timeout`
#   nogmalloc        not under libgmalloc (programs that allocate millions of blocks)
#   cores N R        also run the -O2 executable R times with FOGU_CORES=N (one line for each N)
#   rss A B X [M] [F] run the -O2 executable with the argument A and then B (no memcheck) under
#                    /usr/bin/time -l; fails if max RSS(B) > X * max(RSS(A), F megabytes) (X may be a decimal), or
#                    > M megabytes (0: no bound). F is a floor under the baseline: a small run whose RSS is a few MB
#                    one time and 30 the next (when malloc gives its memory back) does not make the ratio flaky.
#                    Both runs must exit 0.
#   rsscmp X M A B [C] max RSS of the -O2 executable run with the arguments A must be at most
#                    X * (RSS with B + RSS with C) + M megabytes; A, B, C are argument lists with
#                    commas for spaces (e.g. 100000,100000). All runs must exit 0.
#   rsscores N...    measure `rss` and `rsscmp` with FOGU_CORES=N, for each N (by default 1)
#   checktime S      `fogu check` must finish in S seconds (a check that is linear in the size of the program)
#   maxtime S [N]    the -O2 executable (no gmalloc, FOGU_MEMCHECK=1) must finish in S seconds, with
#                    FOGU_CORES=N if N is given
#   timecmp X N A B [F] the CPU time (user + sys) of the -O2 executable at FOGU_CORES=N with the arguments A must
#                    be at most X times that with the arguments B (commas for spaces), the best of 2 runs each: a
#                    bound that the load of the machine changes for both runs alike. F: at least F seconds as the
#                    base (a short run takes 0.3 s one time and 0.6 the next)
#
# Each program is run with `fogu run`, and as executables built with `-O0 --no-opt` and with `-O2`;
# on macOS each executable is also run with DYLD_INSERT_LIBRARIES=/usr/lib/libgmalloc.dylib.
# An exit code of 128 or more (a signal: 134 abort, 139 segfault...) is always a failure.
#
# usage: run.sh [name...]       FOGU=path/to/fogu, REGRESS_RESULTS=file (one line per test), NO_GMALLOC=1
#                               REGRESS_QUICK=1: only `fogu check` and `fogu run` (JIT, memcheck), with no
#                               executable, libgmalloc, cores, rss, rsscmp, maxtime or timecmp (quick tier of PR #6)
# numbers with a point: where they have a comma, `bc` refused them and the limits of time were not checked
[ -z "$LC_ALL" ] || export LANG="$LC_ALL"
unset LC_ALL; export LC_NUMERIC=C
dir=$(cd "$(dirname "$0")" && pwd)
fogu=${FOGU:-$dir/../../target/release/fogu}
case $fogu in /*) ;; *) fogu=$PWD/$fogu ;; esac
tmp=$(mktemp -d)
gm=""
if [ "$(uname)" = Darwin ] && [ -f /usr/lib/libgmalloc.dylib ] && [ -z "$NO_GMALLOC" ] && [ -z "$REGRESS_QUICK" ]; then gm=/usr/lib/libgmalloc.dylib; fi
levels="O0 O2"; [ -n "$REGRESS_QUICK" ] && levels=""
results=${REGRESS_RESULTS:-$tmp/results}
: >"$results"
fail=0

# limit SECONDS cmd...: runs cmd; exit 124 if it took too long (and is killed). With GM set, the
# command runs with DYLD_INSERT_LIBRARIES=$GM (set here: macOS removes DYLD_* when it starts perl)
cat >"$tmp/limit.pl" <<'PERL'
$t = shift; $pid = fork;
if (!$pid) { $ENV{DYLD_INSERT_LIBRARIES} = $ENV{GM} if $ENV{GM}; exec @ARGV; exit 127 }
$SIG{ALRM} = sub { kill 9, $pid; waitpid $pid, 0; exit 124 }; alarm $t; waitpid $pid, 0;
exit(($? & 127) ? 128 + ($? & 127) : $? >> 8);
PERL
limit() { perl "$tmp/limit.pl" "$@"; }

opt() { awk -v k="$1" '$1 == k { $1 = ""; sub(/^ +/, ""); print; exit }' "$expect"; }
has() { grep -qx "$1" "$expect"; }
has_noerror() { grep -q "^noerror " "$expect"; }

# judge MODE EXIT: does the run in $tmp/out, $tmp/err match one of the accepted results?
judge() {
  mode=$1; got=$2
  if [ "$got" = 124 ]; then why="timeout"; return 1; fi
  if [ "$got" -ge 128 ]; then
    why="crash: exit $got"
    grep -q "GuardMalloc.*\(error\|fault\)\|Attempting to\|freed" "$tmp/err" && why="$why (gmalloc: $(grep -m1 GuardMalloc "$tmp/err" | grep -v 'Allocations\|boundaries\|overruns\|vector\|version'))"
    return 1
  fi
  while read -r kind arg; do
    case $kind in
      out) [ "$got" = 0 ] && cmp -s "$tmp/out" "$dir/$name.out$arg" \
             && { ! has memcheck || grep -qx "fogu: 0 strings live" "$tmp/err"; } && { how="out$arg"; return 0; } ;;
      outsha) [ "$got" = 0 ] && [ "$(shasum -a 256 <"$tmp/out" | cut -d' ' -f1)" = "$arg" ] \
             && { ! has memcheck || grep -qx "fogu: 0 strings live" "$tmp/err"; } && { how="outsha"; return 0; } ;;
      error) [ "$got" = 1 ] && grep -q "error" "$tmp/err" && ! { has_noerror && grep -qF -- "$(opt noerror)" "$tmp/err"; } && { [ -z "$arg" ] || grep -qF -- "$arg" "$tmp/err"; } \
             && { how="$(grep -m1 'error' "$tmp/err" | cut -c1-80)"; return 0; } ;;
    esac
  done <"$expect"
  case $got in
    0) if has memcheck && ! grep -qx "fogu: 0 strings live" "$tmp/err"; then why="memcheck: $(grep -m1 'strings live\|fogu:' "$tmp/err")"
       else why="wrong output: $(head -c 120 "$tmp/out" | LC_ALL=C tr '\n' '|')"; fi ;;
    1) why="unexpected error: $(grep -v GuardMalloc "$tmp/err" | head -1 | cut -c1-120)" ;;
    *) why="exit $got: $(grep -v GuardMalloc "$tmp/err" | head -1 | cut -c1-120)" ;;
  esac
  return 1
}

if [ $# -gt 0 ]; then names="$*"; else names=$(cd "$dir" && ls *.fg | sed 's/\.fg$//'); fi
for name in $names; do
  f="$dir/$name.fg"; expect="$dir/$name.expect"
  [ -f "$expect" ] || { echo "FAIL $name: no $name.expect"; fail=1; continue; }
  t=$(opt timeout); t=${t:-60}
  args=$(opt args | sed "s|\\\$dir|$dir|g")
  problems=""; hows=""
  note() { problems="$problems; $1: $why"; }
  ok() { case "|$hows|" in *"|$how|"*) ;; *) hows="${hows:+$hows|}$how" ;; esac; }

  ct=$(opt checktime)
  t0=$(perl -MTime::HiRes=time -e 'printf "%.2f", time')
  limit 120 "$fogu" check "$f" >"$tmp/out" 2>"$tmp/err"; got=$?
  if [ -n "$ct" ]; then
    secs=$(perl -MTime::HiRes=time -e 'printf "%.2f", time - shift' "$t0")
    echo "  checktime $name: $secs s" | tee -a "$results"
    if [ "$(echo "$secs > $ct" | bc)" = 1 ]; then echo "FAIL $name: fogu check took $secs s > $ct s"; echo "FAIL $name checktime $secs s" >>"$results"; fail=1; continue; fi
  fi
  if [ "$got" != 0 ]; then
    ok=0
    if [ "$got" = 1 ]; then
      while read -r kind arg; do
        [ "$kind" = refuse ] && { [ -z "$arg" ] || grep -qF -- "$arg" "$tmp/err"; } && ok=1
      done <"$expect"
    fi
    if [ $ok = 1 ]; then echo "PASS $name (refused)"; echo "PASS $name refused" >>"$results"; continue; fi
    why="refused or check failed (exit $got): $(grep -m1 -i error "$tmp/err" | cut -c1-140)"
    echo "FAIL $name: check: $why"; echo "FAIL $name check: $why" >>"$results"; fail=1; continue
  fi
  if ! grep -q '^\(out\|outsha\|error\)' "$expect"; then
    why="not refused"; echo "FAIL $name: $why"; echo "FAIL $name $why" >>"$results"; fail=1; continue
  fi

  # shellcheck disable=SC2086
  env FOGU_MEMCHECK=1 perl "$tmp/limit.pl" "$t" "$fogu" run "$f" -- $args >"$tmp/out" 2>"$tmp/err"; judge jit $? && ok || note "run"
  for level in $levels; do
    if [ $level = O0 ]; then flags="-O0 --no-opt"; else flags="-O2"; fi
    # shellcheck disable=SC2086
    limit 300 "$fogu" build "$f" -o "$tmp/$level" $flags >"$tmp/out" 2>"$tmp/err" || { why="build failed: $(head -1 "$tmp/err")"; note "build -$level"; continue; }
    env FOGU_MEMCHECK=1 perl "$tmp/limit.pl" "$t" "$tmp/$level" $args >"$tmp/out" 2>"$tmp/err"; judge $level $? && ok || note "-$level"
    if [ -n "$gm" ] && ! has nogmalloc; then
      env GM=$gm FOGU_MEMCHECK=1 perl "$tmp/limit.pl" $((t * 5)) "$tmp/$level" $args >"$tmp/out" 2>"$tmp/err"
      judge $level $? && ok || note "-$level gmalloc"
    fi
  done
  # each `cores` line (a test may have several: 1, 4 and 8 cores)
  awk '$1 == "cores" { print $2, $3 }' "$expect" > "$tmp/cores"
  [ -n "$REGRESS_QUICK" ] && : > "$tmp/cores"
  while read -r n reps; do
    [ -x "$tmp/O2" ] || break
    i=0
    while [ $i -lt "$reps" ]; do
      env FOGU_CORES=$n FOGU_MEMCHECK=1 perl "$tmp/limit.pl" "$t" "$tmp/O2" $args >"$tmp/out" 2>"$tmp/err" </dev/null; judge cores $? && ok || { note "-O2 FOGU_CORES=$n (try $((i + 1)))"; break; }
      i=$((i + 1))
    done
  done < "$tmp/cores"
  # `rss` and `rsscmp` are measured with FOGU_CORES set to each number of `rsscores` (1 if there is none)
  ncs=$(opt rsscores); ncs=${ncs:-1}
  r=$(opt rss); [ -n "$REGRESS_QUICK" ] && r=""
  for nc in $ncs; do
  if [ -n "$r" ] && [ -x "$tmp/O2" ]; then
    set -- $r; small=$1; big=$2; ratio=$3; cap=${4:-0}; floor=${5:-0}; rss=""
    for a in $small $big; do
      env FOGU_CORES=$nc /usr/bin/time -l perl -e 'alarm shift; exec @ARGV' "$((t * 3))" "$tmp/O2" "$a" >"$tmp/out" 2>"$tmp/err"; got=$?
      kb=$(sed -n 's/^ *\([0-9]*\)  *maximum resident set size.*/\1/p' "$tmp/err")
      [ -z "$kb" ] && kb=$(sed -n 's/^\([0-9]*\).*maximum resident.*/\1/p' "$tmp/err")
      [ "$(uname)" = Darwin ] && kb=$((kb / 1024))       # bytes on macOS, KB on Linux
      rss="$rss $kb"
      [ $got = 0 ] || { why="exit $got with $a"; note "rss FOGU_CORES=$nc"; }
    done
    set -- $rss
    basekb=$1; [ -n "$1" ] && [ "$1" -lt $((floor * 1024)) ] && basekb=$((floor * 1024))
    if [ -n "$2" ] && [ "$(echo "$2 > $basekb * $ratio" | bc)" = 1 ]; then why="max RSS ${2} KB with $big > $ratio x ${basekb} KB (${1} KB with $small, at least $floor MB)"; note "rss FOGU_CORES=$nc"; fi
    if [ "$cap" -gt 0 ] && [ -n "$2" ] && [ "$2" -gt $((cap * 1024)) ]; then why="max RSS ${2} KB with $big > $cap MB"; note "rss FOGU_CORES=$nc"; fi
    echo "  rss $name FOGU_CORES=$nc: $small -> ${1} KB, $big -> ${2} KB" | tee -a "$results"
  fi
  done
  mt=$(opt maxtime); [ -n "$REGRESS_QUICK" ] && mt=""
  if [ -n "$mt" ] && [ -x "$tmp/O2" ]; then
    set -- $mt; mt=$1; mc=${2:+FOGU_CORES=$2}
    perl -MTime::HiRes=time -e '$f = shift; $t = time; system(@ARGV); open(F, ">", $f); printf F "%.2f %d", time - $t, $? >> 8' \
      "$tmp/secs" env FOGU_MEMCHECK=1 $mc perl "$tmp/limit.pl" $((t * 2)) "$tmp/O2" $args >"$tmp/out" 2>/dev/null
    secs=$(cat "$tmp/secs")
    set -- $secs
    if [ "$2" != 0 ]; then why="exit $2"; note "maxtime${mc:+ $mc}"
    elif [ "$(echo "$1 > $mt" | bc)" = 1 ]; then why="took $1 s > $mt s"; note "maxtime${mc:+ $mc}"; fi
    echo "  time $name${mc:+ $mc}: $1 s" | tee -a "$results"
  fi
  tc=$(opt timecmp); [ -n "$REGRESS_QUICK" ] && tc=""
  if [ -n "$tc" ] && [ -x "$tmp/O2" ]; then
    set -- $tc; x=$1; tn=$2; ta=$3; tb=$4; tf=${5:-0}; cpus=""
    for a in $ta $tb; do
      best=""
      for k in 1 2; do
        env FOGU_CORES=$tn /usr/bin/time -p perl "$tmp/limit.pl" $((t * 2)) "$tmp/O2" $(echo "$a" | tr , ' ') >"$tmp/out" 2>"$tmp/err"; got=$?
        [ $got = 0 ] || { why="exit $got with $a"; note "timecmp"; }
        c=$(awk '$1 == "user" { u = $2 } $1 == "sys" { s = $2 } END { printf "%.2f", u + s }' "$tmp/err")
        if [ -z "$best" ] || [ "$(echo "$c < $best" | bc)" = 1 ]; then best=$c; fi
      done
      cpus="$cpus $best"
    done
    set -- $cpus
    tbase=$2; [ "$(echo "$tbase < $tf" | bc)" = 1 ] && tbase=$tf
    if [ "$(echo "$1 > $tbase * $x" | bc)" = 1 ]; then why="CPU $1 s with $ta > $x x $tbase s ($2 s with $tb, at least $tf s)"; note "timecmp FOGU_CORES=$tn"; fi
    echo "  timecmp $name FOGU_CORES=$tn: $ta -> $1 s, $tb -> $2 s" | tee -a "$results"
  fi
  rc=$(opt rsscmp); [ -n "$REGRESS_QUICK" ] && rc=""
  for nc in $ncs; do
  if [ -n "$rc" ] && [ -x "$tmp/O2" ]; then
    set -- $rc; x=$1; extra=$2; shift 2; vals=""
    for a in "$@"; do
      env FOGU_CORES=$nc /usr/bin/time -l perl -e 'alarm shift; exec @ARGV' "$((t * 3))" "$tmp/O2" $(echo "$a" | tr , ' ') >"$tmp/out" 2>"$tmp/err"; got=$?
      kb=$(sed -n 's/^ *\([0-9]*\)  *maximum resident set size.*/\1/p' "$tmp/err")
      [ "$(uname)" = Darwin ] && kb=$((kb / 1024))
      vals="$vals ${kb:-0}"
      [ $got = 0 ] || { why="exit $got with $a"; note "rsscmp FOGU_CORES=$nc"; }
    done
    set -- $vals; base=$(( ${2:-0} + ${3:-0} )); limitkb=$(echo "$base * $x + $extra * 1024" | bc | cut -d. -f1)
    [ "$1" -gt "$limitkb" ] && { why="max RSS $1 KB > $x x $base KB + $extra MB"; note "rsscmp FOGU_CORES=$nc"; }
    echo "  rsscmp $name FOGU_CORES=$nc: $rc -> KB$vals" | tee -a "$results"
  fi
  done
  if [ -z "$problems" ]; then echo "PASS $name ($hows)"; echo "PASS $name ($hows)" >>"$results"
  else echo "FAIL $name${problems}"; echo "FAIL $name${problems}" >>"$results"; fail=1; fi
done
rm -rf "$tmp"
exit $fail
