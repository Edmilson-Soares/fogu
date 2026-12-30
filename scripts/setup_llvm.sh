#!/bin/sh
# Downloads the official LLVM (github.com/llvm) to lang/.toolchain/llvm, without touching the system.
# On Linux the distribution package can be used instead: LLVM_SYS_191_PREFIX=/usr/lib/llvm-19
set -eu
VERSION=19.1.7
ROOT=$(cd "$(dirname "$0")/.." && pwd)
DEST="$ROOT/.toolchain"
case "$(uname -s)-$(uname -m)" in
  Darwin-x86_64) NAME="LLVM-$VERSION-macOS-X64" ;;
  Darwin-arm64)  NAME="LLVM-$VERSION-macOS-ARM64" ;;
  Linux-x86_64)  NAME="LLVM-$VERSION-Linux-X64" ;;
  MINGW*-x86_64|MSYS*-x86_64) NAME="clang+llvm-$VERSION-x86_64-pc-windows-msvc" ;;
  *) echo "no official binary for this platform: install LLVM 19 and set LLVM_SYS_191_PREFIX" >&2; exit 1 ;;
esac
# The official llvm-config points to the zstd of the machine where LLVM was compiled
# (/usr/local/lib/libzstd.a). That reference is removed: zstd comes from the zstd-sys crate.
wrap_llvm_config() {
  [ -x "$1/bin/llvm-config.real" ] && return 0
  mv "$1/bin/llvm-config" "$1/bin/llvm-config.real"
  cat > "$1/bin/llvm-config" <<'WRAP'
#!/bin/sh
out=$("$(dirname "$0")/llvm-config.real" "$@") || exit $?
printf '%s\n' "$out" | sed -E 's# [^ ]*/libzstd\.a##g; s# ?[^ ]*Polly(ISL)?(\.a)?##g'
WRAP
  chmod +x "$1/bin/llvm-config"
}
# On macOS the official libraries come as bitcode (ThinLTO) and every link would recompile LLVM,
# for more than 10 minutes. They are compiled once into llvm-native, which scripts/bazel.sh prefers.
make_native() {
  [ "$(uname -s)" = Darwin ] || return 0
  [ -d "$DEST/llvm-native" ] && return 0
  echo "compiling the LLVM libraries (only once, about 10 minutes)..."
  python3 "$ROOT/scripts/native_llvm.py" "$DEST/llvm" "$DEST/llvm-native"
}
# The official LLVM for Windows generates code only for x86 and ARM (`LLVM_TARGETS_TO_BUILD` of its
# build_llvm_release.bat). The part for WebAssembly is compiled from the same version, as those libraries were: Release,
# with the static C runtime. build.rs gives it to the linker, because this llvm-config does not know it.
webassembly() {
  [ -e "$1/lib/LLVMWebAssemblyCodeGen.lib" ] && return 0
  echo "compiling the part of LLVM for WebAssembly (only once)..."
  rm -rf "$DEST/wasm"
  mkdir -p "$DEST/wasm"
  for part in llvm cmake; do
    curl -fL --retry 3 -o "$DEST/wasm/$part.tar.xz" \
      "https://github.com/llvm/llvm-project/releases/download/llvmorg-$VERSION/$part-$VERSION.src.tar.xz"
    # the tests have links, which Windows may refuse
    (cd "$DEST/wasm" && 7z x -so "$part.tar.xz" | 7z x -si -ttar -bso0 "-xr!test" "-xr!unittests")
    mv "$DEST/wasm/$part-$VERSION.src" "$DEST/wasm/$part"
  done
  vcvars=$("/c/Program Files (x86)/Microsoft Visual Studio/Installer/vswhere.exe" -latest -products '*' -find 'VC\Auxiliary\Build\vcvars64.bat')
  cat > "$DEST/wasm/build.bat" <<END
@echo off
call "$vcvars" || exit /b 1
cd /d "%~dp0"
cmake -G Ninja -S llvm -B out -DCMAKE_C_COMPILER=cl -DCMAKE_CXX_COMPILER=cl -DCMAKE_BUILD_TYPE=Release ^
  -DCMAKE_MSVC_RUNTIME_LIBRARY=MultiThreaded -DCMAKE_OPTIMIZE_DEPENDENCIES=ON -DLLVM_TARGETS_TO_BUILD=WebAssembly ^
  -DLLVM_ENABLE_ASSERTIONS=OFF -DLLVM_ENABLE_ZLIB=OFF -DLLVM_ENABLE_ZSTD=OFF -DLLVM_ENABLE_LIBXML2=OFF ^
  -DLLVM_INCLUDE_TESTS=OFF -DLLVM_INCLUDE_BENCHMARKS=OFF -DLLVM_INCLUDE_EXAMPLES=OFF -DLLVM_INCLUDE_DOCS=OFF || exit /b 1
cmake --build out --target LLVMWebAssemblyCodeGen LLVMWebAssemblyAsmParser LLVMWebAssemblyDesc ^
  LLVMWebAssemblyDisassembler LLVMWebAssemblyInfo LLVMWebAssemblyUtils || exit /b 1
END
  (cd "$DEST/wasm" && cmd //c build.bat)
  # the one that is looked for above goes last
  for lib in AsmParser Desc Disassembler Info Utils CodeGen; do cp "$DEST/wasm/out/lib/LLVMWebAssembly$lib.lib" "$1/lib/"; done
  rm -rf "$DEST/wasm"
}
if [ -x "$DEST/llvm/bin/llvm-config.exe" ]; then
  webassembly "$DEST/llvm"
  echo "LLVM already installed in $DEST/llvm"; exit 0
fi
if [ -x "$DEST/llvm/bin/llvm-config" ]; then
  wrap_llvm_config "$DEST/llvm"
  make_native
  echo "LLVM $("$DEST/llvm/bin/llvm-config" --version) already installed in $DEST/llvm"; exit 0
fi
mkdir -p "$DEST/llvm.part"
case "$NAME" in *windows*)
  # run it in Git Bash, with Visual Studio's C++ tools and clang-cl installed
  curl -fL --retry 3 -o "$DEST/$NAME.tar.xz" \
    "https://github.com/llvm/llvm-project/releases/download/llvmorg-$VERSION/$NAME.tar.xz"
  # 7-Zip: the tar of Windows takes more than 10 minutes with this file
  (cd "$DEST" && 7z x -so "$NAME.tar.xz" | 7z x -si -ttar -ollvm.unpacked -bso0 \
    "$NAME/bin/llvm-config.exe" "$NAME/bin/llvm-lib.exe" "$NAME/include/llvm" "$NAME/include/llvm-c" "$NAME/lib/LLVM*.lib")
  rmdir "$DEST/llvm.part"
  mv "$DEST/llvm.unpacked/$NAME" "$DEST/llvm.part"
  rmdir "$DEST/llvm.unpacked"
  # llvm-config asks for libxml2, which only the manifest tools use: an empty library is enough
  echo "" > "$DEST/empty.c"
  (cd "$DEST" && clang-cl -nologo -c empty.c -Foempty.obj && llvm.part/bin/llvm-lib.exe -nologo -out:llvm.part/lib/libxml2s.lib empty.obj)
  webassembly "$DEST/llvm.part"
  mv "$DEST/llvm.part" "$DEST/llvm"
  rm -f "$DEST/$NAME.tar.xz" "$DEST"/empty.*
  echo "LLVM $("$DEST/llvm/bin/llvm-config.exe" --version) installed in $DEST/llvm"
  exit 0 ;;
esac
curl -fL --retry 3 -C - -o "$DEST/$NAME.tar.xz" \
  "https://github.com/llvm/llvm-project/releases/download/llvmorg-$VERSION/$NAME.tar.xz"
# only what is needed to compile and link Fogu
tar -xJf "$DEST/$NAME.tar.xz" -C "$DEST/llvm.part" --strip-components 1 \
  "$NAME/bin/llvm-config" "$NAME/include/llvm" "$NAME/include/llvm-c" "$NAME/lib/libLLVM*"
mv "$DEST/llvm.part" "$DEST/llvm"
wrap_llvm_config "$DEST/llvm"
make_native
rm -f "$DEST/$NAME.tar.xz"
echo "LLVM $("$DEST/llvm/bin/llvm-config" --version) installed in $DEST/llvm"
