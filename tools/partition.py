#!/usr/bin/python3
"""Copie une partition d'une image disque (table MBR ou GPT) dans un fichier, sans écrire la place vide (trous).

    tools/partition.py IMAGE NUMERO SORTIE
"""
import struct
import sys

TS = 512


def main():
    image, numero, sortie = sys.argv[1], int(sys.argv[2]), sys.argv[3]
    with open(image, "rb") as f, open(sortie, "wb") as s:
        d = f.read(34 * TS)
        if d[TS : TS + 8] == b"EFI PART":
            table, = struct.unpack_from("<Q", d, TS + 72)
            f.seek(table * TS + 128 * (numero - 1))
            debut, dernier = struct.unpack_from("<QQ", f.read(128), 32)
            n = dernier + 1 - debut
        else:
            debut, n = struct.unpack_from("<II", d, 446 + 16 * (numero - 1) + 8)
        s.truncate(n * TS)
        fait = 0
        while fait < n * TS:
            f.seek(debut * TS + fait)
            m = f.read(min(1 << 20, n * TS - fait))
            if not m:
                sys.exit("image trop courte")
            if m.count(0) != len(m):
                s.seek(fait)
                s.write(m)
            fait += len(m)


main()
