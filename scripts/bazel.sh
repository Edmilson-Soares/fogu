#!/bin/sh
# Bazel with LLVM 19 and the project cache. usage: scripts/bazel.sh build //:fogu | test //...
here=$(cd "$(dirname "$0")/.." && pwd)
prefix=$LLVM_SYS_191_PREFIX
# llvm-native: the same libraries already compiled, so that linking takes seconds (scripts/native_llvm.py)
for dir in "$here/.toolchain/llvm-native" "$here/.toolchain/llvm" /usr/lib/llvm-19; do
  [ -n "$prefix" ] || { [ -d "$dir" ] && prefix=$dir; }
done
bazel=${BAZEL:-$here/.toolchain/bazel/bazelisk}
[ -x "$bazel" ] || bazel=bazelisk
export BAZELISK_HOME=${BAZELISK_HOME:-$here/.toolchain/bazel/home}
cd "$here"
cmd=$1
shift
# FOGU_STD: what to give to std.sh, such as --all
case $cmd in build|test|run) "$here/scripts/std.sh" ${FOGU_STD:-} >/dev/null ;; esac
# Bazel chooses gold, which stops with an internal error in the correction for the Cortex-A53, depending on where the code
# falls ("update_erratum_insn"). The linker of GNU makes the same correction; the last -fuse-ld is the one that counts.
case $cmd-$(uname -sm) in
  build-Linux\ aarch64 | test-Linux\ aarch64 | run-Linux\ aarch64 | info-Linux\ aarch64)
    set -- --@rules_rust//rust/settings:extra_rustc_flag=-Clink-arg=-fuse-ld=bfd "$@" ;;
esac
exec "$bazel" "$cmd" --action_env=LLVM_SYS_191_PREFIX="$prefix" --disk_cache="$here/.toolchain/bazel/cache" "$@"
