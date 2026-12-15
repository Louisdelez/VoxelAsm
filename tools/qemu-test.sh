#!/bin/sh
# Test automatique dans QEMU + OVMF (vrai firmware UEFI), sans fenêtre :
# démarre build/voxelasm.img, déplace la caméra dans la scène 3D, ouvre le menu pause et redémarre ; vérifie que
# la partie reprend depuis la sauvegarde, puis éteint la machine et vérifie que QEMU s'arrête seul.
# Résultats dans build/qemu/ : captures ecran-*.png et console.log.
set -eu

ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT"
QEMU=tools/qemu/bin/qemu-system-x86_64
FIRMWARE=tools/qemu/share/qemu/edk2-x86_64-code.fd
OUT=build/qemu
SOCK=$OUT/monitor.sock

[ -x "$QEMU" ] || { echo "QEMU absent : lancez 'make qemu-deps'."; exit 1; }
mkdir -p "$OUT"
rm -f "$SOCK" "$OUT"/*.ppm "$OUT"/*.png "$OUT/console.log"

monitor() { printf '%s\n' "$1" | nc -U -w 2 "$SOCK" > /dev/null 2>&1 || true; }
capture() {
    monitor "screendump $ROOT/$OUT/$1.ppm"
    sleep 1
    /usr/bin/python3 -I tools/ppm2png.py "$OUT/$1.ppm" "$OUT/$1.png" && rm -f "$OUT/$1.ppm"
    echo "capture : $OUT/$1.png"
}

"$QEMU" -machine q35 -m 256 -net none -display none \
    -drive if=pflash,format=raw,readonly=on,file="$FIRMWARE" \
    -drive format=raw,file=build/voxelasm.img,snapshot=on \
    -serial file:"$OUT/console.log" \
    -monitor unix:"$SOCK",server,nowait &
QEMU_PID=$!
trap 'kill $QEMU_PID 2>/dev/null || true' EXIT
# (snapshot=on : l'image n'est pas modifiée ; les écritures du jeu durent jusqu'à l'arrêt de QEMU,
#  redémarrages compris.)

echo "QEMU démarré (firmware OVMF), attente du démarrage du jeu…"
sleep "${WAIT_BOOT:-15}"
capture ecran-scene
# Avancer vers le cube (frappes répétées, comme une touche tenue), puis tourner à gauche.
for i in $(seq 1 14); do monitor "sendkey w"; sleep 0.1; done
sleep 0.8
capture ecran-avance
for i in $(seq 1 8); do monitor "sendkey left"; sleep 0.1; done
sleep 0.8
capture ecran-tourne
# (Pas de test de la souris : le firmware OVMF fourni avec QEMU n'a pas de pilote de souris ;
#  la souris se vérifie sur le banc d'essai et sur une vraie machine.)
# Pause, puis redémarrage (R) : la partie est sauvegardée.
monitor "sendkey esc"
sleep 1
capture ecran-pause
monitor "sendkey r"
echo "redémarrage demandé, attente du nouveau démarrage…"
sleep "${WAIT_BOOT:-15}"
capture ecran-reprise
# Pause, puis extinction (E) : QEMU doit s'arrêter de lui-même.
monitor "sendkey esc"
sleep 1
monitor "sendkey e"
stopped=1
for i in $(seq 1 20); do
    if ! kill -0 $QEMU_PID 2>/dev/null; then stopped=0; break; fi
    sleep 1
done
if [ $stopped -ne 0 ]; then monitor "quit"; fi
wait $QEMU_PID 2>/dev/null || true
trap - EXIT

echo "--- console UEFI (port série) ---"
# Retire les séquences de contrôle du terminal pour ne garder que le texte.
LC_ALL=C sed -e 's/\x1b\[[0-9;?]*[A-Za-z]//g' -e 's/\r//g' "$OUT/console.log" | grep -v '^[[:space:]]*$' \
    | grep -v '^BdsDxe' | tail -30
echo "---"
ok=0
for msg in "VoxelAsm demarre" "Ecran :" "Rendu :" "peripherique(s) de pointage" "Sauvegarde : sur le volume" \
           "Partie sauvegardee" "redemarrage" "Partie reprise" "extinction"; do
    if LC_ALL=C grep -q "$msg" "$OUT/console.log"; then echo "OK      « $msg »"; else echo "MANQUE  « $msg »"; ok=1; fi
done
if [ $stopped -eq 0 ]; then echo "OK      la machine s'est éteinte (QEMU arrêté seul)"
else echo "MANQUE  extinction : QEMU tournait encore"; ok=1; fi
exit $ok
