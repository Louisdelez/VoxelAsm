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
SHA256=2860e6d2bfd2bfc625c2bdda26ec3aaa2e87efbb44ba99d8b52ad50ee093b99d        # ./netboot/debian-installer/amd64/linux
SHA256_INITRD=d7615e572d6704c68bfc6c22b0e9fcc3e0c22691d94666645e3809480d66127f # ./netboot/debian-installer/amd64/initrd.gz
D="$ROOT/tools/linux"
mkdir -p "$D"

# prendre NOM EMPREINTE : télécharge netboot/debian-installer/amd64/NOM dans tools/linux/NOM-debian-DATE
prendre() {
    F="$D/$1-debian-$DATE"
    if [ ! -f "$F" ]; then
        echo "téléchargement : $1 de Debian 13 ($DATE)"
        curl -fL --proto '=https' -o "$F.part" "$URL/netboot/debian-installer/amd64/$1"
        echo "$2  $F.part" | shasum -a 256 -c - >/dev/null || { rm -f "$F.part"; echo "empreinte fausse : $1"; exit 1; }
        mv "$F.part" "$F"
    fi
    echo "$2  $F" | shasum -a 256 -c - >/dev/null
}
prendre linux "$SHA256"
ln -sf "linux-debian-$DATE" "$D/linux"
echo "linux : $(wc -c < "$D/linux" | tr -d ' ') octets (Debian 13, $DATE)"
# Le disque d'installation réseau : on n'en garde que les modules de la carte réseau virtio (même noyau).
prendre initrd.gz "$SHA256_INITRD"
/usr/bin/python3 -I "$ROOT/tools/initramfs.py" modules "$D/initrd.gz-debian-$DATE" "$D/modules" failover net_failover virtio_net
