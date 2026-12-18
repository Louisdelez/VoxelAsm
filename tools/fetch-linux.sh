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
/usr/bin/python3 -I "$ROOT/tools/initramfs.py" modules "$D/initrd.gz-debian-$DATE" "$D/modules" failover net_failover virtio_net \
    crc16 mbcache crc32c_generic
# Le disque du caisson : virtio_blk et ext4 (avec jbd2), dans deux paquets de l'installateur de Debian (même
# noyau ; empreintes : celles de son index dists/trixie/main/debian-installer/binary-amd64/Packages).
POOL=https://snapshot.debian.org/archive/debian/$DATE/pool/main/l/linux-signed-amd64
# udeb NOM EMPREINTE : NOM-6.12.57+deb13-amd64-di_6.12.57-1_amd64.udeb dans tools/linux/
udeb() {
    F="$D/$1-6.12.57+deb13-amd64-di_6.12.57-1_amd64.udeb"
    if [ ! -f "$F" ]; then
        echo "téléchargement : $1 (installateur de Debian 13, $DATE)"
        curl -fL --proto '=https' -o "$F.part" "$POOL/$1-6.12.57%2Bdeb13-amd64-di_6.12.57-1_amd64.udeb"
        echo "$2  $F.part" | shasum -a 256 -c - >/dev/null || { rm -f "$F.part"; echo "empreinte fausse : $1"; exit 1; }
        mv "$F.part" "$F"
    fi
    echo "$2  $F" | shasum -a 256 -c - >/dev/null
}
udeb scsi-modules d5c56625ff3933fc9e378fd5cbf8b01ad30a8af88b3b664a1618d312c77d3d3b
udeb ext4-modules ab58d610648521c3fe426086df75748e1d280946643ddc9c8ee46a61ddd9e6a4
/usr/bin/python3 -I "$ROOT/tools/initramfs.py" modules "$D/scsi-modules-6.12.57+deb13-amd64-di_6.12.57-1_amd64.udeb" "$D/modules" virtio_blk
/usr/bin/python3 -I "$ROOT/tools/initramfs.py" modules "$D/ext4-modules-6.12.57+deb13-amd64-di_6.12.57-1_amd64.udeb" "$D/modules" jbd2 ext4

# Alpine Linux (« minirootfs » : busybox, musl, apk), les logiciels du caisson : déballé dans son disque mémoire
# (/alpine), Linux y entre par la commande alpine. Empreinte : celle de latest-releases.yaml d'Alpine, fixée
# ici. Licences : celles de ses paquets (busybox GPL-2.0, musl MIT, apk-tools GPL-2.0) ; sources :
# https://gitlab.alpinelinux.org/alpine/aports (même version).
ALPINE=3.25.1
SHA256_ALPINE=b1382140c8e6c1b83d2aa7a1e2f1ea96d049110e9e75f79ea64af63ec0fa5a53
F="$D/alpine-minirootfs-$ALPINE-x86_64.tar.gz"
if [ ! -f "$F" ]; then
    echo "téléchargement : Alpine $ALPINE (minirootfs)"
    curl -fL --proto '=https' -o "$F.part" "https://dl-cdn.alpinelinux.org/alpine/v${ALPINE%.*}/releases/x86_64/alpine-minirootfs-$ALPINE-x86_64.tar.gz"
    echo "$SHA256_ALPINE  $F.part" | shasum -a 256 -c - >/dev/null || { rm -f "$F.part"; echo "empreinte fausse : Alpine"; exit 1; }
    mv "$F.part" "$F"
fi
echo "$SHA256_ALPINE  $F" | shasum -a 256 -c - >/dev/null
ln -sf "alpine-minirootfs-$ALPINE-x86_64.tar.gz" "$D/alpine.tar.gz"
echo "alpine : $(wc -c < "$F" | tr -d ' ') octets (Alpine $ALPINE)"
