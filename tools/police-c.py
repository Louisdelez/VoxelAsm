#!/usr/bin/python3
"""Écrit programmes/libc/src/police.h : la police 5 × 7 du système (noyau/src/police.rs) pour la bibliothèque C."""
import re
import sys

source = open("noyau/src/police.rs", encoding="utf-8").read()
glyphes = re.findall(r'g\(\[((?:"[.#]{5}",?\s*){7})\]\)', source)
assert len(glyphes) == 59, len(glyphes)
lignes = []
for k, g in enumerate(glyphes):
    octets = []
    for l in re.findall(r'"([.#]{5})"', g):
        v = 0
        for j, c in enumerate(l):
            if c == "#":
                v |= 1 << (4 - j)
        octets.append(f"0x{v:02x}")
    lignes.append("    {" + ", ".join(octets) + "}, /* " + repr(chr(32 + k))[1:-1].replace("*/", "* /") + " */")
sortie = sys.argv[1] if len(sys.argv) > 1 else "programmes/libc/src/police.h"
with open(sortie, "w", encoding="utf-8") as f:
    f.write("/* Police 5 x 7 du système (de l'espace à « Z »), produite par tools/police-c.py depuis noyau/src/police.rs. */\n")
    f.write("static const unsigned char POLICE[59][7] = {\n" + "\n".join(lignes) + "\n};\n")
