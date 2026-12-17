#!/bin/sh
# Construit l'émulateur QEMU (x86-64) et le firmware UEFI OVMF dans tools/qemu/,
# pour tester BOOTX64.EFI avec un vrai firmware UEFI (make qemu).
#
# Tout reste dans le projet : sources et compilation dans tools/.deps/, résultat dans tools/qemu/.
# Seuls les outils de macOS sont utilisés (clang, /usr/bin/python3, make) ; rien n'est installé ailleurs.
# Les bibliothèques (glib, pixman, libslirp) sont compilées en statique : le binaire QEMU ne dépend que de macOS.
# libslirp donne le réseau « user » (DHCP, DNS, accès à Internet et au Mac par 10.0.2.2) des essais du réseau.
set -eu

ROOT=$(cd "$(dirname "$0")/.." && pwd)
DEPS="$ROOT/tools/.deps"
PREFIX="$ROOT/tools/qemu"
PY=/usr/bin/python3

QEMU_V=11.1.4;   QEMU_SHA256=2ec793f6eb71425797906837e05f7539df2ba580810d5bcfcbb06f2dc9b07458   # relevée au 1er téléchargement
GLIB_V=2.90.2;   GLIB_SHA256=edf473b4f5ee70a31d2410622ee605dc4a2c8c46dbc0ec53c9abbaf3960232fd   # publiée par GNOME
PIXMAN_V=0.46.4; PIXMAN_SHA512=83b133e7969ba34f883f4e08dcc5d388c4397f43ce836c191c05945fe77c16ff501d531600780c12678a0d08105828a6bdeff2156b63f9c1a84087bc7f40ae9f
PKGCONF_V=3.0.11; PKGCONF_SHA256=d0cd841bc8e55b9da888106c00dc256d05b7d1d8e5a46f4be4eb4c5125bd2dc4  # relevée au 1er téléchargement
TOMLI_V=2.5.0;   TOMLI_SHA256=32a7b79ac57a2e83670ce329ccf675798bc5a2094783a63676866b70503f2e2b    # publiée par PyPI
SLIRP_V=4.9.8;   SLIRP_SHA256=8e6419aba575d9b35a188ae3c1f2c4ba5140469100823561122bd890e5b94bae   # relevée au 1er téléchargement
NINJA_V=1.13.2;  NINJA_SHA256=c99048673aa765960a99cf10c6ddb9f1fad506099ff0a0e137ad8960a88f321b    # publiée sur GitHub

if [ -x "$PREFIX/bin/qemu-system-x86_64" ] && "$PREFIX/bin/qemu-system-x86_64" -netdev help 2>/dev/null | grep -qx user; then
    echo "déjà présent : tools/qemu ($("$PREFIX/bin/qemu-system-x86_64" --version | head -1))"
    exit 0
fi

# Environnement fermé : pas de /usr/local, pas de pkg-config du système.
export PATH="$PREFIX/bin:$DEPS/venv/bin:/usr/bin:/bin:/usr/sbin:/sbin"
export PKG_CONFIG_LIBDIR="$PREFIX/lib/pkgconfig"
unset PKG_CONFIG_PATH CPATH LIBRARY_PATH
JOBS=$(sysctl -n hw.ncpu)
mkdir -p "$DEPS" "$PREFIX/bin"
cd "$DEPS"

fetch() { # fichier url algo empreinte
    if [ ! -f "$1" ]; then
        echo "téléchargement : $1"
        curl -fL --proto '=https' -o "$1.part" "$2"
        mv "$1.part" "$1"
    fi
    echo "$4  $1" | shasum -a "$3" -c -
}
unpack() { [ -d "$1" ] || tar -xf "$1.tar.xz"; }

fetch qemu-$QEMU_V.tar.xz https://download.qemu.org/qemu-$QEMU_V.tar.xz 256 $QEMU_SHA256
fetch glib-$GLIB_V.tar.xz https://download.gnome.org/sources/glib/${GLIB_V%.*}/glib-$GLIB_V.tar.xz 256 $GLIB_SHA256
fetch pixman-$PIXMAN_V.tar.xz https://www.cairographics.org/releases/pixman-$PIXMAN_V.tar.xz 512 $PIXMAN_SHA512
fetch pkgconf-$PKGCONF_V.tar.xz https://distfiles.ariadne.space/pkgconf/pkgconf-$PKGCONF_V.tar.xz 256 $PKGCONF_SHA256
fetch tomli-$TOMLI_V-py3-none-any.whl https://files.pythonhosted.org/packages/py3/t/tomli/tomli-$TOMLI_V-py3-none-any.whl 256 $TOMLI_SHA256
fetch libslirp-v$SLIRP_V.tar.gz https://gitlab.freedesktop.org/slirp/libslirp/-/archive/v$SLIRP_V/libslirp-v$SLIRP_V.tar.gz 256 $SLIRP_SHA256
fetch ninja-mac.zip https://github.com/ninja-build/ninja/releases/download/v$NINJA_V/ninja-mac.zip 256 $NINJA_SHA256
for d in qemu-$QEMU_V glib-$GLIB_V pixman-$PIXMAN_V pkgconf-$PKGCONF_V; do unpack $d; done
[ -d libslirp-v$SLIRP_V ] || tar -xzf libslirp-v$SLIRP_V.tar.gz

