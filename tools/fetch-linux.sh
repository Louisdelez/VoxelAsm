#!/bin/sh
# Télécharge un noyau Linux pour essayer le caisson (la machine virtuelle du monde) : le noyau d'installation
# réseau de Debian 13 (trixie), pris dans l'archive figée snapshot.debian.org, empreinte vérifiée (celle de la
# liste SHA256SUMS de Debian, fixée ici). Il va dans tools/linux/ (ignoré par git) ; make le copie dans
# VOXELASM/A/CAISSON/LINUX.BIN. Licence du noyau : GPL-2.0 ; ses sources : https://snapshot.debian.org
# (paquet linux, même date).
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
DATE=20251201T000000Z
URL=https://snapshot.debian.org/archive/debian/$DATE/dists/trixie/main/installer-amd64/current/images
SHA256=2860e6d2bfd2bfc625c2bdda26ec3aaa2e87efbb44ba99d8b52ad50ee093b99d   # ./netboot/debian-installer/amd64/linux
D="$ROOT/tools/linux"
F="$D/linux-debian-$DATE"
mkdir -p "$D"
if [ ! -f "$F" ]; then
    echo "téléchargement : noyau Linux de Debian 13 ($DATE)"
    curl -fL --proto '=https' -o "$F.part" "$URL/netboot/debian-installer/amd64/linux"
    echo "$SHA256  $F.part" | shasum -a 256 -c - >/dev/null || { rm -f "$F.part"; echo "empreinte fausse"; exit 1; }
    mv "$F.part" "$F"
fi
echo "$SHA256  $F" | shasum -a 256 -c - >/dev/null
ln -sf "linux-debian-$DATE" "$D/linux"
echo "linux : $(wc -c < "$F" | tr -d ' ') octets (Debian 13, $DATE)"
