#!/bin/sh
# Test automatique du système dans QEMU + OVMF (vrai firmware UEFI), sans fenêtre.
#   1. démarrage normal : le chargeur lit le noyau, quitte le firmware ; le noyau affiche ce qu'il a trouvé ;
#   2. option test-panne : une exception du processeur affiche l'écran d'erreur ;
#   3. option test-panique : une panique du noyau affiche l'écran d'erreur.
# Le démarrage normal est vérifié sur q35 (disque SATA), sur l'ancienne machine pc (disque IDE) et avec 6 Gio de
# mémoire (vue à l'identique au-delà de 4 Gio).
# Résultats dans build/qemu/ : captures *.png et journaux *.log (console du firmware puis port série du noyau).
set -eu

ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT"
QEMU=tools/qemu/bin/qemu-system-x86_64
FIRMWARE=tools/qemu/share/qemu/edk2-x86_64-code.fd
OUT=build/qemu
SOCK=$OUT/monitor.sock

[ -x "$QEMU" ] || { echo "QEMU absent : lancez 'make qemu-deps'."; exit 1; }
rm -rf "$OUT"
mkdir -p "$OUT"

# image NOM [OPTIONS] : clé FAT32 avec le système de build/esp, et ce texte dans \VOXELASM\OPTIONS.TXT
image() {
    rm -rf "$OUT/esp"
    cp -R build/esp "$OUT/esp"
    rm -f "$OUT/esp/VOXELASM/OPTIONS.TXT"
    [ -n "${2:-}" ] && printf '%s\n' "$2" > "$OUT/esp/VOXELASM/OPTIONS.TXT"
    hdiutil create -quiet -srcfolder "$OUT/esp" -volname VOXELASM -fs "MS-DOS FAT32" \
        -layout MBRSPUD -size 64m -format UDTO "$OUT/$1"
    mv "$OUT/$1.cdr" "$OUT/$1.img"
    rm -rf "$OUT/esp"
}

monitor() { printf '%s\n' "$1" | nc -U -w 2 "$SOCK" > /dev/null 2>&1 || true; }
capture() {
    monitor "screendump $ROOT/$OUT/$1.ppm"
    sleep 1
    if /usr/bin/python3 -I tools/ppm2png.py "$OUT/$1.ppm" "$OUT/$1.png" 2>/dev/null; then
        rm -f "$OUT/$1.ppm"
        echo "capture : $OUT/$1.png"
    else
        echo "capture impossible : $1"
    fi
}
# attendre FICHIER TEXTE : au plus 60 s
attendre() {
    for i in $(seq 1 120); do
        if LC_ALL=C grep -q "$2" "$1" 2>/dev/null; then sleep 1; return 0; fi
        sleep 0.5
    done
    echo "attente dépassée : « $2 » absent de $1"
}

if [ -z "${ACCEL:-}" ]; then
    if [ "$(sysctl -n kern.hv_support 2>/dev/null)" = 1 ]; then ACCEL=hvf; else ACCEL=tcg; fi
fi
SMP=${SMP:-4}
echo "Processeur : $ACCEL, $SMP cœur(s)"

QEMU_PID=
arreter() { [ -n "$QEMU_PID" ] && kill "$QEMU_PID" 2>/dev/null && wait "$QEMU_PID" 2>/dev/null; QEMU_PID=; }
trap arreter EXIT

# essai NOM IMAGE ATTENDU [MACHINE [MÉMOIRE]] : démarre, attend le texte ATTENDU sur le port série, capture l'écran
essai() {
    rm -f "$SOCK"
    "$QEMU" -machine "${4:-q35}" -accel "$ACCEL" -smp "$SMP" -m "${5:-256}" -net none -display none \
        -drive if=pflash,format=raw,readonly=on,file="$FIRMWARE" \
        -drive format=raw,file="$OUT/$2.img",snapshot=on \
        -serial file:"$OUT/$1.log" \
        -monitor unix:"$SOCK",server,nowait &
    QEMU_PID=$!
    attendre "$OUT/$1.log" "$3"
    capture "$1"
    arreter
}

image normal
image panne "test-panne"
image panique "test-panique"

essai demarrage normal "Le firmware est quitt"
essai demarrage-pc normal "Le firmware est quitt" pc
essai demarrage-6g normal "Le firmware est quitt" q35 6144
essai panne panne "PANNE : Exception 6"
essai panique panique "PANNE : Panique du noyau"

ok=0; echecs=0
verifier() {  # verifier FICHIER TEXTE DESCRIPTION
    if LC_ALL=C grep -qE "$2" "$OUT/$1.log"; then
        echo "OK     $3"; ok=$((ok + 1))
    else
        echo "ÉCHEC  $3 (« $2 » absent de $OUT/$1.log)"; echecs=$((echecs + 1))
    fi
}
for j in demarrage demarrage-pc demarrage-6g; do
    verifier $j "VoxelAsm : chargeur UEFI \\(Rust\\)" "$j : chargeur lancé par le firmware"
    verifier $j "Lancement du noyau" "$j : noyau lu et préparé"
    verifier $j "Noyau : demarre" "$j : noyau démarré après ExitBootServices"
    verifier $j "Processeur : " "$j : processeur identifié"
    verifier $j "moire vive utilisable : [1-9]" "$j : mémoire trouvée"
    verifier $j "cran : [0-9]* . [0-9]*" "$j : écran trouvé"
    verifier $j "ACPI : r" "$j : table ACPI trouvée"
    verifier $j "Le firmware est quitt" "$j : noyau arrivé au bout"
done
verifier demarrage-6g "moire vive utilisable : [5-6][0-9][0-9][0-9] Mio" "6 Gio : toute la mémoire trouvée"
verifier demarrage-6g "identique jusqu.a ([7-9]|[1-9][0-9]+) Gio" "6 Gio : mémoire haute vue à l'identique"
verifier panne "PANNE : Exception 6 : instruction invalide" "test-panne : écran d'erreur (exception)"
verifier panne "RIP 0xffffffff8" "test-panne : adresse de l'exception dans le noyau"
verifier panique "PANNE : Panique du noyau" "test-panique : écran d'erreur (panique)"
verifier panique "essai de l" "test-panique : message de la panique"
for c in demarrage demarrage-pc demarrage-6g panne panique; do
    if [ -f "$OUT/$c.png" ]; then echo "OK     capture $c"; ok=$((ok + 1)); else echo "ÉCHEC  capture $c"; echecs=$((echecs + 1)); fi
done
echo "Résultat : $ok OK, $echecs échec(s). Captures et journaux : $OUT/"
[ "$echecs" -eq 0 ]
