#!/usr/bin/python3
"""Mises à jour signées du système (lues par la machine antenne, commande MISEAJOUR).

  maj.py cle CLE PUB                  crée la clé privée CLE (32 octets, si elle n'existe pas) et écrit sa clé
                                      publique dans PUB (32 octets, fixée dans le programme antenne)
  maj.py signer CLE SOURCE SORTIE VERSION CHEMIN…
                                      prend les fichiers CHEMIN (relatifs à SOURCE, le dossier VOXELASM),
                                      les copie dans SORTIE avec MANIFESTE.TXT et MANIFESTE.SIG (Ed25519)
  maj.py essai                        vérifie l'Ed25519 sur les exemples de la RFC 8032

La clé privée reste sur cette machine (cles/, ignoré par git) : qui l'a peut mettre à jour les systèmes qui
font confiance à sa clé publique.
"""
import hashlib
import os
import shutil
import sys

# Ed25519 (RFC 8032, section 5.1), en entiers Python.
P = 2**255 - 19
L = 2**252 + 27742317777372353535851937790883648493
D = -121665 * pow(121666, P - 2, P) % P
I = pow(2, (P - 1) // 4, P)


def x_de(y, signe):
    x2 = (y * y - 1) * pow(D * y * y + 1, P - 2, P)
    x = pow(x2, (P + 3) // 8, P)
    if (x * x - x2) % P:
        x = x * I % P
    if x & 1 != signe:
        x = P - x
    return x


BY = 4 * pow(5, P - 2, P) % P
B = (x_de(BY, 0), BY, 1, x_de(BY, 0) * BY % P)


def ajouter(a, b):
    x1, y1, z1, t1 = a
    x2, y2, z2, t2 = b
    aa = (y1 - x1) * (y2 - x2) % P
    bb = (y1 + x1) * (y2 + x2) % P
    c = 2 * D * t1 * t2 % P
    d = 2 * z1 * z2 % P
    e, f, g, h = bb - aa, d - c, d + c, bb + aa
    return (e * f % P, g * h % P, f * g % P, e * h % P)


def multiplier(s, p):
    q = (0, 1, 1, 0)
    while s:
        if s & 1:
            q = ajouter(q, p)
        p = ajouter(p, p)
        s >>= 1
    return q


def coder(p):
    x, y, z, _ = p
    zi = pow(z, P - 2, P)
    x, y = x * zi % P, y * zi % P
    return int.to_bytes(y | ((x & 1) << 255), 32, "little")


def h512(*d):
    return int.from_bytes(hashlib.sha512(b"".join(d)).digest(), "little")


def secret(graine):
    h = hashlib.sha512(graine).digest()
    a = int.from_bytes(h[:32], "little")
    a &= (1 << 254) - 8
    a |= 1 << 254
    return a, h[32:]


def publique(graine):
    return coder(multiplier(secret(graine)[0], B))


def signer(graine, m):
    a, prefixe = secret(graine)
    pub = coder(multiplier(a, B))
    r = h512(prefixe, m) % L
    rr = coder(multiplier(r, B))
    s = (r + h512(rr, pub, m) * a) % L
    return rr + int.to_bytes(s, 32, "little")


def essai():
    # RFC 8032, 7.1, essais 1 et 2.
    for g, pub, m, sig in [
        ("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60",
         "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a", "",
         "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b"),
        ("4ccd089b28ff96da9db6c346ec114e0f5b8a319f35aba624da8cf6ed4fb8a6fb",
         "3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c", "72",
         "92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00"),
    ]:
        g, m = bytes.fromhex(g), bytes.fromhex(m)
        assert publique(g).hex() == pub
        assert signer(g, m).hex() == sig
    print("ed25519 : exemples de la RFC 8032 retrouvés")


def cle(chemin, sortie):
    if not os.path.exists(chemin):
        os.makedirs(os.path.dirname(chemin) or ".", exist_ok=True)
        fd = os.open(chemin, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
        os.write(fd, os.urandom(32))
        os.close(fd)
        print(f"maj : nouvelle clé privée {chemin}")
    g = open(chemin, "rb").read()
    assert len(g) == 32, "clé privée abîmée"
    pub = publique(g)
    if not os.path.exists(sortie) or open(sortie, "rb").read() != pub:
        os.makedirs(os.path.dirname(sortie) or ".", exist_ok=True)
        open(sortie, "wb").write(pub)


def signer_dossier(chemin_cle, source, sortie, version, chemins):
    g = open(chemin_cle, "rb").read()
    lignes = ["VOXELASM MISE A JOUR", f"version {version}"]
    os.makedirs(sortie, exist_ok=True)
    for c in chemins:
        d = open(os.path.join(source, c), "rb").read()
        lignes.append(f"fichier {hashlib.sha256(d).hexdigest()} {len(d)} {c}")
        os.makedirs(os.path.dirname(os.path.join(sortie, c)) or sortie, exist_ok=True)
        shutil.copyfile(os.path.join(source, c), os.path.join(sortie, c))
    texte = ("\n".join(lignes) + "\n").encode()
    open(os.path.join(sortie, "MANIFESTE.TXT"), "wb").write(texte)
    open(os.path.join(sortie, "MANIFESTE.SIG"), "wb").write(signer(g, texte))
    print(f"maj : {len(chemins)} fichier(s), version {version}, dans {sortie}")


if __name__ == "__main__":
    a = sys.argv[1:]
    if a[:1] == ["essai"]:
        essai()
    elif a[:1] == ["cle"] and len(a) == 3:
        cle(a[1], a[2])
    elif a[:1] == ["signer"] and len(a) >= 6:
        signer_dossier(a[1], a[2], a[3], a[4], a[5:])
    else:
        sys.exit(__doc__)
