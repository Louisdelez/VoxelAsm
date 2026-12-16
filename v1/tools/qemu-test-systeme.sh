#!/bin/sh
# Test du mode système dans QEMU + OVMF, sans fenêtre (make qemu-test-systeme) :
# 1. clé avec \VOXELASM\SYSTEME : le jeu quitte le firmware, démarre les cœurs lui-même, se joue au clavier et
#    à la souris PS/2 (titre, marche, arrêt quand la touche est relâchée, regard, pause), puis s'éteint par le
#    menu (QEMU doit s'arrêter seul) ;
# 2. même chose sans PS/2, en USB : contrôleur xHCI, concentrateur, clavier et souris derrière lui ; un second
#    clavier est branché puis débranché pendant la partie ;
# 3. même clé avec BOOTX64-panne.efi (exception provoquée exprès) : l'écran d'erreur s'affiche, Entrée redémarre ;
# 4. sauvegarde par nos pilotes, sur un disque SATA (table MBR), NVMe (table GPT) puis une clé USB : un bloc cassé,
#    « Redemarrer » (partie et blocs écrits en FAT32 par le jeu), reprise au démarrage suivant (relue par le
#    firmware), extinction (fichiers remplacés), puis l'image vérifiée par fsck_msdos (macOS).
# Résultats dans build/qemu-systeme/ : captures, console-*.log (port série).
set -eu

ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT"
QEMU=../tools/qemu/bin/qemu-system-x86_64
FIRMWARE=../tools/qemu/share/qemu/edk2-x86_64-code.fd
OUT=build/qemu-systeme
SOCK=$OUT/monitor.sock

[ -x "$QEMU" ] || { echo "QEMU absent : lancez 'make qemu-deps'."; exit 1; }
rm -rf "$OUT"
mkdir -p "$OUT"

# image ESPRIT NOM [DISPOSITION] : clé FAT32 (MBR, ou GPT avec GPTSPUD) avec ce jeu et le fichier qui demande
# le mode système
image() {
    rm -rf "$OUT/esp"
    mkdir -p "$OUT/esp/EFI/BOOT" "$OUT/esp/VOXELASM"
    cp "$1" "$OUT/esp/EFI/BOOT/BOOTX64.EFI"
    echo "mode systeme" > "$OUT/esp/VOXELASM/SYSTEME"
    hdiutil create -quiet -srcfolder "$OUT/esp" -volname VOXELASM -fs "MS-DOS FAT32" \
        -layout "${3:-MBRSPUD}" -size 64m -format UDTO "$OUT/$2"
    mv "$OUT/$2.cdr" "$OUT/$2.img"
    rm -rf "$OUT/esp"
}
image build/BOOTX64.EFI systeme
image build/BOOTX64-panne.efi panne

