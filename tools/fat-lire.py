#!/usr/bin/python3
"""fat-lire.py IMAGE CHEMIN : écrit sur la sortie le fichier CHEMIN (« /dossier/nom.txt », noms longs compris)
de la première partition FAT32 (table MBR ou GPT) de l'image IMAGE, sans la monter. Code 1 si le fichier est absent."""

import mmap
import struct
import sys


def main():
    image, chemin = sys.argv[1], sys.argv[2]
    with open(image, "rb") as f:
        d = mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ)  # l'image peut être grande : rien n'est lu d'avance
    # Première partition de la table MBR (sinon : pas de table, le volume commence au secteur 0).
    debut = 0
    if d[510:512] == b"\x55\xaa" and d[446 + 4] != 0 and d[3:11] != b"MSDOS5.0":
        debut = struct.unpack_from("<I", d, 446 + 8)[0] * 512
        # Table GPT (MBR protecteur) : la première partition de la table GPT.
        if d[446 + 4] == 0xEE and d[512:520] == b"EFI PART":
            entrees = struct.unpack_from("<Q", d, 512 + 72)[0] * 512
            debut = struct.unpack_from("<Q", d, entrees + 32)[0] * 512
    if debut % mmap.ALLOCATIONGRANULARITY == 0:
        with open(image, "rb") as f:
            v = mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ, offset=debut)
    else:
        v = d[debut:]
    octets_secteur, secteurs_amas, reserves, fats = struct.unpack_from("<HBHB", v, 11)
    taille_fat = struct.unpack_from("<I", v, 36)[0]
    racine = struct.unpack_from("<I", v, 44)[0]
    amas = octets_secteur * secteurs_amas
    fat = v[reserves * octets_secteur:(reserves + taille_fat) * octets_secteur]
    donnees = (reserves + fats * taille_fat) * octets_secteur

    def chaine(n):
        while 2 <= n < 0x0FFFFFF8:
            yield v[donnees + (n - 2) * amas:donnees + (n - 1) * amas]
            n = struct.unpack_from("<I", fat, n * 4)[0] & 0x0FFFFFFF

    def entrees(n):
        long = []
        for bloc in chaine(n):
            for i in range(0, len(bloc), 32):
                e = bloc[i:i + 32]
                if e[0] == 0:
                    return
                if e[0] == 0xE5:
                    long = []
                    continue
                if e[11] == 0x0F:
                    parts = e[1:11] + e[14:26] + e[28:32]
                    long.insert(0, parts.decode("utf-16-le").split("\x00")[0].replace("￿", ""))
                    continue
                if e[11] & 0x08:  # étiquette du volume
                    long = []
                    continue
                court = e[0:8].decode("latin-1").rstrip() + ("." + e[8:11].decode("latin-1").rstrip() if e[8:11].strip() else "")
                nom = "".join(long) or court
                long = []
                premier = (struct.unpack_from("<H", e, 20)[0] << 16) | struct.unpack_from("<H", e, 26)[0]
                yield nom, e[11], premier, struct.unpack_from("<I", e, 28)[0]

    n = racine
    morceaux = [m for m in chemin.split("/") if m]
    for k, m in enumerate(morceaux):
        trouve = next((x for x in entrees(n) if x[0].lower() == m.lower()), None)
        if trouve is None:
            sys.exit(1)
        nom, attributs, premier, taille = trouve
        if k == len(morceaux) - 1:
            sys.stdout.buffer.write(b"".join(chaine(premier))[:taille])
            return
        n = premier


main()
