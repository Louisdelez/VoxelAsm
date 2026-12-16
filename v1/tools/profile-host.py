#!/usr/bin/python3
"""Profil du jeu sur le banc d'essai macOS.

Lance build/uefi-host, échantillonne le processus avec `sample` (fourni par macOS), puis attribue chaque
échantillon tombé dans BOOTX64.EFI à la fonction du jeu qui le contient, grâce à une table des symboles
produite par NASM (même source, même binaire). Usage : make profile  (ou tools/profile-host.py [secondes])
"""
import os, re, subprocess, sys, tempfile, time
from collections import Counter

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
os.chdir(ROOT)
seconds = int(sys.argv[1]) if len(sys.argv) > 1 else 4
os.makedirs("build", exist_ok=True)
tmp = tempfile.mkdtemp(prefix="profil-", dir="build")   # sur le disque du projet, pas dans /tmp

# Table des symboles : on réassemble la même image avec une directive [map].
wrap = os.path.join(tmp, "carte.asm")
with open(wrap, "w") as f:
    f.write('[map symbols %s]\n%%include "uefi/image.asm"\n' % os.path.join(tmp, "carte.txt"))
subprocess.run(["../tools/nasm/bin/nasm", "-f", "bin", "-I", "src/", "-o", os.path.join(tmp, "x.efi"), wrap], check=True)
if open(os.path.join(tmp, "x.efi"), "rb").read() != open("build/BOOTX64.EFI", "rb").read():
    sys.exit("build/BOOTX64.EFI n'est pas à jour : lancez make")
symbols = []
for line in open(os.path.join(tmp, "carte.txt")):
    m = re.match(r"\s*([0-9A-F]+)\s+[0-9A-F]+\s+(\S+)$", line)
    if m:
        symbols.append((int(m.group(1), 16), m.group(2)))
symbols.sort()

log = open(os.path.join(tmp, "banc.log"), "w")
host = subprocess.Popen(["build/uefi-host", "build/BOOTX64.EFI"], stdout=log, stderr=subprocess.STDOUT)
try:
    time.sleep(3)                                   # démarrage et génération du monde
    out = os.path.join(tmp, "sample.txt")
    subprocess.run(["sample", str(host.pid), str(seconds), "-file", out],
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
finally:
    host.kill()
    host.wait()
log.close()
base = None
for line in open(os.path.join(tmp, "banc.log")):
    m = re.search(r"à l'adresse 0x([0-9a-f]+)", line)
    if m:
        base = int(m.group(1), 16)
if base is None:
    sys.exit("adresse de chargement absente du journal du banc d'essai")

# « Sort by top of stack » : échantillons par adresse où le processeur se trouvait.
total, game, other = 0, Counter(), Counter()
section = False
for line in open(out):
    if line.startswith("Sort by top of stack"):
        section = True
        continue
    if not section:
        continue
    m = re.match(r"\s+(.+?)\s{2,}(\d+)\s*$", line)
    if not m:
        continue
    what, n = m.group(1), int(m.group(2))
    total += n
    a = re.search(r"\[0x([0-9a-f]+)\]", what)
    if "???" in what and a:
        rva = int(a.group(1), 16) - base
        name = "?"
        for addr, sym in symbols:
            if addr > rva:
                break
            name = sym
        game[name.split(".")[0]] += n
        game["  " + name] += n
    else:
        other[what.split("  (in ")[0]] += n

busy = total - other.get("__workq_kernreturn", 0) - other.get("mach_msg2_trap", 0)
print("Échantillons : %d (hors attente : %d) ; dans le jeu : %d" % (total, busy, sum(v for k, v in game.items() if not k.startswith(" "))))
print("\nJeu, par fonction (et par étiquette) :")
for name, n in game.most_common(30):
    print("  %6d  %5.1f %%  %s" % (n, 100.0 * n / max(busy, 1), name))
print("\nHors du jeu (banc d'essai, macOS) :")
for name, n in other.most_common(8):
    print("  %6d  %s" % (n, name))
