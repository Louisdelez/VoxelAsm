#!/usr/bin/python3
"""medias-essais.py DOSSIER : fabrique les fichiers d'essai de la bibliothèque medias avec ce qu'offre macOS
(Python, zlib, sips, afconvert), et ce qu'on doit en lire (.brut, .argb : pixels attendus, u32 petit-boutiste).

Images : PNG de toutes les sortes (gris, couleurs, palette, alpha, 1 à 16 bits, entrelacé, tous les filtres),
JPEG faits par sips et l'image qu'en tire macOS (.argb) ; sons : WAV (8, 16, 24 bits, flottant) et FLAC
(afconvert, sans perte : on doit relire exactement le WAV) ; vidéo : AVI en JPEG animé avec du son PCM.
"""

import math
import os
import struct
import subprocess
import sys
import zlib

D = sys.argv[1]
os.makedirs(D, exist_ok=True)
TMP = os.path.join(D, "tmp")
os.makedirs(TMP, exist_ok=True)


def ecrire(nom, octets):
    with open(os.path.join(D, nom), "wb") as f:
        f.write(octets)


# --- deflate -----------------------------------------------------------------------------------------------------
texte = b"".join(b"Le monde des blocs %d : " % i + bytes(range(i % 50, i % 50 + 30)) for i in range(400))
ecrire("inflate-dynamique.brut", texte)
ecrire("inflate-dynamique.z", zlib.compress(texte, 9))
court = b"abcabcabcabc, abracadabra, abracadabra !" * 3
c = zlib.compressobj(9, zlib.DEFLATED, 15, 9, zlib.Z_FIXED)
ecrire("inflate-fixe.brut", court)
ecrire("inflate-fixe.z", c.compress(court) + c.flush())
hasard = bytes((i * 7919 + (i >> 3) * 104729) & 0xFF for i in range(70000))
ecrire("inflate-stocke.brut", hasard)
ecrire("inflate-stocke.z", zlib.compress(hasard, 0))


# --- PNG ---------------------------------------------------------------------------------------------------------
L, H = 37, 23


def pixel(x, y):
    """Couleur de référence (r, v, b, a) sur 16 bits."""
    r = (x * 65535) // (L - 1)
    v = (y * 65535) // (H - 1)
    b = ((x * 3 + y * 5) % 17) * 4095
    a = 65535 if (x + y) % 5 else (x * 3000) % 65536
    return r, v, b, a


def morceau(genre, donnees):
    return struct.pack(">I", len(donnees)) + genre + donnees + struct.pack(">I", zlib.crc32(genre + donnees) & 0xFFFFFFFF)


def filtrer(lignes, octets_pixel):
    """Chaque ligne avec un filtre différent (0 à 4, tour à tour)."""
    sortie = b""
    avant = bytes(len(lignes[0]))
    for i, l in enumerate(lignes):
        f = i % 5
        r = bytearray()
        for k in range(len(l)):
            a = l[k - octets_pixel] if k >= octets_pixel else 0
            b = avant[k]
            c = avant[k - octets_pixel] if k >= octets_pixel else 0
            if f == 0:
                p = 0
            elif f == 1:
                p = a
            elif f == 2:
                p = b
            elif f == 3:
                p = (a + b) // 2
            else:
                pa, pb, pc = abs(b - c), abs(a - c), abs(a + b - 2 * c)
                p = a if pa <= pb and pa <= pc else (b if pb <= pc else c)
            r.append((l[k] - p) & 0xFF)
        sortie += bytes([f]) + bytes(r)
        avant = l
    return sortie


def bits(valeurs, profondeur):
    """Range des valeurs de `profondeur` bits dans des octets (poids fort d'abord)."""
    if profondeur == 8:
        return bytes(valeurs)
    if profondeur == 16:
        return b"".join(struct.pack(">H", v) for v in valeurs)
    o, acc, n = bytearray(), 0, 0
    for v in valeurs:
        acc = (acc << profondeur) | v
        n += profondeur
        if n == 8:
            o.append(acc)
            acc, n = 0, 0
    if n:
        o.append(acc << (8 - n))
    return bytes(o)


