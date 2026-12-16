#!/bin/sh
# Test automatique dans QEMU + OVMF (vrai firmware UEFI), sans fenêtre :
# démarre build/voxelasm.img, passe l'écran titre, joue dans la scène 3D, ouvre la pause et les réglages et redémarre ;
# vérifie que la partie reprend depuis la sauvegarde, crée un nouveau monde, puis éteint la machine (QEMU s'arrête seul).
# Résultats dans build/qemu/ : captures ecran-*.png et console.log.
set -eu

ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT"
QEMU=../tools/qemu/bin/qemu-system-x86_64
FIRMWARE=../tools/qemu/share/qemu/edk2-x86_64-code.fd
OUT=build/qemu
SOCK=$OUT/monitor.sock

[ -x "$QEMU" ] || { echo "QEMU absent : lancez 'make qemu-deps'."; exit 1; }
mkdir -p "$OUT"
rm -f "$SOCK" "$OUT"/*.ppm "$OUT"/*.png "$OUT/console.log"

monitor() { printf '%s\n' "$1" | nc -U -w 2 "$SOCK" > /dev/null 2>&1 || true; }
capture() {
    monitor "screendump $ROOT/$OUT/$1.ppm"
    sleep 1
    /usr/bin/python3 -I ../tools/ppm2png.py "$OUT/$1.ppm" "$OUT/$1.png" && rm -f "$OUT/$1.ppm"
    echo "capture : $OUT/$1.png"
}

# wait_console TEXTE N : attend (au plus 60 s) que TEXTE apparaisse N fois sur la console, puis laisse
# au jeu le temps d'afficher sa première image.
wait_console() {
    for i in $(seq 1 120); do
        n=$(LC_ALL=C grep -c "$1" "$OUT/console.log" 2>/dev/null || true)
        if [ "${n:-0}" -ge "$2" ]; then sleep 3; return 0; fi
        sleep 0.5
    done
    echo "attente dépassée : « $1 » (×$2) absent de la console"
}

# Processeur : virtualisé par macOS (hvf, vitesse réelle) si le Mac le permet, sinon émulé (tcg, environ
# dix fois plus lent pour le rendu). ACCEL=tcg force l'émulation.
if [ -z "${ACCEL:-}" ]; then
    if [ "$(sysctl -n kern.hv_support 2>/dev/null)" = 1 ]; then ACCEL=hvf; else ACCEL=tcg; fi
fi
SMP=${SMP:-4}                                   # cœurs de la machine virtuelle
echo "Processeur : $ACCEL, $SMP cœur(s)"
"$QEMU" -machine q35 -accel "$ACCEL" -smp "$SMP" -m 256 -net none -display none \
    -drive if=pflash,format=raw,readonly=on,file="$FIRMWARE" \
    -drive format=raw,file=build/voxelasm.img,snapshot=on \
    -serial file:"$OUT/console.log" \
    -monitor unix:"$SOCK",server,nowait &
QEMU_PID=$!
trap 'kill $QEMU_PID 2>/dev/null || true' EXIT
# (snapshot=on : l'image n'est pas modifiée ; les écritures du jeu durent jusqu'à l'arrêt de QEMU,
#  redémarrages compris.)

echo "QEMU démarré (firmware OVMF), attente du démarrage du jeu…"
wait_console "Echap : pause" 1
sleep 1
capture ecran-titre
# Écran titre : « Jouer » (Entrée).
monitor "sendkey ret"; sleep 1
capture ecran-scene
# Avancer vers le cube (frappes répétées, comme une touche tenue), puis tourner à gauche.
for i in $(seq 1 14); do monitor "sendkey w"; sleep 0.1; done
sleep 0.8
capture ecran-avance
for i in $(seq 1 8); do monitor "sendkey left"; sleep 0.1; done
sleep 0.8
capture ecran-tourne
# Blocs : regarder vers le sol (une frappe sur la flèche bas, tenue environ une demi-seconde : le monde est tiré
# au hasard, le sol devant n'est pas toujours à portée), casser le bloc visé (X) deux fois, puis poser des pavés
# (touche 2, puis E) dans le trou.
monitor "sendkey down"; sleep 0.8
monitor "sendkey x"; sleep 0.5
monitor "sendkey x"; sleep 0.5
capture ecran-casse
monitor "sendkey 2"; sleep 0.2; monitor "sendkey e"; sleep 0.5
capture ecran-pose
# Nuit (T avance d'une heure : 14 fois, vers 22 h), puis une torche (case 9) posée contre le bloc visé ;
# l'heure est sauvegardée et retrouvée à la reprise.
for i in $(seq 1 14); do monitor "sendkey t"; sleep 0.1; done
sleep 1
capture ecran-nuit
monitor "sendkey 9"; sleep 0.2; monitor "sendkey e"; sleep 0.8
capture ecran-torche
# Distance de vue + 2 (touche =), puis longue marche en sautant (W et Espace tenus : frappes alternées) par-dessus
# les marches du terrain : le monde se charge en route (environ 50 blocs).
monitor "sendkey equal"; sleep 0.3; monitor "sendkey equal"; sleep 0.3
for i in $(seq 1 100); do monitor "sendkey w"; sleep 0.06; monitor "sendkey spc"; sleep 0.06; done
sleep 1
capture ecran-marche
# Saut (capture en l'air), puis vol (V) et montée (Espace tenu) : la reprise doit retrouver le joueur en vol.
monitor "sendkey spc"; sleep 0.25
capture ecran-saut
sleep 1
monitor "sendkey v"; sleep 0.3
for i in $(seq 1 25); do monitor "sendkey spc"; sleep 0.06; done
sleep 1
capture ecran-vol
# (Pas de test de la souris : le firmware OVMF fourni avec QEMU n'a pas de pilote de souris ;
#  la souris se vérifie sur le banc d'essai et sur une vraie machine.)
# Pause, réglages (distance de vue + 1 avec la flèche droite), retour, puis « Redemarrer » : la partie est
# sauvegardée. Menu pause : Reprendre, Reglages, Ecran titre, Eteindre, Redemarrer, Revenir au firmware.
monitor "sendkey esc"
sleep 1
capture ecran-pause
monitor "sendkey down"; sleep 0.2; monitor "sendkey ret"; sleep 0.5
monitor "sendkey right"; sleep 0.5
capture ecran-reglages
monitor "sendkey esc"; sleep 0.3
for i in 1 2 3; do monitor "sendkey down"; sleep 0.2; done
monitor "sendkey ret"
echo "redémarrage demandé, attente du nouveau démarrage…"
wait_console "Echap : pause" 2
sleep 1
monitor "sendkey ret"; sleep 1
capture ecran-reprise
# Pause, « Ecran titre », « Nouveau monde », « Oui » : le monde et ses blocs changés sont remplacés.
monitor "sendkey esc"; sleep 0.5
monitor "sendkey down"; sleep 0.2; monitor "sendkey down"; sleep 0.2; monitor "sendkey ret"; sleep 0.5
monitor "sendkey down"; sleep 0.2; monitor "sendkey ret"; sleep 0.5
monitor "sendkey down"; sleep 0.2; monitor "sendkey ret"; sleep 3
capture ecran-nouveau
# « Jouer », pause, « Eteindre la machine » : QEMU doit s'arrêter de lui-même (plus aucun bloc changé).
monitor "sendkey ret"; sleep 1
monitor "sendkey esc"; sleep 0.5
for i in 1 2 3; do monitor "sendkey down"; sleep 0.2; done
monitor "sendkey ret"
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
           "Partie sauvegardee" "redemarrage" "Partie reprise" "Blocs changes sauvegardes : 0" "extinction"; do
    if LC_ALL=C grep -q "$msg" "$OUT/console.log"; then echo "OK      « $msg »"; else echo "MANQUE  « $msg »"; ok=1; fi
done
# Blocs changés : autant retrouvés au redémarrage que sauvegardés avant (au moins un ; leur nombre dépend du
# terrain, tiré au hasard).
saved=$(LC_ALL=C grep -a -o "Blocs changes sauvegardes : [0-9]*" "$OUT/console.log" | head -1 | grep -o "[0-9]*$")
loaded=$(LC_ALL=C grep -a -o "Blocs changes : [0-9]*" "$OUT/console.log" | sed -n 2p | grep -o "[0-9]*$")
if [ -n "$saved" ] && [ "$saved" -gt 0 ] && [ "$saved" = "$loaded" ]; then
    echo "OK      $saved bloc(s) changé(s) sauvegardé(s), retrouvé(s) au redémarrage"
else echo "MANQUE  blocs changés : ${saved:-?} sauvegardé(s), ${loaded:-?} retrouvé(s)"; ok=1; fi
if [ $stopped -eq 0 ]; then echo "OK      la machine s'est éteinte (QEMU arrêté seul)"
else echo "MANQUE  extinction : QEMU tournait encore"; ok=1; fi
exit $ok
