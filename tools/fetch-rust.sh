#!/bin/sh
# Installe Rust (version fixée) dans tools/rust/, à l'intérieur du projet uniquement : pas de rustup, rien dans le
# dossier personnel, aucune variable d'environnement globale. Le Makefile appelle tools/rust/bin/cargo directement.
#
# Les archives viennent de static.rust-lang.org. L'empreinte du manifeste de la version est fixée ici (relevée le
# 2026-12-16) ; le manifeste donne à son tour l'empreinte de chaque archive, vérifiée avant installation.
set -eu

ROOT=$(cd "$(dirname "$0")/.." && pwd)
DEPS="$ROOT/tools/.deps/rust"
PREFIX="$ROOT/tools/rust"

RUST_VERSION=1.100.1
MANIFEST_SHA256=5b7037aed7436905b9c8ebc5af92554df9e045408a294a8f08f216ff7687d273
HOST=x86_64-apple-darwin
# paquet:cible ; les cibles du système : le chargeur (UEFI), le noyau (sans système, sans SSE) et le moteur du
# monde (x86_64-unknown-linux-musl : sa bibliothèque core est compilée avec SSE2 ; le moteur n'utilise que core,
# rien de Linux, et il est chargé par le noyau).
COMPONENTS="rustc:$HOST cargo:$HOST rust-std:$HOST rust-std:x86_64-unknown-uefi rust-std:x86_64-unknown-none
rust-std:x86_64-unknown-linux-musl llvm-tools-preview:$HOST"

if [ -x "$PREFIX/bin/cargo" ] && "$PREFIX/bin/rustc" --version | grep -q "^rustc $RUST_VERSION " \
    && [ -d "$PREFIX/lib/rustlib/x86_64-unknown-linux-musl" ]; then
    echo "déjà présent : tools/rust ($("$PREFIX/bin/rustc" --version))"
    exit 0
fi

mkdir -p "$DEPS"
MANIFEST="$DEPS/channel-rust-$RUST_VERSION.toml"
if [ ! -f "$MANIFEST" ]; then
    curl -fsSL --proto '=https' -o "$MANIFEST.part" "https://static.rust-lang.org/dist/channel-rust-$RUST_VERSION.toml"
    mv "$MANIFEST.part" "$MANIFEST"
fi
echo "$MANIFEST_SHA256  $MANIFEST" | shasum -a 256 -c - >/dev/null || { rm -f "$MANIFEST"; echo "manifeste refusé"; exit 1; }

# Adresse et empreinte d'un paquet, lues dans le manifeste (Python de macOS, mode isolé).
lookup() {
    /usr/bin/python3 -I - "$MANIFEST" "$1" "$2" <<'EOF'
import re, sys
text, pkg, target = open(sys.argv[1]).read(), sys.argv[2], sys.argv[3]
m = re.search(r'\[pkg\.%s\.target\.%s\]\navailable = true\n(?:.*\n)*?xz_url = "([^"]+)"\nxz_hash = "([0-9a-f]{64})"'
              % (re.escape(pkg), re.escape(target)), text)
if not m or not m.group(1).startswith("https://static.rust-lang.org/"):
    sys.exit("paquet introuvable : %s pour %s" % (pkg, target))
print(m.group(1), m.group(2))
EOF
}

rm -rf "$PREFIX"
mkdir -p "$PREFIX"
for c in $COMPONENTS; do
    pkg=${c%%:*}; target=${c#*:}
    set -- $(lookup "$pkg" "$target")
    url=$1; sha=$2
    archive="$DEPS/$(basename "$url")"
    if [ ! -f "$archive" ]; then
        echo "téléchargement : $(basename "$url")"
        curl -fsSL --proto '=https' -o "$archive.part" "$url"
        mv "$archive.part" "$archive"
    fi
    echo "$sha  $archive" | shasum -a 256 -c - >/dev/null || { rm -f "$archive"; echo "archive refusée : $archive"; exit 1; }
    dir="$DEPS/$(basename "$url" .tar.xz)"
    rm -rf "$dir"
    tar -xf "$archive" -C "$DEPS"
    sh "$dir/install.sh" --prefix="$PREFIX" --disable-ldconfig > "$DEPS/install-$pkg-$target.log" 2>&1
    rm -rf "$dir"
done
echo "installé : tools/rust ($("$PREFIX/bin/rustc" --version), $("$PREFIX/bin/cargo" --version))"
