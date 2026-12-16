#!/usr/bin/python3
"""Assemble l'image disque du système : table MBR, partition 1 = volume FAT32 de démarrage (fait par hdiutil,
sans table), partition 2 = le magasin du monde (type 0x7F, vide : le noyau la prépare au premier démarrage).

    tools/image.py SORTIE VOLUME_FAT MAGASIN_MIO [garder]

Le volume FAT est placé à 1 Mio ; son champ « secteurs cachés » (et celui de sa copie) est mis à sa position.
Avec « garder », le contenu du magasin d'une SORTIE déjà là (même taille) est repris : seul le système change.
"""
import os
import struct
import sys

SECTEUR = 512
DEBUT = 2048  # 1 Mio
TYPE_FAT32 = 0x0C
TYPE_MAGASIN = 0x7F


def entree(actif, genre, debut, taille):
    # Adresses CHS hors d'usage (0xFE 0xFF 0xFF) : seules comptent les adresses LBA.
    return struct.pack("<B3sB3sII", 0x80 if actif else 0, b"\xfe\xff\xff", genre, b"\xfe\xff\xff", debut, taille)


def main():
    sortie, volume, mio = sys.argv[1], sys.argv[2], int(sys.argv[3])
    fat = bytearray(open(volume, "rb").read())
    if len(fat) % SECTEUR or fat[82:87] != b"FAT32" or fat[510:512] != b"\x55\xaa":
        sys.exit("pas un volume FAT32 : " + volume)
    secteurs_fat = len(fat) // SECTEUR
    struct.pack_into("<I", fat, 28, DEBUT)
    copie = struct.unpack_from("<H", fat, 50)[0]
    if 0 < copie < 32:
        struct.pack_into("<I", fat, copie * SECTEUR + 28, DEBUT)
    debut_magasin = -(-(DEBUT + secteurs_fat) // 2048) * 2048
    secteurs_magasin = mio * 2048
    total = debut_magasin + secteurs_magasin

    mbr = bytearray(SECTEUR)
    mbr[440:444] = os.urandom(4)  # signature du disque
    mbr[446:462] = entree(True, TYPE_FAT32, DEBUT, secteurs_fat)
    if mio:
        mbr[462:478] = entree(False, TYPE_MAGASIN, debut_magasin, secteurs_magasin)
    mbr[510:512] = b"\x55\xaa"

    ancien = None
    if len(sys.argv) > 4 and sys.argv[4] == "garder" and os.path.exists(sortie):
        with open(sortie, "rb") as f:
            if f.read(SECTEUR)[462:478] == mbr[462:478]:
                f.seek(debut_magasin * SECTEUR)
                ancien = f.read(secteurs_magasin * SECTEUR)
    with open(sortie + ".tmp", "wb") as f:
        f.write(mbr)
        f.seek(DEBUT * SECTEUR)
        f.write(fat)
        if ancien:
            f.seek(debut_magasin * SECTEUR)
            f.write(ancien)
        f.truncate(total * SECTEUR)
    os.replace(sortie + ".tmp", sortie)


main()
