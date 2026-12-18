#!/usr/bin/python3 -I
"""La racine des programmes Linux lancés par VoxelAsm sans machine virtuelle (`/SYSTEME/LINUX`) : quelques
fichiers d'Alpine Linux (son minirootfs, `tools/linux/alpine.tar.gz`), copiés sur la partition du système.

La partition est en FAT32, sans liens symboliques : un lien de l'archive devient une copie de sa cible.
Seuls les fichiers nommés ici sont copiés (pas d'extraction de toute l'archive).

    racine-linux.py ARCHIVE DOSSIER
"""
import os
import posixpath
import shutil
import sys
import tarfile

# busybox (lié dynamiquement à musl) et son interprète ; quelques fichiers de /etc.
FICHIERS = [
    "bin/busybox",
    "lib/ld-musl-x86_64.so.1",
    "lib/libc.musl-x86_64.so.1",
    "etc/alpine-release",
    "etc/os-release",
    "etc/hostname",
    "etc/passwd",
    "etc/group",
]


def membre(archive, nom, profondeur=0):
    """Le fichier ordinaire de l'archive à ce chemin, liens symboliques suivis."""
    if profondeur > 8:
        raise SystemExit(f"{nom} : trop de liens")
    m = archive.getmember("./" + nom)
    if m.issym():
        cible = posixpath.normpath(posixpath.join(posixpath.dirname(nom), m.linkname)).lstrip("/")
        return membre(archive, cible, profondeur + 1)
    if not m.isfile():
        raise SystemExit(f"{nom} : pas un fichier")
    return m


def main():
    archive_chemin, dossier = sys.argv[1], sys.argv[2]
    if os.path.isdir(dossier):
        shutil.rmtree(dossier)
    with tarfile.open(archive_chemin, "r:gz") as archive:
        for nom in FICHIERS:
            m = membre(archive, nom)
            destination = os.path.join(dossier, *nom.split("/"))
            os.makedirs(os.path.dirname(destination), exist_ok=True)
            with archive.extractfile(m) as source, open(destination, "wb") as sortie:
                shutil.copyfileobj(source, sortie)
    print(f"Racine Linux : {len(FICHIERS)} fichiers d'Alpine dans {dossier}")


if __name__ == "__main__":
    main()
