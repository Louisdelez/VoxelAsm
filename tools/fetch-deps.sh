#!/bin/sh
# Télécharge les composants Vulkan dans third_party/ (à l'intérieur du projet uniquement).
# Versions et empreintes SHA-256 figées : le script refuse un fichier qui ne correspond pas.
set -eu

ROOT=$(cd "$(dirname "$0")/.." && pwd)
TP="$ROOT/third_party"
DL="$TP/_downloads"
mkdir -p "$DL"

fetch() { # nom url sha256 dossier
    name=$1 url=$2 sum=$3 dest=$4
    if [ -d "$TP/$dest" ]; then
        echo "déjà présent : third_party/$dest"
        return
    fi
    if [ ! -f "$DL/$name" ]; then
        echo "téléchargement : $name"
        curl -fL --proto '=https' -o "$DL/$name.part" "$url"
        mv "$DL/$name.part" "$DL/$name"
    fi
    echo "$sum  $DL/$name" | shasum -a 256 -c -
    mkdir -p "$TP/$dest.tmp"
    tar -xf "$DL/$name" -C "$TP/$dest.tmp"
    mv "$TP/$dest.tmp" "$TP/$dest"
    echo "extrait : third_party/$dest"
}

fetch MoltenVK-macos.tar \
    https://github.com/KhronosGroup/MoltenVK/releases/download/v1.4.2/MoltenVK-macos.tar \
    f95765a6229cb7b915990a2890ce12ebe36a730b021545d3d52ae69ce4c4024e \
    moltenvk

fetch glslang-16.7.0-macos-universal-release.tar.gz \
    https://github.com/KhronosGroup/glslang/releases/download/16.7.0/glslang-16.7.0-macos-universal-release.tar.gz \
    acda3719606175cb4617ef6b510ddf5048d46b9106c7c4482c377b176cb43972 \
    glslang