monitor() { printf '%s\n' "$1" | nc -U -w 2 "$SOCK" > /dev/null 2>&1 || true; }
capture() {
    monitor "screendump $ROOT/$OUT/$1.ppm"
    sleep 1
    if /usr/bin/python3 -I ../tools/ppm2png.py "$OUT/$1.ppm" "$OUT/$1.png" 2>/dev/null; then
        echo "capture : $OUT/$1.png"
    else
        echo "capture impossible : $1 (QEMU arrêté ?)"
    fi
}
differ() {  # differ A B : part du centre de l'image qui a changé entre deux captures (en %)
    /usr/bin/python3 -I tools/compare-ppm.py "$OUT/$1.ppm" "$OUT/$2.ppm"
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
start() {   # start IMAGE CONSOLE [MACHINE [OPTIONS…]]
    image=$1; console=$2; machine=${3:-q35}
    shift 2; [ $# -gt 0 ] && shift
    rm -f "$SOCK"
    # (DISK : branchement du disque, par défaut SATA et sans écrire dans l'image)
    "$QEMU" -machine "$machine" -accel "$ACCEL" -smp "$SMP" -m 256 -net none -display none "$@" \
        -drive if=pflash,format=raw,readonly=on,file="$FIRMWARE" \
        ${DISK:--drive format=raw,file=$OUT/$image.img,snapshot=on} \
        -serial file:"$OUT/$console" \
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

# play PRÉFIXE : titre, marche, arrêt, regard à la souris, pause, extinction ; résultats dans PRÉFIXE_*
play() {
    capture "$1-titre"
    monitor "sendkey ret"; sleep 1                  # « Jouer »
    capture "$1-scene"
    monitor "sendkey w 1500"; sleep 2               # touche tenue 1,5 s
    capture "$1-avance"
    eval "${1}_moved=\$(differ $1-scene $1-avance)"
    # Touche relâchée : l'image doit se figer (le joueur peut encore finir de tomber : on attend 10 s au plus)
    previous="$1-avance"
    for i in 1 2 3 4 5 6 7 8 9 10; do
        sleep 1
        capture "$1-arret"
        still=$(differ "$previous" "$1-arret")
        if /usr/bin/python3 -I -c "import sys; sys.exit(float(sys.argv[1]) >= 3)" "$still"; then break; fi
        cp "$OUT/$1-arret.ppm" "$OUT/$1-avant-arret.ppm"; previous="$1-avant-arret"
    done
    eval "${1}_still=$still"
    for i in 1 2 3; do monitor "mouse_move 120 0"; sleep 0.3; done
    sleep 1
    capture "$1-souris"
    eval "${1}_looked=\$(differ $1-arret $1-souris)"
    monitor "sendkey esc"; sleep 1
    capture "$1-pause"
    for i in 1 2 3; do monitor "sendkey down"; sleep 1; done
    monitor "sendkey ret"                           # « Eteindre la machine »
    if stopped; then eval "${1}_stop=0"; else eval "${1}_stop=1"; fi
}

# disk_opts SORTE IMAGE : le disque de démarrage branché en SATA (AHCI), NVMe ou clé USB (xHCI)
disk_opts() {
    case $1 in
        sata) echo "-drive format=raw,file=$OUT/$2.img" ;;
        nvme) echo "-drive if=none,id=d0,format=raw,file=$OUT/$2.img -device nvme,drive=d0,serial=voxelasm" ;;
        usb)  echo "-device qemu-xhci,id=xhci -drive if=none,id=d0,format=raw,file=$OUT/$2.img -device usb-storage,bus=xhci.0,drive=d0" ;;
    esac
}
# fsck_image IMAGE : 0 si fsck_msdos ne trouve rien à corriger (image vue comme un disque, sans la monter)
fsck_image() {
    dev=$(hdiutil attach -nomount -imagekey diskimage-class=CRawDiskImage "$OUT/$1.img" | head -1 | awk '{print $1}')
    if fsck_msdos -n "${dev}s1" > "$OUT/fsck-$1.log" 2>&1; then r=0; else r=1; fi
    hdiutil detach -quiet "$dev"
    return $r
}
# play_from_title PRÉFIXE : Entrée à l'écran titre, renvoyée si l'image n'a pas changé (une frappe peut se
# perdre côté QEMU quand le Mac est très occupé)
play_from_title() {
    capture "$1-titre"
    for i in 1 2 3; do
        monitor "sendkey ret"; sleep 1.5
        capture "$1-jeu"
        if /usr/bin/python3 -I -c "import sys; sys.exit(float(sys.argv[1]) < 20)" "$(differ "$1-titre" "$1-jeu")"; then
            return 0
        fi
        echo "Entrée sans effet à l'écran titre : renvoyée"
    done
}
# save_round SORTE DISPOSITION : partie, bloc cassé, « Redemarrer », reprise, extinction, fsck ; résultats
# dans console-disque-SORTE.log, SORTE_stop et SORTE_fsck (0 = bon)
save_round() {
    image build/BOOTX64.EFI "disque-$1" "$2"
    L=$OUT/console-disque-$1.log
    DISK=$(disk_opts "$1" "disque-$1")
    start "disque-$1" "console-disque-$1.log"
    DISK=
    wait_console "$L" "Sauvegardes" 1; sleep 2
    play_from_title "disque-$1"                     # « Jouer »
    monitor "sendkey down 2000"; sleep 2.5          # regard vers le sol…
    monitor "sendkey x 1500"; sleep 2               # … blocs cassés (X tenu)
    capture "disque-$1-casse"
    # (frappes espacées : QEMU ne garde que 16 octets de clavier PS/2, et sous TCG une image dure ~1 s)
    monitor "sendkey esc"; sleep 1.5
    for i in 1 2 3 4; do monitor "sendkey down"; sleep 1; done
    monitor "sendkey ret"                           # « Redemarrer » : partie et blocs sauvegardés
    wait_console "$L" "Sauvegardes" 2; sleep 2
    play_from_title "disque-$1-reprise"
    monitor "sendkey esc"; sleep 1.5
    for i in 1 2 3; do monitor "sendkey down"; sleep 1; done
    monitor "sendkey ret"                           # « Eteindre la machine » : sauvegardés de nouveau
    if stopped; then eval "${1}_stop=0"; else eval "${1}_stop=1"; fi
    if fsck_image "disque-$1"; then eval "${1}_fsck=0"; else eval "${1}_fsck=1"; fi
}

# --- 1. Jeu en mode système, PS/2 ---
LOG=$OUT/console-jeu.log
start systeme console-jeu.log
trap 'kill $QEMU_PID 2>/dev/null || true' EXIT
wait_console "$LOG" "PS/2 : clavier" 1
play sys

# --- 2. Jeu en mode système, USB seulement ---
ULOG=$OUT/console-usb.log
start systeme console-usb.log q35,i8042=off -device qemu-xhci,id=xhci \
    -device usb-hub,bus=xhci.0,port=1 \
    -device usb-kbd,bus=xhci.0,port=1.1 -device usb-mouse,bus=xhci.0,port=1.2
