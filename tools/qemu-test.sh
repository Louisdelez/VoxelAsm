#!/bin/sh
# Test automatique dans QEMU + OVMF (vrai firmware UEFI), sans fenêtre :
# démarre build/voxelasm.img, capture l'écran, appuie sur Échap, vérifie les messages du jeu.
# Résultats dans build/qemu/ : ecran-jeu.png, ecran-apres-echap.png, console.log.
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

echo "QEMU démarré (firmware OVMF), attente du démarrage du jeu…"
sleep "${WAIT_BOOT:-15}"
capture ecran-jeu
monitor "sendkey esc"
sleep 3
capture ecran-apres-echap
monitor "quit"
wait $QEMU_PID 2>/dev/null || true
trap - EXIT

echo "--- console UEFI (port série) ---"
# Retire les séquences de contrôle du terminal pour ne garder que le texte.
LC_ALL=C sed -e 's/\x1b\[[0-9;?]*[A-Za-z]//g' -e 's/\r//g' "$OUT/console.log" | grep -v '^[[:space:]]*$' | tail -15
echo "---"
ok=0
for msg in "VoxelAsm demarre" "Ecran :" "au revoir"; do
    if LC_ALL=C grep -q "$msg" "$OUT/console.log"; then echo "OK      « $msg »"; else echo "MANQUE  « $msg »"; ok=1; fi
done
exit $ok
