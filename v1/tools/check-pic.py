"""Vérifie que BOOTX64.EFI ne contient aucune adresse mémoire absolue.

Le firmware charge l'image n'importe où et l'image n'a pas de relocations : toute adresse doit être
relative à RIP. NASM encode pourtant en absolu, sans avertir, un opérande « étiquette + index »
(par exemple [table + rsi*8]), que RIP-relatif ne permet pas. On désassemble donc l'image et on
refuse tout opérande mémoire sans registre de base : [8*rsi + 0x3760] ou [0x3760] sont des adresses
absolues ; [rcx + 8*rsi], [rsp + 40] ou [rip + 0x123] sont permis.

Usage : python3 -I tools/check-pic.py build/BOOTX64.EFI
"""
import re
import subprocess
import sys

path = sys.argv[1]
out = subprocess.run(["xcrun", "llvm-objdump", "-d", "--no-show-raw-insn",
                      "--x86-asm-syntax=intel", path],
                     check=True, capture_output=True, text=True).stdout
bad = []
for line in out.splitlines():
    code = line.split("#", 1)[0]                     # sans le commentaire ajouté par objdump
    for operand in re.findall(r"\[([^\]]*)\]", code):
        terms = [t.strip() for t in re.split(r"[+-]", operand)]
        has_base = any(re.fullmatch(r"[a-z][a-z0-9]*", t) for t in terms)  # registre seul, sans « * »
        if not has_base:
            bad.append(line.strip())
if bad:
    print("ERREUR : adresses absolues dans %s (à rendre relatives à RIP) :" % path)
    for line in bad:
        print("   ", line)
    sys.exit(1)
print("Indépendance de la position : OK")
