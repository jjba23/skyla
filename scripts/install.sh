#!/usr/bin/env bash
# Skýla -- a standalone wallpaper engine for GTK4 Wayland desktops
#
# SPDX-License-Identifier: MIT
# Copyright © Josep Bigorra <jjbigorra@gmail.com>
#
# Install the engine and the part it loads at run time: the (skyla config)
# settings language, the documents and the licence.  A distribution recipe
# stages the same tree with --destdir, and a cross build names the binary it
# compiled with --binary.
set -euo pipefail
unset CDPATH

cd "$(dirname "${BASH_SOURCE[0]}")/.."
source_root=$PWD

usage() {
  cat <<'EOF'
Usage: scripts/install.sh [--prefix DIR] [--destdir DIR] [--binary PATH]
                          [--no-build]

  --prefix DIR   install prefix (default: /usr/local)
  --destdir DIR  staging root, as used by package recipes (or $DESTDIR)
  --binary PATH  install this skyla instead of building one
  --no-build     install the target/release/skyla already built
EOF
}

prefix=/usr/local
destdir=${DESTDIR:-}
binary=
build=1

while [[ $# -gt 0 ]]; do
  case "$1" in
    --prefix)
      [[ $# -ge 2 ]] || { usage >&2; exit 2; }
      prefix=$2
      shift 2
      ;;
    --prefix=*)
      prefix=${1#--prefix=}
      shift
      ;;
    --destdir)
      [[ $# -ge 2 ]] || { usage >&2; exit 2; }
      destdir=$2
      shift 2
      ;;
    --destdir=*)
      destdir=${1#--destdir=}
      shift
      ;;
    --binary)
      [[ $# -ge 2 ]] || { usage >&2; exit 2; }
      binary=$2
      build=0
      shift 2
      ;;
    --binary=*)
      binary=${1#--binary=}
      build=0
      shift
      ;;
    --no-build)
      build=0
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      printf 'install: unknown option %s\n' "$1" >&2
      usage >&2
      exit 2
      ;;
  esac
done

if [[ -n "$binary" ]]; then
  [[ $binary = /* ]] || binary=$source_root/$binary
else
  if [[ $build -eq 1 ]]; then
    cargo build --locked --release --bin skyla
  fi
  binary=$source_root/target/release/skyla
fi

[[ -x "$binary" ]] || {
  printf 'install: %s is missing; run without --no-build first\n' "$binary" >&2
  exit 1
}

if [[ -n "$destdir" ]]; then
  root=$destdir${prefix}
else
  root=$prefix
fi

install -Dm755 "$binary" "$root/bin/skyla"
# The settings language is installed next to the binary's prefix on purpose:
# Skýla looks for (skyla config) in $prefix/share/guile/site/3.0 before
# /usr/share, so an installation in a home directory is found without touching
# %load-path.
install -d "$root/share/guile/site/3.0"
cp -R "$source_root/scheme/skyla" "$root/share/guile/site/3.0/skyla"
install -Dm644 "$source_root/README.org" "$root/share/doc/skyla/README.org"
install -Dm644 "$source_root/NEWS.org" "$root/share/doc/skyla/NEWS.org"
install -Dm644 "$source_root/LICENSE" "$root/share/licenses/skyla/LICENSE"

printf 'installed skyla to %s/bin/skyla\n' "$root"
printf 'installed (skyla config) to %s\n' "$root/share/guile/site/3.0/skyla"
