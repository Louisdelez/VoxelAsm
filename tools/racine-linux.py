#!/usr/bin/python3 -I
"""La racine des programmes Linux lancés par VoxelAsm sans machine virtuelle (`/SYSTEME/LINUX`) : quelques
fichiers d'Alpine Linux (son minirootfs, `tools/linux/alpine.tar.gz`), copiés sur la partition du système.

La partition est en FAT32, sans liens symboliques : un lien est un petit fichier « !<voxlien>cible », que le
noyau suit (noyau/src/processus/linux.rs). Seuls les fichiers nommés ici sont copiés (pas d'extraction de
toute l'archive) ; les commandes de busybox (liens de bin/, sbin/, usr/bin/, usr/sbin/) deviennent ces liens.

    racine-linux.py ARCHIVE DOSSIER
"""
import os
import posixpath
import shutil
import sys
import tarfile

# busybox (lié dynamiquement à musl) et son interprète ; quelques fichiers de /etc ; `ssl_client` et OpenSSL,
# dont le `wget` de busybox se sert pour HTTPS, avec les racines de confiance d'Alpine ; `apk`, qui installe les
# autres logiciels d'Alpine (sa bibliothèque, sa liste des paquets, ses clés, l'adresse de ses dépôts).
FICHIERS = [
    "bin/busybox",
    "lib/ld-musl-x86_64.so.1",
    "usr/lib/os-release",
    "etc/alpine-release",
    "etc/hostname",
    "etc/passwd",
    "etc/group",
    "etc/hosts",
    "etc/services",
    "etc/protocols",
    "usr/bin/ssl_client",
    "usr/lib/libssl.so.3",
    "usr/lib/libcrypto.so.3",
    "etc/ssl/openssl.cnf",
    "etc/ssl/certs/ca-certificates.crt",
    "sbin/apk",
    "usr/lib/libapk.so.3.0.0",
    "usr/lib/libz.so.1.4",
    "etc/apk/arch",
    "etc/apk/repositories",
    "etc/apk/world",
    "lib/apk/db/installed",
    "lib/apk/db/scripts.tar.gz",
    "lib/apk/db/triggers",
    *(f"etc/apk/keys/alpine-devel@lists.alpinelinux.org-{n}.rsa.pub" for n in ("4a6a0840", "5261cecb", "6165ee59")),
]
# Liens gardés comme liens (en plus des commandes de busybox).
LIENS = ["lib/libc.musl-x86_64.so.1", "etc/os-release", "etc/ssl/cert.pem", "usr/lib/libz.so.1"]
DOSSIERS_COMMANDES = ("bin/", "sbin/", "usr/bin/", "usr/sbin/")
# Dossiers vides dont `apk` se sert (son cache, ses verrous, les scripts des paquets).
DOSSIERS = ["lib/apk/exec", "run", "var/cache/apk"]
LIEN = b"!<voxlien>"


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
    def place(nom):
        destination = os.path.join(dossier, *nom.split("/"))
        os.makedirs(os.path.dirname(destination), exist_ok=True)
        return destination

    for nom in DOSSIERS:
        os.makedirs(os.path.join(dossier, *nom.split("/")))
    with tarfile.open(archive_chemin, "r:gz") as archive:
        for nom in FICHIERS:
            with archive.extractfile(membre(archive, nom)) as source, open(place(nom), "wb") as sortie:
                shutil.copyfileobj(source, sortie)
        liens = list(LIENS)
        for m in archive.getmembers():
            nom = m.name.removeprefix("./")
            if m.issym() and nom.startswith(DOSSIERS_COMMANDES) and membre(archive, nom).name == "./bin/busybox":
                liens.append(nom)
        for nom in liens:
            cible = archive.getmember("./" + nom).linkname
            if "\0" in cible or len(cible) > 512:
                raise SystemExit(f"{nom} : cible invalide")
            with open(place(nom), "wb") as sortie:
                sortie.write(LIEN + cible.encode())
    print(f"Racine Linux : {len(FICHIERS)} fichiers et {len(liens)} liens d'Alpine dans {dossier}")


if __name__ == "__main__":
    main()