# ninja (binaire officiel), meson (fourni dans les sources de QEMU) et tomli (lu par la configuration
# de QEMU ; intégré à Python seulement à partir de 3.11) dans un venv du projet.
[ -x "$PREFIX/bin/ninja" ] || unzip -o -q ninja-mac.zip -d "$PREFIX/bin"
if [ ! -x "$DEPS/venv/bin/meson" ]; then
    "$PY" -m venv "$DEPS/venv"
    "$DEPS/venv/bin/pip" install --quiet --no-index "$DEPS"/qemu-$QEMU_V/python/wheels/meson-*.whl
fi
"$DEPS/venv/bin/python3" -c "import tomli" 2>/dev/null || \
    "$DEPS/venv/bin/pip" install --quiet --no-index "$DEPS/tomli-$TOMLI_V-py3-none-any.whl"

meson_build() { # dossier options...
    src=$1; shift
    echo "compilation : $src"
    rm -rf "$DEPS/$src/_build"
    meson setup "$DEPS/$src/_build" "$DEPS/$src" --prefix="$PREFIX" --libdir=lib \
        --buildtype=release -Ddefault_library=static "$@" > "$DEPS/$src.log" 2>&1 \
        || { tail -30 "$DEPS/$src.log"; exit 1; }
    ninja -C "$DEPS/$src/_build" -j"$JOBS" install >> "$DEPS/$src.log" 2>&1 \
        || { tail -30 "$DEPS/$src.log"; exit 1; }
}

[ -x "$PREFIX/bin/pkg-config" ] || {
    meson_build pkgconf-$PKGCONF_V
    ln -sf pkgconf "$PREFIX/bin/pkg-config"
}
[ -f "$PREFIX/lib/pkgconfig/pixman-1.pc" ] || \
    meson_build pixman-$PIXMAN_V -Dtests=disabled -Ddemos=disabled -Dgtk=disabled -Dlibpng=disabled
[ -f "$PREFIX/lib/pkgconfig/glib-2.0.pc" ] || \
    meson_build glib-$GLIB_V -Dtests=false -Dintrospection=disabled -Dman-pages=disabled \
        -Ddocumentation=false -Dnls=disabled -Dselinux=disabled -Dxattr=false \
        -Dlibmount=disabled -Dsysprof=disabled -Dglib_debug=disabled \
        --force-fallback-for=intl   # sinon glib prend libintl de Homebrew dans /usr/local
[ -f "$PREFIX/lib/pkgconfig/slirp.pc" ] || meson_build libslirp-v$SLIRP_V

echo "compilation : qemu-$QEMU_V (x86_64, peut prendre 15 à 30 minutes)"
rm -rf "$DEPS/qemu-$QEMU_V/_build"
mkdir -p "$DEPS/qemu-$QEMU_V/_build"
cd "$DEPS/qemu-$QEMU_V/_build"
../configure --prefix="$PREFIX" --python="$DEPS/venv/bin/python3" --target-list=x86_64-softmmu \
    --without-default-features --enable-cocoa --enable-hvf --enable-pixman --enable-slirp \
    --enable-install-blobs --disable-docs --disable-werror \
    > "$DEPS/qemu-$QEMU_V.log" 2>&1 || { tail -40 "$DEPS/qemu-$QEMU_V.log"; exit 1; }
make -j"$JOBS" install >> "$DEPS/qemu-$QEMU_V.log" 2>&1 || { tail -40 "$DEPS/qemu-$QEMU_V.log"; exit 1; }

# Contrôle d'isolation : QEMU ne doit dépendre que de bibliothèques de macOS.
foreign=$(otool -L "$PREFIX/bin/qemu-system-x86_64" | tail -n +2 | grep -v -E '^[[:space:]]+(/usr/lib/|/System/)' || true)
if [ -n "$foreign" ]; then
    echo "ERREUR : QEMU dépend de bibliothèques hors de macOS :"; echo "$foreign"
    rm -f "$PREFIX/bin/qemu-system-x86_64"
    exit 1
fi
echo "construit : $("$PREFIX/bin/qemu-system-x86_64" --version | head -1)"
ls "$PREFIX/share/qemu" | grep -i edk2-x86_64
