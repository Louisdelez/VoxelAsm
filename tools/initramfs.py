#!/usr/bin/python3
"""Le disque mémoire du caisson (archive cpio « newc » compressée en gzip, que Linux déballe au démarrage).

initramfs.py creer SORTIE INIT [MODULES [RACINES [ALPINE]]] : les dossiers /dev, /proc, /sys, /tmp, /etc, la
    console /dev/console, INIT en /init, les modules du dossier MODULES (s'il existe) dans /modules, les racines
    de confiance de TLS (RACINES.BIN, certificats DER bout à bout) en /etc/racines.bin, et l'archive ALPINE (le
    « minirootfs » d'Alpine Linux, .tar.gz : fichiers, dossiers et liens seulement) déballée dans /alpine.
initramfs.py modules INITRD DOSSIER NOM… : copie les modules NOM.ko de l'archive INITRD (cpio en gzip, comme le
    disque d'installation de Debian ; modules éventuellement compressés en xz) dans DOSSIER, décompressés."""

import gzip
import lzma
import os
import sys
import tarfile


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


def alpine(archive):
    """Les entrées cpio de l'archive tar, sous alpine/ (rien d'autre que fichiers, dossiers et liens symboliques ;
    aucun chemin qui sorte de alpine/)."""
    a = entree("alpine", 0o040755)
    with tarfile.open(archive, "r:gz") as t:
        for m in t.getmembers():
            nom = os.path.normpath(m.name)
            if nom == ".":
                continue
            if nom.startswith("..") or os.path.isabs(nom):
                raise SystemExit(f"alpine : chemin refusé : {m.name}")
            droits = m.mode & 0o7777
            if m.isdir():
                a += entree("alpine/" + nom, 0o040000 | droits)
            elif m.issym():
                a += entree("alpine/" + nom, 0o120000 | 0o777, m.linkname.encode())
            elif m.isfile():
                a += entree("alpine/" + nom, 0o100000 | droits, t.extractfile(m).read())
            else:
                raise SystemExit(f"alpine : entrée inattendue : {m.name}")
    return a


def creer(sortie, init, modules=None, racines=None, archive=None):
    with open(init, "rb") as f:
        programme = f.read()
    a = b""
    for d in ["dev", "proc", "sys", "tmp", "etc"]:
        a += entree(d, 0o040755)
    a += entree("dev/console", 0o020600, majeur=5, mineur=1)
    a += entree("init", 0o100755, programme)
    if modules and os.path.isdir(modules):
        a += entree("modules", 0o040755)
        for nom in sorted(os.listdir(modules)):
            if nom.endswith(".ko"):
                with open(os.path.join(modules, nom), "rb") as f:
                    a += entree("modules/" + nom, 0o100644, f.read())
    if racines and os.path.isfile(racines):
        with open(racines, "rb") as f:
            a += entree("etc/racines.bin", 0o100644, f.read())
    if archive and os.path.isfile(archive):
        a += alpine(archive)
    a += entree("TRAILER!!!", 0)
    a += b"\0" * (-len(a) % 512)
    with open(sortie, "wb") as f:
        f.write(gzip.compress(a, mtime=0))


def lire_cpio(d):
    """Les fichiers d'une archive cpio newc : (chemin, données)."""
    i = 0
    while i + 110 <= len(d):
        if d[i:i + 6] not in (b"070701", b"070702"):
            raise SystemExit("archive cpio illisible a %d" % i)
        champs = [int(d[i + 6 + 8 * k:i + 14 + 8 * k], 16) for k in range(13)]
        mode, taille, lnom = champs[1], champs[6], champs[11]
        nom = d[i + 110:i + 110 + lnom - 1].decode("utf-8", "replace")
        i += 110 + lnom
        i += -i % 4
        donnees = d[i:i + taille]
        i += taille
        i += -i % 4
        if nom == "TRAILER!!!":
            return
        if mode & 0o170000 == 0o100000:
            yield nom, donnees


def modules(initrd, dossier, noms):
    with open(initrd, "rb") as f:
        d = gzip.decompress(f.read())
    os.makedirs(dossier, exist_ok=True)
    trouves = {}
    for chemin, donnees in lire_cpio(d):
        base = os.path.basename(chemin)
        for n in noms:
            if base in (n + ".ko", n + ".ko.xz"):
                if base.endswith(".xz"):
                    donnees = lzma.decompress(donnees)
                trouves[n] = (chemin, donnees)
    for n in noms:
        if n not in trouves:
            raise SystemExit("module absent de %s : %s" % (initrd, n))
        chemin, donnees = trouves[n]
        with open(os.path.join(dossier, n + ".ko"), "wb") as f:
            f.write(donnees)
        print("module %s : %d octets (%s)" % (n, len(donnees), chemin))


if sys.argv[1] == "creer":
    creer(*sys.argv[2:7])
elif sys.argv[1] == "modules":
    modules(sys.argv[2], sys.argv[3], sys.argv[4:])
else:
    raise SystemExit(__doc__)
