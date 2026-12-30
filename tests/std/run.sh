#!/bin/sh
# Tests of the standard modules. `*.out` is what the program prints in JIT and native, with no leaks;
# that of `math` is what the same program prints in Fogu 0.8. `cerr_*` are refused with the message in
# `*.msg`; `err_*` exit with 1 and print it. The text in `*.absent` must not be printed, in the output or the errors (if it cannot be checked, the test fails).
dir=$(cd "$(dirname "$0")" && pwd)
fogu=${FOGU:-$dir/../../target/release/fogu}
fail=0
tmp=$(mktemp -d)
for f in "$dir"/*.fg; do
  name=$(basename "$f" .fg)
  case $name in
    cerr_*) modes="check" ;;
    err_*) modes="jit:-O0 build:run:-O2" ;;
    *) modes="jit:-O0 jit:-O2 build:run:-O0 build:run:-O2 build:run:--gvn:--sccp:-O2 build:run:--no-opt:-O0" ;;
  esac
  for mode in $modes; do
    FOGU_MEMCHECK=1 $fogu $(echo "$mode" | tr : ' ') "$f" </dev/null >"$tmp/out" 2>"$tmp/err"; got=$?
    case $name in
      cerr_*|err_*) [ $got = 1 ] && grep -qF -- "$(cat "$dir/$name.msg")" "$tmp/err" ;;
      *) [ $got = 0 ] && cmp -s "$tmp/out" "$dir/$name.out" && grep -qx "fogu: 0 strings live" "$tmp/err" ;;
    esac && { [ ! -f "$dir/$name.absent" ] || { grep -qF -- "$(cat "$dir/$name.absent")" "$tmp/out" "$tmp/err"; [ $? = 1 ]; }; } || { echo "FAIL $name ($mode): exit $got"; diff "$dir/$name.out" "$tmp/out" 2>/dev/null | head -10; head -5 "$tmp/err"; fail=1; }
  done
  echo "done $name"
done
# the network with several cores, some times: what could go wrong depends on the moment
for name in net http http_serve tls https signal json bytes binary toml regex events crypto password jwt log csv json5 yaml xml markdown html embedded shell security zip excel image plot types socketio webrtc sync sync_group blocking sync_worker http2 sse websocket protobuf grpc; do
  $fogu build "$dir/$name.fg" -o "$tmp/$name" >/dev/null || fail=1
  for n in 2 4 4 4 16; do
    FOGU_CORES=$n FOGU_MEMCHECK=1 "$tmp/$name" </dev/null >"$tmp/out" 2>"$tmp/err"; got=$?
    [ $got = 0 ] && cmp -s "$tmp/out" "$dir/$name.out" && grep -qx "fogu: 0 strings live" "$tmp/err" \
      || { echo "FAIL $name (FOGU_CORES=$n): exit $got"; diff "$dir/$name.out" "$tmp/out" | head -10; head -5 "$tmp/err"; fail=1; }
  done
done
# a core that waits for a socket wakes at once when another core has something for it: no timer tick
# (wake.fg says what it measures; in the modes above it runs on one core, where only the leaks are new)
$fogu build "$dir/wake.fg" -o "$tmp/wake" >/dev/null || fail=1
for i in 1 2 3; do
  FOGU_CORES=4 "$tmp/wake" </dev/null >"$tmp/out" 2>"$tmp/err"; got=$?
  [ $got = 0 ] && cmp -s "$tmp/out" "$dir/wake.out" \
    || { echo "FAIL wake (FOGU_CORES=4): exit $got"; diff "$dir/wake.out" "$tmp/out" | head -5; head -5 "$tmp/err"; fail=1; }
  # a measure that was late and was taken again is not a failure, and it is written down: the machine was busy
  grep '^wake: ' "$tmp/err" | sed 's/^/note: /'
done
echo "done cores"
rm -rf "$tmp"
exit $fail
