#!/bin/sh
# Installs Fogu on Linux and macOS: downloads the compiler of the latest release, checks it, and adds it to the PATH.
#
#   curl -fsSL https://raw.githubusercontent.com/Edmilson-Soares/fogu/main/install.sh | sh
#   curl -fsSL https://raw.githubusercontent.com/Edmilson-Soares/fogu/main/install.sh | FOGU_VERSION=0.9.2 sh
#   sh install.sh --dir /opt/fogu/bin     another folder (the default is ~/.fogu/bin)
#   sh install.sh --no-path             does not change the files of the shell
#   sh install.sh --uninstall
#
# In a Unix shell of Windows, such as Git Bash, it runs install.ps1, the installer for Windows.
#
# It writes only to that folder (fogu, and its notices fogu-LICENSE and fogu-THIRD_PARTY_LICENSES) and, for the PATH, one line in the files of your shell. To update, run it again.
set -eu

REPO=Edmilson-Soares/fogu
DIR=${FOGU_INSTALL:-$HOME/.fogu/bin}
VERSION=${FOGU_VERSION:-latest}
MARK="# added by the Fogu installer"
set_path=1
uninstall=0
windows=

die() { printf 'error: %s\n' "$*" >&2; exit 1; }

while [ $# -gt 0 ]; do
  case $1 in
    --dir) [ $# -gt 1 ] || die "--dir needs a folder"; DIR=$2; windows="$windows -Dir"; shift ;;
    --no-path) set_path=0; windows="$windows -NoPath" ;;
    --uninstall) uninstall=1; windows="$windows -Uninstall" ;;
    *) die "unknown option: $1 (--dir <folder>, --no-path, --uninstall)" ;;
  esac
  shift
done
case $DIR in /*) ;; *) DIR=$PWD/$DIR ;; esac

case $(uname -s) in
  MINGW* | MSYS* | CYGWIN*)
    command -v powershell.exe >/dev/null 2>&1 || die "PowerShell is needed to install Fogu on Windows"
    # what the options say, in the words of install.ps1 (FOGU_VERSION and FOGU_INSTALL pass by themselves)
    case $windows in *" -Dir"*) windows=$(printf '%s' "$windows" | sed 's/ -Dir//g'); FOGU_INSTALL=$(cygpath -w "$DIR"); export FOGU_INSTALL ;; esac
    # the script comes by the input of this shell: what runs here must not read it
    powershell.exe -NoProfile -Command "\$ErrorActionPreference = 'Stop'; & ([scriptblock]::Create((Invoke-RestMethod 'https://raw.githubusercontent.com/$REPO/main/install.ps1' -UseBasicParsing)))$windows" </dev/null
    exit $? ;;
esac

profiles() {
  for f in "$HOME/.zshrc" "$HOME/.bashrc" "$HOME/.profile"; do
    if [ -f "$f" ]; then echo "$f"; fi
  done
  case ${SHELL:-} in
    */zsh) [ -f "$HOME/.zshrc" ] || echo "$HOME/.zshrc" ;;
    */bash) [ -f "$HOME/.bashrc" ] || echo "$HOME/.bashrc" ;;
  esac
}

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

if [ "$uninstall" = 1 ]; then
  rm -f "$DIR/fogu" "$DIR/fogu-LICENSE" "$DIR/fogu-THIRD_PARTY_LICENSES"
  echo "removed $DIR/fogu"
  profiles | while read -r f; do
    if grep -qsF "$MARK" "$f"; then
      grep -vF "$MARK" "$f" > "$tmp/profile" || true
      cat "$tmp/profile" > "$f"
      echo "removed the PATH line from $f"
    fi
  done
  exit 0
fi

if command -v curl >/dev/null 2>&1; then
  get() { curl -fsSL --proto '=https' "$1" -o "$2"; }
elif command -v wget >/dev/null 2>&1; then
  get() { wget -q "$1" -O "$2"; }
else
  die "curl or wget is needed"
fi

case $(uname -s) in
  Linux) system=linux ;;
  Darwin) system=macos ;;
  *) die "there is no Fogu for $(uname -s); on Windows use install.ps1" ;;
esac
case $(uname -m) in
  x86_64 | amd64) processor=x86_64 ;;
  arm64 | aarch64) processor=arm64 ;;
  *) die "there is no Fogu for the processor $(uname -m)" ;;
esac
# a terminal that runs through Rosetta says x86_64
if [ "$system" = macos ] && [ "$(sysctl -n sysctl.proc_translated 2>/dev/null || true)" = 1 ]; then processor=arm64; fi

