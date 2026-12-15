#!/bin/sh
# Télécharge et compile NASM dans tools/nasm/ (à l'intérieur du projet uniquement).
# NASM ne publie pas d'empreinte : celle-ci a été relevée au premier téléchargement (2026-12-15)
# et le script refuse toute archive différente.
set -eu

ROOT=$(cd "$(dirname "$0")/.." && pwd)
DEPS="$ROOT/tools/.deps"
PREFIX="$ROOT/tools/nasm"

NASM_VERSION=3.02
NASM_URL="https://www.nasm.us/pub/nasm/releasebuilds/$NASM_VERSION/nasm-$NASM_VERSION.tar.xz"
NASM_SHA256=87336eba53b4acfe917424ab5d500d2b0054d9f5148d35c2273ccf2cfb712f0d

if [ -x "$PREFIX/bin/nasm" ]; then
    echo "déjà présent : tools/nasm ($("$PREFIX/bin/nasm" -v))"
    exit 0
fi

mkdir -p "$DEPS"
ARCHIVE="$DEPS/nasm-$NASM_VERSION.tar.xz"
if [ ! -f "$ARCHIVE" ]; then
    echo "téléchargement : nasm-$NASM_VERSION.tar.xz"
    curl -fL --proto '=https' -o "$ARCHIVE.part" "$NASM_URL"
    mv "$ARCHIVE.part" "$ARCHIVE"
fi
echo "$NASM_SHA256  $ARCHIVE" | shasum -a 256 -c -

rm -rf "$DEPS/nasm-$NASM_VERSION"
tar -xf "$ARCHIVE" -C "$DEPS"
cd "$DEPS/nasm-$NASM_VERSION"
CC=clang ./configure --prefix="$PREFIX" > "$DEPS/configure.log" 2>&1
make -j"$(sysctl -n hw.ncpu)" nasm > "$DEPS/make.log" 2>&1
mkdir -p "$PREFIX/bin"
cp nasm "$PREFIX/bin/nasm"
cp LICENSE "$PREFIX/LICENSE"
echo "construit : tools/nasm/bin/nasm ($("$PREFIX/bin/nasm" -v))"