def png(nom, genre, profondeur, entrelace=False):
    canaux = {0: 1, 2: 3, 3: 1, 4: 2, 6: 4}[genre]
    m = (1 << profondeur) - 1
    palette = []

    def valeurs(x, y):
        r, v, b, a = pixel(x, y)
        g = (r * 3 + v * 6 + b) // 10
        if genre == 0:
            return [g * m // 65535]
        if genre == 2:
            return [r * m // 65535, v * m // 65535, b * m // 65535]
        if genre == 4:
            return [g * m // 65535, a * m // 65535]
        if genre == 6:
            return [r * m // 65535, v * m // 65535, b * m // 65535, a * m // 65535]
        k = (x // 3 + y // 2) % (1 << profondeur)
        return [k]

    if genre == 3:
        palette = [((k * 37) % 256, (k * 91) % 256, (k * 53) % 256, 255 if k % 3 else 120) for k in range(1 << profondeur)]

    def attendu(x, y):
        vs = valeurs(x, y)
        h8 = lambda v: (v * 255 + m // 2) // m
        if genre == 0:
            g = h8(vs[0])
            return 0xFF000000 | g << 16 | g << 8 | g
        if genre == 2:
            return 0xFF000000 | h8(vs[0]) << 16 | h8(vs[1]) << 8 | h8(vs[2])
        if genre == 4:
            g = h8(vs[0])
            return h8(vs[1]) << 24 | g << 16 | g << 8 | g
        if genre == 6:
            return h8(vs[3]) << 24 | h8(vs[0]) << 16 | h8(vs[1]) << 8 | h8(vs[2])
        r, v, b, a = palette[vs[0]]
        return a << 24 | r << 16 | v << 8 | b

    def image(xs, ys):
        lignes = []
        for y in ys:
            vals = []
            for x in xs:
                vals += valeurs(x, y)
            lignes.append(bits(vals, profondeur))
        return lignes

    octets_pixel = max(1, canaux * profondeur // 8)
    brut = b""
    if entrelace:
        passes = [(0, 0, 8, 8), (4, 0, 8, 8), (0, 4, 4, 8), (2, 0, 4, 4), (0, 2, 2, 4), (1, 0, 2, 2), (0, 1, 1, 2)]
        for x0, y0, dx, dy in passes:
            xs, ys = list(range(x0, L, dx)), list(range(y0, H, dy))
            if xs and ys:
                brut += filtrer(image(xs, ys), octets_pixel)
    else:
        brut = filtrer(image(range(L), range(H)), octets_pixel)
    d = b"\x89PNG\r\n\x1a\n"
    d += morceau(b"IHDR", struct.pack(">IIBBBBB", L, H, profondeur, genre, 0, 0, 1 if entrelace else 0))
    d += morceau(b"tEXt", b"Comment\x00essai")
    if genre == 3:
        d += morceau(b"PLTE", b"".join(bytes(p[:3]) for p in palette))
        d += morceau(b"tRNS", bytes(p[3] for p in palette))
    z = zlib.compress(brut, 9)
    # Les données en plusieurs morceaux IDAT.
    for k in range(0, len(z), 200):
        d += morceau(b"IDAT", z[k:k + 200])
    d += morceau(b"IEND", b"")
    ecrire(nom + ".png", d)
    ecrire(nom + ".argb", b"".join(struct.pack("<I", attendu(x, y)) for y in range(H) for x in range(L)))


png("gris1", 0, 1)
png("gris8", 0, 8)
png("gris16", 0, 16)
png("rvb8", 2, 8)
png("rvb16", 2, 16)
png("palette4", 3, 4)
png("palette2", 3, 2)
png("grisalpha8", 4, 8)
png("rvba8", 6, 8)
png("rvba16", 6, 16)
png("rvba8-entrelace", 6, 8, True)
png("palette1-entrelace", 3, 1, True)


# --- JPEG (sips) --------------------------------------------------------------------------------------------------
def ppm(chemin, l, h, f):
    with open(chemin, "wb") as o:
        o.write(b"P6\n%d %d\n255\n" % (l, h))
        o.write(bytes(c for y in range(h) for x in range(l) for c in f(x, y)))


def sips(src, fmt, dst, *opts):
    subprocess.run(["sips", "-s", "format", fmt, *opts, src, "--out", dst], check=True, capture_output=True)


def bmp_argb(chemin):
    """Les pixels d'un BMP (24 ou 32 bits, de bas en haut) en ARGB."""
    b = open(chemin, "rb").read()
    deb = struct.unpack("<I", b[10:14])[0]
    l, h = struct.unpack("<ii", b[18:26])
    bpp = struct.unpack("<H", b[28:30])[0]
    o = bpp // 8
    pas = (l * o + 3) & ~3
    haut_en_bas = h < 0
    h = abs(h)
    sortie = []
    for y in range(h):
        ligne = y if haut_en_bas else h - 1 - y
        for x in range(l):
            p = deb + ligne * pas + x * o
            bb, v, r = b[p], b[p + 1], b[p + 2]
            sortie.append(0xFF000000 | r << 16 | v << 8 | bb)
    return l, h, sortie


def jpeg(nom, l, h, f, *opts):
    src = os.path.join(TMP, nom + ".ppm")
    ppm(src, l, h, f)
    # sips ne lit pas le PPM : un PNG d'abord.
    png_src = os.path.join(TMP, nom + ".png")
    d = b"\x89PNG\r\n\x1a\n" + morceau(b"IHDR", struct.pack(">IIBBBBB", l, h, 8, 2, 0, 0, 0))
    d += morceau(b"IDAT", zlib.compress(b"".join(b"\x00" + bytes(c for x in range(l) for c in f(x, y)) for y in range(h))))
    d += morceau(b"IEND", b"")
    open(png_src, "wb").write(d)
    dst = os.path.join(D, nom + ".jpg")
    sips(png_src, "jpeg", dst, *opts)
    bmp = os.path.join(TMP, nom + ".bmp")
    sips(dst, "bmp", bmp)
    ll, hh, px = bmp_argb(bmp)
    assert (ll, hh) == (l, h), (ll, hh)
    ecrire(nom + ".argb", b"".join(struct.pack("<I", p) for p in px))


doux = lambda x, y: ((x * 255) // 95, (y * 255) // 70, (128 + int(90 * math.sin(x / 9.0 + y / 13.0))) & 0xFF)
jpeg("doux", 96, 71, doux, "-s", "formatOptions", "90")
jpeg("doux-faible", 96, 71, doux, "-s", "formatOptions", "30")
jpeg("motif", 129, 65, lambda x, y: (255, 255, 255) if (x // 8 + y // 8) % 2 else (20, 40, 200))

# JPEG progressif : ImageIO l'écrit (petit programme C, tools/jpeg-progressif.c, compilé par le clang de Xcode).
OUTIL = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "build", "outils", "jpeg-progressif")
os.makedirs(os.path.dirname(OUTIL), exist_ok=True)
subprocess.run(["clang", "-O1", "-o", OUTIL, os.path.join(os.path.dirname(os.path.abspath(__file__)), "jpeg-progressif.c"),
                "-framework", "ImageIO", "-framework", "CoreFoundation", "-framework", "CoreGraphics"], check=True)
src = os.path.join(TMP, "progressif.png")
d = b"\x89PNG\r\n\x1a\n" + morceau(b"IHDR", struct.pack(">IIBBBBB", 150, 101, 8, 2, 0, 0, 0))
d += morceau(b"IDAT", zlib.compress(b"".join(b"\x00" + bytes(c for x in range(150) for c in doux(min(95, x * 2 // 3), min(70, y * 2 // 3))) for y in range(101))))
d += morceau(b"IEND", b"")
open(src, "wb").write(d)
subprocess.run([OUTIL, src, os.path.join(D, "progressif.jpg")], check=True)
sips(os.path.join(D, "progressif.jpg"), "bmp", os.path.join(TMP, "progressif.bmp"))
ll, hh, px = bmp_argb(os.path.join(TMP, "progressif.bmp"))
assert (ll, hh) == (150, 101)
ecrire("progressif.argb", b"".join(struct.pack("<I", p) for p in px))


# --- Sons ---------------------------------------------------------------------------------------------------------
def riff_wav(nom, freq, canaux, bits_, format_, echantillons):
    """echantillons : liste d'entiers (ou de flottants pour format 3), voies entrelacées."""
    if format_ == 3:
        data = b"".join(struct.pack("<f", v) for v in echantillons)
    elif bits_ == 8:
        data = bytes((v + 128) & 0xFF for v in echantillons)
    elif bits_ == 16:
        data = b"".join(struct.pack("<h", v) for v in echantillons)
    else:
        data = b"".join(struct.pack("<i", v)[:3] for v in echantillons)
    bloc = canaux * bits_ // 8
    fmt = struct.pack("<HHIIHH", format_, canaux, freq, freq * bloc, bloc, bits_)
    d = b"WAVE" + b"fmt " + struct.pack("<I", len(fmt)) + fmt
    d += b"LIST" + struct.pack("<I", 4) + b"INFO"
    d += b"data" + struct.pack("<I", len(data)) + data + (b"\x00" if len(data) % 2 else b"")
    ecrire(nom, b"RIFF" + struct.pack("<I", len(d)) + d)


n = 44100 // 2
st = []
for i in range(n):
    st += [int(9000 * math.sin(2 * math.pi * 440 * i / 44100)), int(7000 * math.sin(2 * math.pi * 660 * i / 44100) + 2000 * math.sin(i / 7.0))]
riff_wav("stereo16.wav", 44100, 2, 16, 1, st)
riff_wav("mono8.wav", 22050, 1, 8, 1, [int(100 * math.sin(2 * math.pi * 300 * i / 22050)) for i in range(11025)])
mono24 = [int(3000000 * math.sin(2 * math.pi * 523 * i / 48000) * (1 - i / 30000)) for i in range(24000)]
riff_wav("mono24.wav", 48000, 1, 24, 1, mono24)
riff_wav("flottant.wav", 48000, 2, 32, 3, [0.25 * math.sin(2 * math.pi * 1000 * (i // 2) / 48000) for i in range(9600)])
for src, dst in [("stereo16.wav", "stereo16.flac"), ("mono24.wav", "mono24.flac")]:
    subprocess.run(["afconvert", "-f", "flac", "-d", "flac", os.path.join(D, src), os.path.join(D, dst)], check=True)


# --- Vidéo : AVI en JPEG animé, son PCM -----------------------------------------------------------------------------
images = []
for k in range(6):
    f = lambda x, y, k=k: ((x * 4 + k * 40) & 0xFF, (y * 4) & 0xFF, 255 if abs(x - 10 - k * 8) < 6 and abs(y - 30) < 6 else 60)
    nom = "avi%d" % k
    jpeg(nom, 64, 48, f)
    images.append(open(os.path.join(D, nom + ".jpg"), "rb").read())
    for ext in (".jpg", ".argb"):
        os.rename(os.path.join(D, nom + ext), os.path.join(TMP, nom + ext))
son = b"".join(struct.pack("<h", int(6000 * math.sin(2 * math.pi * 330 * i / 11025))) for i in range(11025 * 6 // 10))


def liste(genre, contenu):
    return b"LIST" + struct.pack("<I", len(contenu) + 4) + genre + contenu


def bloc(id_, d):
    return id_ + struct.pack("<I", len(d)) + d + (b"\x00" if len(d) % 2 else b"")


avih = struct.pack("<IIIIIIIIII", 100000, 0, 0, 0x10, 6, 0, 2, 0, 64, 48) + bytes(16)
strh_v = b"vids" + b"MJPG" + struct.pack("<IHHIIIIIIIIhhhh", 0, 0, 0, 0, 1, 10, 0, 6, 0, 0xFFFFFFFF, 0, 0, 0, 64, 48)
strf_v = struct.pack("<IiiHH4sIiiII", 40, 64, 48, 1, 24, b"MJPG", 64 * 48 * 3, 0, 0, 0, 0)
strh_a = b"auds" + bytes(4) + struct.pack("<IHHIIIIIIIIhhhh", 0, 0, 0, 0, 1, 11025, 0, len(son) // 2, 0, 0xFFFFFFFF, 2, 0, 0, 0, 0)
strf_a = struct.pack("<HHIIHH", 1, 1, 11025, 22050, 2, 16)
hdrl = liste(b"hdrl", bloc(b"avih", avih) + liste(b"strl", bloc(b"strh", strh_v) + bloc(b"strf", strf_v))
             + liste(b"strl", bloc(b"strh", strh_a) + bloc(b"strf", strf_a)))
movi = b""
par_image = len(son) // 6
for k, im in enumerate(images):
    movi += bloc(b"00dc", im)
    movi += bloc(b"01wb", son[k * par_image:(k + 1) * par_image])
d = b"AVI " + hdrl + liste(b"movi", movi)
ecrire("film.avi", b"RIFF" + struct.pack("<I", len(d)) + d)
ecrire("film.son", son[:par_image * 6])
ecrire("film-0.argb", open(os.path.join(TMP, "avi0.argb"), "rb").read())
ecrire("film-5.argb", open(os.path.join(TMP, "avi5.argb"), "rb").read())

for f in os.listdir(TMP):
    os.remove(os.path.join(TMP, f))
os.rmdir(TMP)
print("fichiers d'essai dans", D)