if [ "$VERSION" = latest ]; then
  # the newest one, also if it is a beta
  if get "https://api.github.com/repos/$REPO/releases?per_page=1" "$tmp/releases" 2>/dev/null; then
    VERSION=$(tr ',' '\n' < "$tmp/releases" | sed -n 's/.*"tag_name": *"v\([^"]*\)".*/\1/p' | head -n 1)
  # the API answers a limited number of times to each network; the feed has no limit
  elif get "https://github.com/$REPO/releases.atom" "$tmp/releases"; then
    # it also has the tags whose files are not there yet: the newest one with files
    VERSION=
    for v in $(sed -n 's|.*/releases/tag/v\([0-9A-Za-z.-]*\)".*|\1|p' "$tmp/releases" | head -n 5); do
      if get "https://github.com/$REPO/releases/download/v$v/SHA256SUMS" "$tmp/SHA256SUMS" 2>/dev/null; then VERSION=$v; break; fi
    done
  else
    die "cannot ask GitHub for the latest version: choose one with FOGU_VERSION"
  fi
  [ -n "$VERSION" ] || die "there is no release yet"
fi
VERSION=${VERSION#v}
case $VERSION in *[!0-9A-Za-z.-]* | "") die "invalid version: $VERSION" ;; esac

name=fogu-$VERSION-$system-$processor
url=https://github.com/$REPO/releases/download/v$VERSION
echo "downloading Fogu $VERSION for $system $processor"
get "$url/$name.tar.gz" "$tmp/$name.tar.gz" || die "download failed: $url/$name.tar.gz"
get "$url/SHA256SUMS" "$tmp/SHA256SUMS" || die "download failed: $url/SHA256SUMS"
expected=$(awk -v file="$name.tar.gz" '$2 == file || $2 == "*" file { print $1 }' "$tmp/SHA256SUMS")
if command -v sha256sum >/dev/null 2>&1; then
  actual=$(sha256sum "$tmp/$name.tar.gz")
else
  actual=$(shasum -a 256 "$tmp/$name.tar.gz")
fi
actual=${actual%% *}
[ -n "$expected" ] && [ "$expected" = "$actual" ] || die "the file is not the published one (sha256 $actual, expected ${expected:-none})"

tar -xzf "$tmp/$name.tar.gz" -C "$tmp"
fogu=$tmp/$name/fogu
"$fogu" --version >/dev/null 2>"$tmp/problem" || { cat "$tmp/problem" >&2; die "Fogu $VERSION does not run on this system"; }
mkdir -p "$DIR" 2>/dev/null && [ -w "$DIR" ] || die "cannot write to $DIR: choose another folder with --dir"
# Fogu 0.8, another program with the same name, says only its version
if [ -x "$DIR/fogu" ]; then
  case $("$DIR/fogu" --version 2>/dev/null || true) in
    0.[0-8].*) mv "$DIR/fogu" "$DIR/fogu-0.8"; echo "kept the Fogu that was there as $DIR/fogu-0.8" ;;
  esac
fi
# a new file and not the old one changed: it may be running
cp "$fogu" "$DIR/.fogu.new"
mv -f "$DIR/.fogu.new" "$DIR/fogu"
# the notices that have to go with the compiler and with the programs that it makes
for notice in LICENSE THIRD_PARTY_LICENSES; do
  if [ -f "$tmp/$name/$notice" ]; then cp "$tmp/$name/$notice" "$DIR/fogu-$notice"; fi
done
echo "installed $DIR/fogu ($("$DIR/fogu" --version))"

command -v cc >/dev/null 2>&1 || command -v gcc >/dev/null 2>&1 || command -v clang >/dev/null 2>&1 || {
  if [ "$system" = macos ]; then how="xcode-select --install"; else how="your package manager, such as: sudo apt install gcc"; fi
  echo "note: 'fogu build' also needs a C compiler: $how"
}

case ":$PATH:" in *":$DIR:"*)
  found=$(command -v fogu 2>/dev/null || true)
  if [ -n "$found" ] && [ "$found" != "$DIR/fogu" ]; then
    # another fogu comes first, such as Fogu 0.8 in another folder: it is not changed
    echo "note: in this terminal 'fogu' is $found ($("$found" --version 2>/dev/null || echo "unknown version")), which comes first in the PATH"
    echo "in this terminal, run:  export PATH=\"$DIR:\$PATH\""
    echo "then try:  fogu --version"
  else
    echo "try: fogu --version"
  fi
  exit 0 ;;
esac
if [ "$set_path" = 1 ]; then
  profiles | while read -r f; do
    grep -qsF "$MARK" "$f" || { printf '\nexport PATH="%s:$PATH" %s\n' "$DIR" "$MARK" >> "$f"; echo "added to the PATH in $f"; }
  done
fi
echo "in this terminal, run:  export PATH=\"$DIR:\$PATH\""
echo "then try:  fogu --version"