wait_console "$ULOG" "USB : souris" 1
monitor "device_add usb-kbd,bus=xhci.0,port=2,id=kbd2"     # branché pendant le titre…
wait_console "$ULOG" "USB : clavier" 2
monitor "device_del kbd2"                                  # … et débranché
wait_console "$ULOG" "debranche" 1
play usb

# --- 3. Écran d'erreur ---
PLOG=$OUT/console-panne.log
start panne console-panne.log
wait_console "$PLOG" "Exception" 1
capture sys-panne
monitor "sendkey ret"                           # redémarrer
wait_console "$PLOG" "VoxelAsm demarre" 2
monitor "quit"; sleep 1

# --- 4. Sauvegardes : SATA, NVMe, clé USB ---
save_round sata MBRSPUD
save_round nvme GPTSPUD
save_round usb MBRSPUD
trap - EXIT

echo "--- console du mode système (port série) ---"
LC_ALL=C sed -e 's/\x1b\[[0-9;?]*[A-Za-z]//g' -e 's/\r//g' "$LOG" | grep -a -E "Mode systeme|PS/2|USB|extinction" | tail -12
echo "--- console, USB seulement ---"
LC_ALL=C sed -e 's/\x1b\[[0-9;?]*[A-Za-z]//g' -e 's/\r//g' "$ULOG" | grep -a -E "Mode systeme|PS/2|USB|extinction" | tail -12
echo "--- changements à l'image (%) : marche, après le relâchement, regard ---"
echo "PS/2 : $sys_moved  $sys_still  $sys_looked"
echo "USB  : $usb_moved  $usb_still  $usb_looked"
echo "--- sauvegardes (console) ---"
for k in sata nvme usb; do
    LC_ALL=C sed -e 's/\x1b\[[0-9;?]*[A-Za-z]//g' -e 's/\r//g' "$OUT/console-disque-$k.log" \
        | grep -a -E "Disque|Sauvegardes|Blocs|Partie reprise" | tr '\n' '|' ; echo
done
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
check "$LOG" "PS/2 : clavier et souris"
check "$LOG" "Disque : SATA, port 0"
check "$LOG" "Sauvegardes : volume de demarrage retrouve"
check "$LOG" "extinction"
check "$ULOG" "USB : controleur xHCI"
# (le xHCI de QEMU numérote d'abord ses 4 ports USB 3 : les ports USB 2 sont 5 à 8)
check "$ULOG" "USB : concentrateur, port 5"
check "$ULOG" "USB : clavier, port 5"
check "$ULOG" "USB : souris, port 5"
check "$ULOG" "USB : clavier, port 6"
check "$ULOG" "USB : debranche, port 6"
check "$ULOG" "extinction"
moves() {  # moves NOM AVANCE ARRÊT REGARD STOP
    if [ "$5" -eq 0 ]; then echo "OK      $1 : la machine s'est éteinte (QEMU arrêté seul)"
    else echo "MANQUE  $1 : extinction, QEMU tournait encore"; ok=1; fi
    if /usr/bin/python3 -I -c "import sys; a,b,c = map(float, sys.argv[1:]); sys.exit(not (a > 10 and b < 3 and c > 10))" "$2" "$3" "$4"
    then echo "OK      $1 : marche, arrêt au relâchement, regard à la souris"
    else echo "MANQUE  $1 : marche $2 %, après relâchement $3 %, regard $4 %"; ok=1; fi
}
moves PS/2 "$sys_moved" "$sys_still" "$sys_looked" "$sys_stop"
moves USB "$usb_moved" "$usb_still" "$usb_looked" "$usb_stop"
check "$PLOG" "instruction invalide (vecteur 6), coeur 0"
n=$(LC_ALL=C grep -c "VoxelAsm demarre" "$PLOG" || true)
if [ "${n:-0}" -ge 2 ]; then echo "OK      redémarrage depuis l'écran d'erreur"
else echo "MANQUE  redémarrage depuis l'écran d'erreur"; ok=1; fi
saved() {  # saved SORTE TEXTE-DU-DISQUE STOP FSCK
    L=$OUT/console-disque-$1.log
    check "$L" "Disque : $2"
    check "$L" "Blocs changes sauvegardes : [1-9]"
    check "$L" "Partie reprise"
    check "$L" "Blocs changes : [1-9]"
    if [ "$3" -eq 0 ]; then echo "OK      $1 : la machine s'est éteinte (QEMU arrêté seul)"
    else echo "MANQUE  $1 : extinction, QEMU tournait encore"; ok=1; fi
    if [ "$4" -eq 0 ]; then echo "OK      $1 : fsck_msdos ne trouve rien à corriger"
    else echo "MANQUE  $1 : fsck_msdos (voir $OUT/fsck-disque-$1.log)"; ok=1; fi
}
saved sata "SATA, port 0" "$sata_stop" "$sata_fsck"
saved nvme "NVMe" "$nvme_stop" "$nvme_fsck"
saved usb "cle USB" "$usb_stop" "$usb_fsck"
exit $ok
