#!/bin/sh
# `fogu:ssh` against a real server: an `sshd` of this user, on 127.0.0.1, with keys, configuration and known hosts of its
# own in a temporary folder. Nothing of ~/.ssh is read or written, and the sshd of the system is not used.
# usage: scripts/ssh.sh   (FOGU: the compiler; needs sshd, ssh-keygen and python3)
set -eu
here=$(cd "$(dirname "$0")/.." && pwd)
fogu=${FOGU:-$here/bin/fogu}
sshd=$(command -v sshd || echo /usr/sbin/sshd)
[ -x "$sshd" ] || { echo "ssh.sh: there is no sshd"; exit 2; }
t=$(mktemp -d)
servers=
finish() {
    for p in $servers; do kill "$p" 2>/dev/null || true; done
    rm -rf "$t"
}
trap finish EXIT
trap 'exit 1' INT TERM
mkdir "$t/with space"
for k in host other mine wrong; do ssh-keygen -q -t ed25519 -N '' -C test -f "$t/with space/$k"; done
cp "$t/with space/mine.pub" "$t/authorized"
free() { python3 -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])'; }
# usage: server <name> <port> <key of the host>
server() {
    cat > "$t/$1.conf" <<END
ListenAddress 127.0.0.1:$2
HostKey "$t/with space/$3"
PidFile none
AuthorizedKeysFile $t/authorized
StrictModes no
PasswordAuthentication no
KbdInteractiveAuthentication no
AllowTcpForwarding yes
Subsystem sftp internal-sftp
END
    # a new one refuses for a while who fails, as these tests do on purpose; an old one does not know the name
    cp "$t/$1.conf" "$t/try.conf"; echo "PerSourcePenalties no" >> "$t/try.conf"
    if "$sshd" -t -f "$t/try.conf" 2>/dev/null; then cp "$t/try.conf" "$t/$1.conf"; fi
    "$sshd" -D -e -f "$t/$1.conf" 2>"$t/$1.log" &
    servers="$servers $!"
}
port=$(free); server one "$port" host
second=$(free); server two "$second" other
tries=0
until ssh-keyscan -T 1 -p "$port" 127.0.0.1 2>/dev/null | grep -q . && ssh-keyscan -T 1 -p "$second" 127.0.0.1 2>/dev/null | grep -q .; do
    tries=$((tries+1)); [ $tries -lt 50 ] || { echo "ssh.sh: sshd did not start"; cat "$t"/*.log; exit 1; }
    sleep 0.1
done
key() { cut -d' ' -f1,2 "$t/with space/$1.pub"; }
{ echo "[127.0.0.1]:$port $(key host)"; echo "[127.0.0.1]:$second $(key other)"; } > "$t/with space/known"
echo "[127.0.0.1]:$port $(key other)" > "$t/with space/changed"
: > "$t/with space/none"

export SSH_TEST_DIR="$t/with space" SSH_TEST_PORT="$port" SSH_TEST_SECOND="$second" SSH_AUTH_SOCK=
fail=0
"$fogu" build "$here/tests/ssh/real.fg" -o "$t/real" >/dev/null
for way in "run -O0" "run -O2" built; do
    rm -rf "$t/work"; mkdir "$t/work"
    # shellcheck disable=SC2086
    case $way in built) set -- "$t/real" ;; *) set -- "$fogu" $way "$here/tests/ssh/real.fg" ;; esac
    if (cd "$t/work" && FOGU_MEMCHECK=1 "$@" >"$t/out" 2>"$t/err") && cmp -s "$t/out" "$here/tests/ssh/real.out" && grep -qx 'fogu: 0 strings live' "$t/err"; then
        echo "ok   real ($way)"
    else
        echo "FAIL real ($way)"; diff "$here/tests/ssh/real.out" "$t/out" || true; cat "$t/err"; fail=1
    fi
done
# what `ssh` receives, with a program that only seems to be it
for way in "run -O0" "run -O2" "build run -O0" "build run -O2" "build run --gvn --sccp -O2" "build run --no-opt -O0"; do
    # shellcheck disable=SC2086
    if FOGU_MEMCHECK=1 "$fogu" $way "$here/tests/ssh/fake.fg" >"$t/out" 2>"$t/err" && cmp -s "$t/out" "$here/tests/ssh/fake.out" && grep -qx 'fogu: 0 strings live' "$t/err"; then
        echo "ok   fake ($way)"
    else
        echo "FAIL fake ($way)"; diff "$here/tests/ssh/fake.out" "$t/out" || true; cat "$t/err"; fail=1
    fi
done
# the tunnel ends with the program, however it ends
"$fogu" build "$here/tests/ssh/left.fg" -o "$t/left" >/dev/null
for how in return exit fail KILL INT; do
    : > "$t/port"
    "$t/left" "$how" > "$t/port" 2>/dev/null & program=$!
    tries=0; until [ -s "$t/port" ] || [ $tries -gt 100 ]; do sleep 0.1; tries=$((tries+1)); done
    case $how in KILL|INT) sleep 0.2; kill -$how $program ;; esac
    wait $program 2>/dev/null || true
    at=$(cat "$t/port"); tries=0
    until [ -n "$at" ] && ! pgrep -f "127.0.0.1:$at:127.0.0.1:$port" >/dev/null || [ $tries -gt 50 ]; do sleep 0.1; tries=$((tries+1)); done
    if [ $tries -le 50 ]; then echo "ok   ends ($how)"; else echo "FAIL ends ($how): ssh is still there, port '$at'"; fail=1; fi
done
exit $fail
