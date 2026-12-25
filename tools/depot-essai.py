#!/usr/bin/python3 -I
"""Un petit dépôt de paquets Alpine, signé par une clé d'essai, pour vérifier `apk` sans Internet.

    tools/depot-essai.py DOSSIER

Écrit DOSSIER/x86_64/APKINDEX.tar.gz et les paquets, et la clé publique DOSSIER/essai-voxelasm.rsa.pub :
  voxel-base    un fichier de données (3 Mo) ;
  voxel-essai   dépend de voxel-base : une commande (script), un lien vers elle, un script d'après installation ;
  voxel-abime   son contenu ne correspond pas à l'index (doit être refusé) ;
et DOSSIER/faux/x86_64/APKINDEX.tar.gz, le même index signé par une autre clé (doit être refusé).
Le format (« v2 ») : trois archives tar.gz bout à bout, signature, contrôle, données.
"""
import base64
import gzip
import hashlib
import io
import os
import subprocess
import sys
import tarfile

CLE = "essai-voxelasm.rsa.pub"


def archive(entrees, fin):
    """Un tar.gz ; `fin` faux : sans les blocs vides de la fin (l'archive suivante continue celle-ci)."""
    b = io.BytesIO()
    with tarfile.open(fileobj=b, mode="w", format=tarfile.PAX_FORMAT) as t:
        for nom, contenu, mode, genre in entrees:
            m = tarfile.TarInfo(nom)
            m.mode, m.uname, m.gname, m.mtime = mode, "root", "root", 1700000000
            if genre == "dossier":
                m.type = tarfile.DIRTYPE
                t.addfile(m)
            elif genre == "lien":
                m.type, m.linkname = tarfile.SYMTYPE, contenu.decode()
                t.addfile(m)
            else:
                m.size = len(contenu)
                if genre == "donnees":
                    m.pax_headers = {"APK-TOOLS.checksum.SHA1": hashlib.sha1(contenu).hexdigest()}
                t.addfile(m, io.BytesIO(contenu))
        longueur = t.offset
    d = b.getvalue()
    return gzip.compress(d if fin else d[:longueur], mtime=0)


def signer(cle, d):
    s = subprocess.run(["/usr/bin/openssl", "dgst", "-sha256", "-sign", cle], input=d, stdout=subprocess.PIPE, check=True).stdout
    return archive([(".SIGN.RSA256." + CLE, s, 0o644, "fichier")], False) + d


def paquet(cle, nom, depend, contenu, scripts=(), abime=False):
    donnees = archive(contenu, True)
    taille = sum(len(c) for _, c, _, g in contenu if g == "donnees")
    champs = [("pkgname", nom), ("pkgver", "1.0-r0"), ("pkgdesc", "essai de VoxelAsm"), ("url", "https://example.org"),
              ("builddate", "1700000000"), ("packager", "VoxelAsm"), ("size", str(taille)), ("arch", "x86_64"), ("origin", nom),
              ("license", "MIT")] + [("depend", x) for x in depend] + [("datahash", hashlib.sha256(donnees).hexdigest())]
    info = "".join(f"{a} = {b}\n" for a, b in champs).encode()
    controle = archive([(".PKGINFO", info, 0o644, "fichier")] + [(n, c, 0o755, "fichier") for n, c in scripts], False)
    fichier = signer(cle, controle) + donnees
    index = [("C", "Q1" + base64.b64encode(hashlib.sha1(controle).digest()).decode()), ("P", nom), ("V", "1.0-r0"), ("A", "x86_64"),
             ("S", str(len(fichier))), ("I", str(taille)), ("T", "essai de VoxelAsm"), ("U", "https://example.org"), ("L", "MIT")]
    if depend:
        index.append(("D", " ".join(depend)))
    if abime:
        # Un octet des données change, l'index et la signature restent.
        i = len(fichier) - len(donnees) // 2
        fichier = fichier[:i] + bytes([fichier[i] ^ 0x55]) + fichier[i + 1:]
    return nom, fichier, "".join(f"{a}:{b}\n" for a, b in index) + "\n"


def main():
    d = sys.argv[1]
    os.makedirs(os.path.join(d, "x86_64"), exist_ok=True)
    os.makedirs(os.path.join(d, "faux", "x86_64"), exist_ok=True)
    cles = [os.path.join(d, n) for n in ("essai.key", "autre.key")]
    for c in cles:
        subprocess.run(["/usr/bin/openssl", "genrsa", "-out", c, "2048"], check=True, stderr=subprocess.DEVNULL)
    subprocess.run(["/usr/bin/openssl", "rsa", "-in", cles[0], "-pubout", "-out", os.path.join(d, CLE)], check=True, stderr=subprocess.DEVNULL)
    gros = bytes((i * 7 + i // 251) % 256 for i in range(3_000_000))
    dossiers = [(n, b"", 0o755, "dossier") for n in ("usr", "usr/bin", "usr/share", "usr/share/voxel")]
    paquets = [
        paquet(cles[0], "voxel-base", [], [dossiers[0], *dossiers[2:], ("usr/share/voxel/gros.bin", gros, 0o644, "donnees")]),
        paquet(cles[0], "voxel-essai", ["voxel-base"],
               [*dossiers[:2],
                ("usr/bin/voxel-essai", b"#!/bin/sh\necho \"paquet lance : $(md5sum < /usr/share/voxel/gros.bin | cut -c1-32)\"\n", 0o755, "donnees"),
                ("usr/bin/voxel-lien", b"voxel-essai", 0o777, "lien")],
               [(".post-install", b"#!/bin/sh\necho \"script d'apres installation, version $1\" > /usr/share/voxel/apres\n")]),
        paquet(cles[0], "voxel-abime", [], [*dossiers[:1], dossiers[2], ("usr/share/voxel-abime", gros[:50000], 0o644, "donnees")], abime=True),
    ]
    index = archive([("DESCRIPTION", b"essai", 0o644, "fichier"), ("APKINDEX", "".join(p[2] for p in paquets).encode(), 0o644, "fichier")], True)
    for nom, fichier, _ in paquets:
        open(os.path.join(d, "x86_64", f"{nom}-1.0-r0.apk"), "wb").write(fichier)
    open(os.path.join(d, "x86_64", "APKINDEX.tar.gz"), "wb").write(signer(cles[0], index))
    open(os.path.join(d, "faux", "x86_64", "APKINDEX.tar.gz"), "wb").write(signer(cles[1], index))
    for c in cles:
        os.remove(c)
    print(f"Dépôt d'essai : {len(paquets)} paquets dans {d}, gros.bin {hashlib.md5(gros).hexdigest()}")


main()
