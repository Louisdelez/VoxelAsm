#!/bin/sh
# Test automatique du système dans QEMU + OVMF (vrai firmware UEFI), sans fenêtre.
#   - démarrage sur q35 (disque SATA), sur l'ancienne machine pc (disque IDE) et avec 6 Gio de mémoire : le noyau
#     prend la mémoire, démarre tous les cœurs, répartit des tâches de calcul, dort juste ; puis le bouton
#     d'alimentation (system_powerdown) doit éteindre la machine (QEMU s'arrête seul) ;
#   - options : test-extinction, test-redemarrage (avec -no-reboot : QEMU s'arrête seul), et l'écran d'erreur
#     (test-panne : exception, test-panique, test-ecriture : code du noyau protégé, test-pile : débordement).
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
# attendre FICHIER TEXTE : au plus 90 s
attendre() {
    for i in $(seq 1 180); do
        if LC_ALL=C grep -qE "$2" "$1" 2>/dev/null; then sleep 1; return 0; fi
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

# fin_seule NOM : attend (au plus 20 s) que QEMU s'arrête seul ; l'écrit dans le journal NOM.
fin_seule() {
    for i in $(seq 1 40); do
        if ! kill -0 "$QEMU_PID" 2>/dev/null; then
            wait "$QEMU_PID" 2>/dev/null || true
            QEMU_PID=
            echo "QEMU arrete seul" >> "$OUT/$1.log"
            return 0
        fi
        sleep 0.5
    done
    echo "QEMU toujours en marche" >> "$OUT/$1.log"
    arreter
}

# essai NOM IMAGE ATTENDU [MACHINE [MÉMOIRE [SUITE]]] : démarre, attend le texte ATTENDU sur le port série,
# capture l'écran ; SUITE : « bouton » (bouton d'alimentation, puis arrêt seul attendu), « seul » (arrêt seul
# attendu) ; sinon QEMU est arrêté par le script.
essai() {
    rm -f "$SOCK"
    reboot=
    [ "$1" = redemarrage ] && reboot=-no-reboot
    "$QEMU" -machine "${4:-q35}" -accel "$ACCEL" -smp "$SMP" -m "${5:-256}" -net none -display none $reboot \
        -drive if=pflash,format=raw,readonly=on,file="$FIRMWARE" \
        -drive format=raw,file="$OUT/$2.img",snapshot=on \
        -serial file:"$OUT/$1.log" \
        -monitor unix:"$SOCK",server,nowait &
    QEMU_PID=$!
    attendre "$OUT/$1.log" "$3"
    case "${6:-}" in
        bouton) capture "$1"; monitor system_powerdown; fin_seule "$1" ;;
        seul) fin_seule "$1" ;;
        *) capture "$1"; arreter ;;
    esac
}

image normal
for o in extinction redemarrage panne panique ecriture pile; do image "$o" "test-$o"; done

essai demarrage normal "Bilan : calcul" q35 256 bouton
essai demarrage-pc normal "Bilan : calcul" pc 256 bouton
essai demarrage-6g normal "Bilan : calcul" q35 6144 bouton
essai extinction extinction "Extinction" q35 256 seul
essai redemarrage redemarrage "Redemarrage" q35 256 seul
essai panne panne "PANNE : Exception 6"
essai panique panique "PANNE : Panique du noyau"
essai ecriture ecriture "PANNE : Exception 14"
essai pile pile "PANNE : Exception 8"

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
    verifier $j "Noyau : demarre" "$j : noyau démarré après ExitBootServices"
    verifier $j "Memoire : tables du noyau en place, [1-9][0-9]* Mio libres" "$j : tables des pages et cadres du noyau"
    verifier $j "ACPI : r.+vision [0-9], .*[1-9] c.+urs, [1-9] IOAPIC" "$j : tables ACPI (MADT)"
    verifier $j "Horloge : TSC [0-9]+\\.[0-9]+ GHz \\((minuterie ACPI|HPET)\\)" "$j : TSC étalonné"
    verifier $j "Coeurs : $SMP en marche" "$j : $SMP cœur(s) démarré(s)"
    verifier $j "Tas : ok" "$j : tas du noyau"
    verifier $j "Sommeil : 500 ms demandees, (49[5-9]|5[0-2][0-9]) ms mesurees" "$j : sommeil d'une tâche (500 ms ± 25)"
    verifier $j "Bilan : calcul sur $SMP coeur\\(s\\)" "$j : tâches de calcul réparties sur les $SMP cœur(s)"
    verifier $j "Bilan : coeur $((SMP - 1)) \\(APIC [0-9]+\\) : [1-9][0-9]* tics" "$j : minuterie sur le dernier cœur"
    verifier $j "Bouton d'alimentation : extinction" "$j : bouton d'alimentation reçu"
    verifier $j "QEMU arrete seul" "$j : machine éteinte (QEMU arrêté seul)"
done
verifier demarrage-6g "Memoire : tables du noyau en place, [5-6][0-9][0-9][0-9] Mio libres" "6 Gio : toute la mémoire prise en main"
verifier extinction "QEMU arrete seul" "test-extinction : machine éteinte"
verifier redemarrage "QEMU arrete seul" "test-redemarrage : machine redémarrée"
verifier panne "PANNE : Exception 6 : instruction invalide" "test-panne : écran d'erreur (exception)"
verifier panne "RIP 0xffffffff8" "test-panne : adresse de l'exception dans le noyau"
verifier panique "PANNE : Panique du noyau" "test-panique : écran d'erreur (panique)"
verifier panique "essai de l" "test-panique : message de la panique"
verifier ecriture "PANNE : Exception 14 : d.+faut de page" "test-ecriture : code du noyau protégé en écriture"
verifier ecriture "CR2 0xffffffff8" "test-ecriture : adresse fautive dans le code du noyau"
verifier pile "PANNE : Exception 8 : double faute" "test-pile : débordement de pile arrêté (pile de secours)"
for c in demarrage demarrage-pc demarrage-6g panne panique ecriture pile; do
    if [ -f "$OUT/$c.png" ]; then echo "OK     capture $c"; ok=$((ok + 1)); else echo "ÉCHEC  capture $c"; echecs=$((echecs + 1)); fi
done
echo "Résultat : $ok OK, $echecs échec(s). Captures et journaux : $OUT/"
[ "$echecs" -eq 0 ]
