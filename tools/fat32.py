#!/usr/bin/python3
"""Un volume FAT32 (sans table) fait du contenu d'un dossier, sans hdiutil : une à deux secondes au lieu d'une quinzaine.
Pour « make image », « make qemu » et les essais (tools/qemu-test.sh). Secteurs de 512 octets, 32 réservés, deux
tables ; un secteur par cluster comme hdiutil, 4 Kio par cluster à partir de 260 Mio (comme l'installation,
installation/src/fat32.rs). La place vide n'est pas écrite : le fichier a des trous.

    tools/fat32.py DOSSIER SORTIE MIO ETIQUETTE
"""
import os, struct, sys, time

TS = 512


def somme(court):
    s = 0
    for c in court:
        s = (((s & 1) << 7) + (s >> 1) + c) & 0xFF
    return s


def date_fat(t):
    l = time.localtime(t)
    return ((l.tm_year - 1980) << 9) | (l.tm_mon << 5) | l.tm_mday, (l.tm_hour << 11) | (l.tm_min << 5) | (l.tm_sec // 2)


VALIDES = set(b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789!#$%&'()-@^_`{}~")


def court_exact(nom):
    """Le nom tel quel en 8.3 majuscule, s'il l'est déjà."""
    if nom in (".", ".."):
        return None
    b, _, e = nom.partition(".")
    if "." in e or not b or len(b) > 8 or len(e) > 3:
        return None
    o = (b + e).encode("ascii", "replace")
    if any(c not in VALIDES for c in o):
        return None
    return b.encode().ljust(8) + e.encode().ljust(3)


def court_pour(nom, pris):
    b, _, e = nom.rpartition(".") if "." in nom.lstrip(".") else (nom, "", "")
    nettoie = lambda s: bytes(c if c in VALIDES else ord("_") for c in s.upper().encode("ascii", "replace").replace(b" ", b"").replace(b".", b""))
    b, e = nettoie(b) or b"_", nettoie(e)[:3]
    for n in range(1, 1000000):
        q = b"~%d" % n
        c = b[: 8 - len(q)] + q
        c = c.ljust(8) + e.ljust(3)
        if c not in pris:
            return c
    raise SystemExit("trop de noms")


def entrees(nom, court, attr, cluster, taille, t):
    d, h = date_fat(t)
    sortie = b""
    if nom not in (".", "..") and court_exact(nom) != court:
        u = nom.encode("utf-16-le")
        car = [u[i : i + 2] for i in range(0, len(u), 2)]
        car.append(b"\0\0")
        while len(car) % 13:
            car.append(b"\xff\xff")
        n = len(car) // 13
        s = somme(court)
        for k in range(n, 0, -1):
            m = car[(k - 1) * 13 : k * 13]
            e = bytes([k | (0x40 if k == n else 0)]) + b"".join(m[0:5]) + bytes([0x0F, 0, s]) + b"".join(m[5:11]) + b"\0\0" + b"".join(m[11:13])
            sortie += e
    sortie += court + struct.pack("<BBBHHHHHHHI", attr, 0, 0, h, d, d, cluster >> 16, h, d, cluster & 0xFFFF, taille)
    return sortie


def main():
    dossier, sortie, mio, etiquette = sys.argv[1], sys.argv[2], int(sys.argv[3]), sys.argv[4]
    total = mio * 2048
    res, nfat = 32, 2
    spc = 1 if mio < 260 else 8
    cs = spc * TS
    fatsz = 1
    while True:
        clusters = (total - res - nfat * fatsz) // spc
        besoin = -(-(clusters + 2) * 4 // TS)
        if besoin <= fatsz:
            break
        fatsz = besoin
    debut = res + nfat * fatsz
    nclusters = (total - debut) // spc
    if nclusters < 65525:
        raise SystemExit("trop petit pour du FAT32")
    img = open(sortie, "wb")
    img.truncate(total * TS)

    def ecrire(o, donnees):
        img.seek(o)
        img.write(donnees)

    fat = [0] * (nclusters + 2)
    fat[0], fat[1] = 0x0FFFFFF8, 0x0FFFFFFF
    prochain = [2]

    def allouer(n):
        n = max(n, 1)
        p = prochain[0]
        if p + n > nclusters + 2:
            raise SystemExit("volume plein")
        for c in range(p, p + n - 1):
            fat[c] = c + 1
        fat[p + n - 1] = 0x0FFFFFFF
        prochain[0] = p + n
        return p

    def poser(c, donnees):
        ecrire((debut + (c - 2) * spc) * TS, donnees)

    now = time.time()

    def faire(chemin, parent, racine):
        """Écrit le dossier et son contenu ; rend son premier cluster."""
        noms = sorted(n for n in os.listdir(chemin) if n != ".DS_Store" and not n.startswith("._"))
        pris = set()
        enfants = []
        for n in noms:
            c = court_exact(n)
            if c is None or c in pris:
                c = court_pour(n, pris)
            pris.add(c)
            p = os.path.join(chemin, n)
            enfants.append((n, c, p, os.path.isdir(p), os.stat(p).st_mtime))
        long = (32 if racine else 64) + sum(len(entrees(n, c, 0, 0, 0, m)) for n, c, _, _, m in enfants) + 32
        cluster = allouer(-(-long // cs))
        if racine:
            t = etiquette.upper().encode().ljust(11)[:11] + bytes([0x08]) + bytes(20)
        else:
            t = entrees(".", b".          ", 0x10, cluster, 0, now) + entrees("..", b"..         ", 0x10, 0 if racine_de(parent) else parent, 0, now)
        for n, c, p, est_dossier, m in enfants:
            if est_dossier:
                t += entrees(n, c, 0x10, faire(p, cluster, False), 0, m)
            else:
                d = open(p, "rb").read()
                k = 0
                if d:
                    k = allouer(-(-len(d) // cs))
                    poser(k, d)
                t += entrees(n, c, 0x20, k, len(d), m)
        assert len(t) + 32 <= -(-long // cs) * cs
        poser(cluster, t)
        return cluster

    racine_de = lambda c: c == 2
    racine = faire(dossier, 0, True)
    assert racine == 2
    # Tables
    octets = b"".join(struct.pack("<I", v) for v in fat[: prochain[0]])
    for k in range(nfat):
        ecrire((res + k * fatsz) * TS, octets)
    libres = nclusters + 2 - prochain[0]
    bs = bytearray(TS)
    bs[0:3] = b"\xeb\x58\x90"
    bs[3:11] = b"VOXELASM"
    struct.pack_into("<HBHBHHBHHHII", bs, 11, TS, spc, res, nfat, 0, 0, 0xF8, 0, 32, 32, 0, total)
    struct.pack_into("<IHHIHH", bs, 36, fatsz, 0, 0, racine, 1, 6)
    bs[64], bs[66] = 0x80, 0x29
    struct.pack_into("<I", bs, 67, int(now) & 0xFFFFFFFF)
    bs[71:82] = etiquette.upper().encode().ljust(11)[:11]
    bs[82:90] = b"FAT32   "
    bs[510:512] = b"\x55\xaa"
    fi = bytearray(TS)
    struct.pack_into("<I", fi, 0, 0x41615252)
    struct.pack_into("<III", fi, 484, 0x61417272, libres, prochain[0])
    struct.pack_into("<I", fi, 508, 0xAA550000)
    for base in (0, 6):
        ecrire(base * TS, bs + fi)
        ecrire((base + 2) * TS + 510, b"\x55\xaa")
    img.close()


main()
