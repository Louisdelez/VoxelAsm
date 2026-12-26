#!/usr/bin/python3
"""Assemble l'image disque du système : table MBR, partition 1 = volume FAT32 de démarrage (fait par
tools/fat32.py ou hdiutil, sans table), partition 2 = le magasin du monde (type 0x7F, vide : le noyau la prépare au premier démarrage).

    tools/image.py SORTIE VOLUME_FAT MAGASIN_MIO [garder]

Le volume FAT est placé à 1 Mio ; son champ « secteurs cachés » (et celui de sa copie) est mis à sa position.
Avec « garder », le contenu du magasin d'une SORTIE déjà là (même taille) est repris, même s'il commençait ailleurs
(la partition du système a grandi) : seul le système change. La place vide n'est pas écrite (trous).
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


def recopier(de, debut, longueur, vers, ou):
    """Recopie des octets d'un fichier dans un autre, sans écrire ceux qui sont à zéro."""
    morceau, fait = 1 << 20, 0
    while fait < longueur:
        de.seek(debut + fait)
        d = de.read(min(morceau, longueur - fait))
        if not d:
            sys.exit("fichier trop court : " + de.name)
        if d.count(0) != len(d):
            vers.seek(ou + fait)
            vers.write(d)
        fait += len(d)


def magasin_de(f):
    """La partition du magasin d'une image (premier secteur, nombre), si elle est là entière."""
    f.seek(0)
    m = f.read(SECTEUR)
    if m[510:512] != b"\x55\xaa" or m[466] != TYPE_MAGASIN:
        return None
    debut, n = struct.unpack_from("<II", m, 470)
    return (debut, n) if (debut + n) * SECTEUR <= f.seek(0, 2) else None


def main():
    sortie, volume, mio = sys.argv[1], sys.argv[2], int(sys.argv[3])
    fat = open(volume, "rb")
    entete = bytearray(fat.read(32 * SECTEUR))
    octets_fat = fat.seek(0, 2)
    if octets_fat % SECTEUR or entete[82:87] != b"FAT32" or entete[510:512] != b"\x55\xaa":
        sys.exit("pas un volume FAT32 : " + volume)
    secteurs_fat = octets_fat // SECTEUR
    struct.pack_into("<I", entete, 28, DEBUT)
    copie = struct.unpack_from("<H", entete, 50)[0]
    if 0 < copie < 32:
        struct.pack_into("<I", entete, copie * SECTEUR + 28, DEBUT)
    debut_magasin = -(-(DEBUT + secteurs_fat) // 2048) * 2048
    secteurs_magasin = mio * 2048
    total = debut_magasin + secteurs_magasin

    mbr = bytearray(SECTEUR)
    mbr[440:444] = os.urandom(4)  # signature du disque
    mbr[446:462] = entree(True, TYPE_FAT32, DEBUT, secteurs_fat)
    if mio:
        mbr[462:478] = entree(False, TYPE_MAGASIN, debut_magasin, secteurs_magasin)
    mbr[510:512] = b"\x55\xaa"

    with open(sortie + ".tmp", "wb") as f:
        f.truncate(total * SECTEUR)
        f.write(mbr)
        recopier(fat, 0, octets_fat, f, DEBUT * SECTEUR)
        f.seek(DEBUT * SECTEUR)
        f.write(entete)
        if len(sys.argv) > 4 and sys.argv[4] == "garder" and os.path.exists(sortie):
            with open(sortie, "rb") as ancien:
                m = magasin_de(ancien)
                if m and m[1] == secteurs_magasin:
                    recopier(ancien, m[0] * SECTEUR, m[1] * SECTEUR, f, debut_magasin * SECTEUR)
                else:
                    # Jamais un monde perdu sans le dire : l'ancienne image est mise de côté.
                    os.rename(sortie, sortie + ".ancien")
                    print(f"magasin d'une autre taille : ancienne image gardée dans {sortie}.ancien")
    os.replace(sortie + ".tmp", sortie)


main()
