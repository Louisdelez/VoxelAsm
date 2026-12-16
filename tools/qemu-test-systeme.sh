#!/bin/sh
# Test du mode système dans QEMU + OVMF, sans fenêtre (make qemu-test-systeme) :
# 1. clé avec \VOXELASM\SYSTEME : le jeu quitte le firmware, démarre les cœurs lui-même, se joue au clavier PS/2
#    (titre, marche, pause), puis s'éteint par le menu (QEMU doit s'arrêter seul) ;
# 2. même clé avec BOOTX64-panne.efi (exception provoquée exprès) : l'écran d'erreur s'affiche, Entrée redémarre.
# Résultats dans build/qemu-systeme/ : captures, console-*.log (port série).
set -eu

ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT"
QEMU=tools/qemu/bin/qemu-system-x86_64
FIRMWARE=tools/qemu/share/qemu/edk2-x86_64-code.fd
OUT=build/qemu-systeme
SOCK=$OUT/monitor.sock

[ -x "$QEMU" ] || { echo "QEMU absent : lancez 'make qemu-deps'."; exit 1; }
rm -rf "$OUT"
mkdir -p "$OUT"

# image ESPRIT NOM : clé FAT32 avec ce jeu et le fichier qui demande le mode système
image() {
    rm -rf "$OUT/esp"
    mkdir -p "$OUT/esp/EFI/BOOT" "$OUT/esp/VOXELASM"
    cp "$1" "$OUT/esp/EFI/BOOT/BOOTX64.EFI"
    echo "mode systeme" > "$OUT/esp/VOXELASM/SYSTEME"
    hdiutil create -quiet -srcfolder "$OUT/esp" -volname VOXELASM -fs "MS-DOS FAT32" \
        -layout MBRSPUD -size 64m -format UDTO "$OUT/$2"
    mv "$OUT/$2.cdr" "$OUT/$2.img"
    rm -rf "$OUT/esp"
}
image build/BOOTX64.EFI systeme
image build/BOOTX64-panne.efi panne

monitor() { printf '%s\n' "$1" | nc -U -w 2 "$SOCK" > /dev/null 2>&1 || true; }
capture() {
    monitor "screendump $ROOT/$OUT/$1.ppm"
    sleep 1
    /usr/bin/python3 -I tools/ppm2png.py "$OUT/$1.ppm" "$OUT/$1.png" && rm -f "$OUT/$1.ppm"
    echo "capture : $OUT/$1.png"
}
# wait_console FICHIER TEXTE N : attend (60 s au plus) que TEXTE apparaisse N fois
wait_console() {
    for i in $(seq 1 120); do
        n=$(LC_ALL=C grep -c "$2" "$1" 2>/dev/null || true)
        if [ "${n:-0}" -ge "$3" ]; then sleep 2; return 0; fi
        sleep 0.5
    done
    echo "attente dépassée : « $2 » (×$3) absent de la console"
}
if [ -z "${ACCEL:-}" ]; then
    if [ "$(sysctl -n kern.hv_support 2>/dev/null)" = 1 ]; then ACCEL=hvf; else ACCEL=tcg; fi
fi
SMP=${SMP:-4}
echo "Processeur : $ACCEL, $SMP cœur(s)"
start() {   # start IMAGE CONSOLE
    rm -f "$SOCK"
    "$QEMU" -machine q35 -accel "$ACCEL" -smp "$SMP" -m 256 -net none -display none \
        -drive if=pflash,format=raw,readonly=on,file="$FIRMWARE" \
        -drive format=raw,file="$OUT/$1.img",snapshot=on \
        -serial file:"$OUT/$2" \
        -monitor unix:"$SOCK",server,nowait &
    QEMU_PID=$!
}
stopped() {  # attend (20 s au plus) que QEMU s'arrête seul ; 0 = arrêté
    for i in $(seq 1 20); do
        if ! kill -0 $QEMU_PID 2>/dev/null; then return 0; fi
        sleep 1
    done
    monitor "quit"; sleep 1; return 1
}

# --- 1. Jeu en mode système ---
LOG=$OUT/console-jeu.log
start systeme console-jeu.log
trap 'kill $QEMU_PID 2>/dev/null || true' EXIT
wait_console "$LOG" "clavier PS/2" 1
capture sys-titre
monitor "sendkey ret"; sleep 1                  # « Jouer »
capture sys-scene
monitor "sendkey w 1500"; sleep 2               # touche tenue 1,5 s (le PS/2 signale le relâchement)
capture sys-avance
monitor "sendkey left 600"; sleep 1
capture sys-tourne
monitor "sendkey esc"; sleep 1
capture sys-pause
for i in 1 2 3; do monitor "sendkey down"; sleep 0.3; done
monitor "sendkey ret"                           # « Eteindre la machine »
if stopped; then jeu_stop=0; else jeu_stop=1; fi

# --- 2. Écran d'erreur ---
PLOG=$OUT/console-panne.log
start panne console-panne.log
wait_console "$PLOG" "Exception" 1
capture sys-panne
monitor "sendkey ret"                           # redémarrer
wait_console "$PLOG" "VoxelAsm demarre" 2
monitor "quit"; sleep 1
trap - EXIT

echo "--- console du mode système (port série) ---"
LC_ALL=C sed -e 's/\x1b\[[0-9;?]*[A-Za-z]//g' -e 's/\r//g' "$LOG" | grep -a -E "Mode systeme|coeur|Sauvegarde|extinction" | tail -12
echo "--- écran d'erreur ---"
LC_ALL=C sed -e 's/\r//g' "$PLOG" | grep -a -A3 "s'est arrete" | head -6
echo "---"
ok=0
check() {  # check FICHIER TEXTE
    if LC_ALL=C grep -q "$2" "$1"; then echo "OK      « $2 »"; else echo "MANQUE  « $2 »"; ok=1; fi
}
check "$LOG" "le jeu quitte les services du firmware"
check "$LOG" "machine prise"
check "$LOG" "$SMP coeur(s) en marche"
check "$LOG" "clavier PS/2"
check "$LOG" "extinction"
if [ $jeu_stop -eq 0 ]; then echo "OK      la machine s'est éteinte (QEMU arrêté seul)"
else echo "MANQUE  extinction : QEMU tournait encore"; ok=1; fi
check "$PLOG" "instruction invalide (vecteur 6), coeur 0"
n=$(LC_ALL=C grep -c "VoxelAsm demarre" "$PLOG" || true)
if [ "${n:-0}" -ge 2 ]; then echo "OK      redémarrage depuis l'écran d'erreur"
else echo "MANQUE  redémarrage depuis l'écran d'erreur"; ok=1; fi
exit $ok
