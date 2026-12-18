#!/usr/bin/python3
"""initramfs.py SORTIE INIT : le disque mémoire du caisson (archive cpio « newc » compressée en gzip, que Linux
déballe au démarrage) : les dossiers /dev, /proc, /sys, /tmp, la console /dev/console, et INIT en /init."""

import gzip
import sys


def entree(nom, mode, donnees=b"", majeur=0, mineur=0, ino=[100]):
    ino[0] += 1
    nom = nom.encode() + b"\0"
    champs = [ino[0], mode, 0, 0, 1, 0, len(donnees), 0, 0, majeur, mineur, len(nom), 0]
    t = b"070701" + b"".join(b"%08X" % c for c in champs)
    t += nom
    t += b"\0" * (-len(t) % 4)
    t += donnees
    t += b"\0" * (-len(t) % 4)
    return t


def main():
    sortie, init = sys.argv[1], sys.argv[2]
    with open(init, "rb") as f:
        programme = f.read()
    a = b""
    for d in ["dev", "proc", "sys", "tmp"]:
        a += entree(d, 0o040755)
    a += entree("dev/console", 0o020600, majeur=5, mineur=1)
    a += entree("init", 0o100755, programme)
    a += entree("TRAILER!!!", 0)
    a += b"\0" * (-len(a) % 512)
    with open(sortie, "wb") as f:
        f.write(gzip.compress(a, mtime=0))


main()
