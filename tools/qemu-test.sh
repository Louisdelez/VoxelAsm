#!/bin/sh
# Test automatique du système dans QEMU + OVMF (vrai firmware UEFI), sans fenêtre.
#   - démarrage sur q35 avec un disque NVMe (GPT), un contrôleur USB 3 (clavier, souris, clé, concentrateur avec
#     un second clavier), touches et souris envoyées, clé branchée puis retirée derrière le concentrateur, puis
#     bouton d'alimentation : la machine doit s'éteindre (QEMU s'arrête seul) ;
#     Pendant ce temps, les programmes d'essai (\VOXELASM\A\PROGRAMMES, en Rust et en C) tournent isolés : calcul
#     dans plusieurs fils, fautes (seul le fautif s'arrête), fichiers, canaux, mémoire partagée, signaux, droits ;
#   - démarrage sur l'ancienne machine pc (clavier et souris PS/2) et avec 6 Gio de mémoire ;
#   - fichiers : deux démarrages de suite écrivent sur le disque SATA, le disque NVMe et une clé USB ; les
#     volumes sont ensuite vérifiés par fsck_msdos (macOS) ;
#   - options : test-extinction, test-redemarrage (avec -no-reboot : QEMU s'arrête seul), et l'écran d'erreur
#     (test-panne : exception, test-panique, test-ecriture : code du noyau protégé, test-pile : débordement) ;
#   - magasin du monde (partition 2 de la clé de démarrage) : coupures de courant (QEMU tué net) pendant des
#     écritures sans fin (test-coupure), puis vérification au démarrage suivant que rien de validé n'est perdu et
#     que tout est cohérent ; partie reprise après une coupure (même graine, bloc posé toujours là).
#   - le bureau (option test-bureau) : carnet écrit, coffres nommés et reliés, index, incinérateur, fichiers d'une
#     clé USB entrés dans le monde et carnet copié sur la clé (relu par macOS), programme sur un écran du monde
#     (clavier et souris donnés au programme) ; tout est repris au démarrage suivant, le programme relancé ;
#   - les circuits (option test-circuits, après le bureau) : levier, câbles, lampe, jonction ET, horloge et
#     bascule, vérin, porte, sceau (instantané du magasin), compteur de 8 bits compilé en code machine (comparé à
#     l'interprète à chaque pas), machine allumée par le circuit et programme qui l'alimente ; repris ensuite.
#   - mises à jour A/B : une relève bonne (essayée, confirmée, devenue l'active), un noyau illisible, un moteur
#     du monde abîmé, une panique pendant l'essai : chaque fois, retour à la version d'avant ;
#   - installation depuis la clé, dans le monde (option test-installer) : sur un disque NVMe vide (disque entier),
#     et à côté d'un « autre système » (sa partition EFI partagée, ses données intactes) ; le disque installé
#     démarre ensuite seul, par l'entrée de démarrage écrite dans les variables du firmware, avec ce monde.
#   - le caisson (virtualisation) : QEMU émule un processeur AMD avec SVM et tables imbriquées (TCG, pas de
#     VT-x imbriqué sous macOS) ; un petit invité d'essai, puis Linux (noyau de Debian, make linux-deps) qui fait
#     son essai et s'éteint, puis la machine « caisson » du monde : son programme tape des commandes dans Linux,
#     qui prend un carnet du coffre voisin et y dépose un fichier ; branché sur le réseau par le pont du noyau
#     (carte virtio-net émulée, adresse par DHCP), il lit une page web et en télécharge un fichier dans le coffre.
#     Sans virtualisation, le caisson le dit.
# Les démarrages se font en trois séries menées en même temps (4 cœurs chacune ; SERIES=1 : l'une après l'autre),
# les vérifications une fois toutes finies, sur leurs journaux.
# Résultats dans build/qemu/ : captures *.png et journaux *.log (console du firmware puis port série du noyau).
set -eu

ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT"
QEMU=tools/qemu/bin/qemu-system-x86_64
FIRMWARE=tools/qemu/share/qemu/edk2-x86_64-code.fd
OUT=build/qemu
SOCK=$OUT/monitor.sock
# Le dossier de travail de la série en cours.
TRAVAIL=$OUT/travail

[ -x "$QEMU" ] || { echo "QEMU absent : lancez 'make qemu-deps'."; exit 1; }
rm -rf "$OUT"
mkdir -p "$TRAVAIL"

# volume NOM ÉTIQUETTE DISPOSITION TAILLE DOSSIER : image FAT32 (MBRSPUD ou GPTSPUD) du contenu de DOSSIER
volume() {
    hdiutil create -quiet -srcfolder "$5" -volname "$2" -fs "MS-DOS FAT32" -layout "$3" -size "$4" -format UDTO "$OUT/$1"
    mv "$OUT/$1.cdr" "$OUT/$1.img"
}
# image NOM [OPTIONS] [manuel] : clé de démarrage avec le système de build/esp, et ce texte dans
# \VOXELASM\OPTIONS.TXT. Sauf « manuel », un habitant d'essai entre sans clavier (option test-compte=). Avec
# GARDER=1, le magasin d'une image déjà là est gardé (seules les options et le système changent). PREP : des
# commandes lancées dans l'arborescence de la partition avant de la créer (emplacement B, ETAT.TXT…). MIO : la
# taille de la partition du système (128, celle des premières clés, plus vite prête ; 1024 : celle de « make image »).
image() {
    rm -rf "$TRAVAIL/esp"
    cp -R build/esp "$TRAVAIL/esp"
    find "$TRAVAIL/esp" -name .DS_Store -delete
    rm -f "$TRAVAIL/esp/VOXELASM/OPTIONS.TXT"
    opt=${2:-}
    [ "${3:-}" != manuel ] && [ "${opt#*test-compte=}" = "$opt" ] && opt="$opt test-compte=essai:mot-de-passe-essai"
    [ -n "$opt" ] && printf '%s\n' "$opt" > "$TRAVAIL/esp/VOXELASM/OPTIONS.TXT"
    [ -n "${PREP:-}" ] && (cd "$TRAVAIL/esp" && eval "$PREP")
    # La première partition est faite par macOS ; les autres, bien plus vite, par tools/fat32.py, comme « make image ».
    if [ "$1" = normal ]; then
        hdiutil create -quiet -srcfolder "$TRAVAIL/esp" -volname VOXELASM -fs "MS-DOS FAT32" -layout NONE -size 128m -format UDTO "$TRAVAIL/fat"
    else
        /usr/bin/python3 -I tools/fat32.py "$TRAVAIL/esp" "$TRAVAIL/fat.cdr" "${MIO:-128}" VOXELASM
    fi
    /usr/bin/python3 -I tools/image.py "$OUT/$1.img" "$TRAVAIL/fat.cdr" 32 ${GARDER:+garder}
    rm -rf "$TRAVAIL/esp" "$TRAVAIL/fat.cdr"
}
# clair IMAGE MOT… : combien de fois chaque mot est en clair dans la partition du magasin de l'image
clair() {
    /usr/bin/python3 -I - "$@" <<'PY'
import struct, sys
d = open(sys.argv[1], 'rb').read()
for i in range(4):
    e = d[446 + 16 * i:462 + 16 * i]
    if e[4] == 0x7F:
        a, n = struct.unpack_from('<II', e, 8)
        m = d[a * 512:(a + n) * 512]
        for mot in sys.argv[2:]:
            print('En clair dans le magasin : %s %d fois' % (mot, m.count(mot.encode())))
PY
}
# taper TEXTE : des touches sur un clavier AZERTY (lettres, sans accent ; a, q, z, w, m changent de place)
taper() {
    echo "$1" | /usr/bin/python3 -I -c 'import sys; print("\n".join("sendkey " + {"a": "q", "q": "a", "z": "w", "w": "z", "m": "semicolon"}.get(c, c) for c in sys.stdin.read().strip()))' |
        while read -r c; do monitor "$c"; sleep 0.1; done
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
# attendre FICHIER TEXTE [NOMBRE] : au plus 120 s (ATTENTE demi-secondes), jusqu'à NOMBRE lignes (1 par défaut)
attendre() {
    for i in $(seq 1 "${ATTENTE:-240}"); do
        if [ "$(LC_ALL=C grep -cE "$2" "$1" 2>/dev/null || true)" -ge "${3:-1}" ]; then sleep 1; return 0; fi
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

# lancer NOM IMAGE MACHINE MÉMOIRE [ARGUMENTS QEMU…] : démarre QEMU en arrière-plan (PAR_USB=1 : l'image est une clé
# USB derrière un concentrateur, comme sur une vraie machine, au lieu d'un disque SATA)
lancer() {
    nom=$1; img=$2; machine=$3; memoire=$4; shift 4
    rm -f "$SOCK"
    reboot=
    [ "$nom" = redemarrage ] && reboot=-no-reboot
    instantane=,snapshot=on
    [ "${PERSISTANT:-}" = 1 ] && instantane=
    systeme="-drive format=raw,file=$OUT/$img.img$instantane"
    [ "${PAR_USB:-}" = 1 ] && systeme="-device qemu-xhci,id=hote -device usb-hub,bus=hote.0,port=1
        -drive if=none,id=sys,format=raw,file=$OUT/$img.img$instantane -device usb-storage,bus=hote.0,port=1.2,drive=sys,bootindex=0"
    "$QEMU" -machine "$machine" -accel "$ACCEL" -smp "$SMP" -m "$memoire" -net none -display none $reboot \
        -drive if=pflash,format=raw,readonly=on,file="$FIRMWARE" $systeme \
        -serial file:"$OUT/$nom.log" \
        -monitor unix:"$SOCK",server,nowait "$@" &
    QEMU_PID=$!
}

# creation JOURNAL : passe en mode création (survie, paisible, création : F4 deux fois).
creation() {
    monitor "sendkey f4"; sleep 0.3; monitor "sendkey f4"
    attendre "$1" "Monde : mode creation"
}

# poser JOURNAL : passe en création, regarde vers le sol, choisit la pierre (3) et la pose (clic droit). Le monde
# est tiré au hasard : si rien n'est posé (rien à portée, ou place prise par le joueur), un quart de tour et on
# recommence.
poser() {
    creation "$1"
    monitor "mouse_move 0 200"
    monitor "sendkey 3"; sleep 0.5
    for essai in 1 2 3 4; do
        monitor "mouse_button 2"; sleep 0.1; monitor "mouse_button 0"; sleep 1.5
        LC_ALL=C grep -qE "Monde : bloc .* : Air -> Pierre" "$1" && break
        monitor "mouse_move 650 0"; sleep 0.5
    done
    attendre "$1" "Monde : bloc .* : Air -> Pierre"
}

# essai NOM IMAGE ATTENDU [seul] : démarre sur q35 (256 Mio), attend ATTENDU ; « seul » : QEMU doit s'arrêter
# de lui-même, sinon capture puis arrêt par le script
essai() {
    lancer "$1" "$2" q35 256
    attendre "$OUT/$1.log" "$3"
    case "${4:-}" in
        seul) fin_seule "$1" ;;
        *) capture "$1"; arreter ;;
    esac
}

mkdir -p "$OUT/contenu/nvme/DOCS" "$OUT/contenu/cle" "$OUT/contenu/bureau/Photos"
printf 'Bonjour depuis un disque NVMe\n' > "$OUT/contenu/nvme/LISEZMOI.TXT"
printf 'un fichier au nom long\n' > "$OUT/contenu/nvme/DOCS/Un nom de fichier long.txt"
printf 'Bonjour depuis une cle USB\n' > "$OUT/contenu/cle/CLE.TXT"
volume nvme DONNEES GPTSPUD 100m "$OUT/contenu/nvme"
volume cle CLEUSB MBRSPUD 40m "$OUT/contenu/cle"
cp "$OUT/cle.img" "$OUT/cle2.img"
# La clé du bureau : un texte (carnet), une image (toile), un fichier quelconque (boîte scellée), un dossier.
printf 'Liste des courses\npain, pommes, fromage\n' > "$OUT/contenu/bureau/COURSES.TXT"
/usr/bin/python3 -I -c 'import sys; open(sys.argv[1], "wb").write(b"P6\n64 48\n255\n" + bytes(v for y in range(48) for x in range(64) for v in (x * 4 % 256, y * 5 % 256, 128)))' "$OUT/contenu/bureau/PHOTO.PPM"
/usr/bin/python3 -I -c 'import sys; open(sys.argv[1], "wb").write(bytes(i % 251 for i in range(1500000)))' "$OUT/contenu/bureau/ARCHIVE.BIN"
printf 'dans un dossier\n' > "$OUT/contenu/bureau/Photos/LEGENDE.TXT"
# Des médias (fichiers d'essai de la bibliothèque medias) : une toile, un cristal sonore, une bobine.
cp medias/essais/progressif.jpg "$OUT/contenu/bureau/VUE.JPG"
cp medias/essais/stereo16.flac "$OUT/contenu/bureau/CHANT.FLAC"
cp medias/essais/film.avi "$OUT/contenu/bureau/FILM.AVI"
volume cleb CLEUSB MBRSPUD 40m "$OUT/contenu/bureau"
rm -rf "$OUT/contenu"
image normal
for o in fichiers extinction redemarrage panne panique ecriture pile coupure; do image "$o" "test-$o"; done
# Graine imposée : de l'herbe sous les pieds (né sur un arbre, on creuse du feuillage, qui ne donne presque rien).
image partie "sans-programmes graine=477574513"
image bureau "test-bureau test-circuits sans-programmes"
image son "test-son sans-programmes sans-monde"

NVME="-drive file=$OUT/nvme.img,if=none,id=nv,format=raw,snapshot=on -device nvme,serial=voxel,drive=nv"
USB="-device qemu-xhci,id=xhci -device usb-kbd,bus=xhci.0,port=1 -device usb-mouse,bus=xhci.0,port=2
 -drive if=none,id=cle,file=$OUT/cle.img,format=raw,snapshot=on -device usb-storage,bus=xhci.0,drive=cle,port=3
 -device usb-hub,bus=xhci.0,port=4 -device usb-kbd,bus=xhci.0,port=4.1
 -drive if=none,id=cle2,file=$OUT/cle2.img,format=raw,snapshot=on"

# Les serveurs d'essai sur le Mac : ports à partir de BASE, fichiers servis.
BASE=47100
PKI=$ROOT/build/essais/chiffre/pki
FICHIERS=$ROOT/$OUT/reseau-fichiers
SERVEURS=
servir() { "$@" & SERVEURS="$SERVEURS $!"; }
fin_serveurs() { for p in $SERVEURS; do kill "$p" 2>/dev/null || true; wait "$p" 2>/dev/null || true; done; SERVEURS=; }
export RESEAU_FICHIERS="$FICHIERS"
mkdir -p "$FICHIERS"

# Première série : démarrages, disques, coupures, bureau, son, réseau, extinction et pannes.
serie_a() {
# 1. q35 : NVMe, USB, touches, souris, clé branchée puis retirée, bouton d'alimentation.
lancer demarrage normal q35 256 $NVME $USB
attendre "$OUT/demarrage.log" "Bilan : calcul"
attendre "$OUT/demarrage.log" "USB : clavier, concentrateur"
attendre "$OUT/demarrage.log" "Programmes : [0-9]+ lances"
monitor "sendkey q"
monitor "sendkey shift-q"
monitor "mouse_move 7 4"
# Le monde : poser une pierre (clic droit) puis la casser (clic gauche).
attendre "$OUT/demarrage.log" "Monde : [0-9]+ images/s"
poser "$OUT/demarrage.log"
monitor "mouse_button 1"; sleep 0.1; monitor "mouse_button 0"
attendre "$OUT/demarrage.log" "Monde : bloc .* : Pierre -> Air"
monitor "device_add usb-storage,id=c2,bus=xhci.0,port=4.2,drive=cle2"
attendre "$OUT/demarrage.log" "Volume CLEUSB : FAT32, disque [0-9]+ partition 1" 2
monitor "device_del c2"
attendre "$OUT/demarrage.log" "Disque [0-9]+ retir"
sleep 1
capture demarrage
monitor system_powerdown
fin_seule demarrage

# 2. pc : clavier et souris PS/2.
lancer demarrage-pc normal pc 256
attendre "$OUT/demarrage-pc.log" "Bilan : calcul"
monitor "sendkey q"
monitor "mouse_move 7 4"
attendre "$OUT/demarrage-pc.log" "Monde : [0-9]+ images/s"
creation "$OUT/demarrage-pc.log"
monitor "mouse_move 0 300"; sleep 0.5
for essai in 1 2 3 4; do
    monitor "sendkey x"; sleep 1.5
    LC_ALL=C grep -qE "Monde : bloc .* -> Air" "$OUT/demarrage-pc.log" && break
    monitor "mouse_move 650 0"; sleep 0.5
done
attendre "$OUT/demarrage-pc.log" "Monde : bloc .* -> Air"
capture demarrage-pc
monitor system_powerdown
fin_seule demarrage-pc

# 3. 6 Gio.
lancer demarrage-6g normal q35 6144
attendre "$OUT/demarrage-6g.log" "Bilan : calcul"
attendre "$OUT/demarrage-6g.log" "Programmes : [0-9]+ lances"
attendre "$OUT/demarrage-6g.log" "Monde : [0-9]+ images/s"
capture demarrage-6g
monitor system_powerdown
fin_seule demarrage-6g

# 4. Fichiers sur trois disques, deux démarrages de suite.
for n in 1 2; do
    PERSISTANT=1 lancer fichiers$n fichiers q35 256 \
        -drive file="$OUT/nvme.img",if=none,id=nv,format=raw -device nvme,serial=voxel,drive=nv \
        -device qemu-xhci,id=xhci -drive if=none,id=cle,file="$OUT/cle.img",format=raw \
        -device usb-storage,bus=xhci.0,drive=cle,port=3
    attendre "$OUT/fichiers$n.log" "Fichiers : .* : suppression" 3
    arreter
done
# Partitions extraites des images (MBR ou GPT), vérifiées par fsck_msdos.
/usr/bin/python3 -I - "$OUT" <<'PY'
import struct, sys
out = sys.argv[1]
for nom in ("fichiers", "nvme", "cle"):
    d = open(f"{out}/{nom}.img", "rb").read()
    if d[512:520] == b"EFI PART":
        lba = struct.unpack("<Q", d[512 + 72:512 + 80])[0]
        a, b = struct.unpack("<QQ", d[lba * 512 + 32:lba * 512 + 48])
        debut, fin = a, b + 1
    else:
        debut, n = struct.unpack("<II", d[446 + 8:446 + 16])
        fin = debut + n
    open(f"{out}/{nom}-partition.img", "wb").write(d[debut * 512:fin * 512])
PY
for nom in fichiers nvme cle; do
    if fsck_msdos -n "$OUT/$nom-partition.img" > "$OUT/fsck-$nom.log" 2>&1; then echo "fsck sans erreur" >> "$OUT/fsck-$nom.log"; fi
    rm -f "$OUT/$nom-partition.img"
done

# 5. Coupures de courant : le magasin écrit sans fin des transactions numérotées ; QEMU est tué net à un moment
# pris au hasard ; au démarrage suivant, la dernière transaction validée doit être là, et tout cohérent.
coupure() {  # coupure NOM : démarre, attend des transactions validées, coupe
    PERSISTANT=1 lancer "$1" coupure q35 256
    attendre "$OUT/$1.log" "Magasin : essai [0-9]+ valide" 20
    sleep "0.$(od -An -N1 -tu1 /dev/urandom | tr -d ' ')"
    kill -9 "$QEMU_PID" 2>/dev/null; wait "$QEMU_PID" 2>/dev/null || true; QEMU_PID=
}
for n in 1 2 3 4 5 6; do coupure coupure$n; done
PERSISTANT=1 lancer coupure7 coupure q35 256
attendre "$OUT/coupure7.log" "Magasin : essai (coherent|INCOHERENT)"
arreter
for n in 1 2 3 4 5 6; do
    valide=$(LC_ALL=C grep -aoE "essai [0-9]+ valide" "$OUT/coupure$n.log" | tail -1 | awk '{print $2}')
    lu=$(LC_ALL=C grep -aoE "essai coherent, compteur [0-9]+" "$OUT/coupure$((n + 1)).log" | awk '{print $4}')
    if [ -n "$valide" ] && [ -n "$lu" ] && [ "$lu" -ge "$valide" ]; then r=durable; else r=PERDU; fi
    echo "coupure $n : derniere validee ${valide:-?}, relue ${lu:-?} : $r" >> "$OUT/coupures.log"
done

# 6. Partie reprise : un bloc posé, coupure une fois enregistré (1 s), même monde au démarrage suivant.
PERSISTANT=1 lancer partie1 partie q35 256
attendre "$OUT/partie1.log" "Monde : [0-9]+ images/s"
# En survie : creuser le sol à la main (bouton gardé), ce qui est creusé va dans le sac.
monitor "mouse_move 0 300"
monitor "mouse_button 1"; sleep 4; monitor "mouse_button 0"
attendre "$OUT/partie1.log" "Monde : \\+[0-9]+ "
monitor "mouse_move 0 -300"
poser "$OUT/partie1.log"
sleep 3
kill -9 "$QEMU_PID" 2>/dev/null; wait "$QEMU_PID" 2>/dev/null || true; QEMU_PID=
PERSISTANT=1 lancer partie2 partie q35 256
attendre "$OUT/partie2.log" "Monde : [0-9]+ images/s"
capture partie2
arreter
g1=$(LC_ALL=C grep -aoE "Monde : graine 0x[0-9a-f]+" "$OUT/partie1.log" | head -1)
g2=$(LC_ALL=C grep -aoE "Monde : graine 0x[0-9a-f]+" "$OUT/partie2.log" | head -1)
[ -n "$g1" ] && [ "$g1" = "$g2" ] && echo "meme graine : $g1" >> "$OUT/partie2.log"

# 7. Le bureau : carnet écrit, coffres nommés et reliés, index, incinérateur, fichiers de la clé entrés dans le
# monde et carnet copié sur la clé, programme sur un écran du monde ; puis tout est repris au démarrage suivant.
SON="-audiodev wav,id=son,path=$OUT/bureau1.wav -device ich9-intel-hda -device hda-output,audiodev=son"
CLEB="$SON -device qemu-xhci,id=xhci -drive if=none,id=cleb,file=$OUT/cleb.img,format=raw -device usb-storage,bus=xhci.0,drive=cleb,port=3"
PERSISTANT=1 lancer bureau1 bureau q35 256 $CLEB
attendre "$OUT/bureau1.log" "Monde : essai : toile montree"
capture toile
attendre "$OUT/bureau1.log" "Monde : essai : machines montrees"
capture machines
attendre "$OUT/bureau1.log" "Monde : essai du bureau fini"
sleep 2
capture bureau1
attendre "$OUT/bureau1.log" "Circuits : essai fini"
capture circuits
kill -9 "$QEMU_PID" 2>/dev/null; wait "$QEMU_PID" 2>/dev/null || true; QEMU_PID=
PERSISTANT=1 lancer bureau2 bureau q35 256 $(echo "$CLEB" | sed "s#bureau1.wav#bureau2.wav#")
attendre "$OUT/bureau2.log" "Monde : ecran : image [0-9]+x[0-9]+ recue"
arreter
# La copie relue sur la clé (sans la monter), puis fsck_msdos sur sa partition.
if /usr/bin/python3 -I tools/fat-lire.py "$OUT/cleb.img" "/essai du bureau.txt" | grep -q "Bonjour du monde"; then
    echo "carnet copie sur la cle" >> "$OUT/bureau2.log"
fi
/usr/bin/python3 -I tools/partition.py "$OUT/cleb.img" 1 "$OUT/cleb-partition.img"
if fsck_msdos -n "$OUT/cleb-partition.img" > "$OUT/fsck-cleb.log" 2>&1; then echo "fsck sans erreur" >> "$OUT/fsck-cleb.log"; fi
rm -f "$OUT/cleb-partition.img"

# 8. Son : carte Intel HD Audio, un ton de 440 Hz pendant une seconde, enregistré par QEMU dans un fichier WAV
# et mesuré ; le monde (carillon, bruits) et le programme d'un écran s'entendent aussi (bureau1.wav).
lancer son son q35 256 -audiodev wav,id=son,path=$OUT/son.wav -device ich9-intel-hda -device hda-output,audiodev=son
attendre "$OUT/son.log" "Son : ton d'essai 440 Hz joue"
sleep 1
monitor "quit"; sleep 1; arreter
# La même chose avec une carte virtio-sound.
lancer sonv son q35 256 -audiodev wav,id=son,path=$OUT/sonv.wav -device virtio-sound-pci,audiodev=son
attendre "$OUT/sonv.log" "Son : ton d'essai 440 Hz joue"
sleep 1
monitor "quit"; sleep 1; arreter
for w in son sonv bureau1; do
    /usr/bin/python3 -I - "$OUT/$w.wav" >> "$OUT/$w.log" <<'PY'
import struct, sys
d = open(sys.argv[1], 'rb').read()
i = d.find(b'data') + 8
canaux, freq = struct.unpack('<HI', d[22:28])
n = (len(d) - i) // 2
g = struct.unpack('<%dh' % n, d[i:i + 2 * n])[0::canaux]
fort = [k for k, v in enumerate(g) if abs(v) > 1000]
if fort:
    seg = g[fort[0]:fort[-1]]
    z = sum(1 for k in range(1, len(seg)) if seg[k - 1] < 0 <= seg[k])
    print('WAV : son de %.2f s, %d Hz' % (len(seg) / freq, round(z / (len(seg) / freq))))
else:
    print('WAV : silence')
PY
done

# 9. Réseau : la pile (DHCP, noms, heure, TCP, UDP, écho, TLS 1.3) avec la carte virtio-net puis Intel e1000
# et e1000e, contre le serveur d'essai (tools/reseau-essai.py) et openssl s_server sur le Mac (réseau user de
# QEMU : le Mac est 10.0.2.2) ; la machine antenne : mises à jour signées (une bonne, une fausse) et téléchargement.
mkdir -p "$FICHIERS" "$OUT/maj-source/PROGRAMMES"
cp "$PKI/racine.der" "$PKI/racine.pem" "$FICHIERS/"
printf 'Mise a jour d essai\n' > "$OUT/maj-source/NOTE.TXT"
cp build/esp/VOXELASM/A/PROGRAMMES/BONJOUR.ELF "$OUT/maj-source/PROGRAMMES/BONJOUR.ELF"
/usr/bin/python3 -I tools/maj.py signer cles/maj.cle "$OUT/maj-source" "$FICHIERS/maj" essai-1 NOTE.TXT PROGRAMMES/BONJOUR.ELF > /dev/null
/usr/bin/python3 -I tools/maj.py cle "$OUT/autre.cle" "$OUT/autre.pub" > /dev/null
/usr/bin/python3 -I tools/maj.py signer "$OUT/autre.cle" "$OUT/maj-source" "$FICHIERS/fausse" essai-2 NOTE.TXT > /dev/null
(cd "$PKI" && exec /usr/bin/openssl s_server -quiet -tls1_3 -WWW -accept $((BASE + 443)) -cert feuille.pem -key feuille.key \
    -CAfile inter.pem > "$ROOT/$OUT/s_server.txt" 2>&1) &
SERVEURS="$SERVEURS $!"
OPT_RESEAU="dns=10.0.2.2:$((BASE + 53)) ntp=10.0.2.2:$((BASE + 123)) test-reseau=10.0.2.2:$BASE"
URL=http://10.0.2.2:$((BASE + 80))/fichier
MIO=1024 image reseau "$OPT_RESEAU sans-programmes test-antenne=~6;miseajour_$URL/fausse;miseajour_$URL/maj;telecharger_http://monde.essai:$((BASE + 80))/bonjour;~4;!voir"
unset MIO
image reseau-intel "$OPT_RESEAU sans-programmes sans-monde"
for carte in virtio-net-pci e1000 e1000e; do
    nom=reseau-$carte; img=reseau-intel
    [ $carte = virtio-net-pci ] && { nom=reseau; img=reseau; }
    servir /usr/bin/python3 -I tools/reseau-essai.py $BASE $((BASE + 70)) > "$OUT/$nom-serveur.txt"
    sleep 0.5
    lancer $nom $img q35 512 -netdev user,id=n,hostfwd=tcp:127.0.0.1:$((BASE + 70))-:7000 -device $carte,netdev=n
    attendre "$OUT/$nom.log" "Reseau de Linux : essai fini"
    if [ $nom = reseau ]; then
        attendre "$OUT/$nom.log" "\[antenne\] antenne : telecharge"
        sleep 6
        capture antenne
    fi
    monitor "quit"; sleep 1; arreter
    for p in $SERVEURS; do case "$(ps -o command= -p $p 2>/dev/null)" in *reseau-essai*) kill $p || true; wait $p 2>/dev/null || true;; esac; done
done

# 10. Antenne entre deux machines reliées par un câble (réseau en prise de QEMU, adresses fixes) : l'hôte
# ouvre sa boîte aux lettres et son monde ; le visiteur voit le monde voisin, envoie une lettre (puis une avec
# un mauvais code, refusée) et un document, et visite : il y pose des briques, parle, puis rentre chez lui.
image hote "ip=192.168.77.1/255.255.255.0 nom=Hote sans-programmes test-antenne=boite_sesame;ouvrir_sesame"
image visiteur "ip=192.168.77.2/255.255.255.0 nom=Visiteur sans-programmes test-visite=- test-antenne=~6;voisins;lettre_192.168.77.1_sesame_Bonjour_voisin;lettre_192.168.77.1_mauvais_Intrus;boite_pomme;envoyer_boite.txt_192.168.77.1_sesame;visiter_1_sesame;~3;!voir"
lancer hote hote q35 512 -netdev socket,id=n,listen=127.0.0.1:$((BASE + 77)) -device virtio-net-pci,netdev=n,mac=52:54:00:aa:00:01
HOTE_PID=$QEMU_PID
sleep 2
"$QEMU" -machine q35 -accel "$ACCEL" -smp "$SMP" -m 512 -net none -display none \
    -drive if=pflash,format=raw,readonly=on,file="$FIRMWARE" -drive format=raw,file="$OUT/visiteur.img,snapshot=on" \
    -serial file:"$OUT/visiteur.log" -monitor unix:"$OUT/visiteur.sock",server,nowait \
    -netdev socket,id=n,connect=127.0.0.1:$((BASE + 77)) -device virtio-net-pci,netdev=n,mac=52:54:00:aa:00:02 &
SERVEURS="$SERVEURS $!"
attendre "$OUT/hote.log" "Antenne : .* change le bloc"
sleep 2
capture visite
attendre "$OUT/visiteur.log" "Antenne : essai fini"
sleep 6
SOCK_HOTE=$SOCK; SOCK=$OUT/visiteur.sock
capture antenne-visiteur
monitor "quit"; SOCK=$SOCK_HOTE
monitor "quit"; sleep 1; arreter
fin_serveurs

essai extinction extinction "Extinction" seul
essai redemarrage redemarrage "Redemarrage" seul
essai panne panne "PANNE : Exception 6"
essai panique panique "PANNE : Panique du noyau"
essai ecriture ecriture "PANNE : Exception 14"
essai pile pile "PANNE : Exception 8"
}

# Deuxième série : habitants, mises à jour, installation, terminal et dossier personnel.
serie_b() {
BASE=48100
# 11. Habitants. L'écran d'accueil au clavier : le premier habitant (le gardien), puis au démarrage suivant un
# mauvais mot de passe (refusé et noté) et le bon. L'essai des comptes : un habitant accueilli, un coffre privé
# sous une visionneuse rendue publique (son programme n'ouvre plus le coffre), le son retiré à un écran, bob qui
# ne peut ni ouvrir ni casser le coffre d'ada. Rien de lisible dans le magasin ; un monde d'avant les habitants
# est chiffré à l'arrivée du premier, et son passé effacé du disque.
image accueil "" manuel
image comptes "test-compte=ada:lune-claire-42 test-comptes"
image ancien "test-ancien-monde" manuel
PERSISTANT=1 lancer accueil1 accueil q35 256
attendre "$OUT/accueil1.log" "Accueil : 0 habitant"
sleep 1
capture accueil
taper ada; monitor "sendkey tab"; taper soleillune; monitor "sendkey tab"; taper soleillune; monitor "sendkey ret"
attendre "$OUT/accueil1.log" "Monde : [0-9]+ images/s"
sleep 2
arreter
PERSISTANT=1 lancer accueil2 accueil q35 256
attendre "$OUT/accueil2.log" "Accueil : 1 habitant"
sleep 1
taper ada; monitor "sendkey tab"; taper lunenoire; monitor "sendkey ret"
attendre "$OUT/accueil2.log" "Securite : ada : connexion refusee"
sleep 1
capture accueil-refus
taper soleillune; monitor "sendkey ret"
attendre "$OUT/accueil2.log" "Monde : [0-9]+ images/s"
arreter
clair "$OUT/accueil.img" comptes/ada habitants/ada "premier habitant accueilli" >> "$OUT/accueil2.log"
PERSISTANT=1 lancer comptes comptes q35 512 -audiodev none,id=son -device ich9-intel-hda -device hda-output,audiodev=son
attendre "$OUT/comptes.log" "Comptes : essai fini"
sleep 2
capture journal-securite
arreter
clair "$OUT/comptes.img" COFFRE-SECRET-ADA comptes/ada "habitant accueilli" lune-claire >> "$OUT/comptes.log"
PERSISTANT=1 lancer ancien1 ancien q35 256
attendre "$OUT/ancien1.log" "Monde : [0-9]+ images/s"
sleep 2
arreter
clair "$OUT/ancien.img" MARQUE-EN-CLAIR >> "$OUT/ancien1.log"
GARDER=1 image ancien "test-compte=ada:lune-claire-42"
PERSISTANT=1 lancer ancien2 ancien q35 256
attendre "$OUT/ancien2.log" "Surete : marque d'essai relue"
arreter
clair "$OUT/ancien.img" MARQUE-EN-CLAIR >> "$OUT/ancien2.log"

# 12. Mises à jour A/B : l'emplacement B préparé à la main (copie de A, abîmée ou non), à l'essai pour deux
# démarrages. Une bonne relève se confirme et devient l'active (relu au démarrage suivant) ; un noyau illisible,
# un moteur du monde abîmé ou une panique pendant l'essai ramènent à A, qui dit au monde ce qui s'est passé.
ESSAI_B='cp -R VOXELASM/A VOXELASM/B; printf "actif A\nessai B 2\n" > VOXELASM/ETAT.TXT'
PREP="$ESSAI_B" image ab-bon
PREP="$ESSAI_B; printf 'pas un ELF' > VOXELASM/B/NOYAU.ELF" image ab-noyau
PREP="$ESSAI_B; head -c 300000 VOXELASM/B/MONDE.ELF | tail -c 1000 > VOXELASM/B/X; mv VOXELASM/B/X VOXELASM/B/MONDE.ELF" image ab-monde
PREP="$ESSAI_B" image ab-panique test-panique
PERSISTANT=1 lancer ab-bon1 ab-bon q35 256
attendre "$OUT/ab-bon1.log" "Systeme : emplacement B confirme"
sleep 1; arreter
/usr/bin/python3 -I tools/fat-lire.py "$OUT/ab-bon.img" /VOXELASM/ETAT.TXT | sed 's/^/ETAT.TXT : /' >> "$OUT/ab-bon1.log" || true
PERSISTANT=1 lancer ab-bon2 ab-bon q35 256
attendre "$OUT/ab-bon2.log" "Monde : [0-9]+ images/s"
arreter
lancer ab-noyau ab-noyau q35 256
attendre "$OUT/ab-noyau.log" "Monde : [0-9]+ images/s"
arreter
lancer ab-monde ab-monde q35 256
attendre "$OUT/ab-monde.log" "Monde : la mise a jour en B n'a pas demarre"
capture ab-repli
arreter
lancer ab-panique ab-panique q35 256
attendre "$OUT/ab-panique.log" "retour a A"
attendre "$OUT/ab-panique.log" "PANNE : Panique du noyau" 3
arreter

# 13. Installation depuis la clé, dans le monde (test-installer) : sur le disque NVMe (vide : disque entier ;
# « autre système » : à côté), avec les variables du firmware dans une mémoire flash qu'on peut écrire. Puis le
# disque NVMe démarre seul, par l'entrée Boot#### : l'habitant entre au clavier et retrouve le monde copié.
VARS=tools/qemu/share/qemu/edk2-i386-vars.fd
mkdir -p "$OUT/autre/EFI/AUTRE"
printf 'un autre systeme\n' > "$OUT/autre/AUTRE.TXT"
/usr/bin/python3 -I -c 'import sys; open(sys.argv[1], "wb").write(bytes((i * 13) % 251 for i in range(300000)))' "$OUT/autre/EFI/AUTRE/AUTRE.EFI"
volume autre-fat AUTRE NONE 100m "$OUT/autre"
/usr/bin/python3 -I tools/autre-systeme.py creer "$OUT/installe-a-cote.img" "$OUT/autre-fat.img"
rm -f "$OUT/autre-fat.img"
# (« entier4k » : le même disque vide, à secteurs de 4096 octets ; la clé en a de 512.)
mkfile -n 10g "$OUT/installe-entier.img"
mkfile -n 10g "$OUT/installe-entier4k.img"
for mode in entier entier4k a-cote; do
    secteur=512
    [ $mode = entier4k ] && secteur=4096
    image installeur-$mode "test-compte=ada:soleillune test-installer=${mode%4k}"
    cp "$VARS" "$OUT/vars-$mode.fd"
    for etape in 1 2; do
        cle="-drive format=raw,file=$OUT/installeur-$mode.img,snapshot=on"
        [ $etape = 2 ] && cle=
        rm -f "$SOCK"
        "$QEMU" -machine q35 -accel "$ACCEL" -smp "$SMP" -m 512 -net none -display none \
            -drive if=pflash,format=raw,readonly=on,file="$FIRMWARE" -drive if=pflash,format=raw,file="$OUT/vars-$mode.fd" \
            $cle -drive file="$OUT/installe-$mode.img",if=none,id=nv,format=raw \
            -device nvme,serial=cible,drive=nv,logical_block_size=$secteur,physical_block_size=$secteur \
            -serial file:"$OUT/installe-${mode}${etape}.log" -monitor unix:"$SOCK",server,nowait &
        QEMU_PID=$!
        if [ $etape = 1 ]; then
            attendre "$OUT/installe-${mode}1.log" "Installation : essai fini"
            capture installation-$mode
        else
            attendre "$OUT/installe-${mode}2.log" "Accueil : 1 habitant"
            sleep 1
            taper ada; monitor "sendkey tab"; taper soleillune; monitor "sendkey ret"
            attendre "$OUT/installe-${mode}2.log" "Monde : [0-9]+ images/s"
        fi
        arreter
    done
    # (Les outils du Mac lisent ces images par secteurs de 512 octets.)
    [ $secteur = 4096 ] && continue
    /usr/bin/python3 -I tools/fat-lire.py "$OUT/installe-$mode.img" /VOXELASM/ETAT.TXT | sed 's/^/ETAT.TXT : /' >> "$OUT/installe-${mode}2.log" || true
    /usr/bin/python3 -I tools/partition.py "$OUT/installe-$mode.img" 1 "$OUT/efi-$mode.img"
    fsck_msdos -n "$OUT/efi-$mode.img" >> "$OUT/installe-${mode}2.log" 2>&1 && echo "Volume EFI : fsck_msdos sans erreur" >> "$OUT/installe-${mode}2.log"
    rm -f "$OUT/efi-$mode.img"
done
/usr/bin/python3 -I tools/autre-systeme.py verifier "$OUT/installe-a-cote.img" >> "$OUT/installe-a-cote2.log" 2>&1 || true
/usr/bin/python3 -I tools/fat-lire.py "$OUT/installe-a-cote.img" /AUTRE.TXT | sed 's/^/AUTRE.TXT : /' >> "$OUT/installe-a-cote2.log" || true
gpt -r show "$OUT/installe-a-cote.img" >> "$OUT/installe-a-cote2.log" 2>&1 || true

# (« VAR=x fonction » garde VAR ensuite dans le sh de macOS : ce qu'ont laissé les sections d'avant est oublié.)
unset PREP GARDER PERSISTANT
# Démarré depuis une clé USB, derrière un concentrateur (elle n'est reconnue qu'après le démarrage du noyau) : le
# monde l'attend, y est enregistré, et repris au démarrage suivant ; les programmes y sont trouvés. Le second
# démarrage a aussi un disque interne avec un autre monde : c'est celui de la clé qui compte.
image usb ""
PAR_USB=1; PERSISTANT=1
lancer usb1 usb q35 512
attendre "$OUT/usb1.log" "Monde : [0-9]+ images/s"
attendre "$OUT/usb1.log" "\[bonjour\] /SYSTEME contient"
arreter
lancer usb2 usb q35 512 -drive format=raw,file="$OUT/ancien.img",snapshot=on
attendre "$OUT/usb2.log" "Monde : [0-9]+ images/s"
arreter
unset PAR_USB PERSISTANT
# Le terminal posé dans le monde, de vraies touches : ls, vi (Ctrl + Échap : Échap pour lui), cat, puis Échap.
image terminal "test-terminal sans-programmes"
PERSISTANT=1 lancer terminal terminal q35 512
attendre "$OUT/terminal.log" "Monde : ecran pris en main .terminal"
taper vi; monitor "sendkey spc"; taper t; monitor "sendkey ret"; sleep 1
taper ibonjour; monitor "sendkey ctrl-esc"; sleep 1
capture terminal
monitor "sendkey dot"; taper wq; monitor "sendkey ret"; sleep 1
taper cat; monitor "sendkey spc"; taper t; monitor "sendkey ret"
attendre "$OUT/terminal.log" "terminal > bonjour"
monitor "sendkey esc"
attendre "$OUT/terminal.log" "Monde : ecran lache"
arreter
# Son historique, gardé dans la machine : retrouvé au démarrage suivant (flèche en haut), effacé avec l'écran.
clair "$OUT/terminal.img" machine/ "vi t" >> "$OUT/terminal.log"
# (La partition du système grandit : le monde, déplacé sur le disque, doit être le même.)
MIO=1024 GARDER=1 image terminal "test-terminal sans-programmes"
PERSISTANT=1 lancer terminal2 terminal q35 512
attendre "$OUT/terminal2.log" "Monde : ecran pris en main .terminal"
monitor "sendkey up"; monitor "sendkey ret"
attendre "$OUT/terminal2.log" "terminal > .*# cat t"
arreter
GARDER=1 image terminal "test-terminal terminal-casse sans-programmes"
lancer terminal3 terminal q35 512
attendre "$OUT/terminal3.log" "terminal : coquille lancee"
arreter

unset MIO
# Le dossier personnel (/maison, rangé dans le monde) : écrit, puis le courant est coupé pendant qu'un programme y
# écrit sans cesse (chaque fichier porte le nom de sa somme) ; ensuite tout est entier, même l'écran cassé ; plein,
# l'erreur se voit ; l'écran devenu « partagé » n'y mène plus.
mkdir -p "$OUT/contenu/maison"
cat > "$OUT/contenu/maison/M1.SH" <<'SH'
cd; pwd; echo lettre-tres-secrete > lettre; mkdir -p notes/a; ln -s ../../lettre notes/a/l; cat notes/a/l
dd if=/dev/urandom of=gros bs=64k count=48 2>/dev/null; md5sum gros > somme
sync && echo tout""range
SH
cat > "$OUT/contenu/maison/M2.SH" <<'SH'
cd; md5sum -c somme; cat notes/a/l; n=0; echo bou""cle
while :; do
  n=$((n+1)); dd if=gros of=t bs=64k skip=$((n%40)) count=8 2>/dev/null; m=$(md5sum < t | cut -c1-32); mv t f-$m
  for f in f-*; do [ $f = f-$m ] || rm $f; done
done
SH
cat > "$OUT/contenu/maison/M3.SH" <<'SH'
cd; md5sum -c somme; cat notes/a/l; b=0; a=0
for f in f-*; do [ "f-$(md5sum < $f | cut -c1-32)" = $f ] && b=$((b+1)) || a=$((a+1)); done; echo "fichiers $((b > 0)) abimes $a"
dd if=/dev/zero of=z bs=64k count=1280 2>&1 | grep error; rm z; ls | grep -c z; sync && echo tout""range
SH
MAISON="cp '$ROOT/$OUT/contenu/maison/'*.SH VOXELASM/A/"
PREP="$MAISON" image maison "test-terminal terminal-tape=sh_/SYSTEME/M1.SH sans-programmes"
PERSISTANT=1 lancer maison1 maison q35 512
attendre "$OUT/maison1.log" "terminal > toutrange"
kill -9 "$QEMU_PID" 2>/dev/null; wait "$QEMU_PID" 2>/dev/null || true; QEMU_PID=
PREP="$MAISON" GARDER=1 image maison "test-terminal terminal-tape=sh_/SYSTEME/M2.SH sans-programmes"
PERSISTANT=1 lancer maison2 maison q35 512
attendre "$OUT/maison2.log" "terminal > boucle"
sleep 4
kill -9 "$QEMU_PID" 2>/dev/null; wait "$QEMU_PID" 2>/dev/null || true; QEMU_PID=
clair "$OUT/maison.img" lettre-tres-secrete maison/essai/index > "$OUT/maison-clair.log"
PREP="$MAISON" GARDER=1 image maison "test-terminal terminal-casse terminal-tape=sh_/SYSTEME/M3.SH sans-programmes"
lancer maison3 maison q35 512
attendre "$OUT/maison3.log" "terminal > toutrange"
monitor "sendkey esc"
attendre "$OUT/maison3.log" "Monde : ecran lache"
monitor "sendkey g"; sleep 0.5; monitor "sendkey p"
attendre "$OUT/maison3.log" "pas de dossier personnel"
arreter

# Les logiciels d'Alpine : `apk` installe des paquets d'un dépôt d'essai signé (tools/depot-essai.py), servi par le
# Mac ; clé inconnue, fausse signature et paquet abîmé refusés ; au démarrage suivant tout est là, puis retiré. Le
# volume du système est ensuite vérifié par fsck_msdos.
unset PREP GARDER PERSISTANT
/usr/bin/python3 -I tools/depot-essai.py "$FICHIERS/depot"
cat > "$TRAVAIL/PAQUETS.SH" <<SH
D=http://10.0.2.2:$((BASE + 80))/fichier/depot
SH
cat >> "$TRAVAIL/PAQUETS.SH" <<'SH'
C=/etc/apk/keys/essai-voxelasm.rsa.pub
if [ ! -f $C ]; then
  echo "cle inconnue : $(apk add --no-cache --repositories-file /dev/null -X $D voxel-essai 2>&1 | grep -c UNTRUSTED) $(ls /usr/bin | grep -c voxel)"
  wget -qO $C $D/essai-voxelasm.rsa.pub; echo $D > /etc/apk/repositories
  echo "faux depot : $(apk add --no-cache --repositories-file /dev/null -X $D/faux voxel-essai 2>&1 | grep -c 'BAD signature') $(ls /usr/bin | grep -c voxel)"
  apk add voxel-abime 2>&1 | grep -o "voxel-abime.*invalid"; apk del voxel-abime > /dev/null 2>&1
  apk add voxel-essai 2>&1 | grep "^OK"
  voxel-lien; cat /usr/share/voxel/apres
  (flock 9; echo premier; sleep 1; echo second) 9> /tmp/v & sleep 0.3
  flock -n /tmp/v true; echo "verrou tenu : $?"; flock /tmp/v echo troisieme; wait
  L=/SYSTEME/PROGRAMMES/LINUXESSAI.ELF
  $L verrous
  $L locales; echo "locales : code $?"
  $L locales-serveur /tmp/s & sleep 0.5
  echo "nom : $(ls -l /tmp/s | cut -c1-10)"
  $L locales-client /tmp/s bonjour; cd /tmp; $L locales-client s encore; wait %1; cd /
  echo premier passage fini
else
  echo "apres redemarrage : $(apk info 2> /dev/null | grep -c voxel) paquets, $(voxel-essai)"
  apk del voxel-essai > /dev/null 2>&1
  echo "retire : $? $(ls /usr/bin | grep -c voxel) $(ls /usr/share/voxel | grep -c gros)"
  echo second passage fini
fi
SH
servir /usr/bin/python3 -I tools/reseau-essai.py $BASE > "$OUT/paquets-serveur.txt"
PREP="cp '$ROOT/$TRAVAIL/PAQUETS.SH' VOXELASM/A/" MIO=1024 image paquets "test-script=/SYSTEME/PAQUETS.SH sans-programmes sans-monde"
for n in 1 2; do
    PERSISTANT=1 lancer paquets$n paquets q35 512 -netdev user,id=n -device virtio-net-pci,netdev=n
    attendre "$OUT/paquets$n.log" "Programme Linux d'essai .* : code"
    arreter
done
fin_serveurs
/usr/bin/python3 -I tools/partition.py "$OUT/paquets.img" 1 "$TRAVAIL/partition.img"
if fsck_msdos -n "$TRAVAIL/partition.img" > "$OUT/fsck-paquets.log" 2>&1; then echo "fsck sans erreur" >> "$OUT/fsck-paquets.log"; fi
rm -f "$TRAVAIL/partition.img"
unset PREP MIO
}

# Troisième série : le caisson.
serie_c() {
BASE=47600
# 14. Le caisson : un processeur AMD émulé (TCG), avec SVM et tables imbriquées. L'essai de l'hyperviseur (un
# petit invité), Linux seul (son init fait un essai et éteint), puis la machine du monde : son programme tape
# des commandes dans Linux (coffre, prendre, deposer, puis reseau, web et telecharger contre le serveur d'essai
# du Mac : la carte réseau émulée, branchée sur le pont du noyau, passe par la carte virtio-net de QEMU ; et
# HTTPS contre openssl s_server : refusé, puis accepté une fois la racine d'essai ajoutée par confiance ; Alpine
# Linux du disque mémoire : sa version, apk, et wget contre le serveur d'essai ; le disque, rangé dans le
# magasin du monde : formaté, Alpine copié dessus, un fichier écrit, Linux redémarré, le fichier relu ; l'écran
# graphique : une commande tapée au clavier PS/2 sur la console tty1, son fichier relu). Puis, sans virtualisation (processeur de l'hôte), le
# caisson dit qu'il ne peut pas démarrer.
ACCEL_HOTE=$ACCEL
ACCEL=tcg
ATTENTE=1200
image caisson-essai "test-caisson sans-monde sans-programmes"
lancer caisson-essai caisson-essai q35 256 -cpu qemu64,+svm,+npt
attendre "$OUT/caisson-essai.log" "Caisson : 4 Mio"
arreter
image caisson-linux "test-linux sans-monde sans-programmes"
lancer caisson-linux caisson-linux q35 1024 -cpu qemu64,+svm,+npt -netdev user,id=n -device virtio-net-pci,netdev=n
attendre "$OUT/caisson-linux.log" "Caisson : Linux s'est arrete"
arreter
servir /usr/bin/python3 -I tools/reseau-essai.py $BASE > "$OUT/caisson-serveur.log"
(cd "$PKI" && exec /usr/bin/openssl s_server -quiet -tls1_3 -WWW -accept $((BASE + 443)) -cert feuille.pem -key feuille.key \
    -CAfile inter.pem > "$ROOT/$OUT/caisson-s_server.txt" 2>&1) &
SERVEURS="$SERVEURS $!"
image caisson-monde "test-caisson-monde caisson-web=http://10.0.2.2:$((BASE + 80)),https://10.0.2.2:$((BASE + 443)) sans-programmes"
lancer caisson-monde caisson-monde q35 2048 -cpu qemu64,+svm,+npt -netdev user,id=n -device virtio-net-pci,netdev=n
# Deux démarrages de Linux (le disque est relu après un redémarrage) avant l'écran graphique : 20 min au plus.
ATTENTE=2400
attendre "$OUT/caisson-monde.log" "caisson : essai : @attendre 5"
ATTENTE=1200
capture caisson-graphique
attendre "$OUT/caisson-monde.log" "caisson : essai : eteindre"
capture caisson
attendre "$OUT/caisson-monde.log" "caisson : essai fini"
arreter
fin_serveurs
ACCEL=$ACCEL_HOTE
unset ATTENTE
image caisson-sans "test-caisson-monde sans-programmes"
lancer caisson-sans caisson-sans q35 512
attendre "$OUT/caisson-sans.log" "caisson : linux ne demarre pas"
arreter
}

# serie LETTRE : la mène à part, avec son moniteur et son dossier de travail ; ce qu'elle a lancé s'arrête avec elle.
serie() {
    (
        SOCK=$OUT/monitor-$1.sock
        TRAVAIL=$OUT/travail-$1
        mkdir -p "$TRAVAIL"
        trap 'arreter; fin_serveurs' EXIT
        trap 'exit 1' INT TERM
        "serie_$1"
    ) &
    EN_COURS="$EN_COURS $!"
}
EN_COURS=
INTERROMPUES=0
finir_series() { for p in $EN_COURS; do wait "$p" || INTERROMPUES=$((INTERROMPUES + 1)); done; EN_COURS=; }
trap 'for p in $EN_COURS; do kill $p 2>/dev/null; done' EXIT
trap 'exit 1' INT TERM
for x in ${SERIES_VOULUES:-a b c}; do
    serie $x
    [ "${SERIES:-3}" != 1 ] || finir_series
done
finir_series

ok=0; echecs=0
[ $INTERROMPUES = 0 ] || { echo "ÉCHEC  $INTERROMPUES série(s) de démarrages interrompue(s)"; echecs=$INTERROMPUES; }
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
    verifier $j "Date : 20[0-9][0-9]-[01][0-9]-[0-3][0-9]" "$j : date lue dans l'horloge de la machine"
    verifier $j "PCI : [1-9][0-9]* fonctions" "$j : bus PCI parcouru"
    verifier $j "Tas : ok" "$j : tas du noyau"
    verifier $j "Sommeil : 500 ms demandees, (49[5-9]|5[0-2][0-9]) ms mesurees" "$j : sommeil d'une tâche (500 ms ± 25)"
    verifier $j "Bilan : calcul sur $SMP coeur\\(s\\)" "$j : tâches de calcul réparties sur les $SMP cœur(s)"
    verifier $j "Bouton d'alimentation : extinction" "$j : bouton d'alimentation reçu"
    verifier $j "QEMU arrete seul" "$j : machine éteinte (QEMU arrêté seul)"
done
for j in demarrage demarrage-pc demarrage-6g; do
    verifier $j "Monde : MONDE.ELF charge \\([0-9]+ Kio\\), entree 0xffffffffc" "$j : moteur du monde chargé en haut de la mémoire"
    verifier $j "Monde : graine 0x[0-9a-f]+, $SMP coeurs, ecran [0-9]+x[0-9]+" "$j : moteur du monde lancé sur les $SMP cœur(s)"
    verifier $j "Monde : pret en [0-9]+ ms" "$j : monde généré et maillé autour du joueur"
    verifier $j "Monde : [1-9][0-9]* images/s \\(dessin [0-9]+ ms, monde [0-9]+ ms\\), [0-9]+x[0-9]+, [1-9][0-9]* faces" "$j : images du monde dessinées"
done
verifier demarrage "Monde : bloc .* : Air -> Pierre" "q35 : bloc posé (touche 3, clic droit USB)"
verifier demarrage "Monde : bloc .* : Pierre -> Air" "q35 : bloc cassé (clic gauche USB)"
verifier demarrage-pc "Monde : bloc .* -> Air" "pc : bloc cassé (touche X, PS/2)"
verifier demarrage "PCI : .* \\(PCI Express\\)" "q35 : configuration PCI Express (MCFG)"
verifier demarrage "Disque [0-9]+ : NVMe 0, QEMU NVMe Ctrl" "q35 : disque NVMe"
verifier demarrage "Disque [0-9]+ : SATA, port 0" "q35 : disque SATA (AHCI)"
verifier demarrage "Volume DONNEES : FAT32, disque [0-9]+ partition 1" "q35 : partition GPT et volume FAT32 du disque NVMe"
verifier demarrage "Volume de demarrage : VOXELASM" "q35 : volume de démarrage retrouvé"
verifier demarrage "USB : clavier, port" "q35 : clavier USB"
verifier demarrage "USB : souris, port" "q35 : souris USB"
verifier demarrage "USB : concentrateur, port" "q35 : concentrateur USB"
verifier demarrage "USB : clavier, concentrateur" "q35 : clavier derrière le concentrateur"
verifier demarrage "USB : stockage, port 3 \\(SuperSpeed" "q35 : clé USB 3"
verifier demarrage "Volume CLEUSB contient : CLE.TXT" "q35 : volume FAT32 de la clé lu"
verifier demarrage "Touche USB : 0x14 'a'" "q35 : touche USB (AZERTY : a)"
verifier demarrage "Touche USB : 0x14 'A'" "q35 : touche USB avec Maj"
verifier demarrage "Souris : 7 4 0 0" "q35 : mouvement de la souris USB"
verifier demarrage "USB : stockage, concentrateur [0-9]+ port 2" "q35 : clé branchée à chaud derrière le concentrateur"
verifier demarrage "Disque [0-9]+ retir" "q35 : clé retirée à chaud"
verifier demarrage-pc "PCI : .* \\(ports 0xCF8\\)" "pc : configuration PCI par les ports"
verifier demarrage-pc "PS/2 : clavier et souris" "pc : contrôleur PS/2"
verifier demarrage-pc "Touche PS/2 : 0x14 'a'" "pc : touche PS/2 (AZERTY : a)"
verifier demarrage-pc "Souris : 7 4 0 0" "pc : mouvement de la souris PS/2"
verifier demarrage-6g "Memoire : tables du noyau en place, [5-6][0-9][0-9][0-9] Mio libres" "6 Gio : toute la mémoire prise en main"
# Programmes (phase D), au démarrage q35 et avec 6 Gio.
P=demarrage
verifier $P "Processus [0-9]+ : fils lanc.+, droits 0x7f, entr.+e 0x400000" "programmes : chargeur ELF (fils lancé à 0x400000)"
verifier $P "\\[fils\\] 4 fils : 148933 nombres premiers sous 2000000" "programmes : 4 fils d'exécution sur les cœurs, résultat juste"
verifier $P "plante : exception 14 \\(d.+faut de page\\) .* adresse 0xffffffff80000000" "programmes : lecture du noyau refusée (défaut de page)"
verifier $P "plante : exception 13 \\(protection g.+n.+rale\\)" "programmes : instruction privilégiée refusée"
verifier $P "plante : exception 14 .* adresse 0x7fff" "programmes : débordement de la pile du programme"
verifier $P "\\[plante\\] attempt to divide by zero" "programmes : panique Rust du programme"
verifier $P "Programme PLANTE \\(processus [0-9]+\\) : code 101" "programmes : code de sortie d'une panique"
verifier $P "plante arr.+t.+ par le signal 3 \\(acc.+s m.+moire interdit\\)" "programmes : le fautif est arrêté par un signal"
verifier $P "\\[bonjour\\] Bonjour ! Processus [0-9]+, arguments .+un deux trois" "programmes : arguments"
verifier $P "\\[bonjour\\] /SYSTEME contient : .*PROGRAMMES/" "programmes : lecture d'un dossier (/SYSTEME, l'emplacement actif)"
verifier $P "\\[bonjour\\] fichier .+crit et relu : 27 octets" "programmes : fichier écrit puis relu"
verifier $P "\\[messager\\] envoy.+ .+trois.+, re.+u .+TROIS" "programmes : canal entre deux processus"
verifier $P "\\[echo\\] lu dans la m.+moire partag.+e : .+Bonjour par la memoire partagee" "programmes : mémoire partagée lue par l'autre"
verifier $P "\\[messager\\] m.+moire partag.+e : .+Reponse d'echo" "programmes : mémoire partagée écrite par l'autre"
verifier $P "\\[messager\\] echo fini, code 7" "programmes : attente d'un processus enfant et son code"
verifier $P "\\[gardien\\] signaux re.+us : 3" "programmes : signaux reçus par un gestionnaire"
verifier $P "\\[gardien\\] .+criture refus.+e : droit manquant" "programmes : droit d'écrire refusé"
verifier $P "\\[gardien\\] lancement refus.+ : droit manquant" "programmes : droit de lancer refusé"
verifier $P "\\[gardien\\] faute rattrap.+e : signal 3" "programmes : faute rattrapée par le programme"
verifier $P "Programme GARDIEN \\(processus [0-9]+\\) : code 42" "programmes : gardien fini normalement après sa faute"
verifier $P "\\[bonjourc\\] Bonjour depuis C ! Processus [0-9]+, 2 argument" "programmes C : bibliothèque C, arguments"
verifier $P "\\[bonjourc\\] printf : \\[   42\\] \\[42   \\] \\[003.1\\] \\[ff\\] \\[010\\] \\[Z\\] \\[tex\\] \\[%\\] \\[1.234568e\\+04\\] \\[0.0001\\] \\[1e\\+20\\]" "programmes C : printf"
verifier $P "\\[bonjourc\\] somme des 1/n.+ \\(identiques\\)" "programmes C : deux pthreads, calcul flottant identique"
verifier $P "\\[bonjourc\\] signaux re.+us : 2, registres flottants intacts" "programmes C : signaux sans perte des registres flottants"
verifier $P "\\[bonjourc\\] fichier : 2 lignes relues" "programmes C : fichiers (stdio)"
verifier $P "Programme BONJOURC \\(processus [0-9]+\\) : code 3" "programmes C : code de sortie"
verifier $P "Processus [0-9]+ : linuxessai lanc.+ \\(programme Linux\\)" "programme Linux : reconnu et chargé (pile de départ de Linux)"
verifier $P "\\[linuxessai\\] linuxessai : bonjour, je suis un programme Linux ; arguments \\[\"un\", \"deux\"\\]" "programme Linux : bibliothèque standard de Rust (musl), arguments"
verifier $P "\\[linuxessai\\] linuxessai : memoire : table de 10000 entrees, 64 Mio alloues \\(somme 201326592\\)" "programme Linux : mémoire (brk, mmap)"
verifier $P "\\[linuxessai\\] linuxessai : fils : 4 fils finis, somme 11999994000000 \\(canal d'accord\\), compteur 80" "programme Linux : fils (clone), verrou et canal (futex)"
verifier $P "\\[linuxessai\\] linuxessai : temps : 1[0-9]{9} s depuis 1970" "programme Linux : date et horloge"
verifier $P "\\[linuxessai\\] linuxessai : fichiers : relu pareil \\(29 octets\\), [0-9]+ programmes dont LINUXESSAI.ELF, efface : true" "programme Linux : fichiers et dossiers du système"
verifier $P "Programme LINUXESSAI \\(processus [0-9]+\\) : code 0" "programme Linux : fini normalement"
verifier $P "\\[busybox\\] bonjour depuis busybox d'Alpine" "programme Linux lié dynamiquement : busybox d'Alpine et son interprète musl"
ALPINE_VERSION=$(cat build/esp/VOXELASM/A/LINUX/etc/alpine-release)
verifier $P "\\[busybox\\] $ALPINE_VERSION" "programme Linux lié dynamiquement : fichier de la racine de Linux (/etc/alpine-release)"
verifier $P "\\[busybox\\] -rwxr-xr-x +1 root +root +670312 .+ ld-musl-x86_64.so.1" "programme Linux lié dynamiquement : ls -l (dossier, stat)"
verifier $P "\\[busybox\\] lrwxrwxrwx .+ libc.musl-x86_64.so.1 -> ld-musl-x86_64.so.1" "programme Linux : lien symbolique émulé (lstat, readlink)"
MUSL_SHA=$(shasum -a 256 build/esp/VOXELASM/A/LINUX/lib/ld-musl-x86_64.so.1 | cut -c1-64)
verifier $P "\\[busybox\\] $MUSL_SHA  /lib/ld-musl-x86_64.so.1" "programme Linux lié dynamiquement : sha256sum de 670 Kio, comme sur le Mac"
verifier $P "Programme /SYSTEME/LINUX/bin/busybox \\(processus [0-9]+\\) : code 0" "programme Linux lié dynamiquement : fini normalement"
verifier $P "\\[busybox\\] mots : 3" "coquille de busybox : tube, sous-coquille \\$(…), fork, execve, wait4"
NB_BIN=$(ls build/esp/VOXELASM/A/LINUX/bin | wc -l | tr -d ' ')
verifier $P "\\[busybox\\] dans /bin : $NB_BIN" "coquille de busybox : ls | wc -l (commandes trouvées par des liens émulés)"
verifier $P "\\[busybox\\] PRETTY_NAME=\"ALPINE LINUX V" "coquille de busybox : grep | tr, lien relatif suivi (/etc/os-release)"
verifier $P "\\[busybox\\] coquille finie : x86_64" "coquille de busybox : uname dans \\$(…)"
verifier $P "Processus [0-9]+ : execve /SYSTEME/LINUX/bin/busybox" "coquille de busybox : execve"
verifier $P "Programme /SYSTEME/LINUX/bin/busybox \\(processus [0-9]+\\) : code 3" "coquille de busybox : exit 3"
verifier $P "\\[terminal\\] terminal > bonjour du terminal" "terminal : coquille de busybox sur un terminal du système"
verifier $P "\\[terminal\\] terminal > $NB_BIN" "terminal : tube dans la coquille"
verifier $P "\\[terminal\\] terminal > 25 80" "terminal : sa taille (stty, TIOCGWINSZ)"
verifier $P "\\[terminal\\] terminal > /dev/tty" "terminal : son nom (tty)"
verifier $P "\\[terminal\\] terminal > edition" "terminal : la coquille édite sa ligne (flèche à gauche, mode brut)"
verifier $P "\\[terminal\\] terminal > rappel fait" "terminal : historique de la coquille (flèche en haut)"
verifier $P "\\[terminal\\] terminal > $ALPINE_VERSION" "terminal : nom de fichier complété par Tab"
verifier $P "Linux : processus [0-9]+ \\(busybox\\) : signal 2, arrêté" "terminal : Ctrl-C (SIGINT au groupe au premier plan : sleep arrêté, la coquille reste)"
verifier $P "\\[terminal\\] terminal >  +[0-9]+ +[0-9]+ R +ps +ps -o pid,ppid,stat,comm,args" "/proc : ps liste les processus (état, nom, arguments)"
verifier $P "\\[terminal\\] terminal >  +[0-9]+ +0 S +terminal +terminal" "/proc : les programmes du système y sont aussi"
verifier $P "\\[terminal\\] terminal > champs 52 \\(awk\\) R" "/proc : /proc/self/stat a les 52 champs de Linux"
verifier $P "\\[terminal\\] terminal > memoire 1" "/proc : free (sysinfo, meminfo)"
verifier $P "\\[terminal\\] terminal > coeurs 4 4" "/proc : nproc et cpuinfo"
verifier $P "\\[terminal\\] terminal > charge average: [0-9]+\\.[0-9]+, " "/proc : uptime (charge moyenne)"
verifier $P "\\[terminal\\] terminal > plus de sommeil" "/proc : pidof et killall trouvent un programme par son nom"
verifier $P "\\[terminal\\] terminal > calcul 1" "temps de calcul compté par programme (times)"
verifier $P "\\[terminal\\] terminal \\| top 1 : Mem: [1-9][0-9]*K used, [1-9][0-9]*K free" "top : mémoire"
verifier $P "\\[terminal\\] terminal \\| top [0-9]+ : +[0-9]+ +[0-9]+ root +R .* top" "top : lui-même dans sa liste, en plein écran"
verifier $P "\\[terminal\\] terminal > tmp tmp 1" "/tmp : en mémoire (df, statfs)"
verifier $P "\\[terminal\\] terminal > deux" "/tmp : fichiers écrits, renommés (rename remplace), relus"
verifier $P "\\[terminal\\] terminal > d/e" "liens symboliques créés (ln -s, readlink)"
verifier $P "\\[terminal\\] terminal > date Feb292020" "dates des fichiers (touch -d, ls -l)"
verifier $P "\\[terminal\\] terminal > refuse" "rename : un dossier ne va pas dans lui-même"
verifier $P "\\[terminal\\] terminal > copie" "/tmp : cp distingue ses fichiers (st_ino), cmp les dit égaux"
verifier $P "\\[terminal\\] terminal > /: bin dev etc lib proc run sbin tmp usr var +/dev: fd full null" "/dev et la racine : dossiers listés"
verifier $P "\\[terminal\\] terminal > plein" "/dev/full : écriture refusée"
verifier $P "\\[terminal\\] terminal > tube" "/dev/stdin : relu par son nom"
verifier $P "\\[terminal\\] terminal > cache un deux 1 85" "volume du système : ce qui est gardé en mémoire suit les écritures (fichier réécrit, effacé)"
verifier $P "\\[terminal\\] terminal > tail -n 1 .HISTFILE" "historique de la coquille : /dev/histoire"
verifier $P "\\[terminal\\] terminal > statut 130" "terminal : statut d'une commande arrêtée par SIGINT (wait4)"
verifier $P "Linux : processus [0-9]+ \\(busybox\\) : signal 20, suspendu" "contrôle des tâches : Ctrl-Z suspend la commande (SIGTSTP)"
verifier $P "\\[terminal\\] terminal > .*\\[1\\]\\+  Stopped +sleep 30" "contrôle des tâches : la coquille le sait (wait4, WUNTRACED ; jobs)"
verifier $P "\\[terminal\\] terminal > repris 0" "contrôle des tâches : fg reprend la commande (SIGCONT, sommeil continué)"
verifier $P "\\[terminal\\] terminal > tue 143" "signaux de Linux : kill d'une commande en arrière-plan (SIGTERM)"
verifier $P "\\[terminal\\] terminal > attrape" "signaux de Linux : gestionnaire (trap), cadre sur la pile et rt_sigreturn"
verifier $P "\\[terminal\\] terminal > apres" "signaux de Linux : la coquille reprend après son gestionnaire"
verifier $P "\\[terminal\\] terminal > LU LIGNE" "terminal : mode canonique (Ctrl-W et effacement corrigent la ligne, Ctrl-D la finit)"
verifier $P "\\[terminal\\] terminal \\| vi 2 : deuxieme ligne" "vi : en plein écran (curseur, effacements, ligne d'état)"
verifier $P "\\[terminal\\] terminal \\| vi 25 : - /SYSTEME/ESSAIVI.TXT \\[Modified\\] 1/2 50%" "vi : sa ligne d'état en bas"
verifier $P "\\[terminal\\] terminal > bonjour de v" "vi : fichier corrigé (Échap, k, x) et enregistré"
verifier $P "\\[terminal\\] terminal > You have stopped jobs" "contrôle des tâches : la coquille prévient avant de quitter"
verifier $P "Linux : processus [0-9]+ \\(busybox\\) : signal 1, arrêté" "contrôle des tâches : tâche suspendue réveillée par SIGHUP à la fin de la coquille"
verifier $P "\\[terminal\\] terminal : coquille finie, code 7" "terminal : exit 7, coquille finie"
verifier $P "Processus [0-9]+ : terminal fini, code 0" "terminal : essai suivi jusqu'au bout (less compris)"
for j in demarrage demarrage-6g; do
    verifier $j "Programmes : espaces memoire tous rendus" "$j : espaces mémoire de tous les programmes finis rendus"
    verifier $j "Programmes : 103 lances, 8 arretes par une faute ou un signal, le systeme continue" "$j : programmes finis, fautifs isolés, le système continue"
done
for v in VOXELASM DONNEES CLEUSB; do
    verifier fichiers1 "Fichiers : $v : nom long et 200000 octets : Ok\\(\\(\\)\\), relu identique" "fichiers : $v : écrit et relu (nom long, 200 000 octets)"
    verifier fichiers1 "Fichiers : $v : suppression Ok\\(\\(\\)\\) Err\\(DossierNonVide\\)" "fichiers : $v : suppression"
    verifier fichiers2 "Fichiers : $v : demarrage numero 2" "fichiers : $v : relu au démarrage suivant"
done
for nom in fichiers nvme cle; do
    verifier fsck-$nom "fsck sans erreur" "fichiers : fsck_msdos sur le volume $nom"
done
verifier demarrage "Magasin : prepare \\(neuf\\), disque [0-9]+ partition 2" "magasin : partition 0x7F trouvée et préparée"
verifier demarrage "Monde : nouvelle partie, enregistree dans le magasin" "magasin : nouvelle partie enregistrée"
verifier demarrage-pc "Monde : pas de magasin, rien ne sera enregistre" "pc : sans disque lisible, le monde tourne sans magasin"
for n in 2 3 4 5 6 7; do
    verifier coupure$n "Magasin : ouvert, disque [0-9]+ partition 2" "coupure $((n - 1)) : magasin rouvert après la coupure"
    verifier coupure$n "Magasin : essai coherent, compteur [1-9]" "coupure $((n - 1)) : contenu cohérent"
done
for n in 1 2 3 4 5 6; do
    verifier coupures "coupure $n : .* durable" "coupure $n : aucune transaction validée perdue"
done
verifier partie1 "Monde : nouvelle partie" "partie : nouvelle partie au premier démarrage"
verifier partie2 "Monde : partie reprise \\(graine 0x[0-9a-f]+, 1 colonnes et [1-9] blocs changes, joueur, [0-9]+ coffres, 0 documents, 0 ecrans\\), instantane" "partie : reprise après la coupure (bloc posé, joueur)"
verifier partie2 "meme graine" "partie : même monde (même graine)"
verifier partie1 "Monde : mode survie, vie 20, satiete 20" "survie : nouvelle partie en survie (vie et satiété pleines)"
verifier partie1 "Monde : bloc .* -> Air" "survie : bloc creusé à la main (bouton gardé)"
verifier partie1 "Monde : \\+[0-9]+ " "survie : ce qui est creusé va dans le sac"
verifier partie1 "Monde : [0-9]+ trotteurs, [0-9]+ rodeurs, mode" "survie : créatures suivies"
verifier partie2 "Monde : mode creation, vie" "survie : mode de jeu repris après la coupure"
verifier bureau1 "Monde : carnet ecrit \\(essai du bureau, document [0-9]+, 42 octets\\)" "bureau : carnet écrit, devenu un document"
verifier bureau1 "Monde : coffre relie, chemin /projets/notes" "bureau : coffres nommés et reliés (dossiers)"
verifier bureau1 "Monde : index : 1 resultat\\(s\\) pour bonjour, /projets/notes" "bureau : l'index retrouve le carnet par son texte"
verifier bureau1 "Monde : incinerateur : document [0-9]+ repris" "bureau : incinérateur, document gardé puis repris"
verifier bureau1 "Monde : quai ouvert \\(CLEUSB\\)" "bureau : quai d'échange, clé USB trouvée"
verifier bureau1 "Monde : importe courses.txt \\(carnet, 40 octets" "bureau : texte de la clé entré comme carnet"
verifier bureau1 "Monde : importe photo.ppm \\(toile, 9229 octets" "bureau : image de la clé entrée comme toile"
verifier bureau1 "Monde : importe archive.bin \\(boite scellee, 1500000 octets" "bureau : gros fichier entré en morceaux (boîte scellée)"
verifier bureau1 "Monde : exporte vers cleusb:/essai du bureau.txt" "bureau : carnet copié sur la clé"
verifier bureau2 "carnet copie sur la cle" "bureau : copie relue sur la clé"
verifier fsck-cleb "fsck sans erreur" "bureau : fsck_msdos sur la clé après la copie"
verifier bureau1 "Monde : importe vue.jpg \\(toile, [0-9]+ octets" "médias : image JPEG de la clé entrée comme toile"
verifier bureau1 "Monde : toile vue.jpg ouverte \\(150x101" "médias : toile JPEG progressif décodée, montrée en grand"
verifier bureau1 "Monde : bobine film.avi : 6 images 64x48, 100 ms par image, avec son" "médias : bobine AVI (MJPEG et son) ouverte"
verifier bureau1 "Monde : bobine film.avi finie \\([1-6] images montrees, [0-9]+ trames de son" "médias : bobine jouée jusqu'au bout"
verifier bureau1 "Monde : cristal chant.flac joue \\(44100 Hz, 22050 trames" "médias : cristal sonore FLAC ouvert"
verifier bureau1 "Monde : cristal chant.flac fini \\(2400[01] trames jouees" "médias : cristal joué en entier, remis à 48 kHz"
verifier bureau1 "\\[ardoise\\] prete, image 320x200" "écran : programme lancé, son image dans le monde"
verifier bureau1 "\\[ardoise\\] texte : hola" "écran : clavier donné au programme"
verifier bureau1 "\\[ardoise\\] premier trait en 60 100" "écran : souris donnée au programme"
verifier bureau2 "Monde : partie reprise .* 12 documents, 10 ecrans\\)" "bureau : documents et écrans repris au démarrage"
verifier bureau2 "Monde : bureau, 12 documents, 2 coffres nommes, 10 ecrans" "bureau : coffres nommés repris"
verifier bureau2 "Monde : ecran [-0-9]+,[0-9]+,[-0-9]+ : ardoise lance" "écran : programme relancé au démarrage"
verifier bureau1 "Monde : essai : 8 machines allumees" "machines : sept machines et un écran posés, leur programme allumé"
verifier bureau1 "\\[console\\] console prete, 0 document" "machines : console, coffre voisin lu"
verifier bureau1 "Monde : programme [0-9]+ : cree essai.txt \\(20 octets" "machines : console, carnet écrit dans le coffre"
verifier bureau1 "\\[console\\] liste : 1 document" "machines : console, liste du coffre"
verifier bureau1 "\\[console\\] calcul : 6\\*7 = 42" "machines : console, calcul"
verifier bureau1 "\\[console\\] lire : essai.txt \\(20 octets\\)" "machines : console, carnet relu"
verifier bureau1 "Monde : programme [0-9]+ : cree journal de bord.txt \\(29 octets" "machines : pupitre, carnet écrit (nom tiré de sa première ligne)"
verifier bureau1 "\\[calculateur\\] calculateur : 12\\*\\(3\\+4\\) = 84" "machines : calculateur"
verifier bureau1 "\\[chevalet\\] chevalet : peinture-1.png enregistree \\([0-9]+ octets" "machines : chevalet, toile peinte rangée en PNG"
verifier bureau1 "\\[visionneuse\\] visionneuse : VUE.JPG \\(150x101\\)" "machines : visionneuse, toile du coffre décodée"
verifier bureau1 "\\[phonographe\\] phonographe : fin de CHANT.FLAC \\(2400[01] trames\\)" "machines : phonographe, cristal joué en entier"
verifier bureau1 "\\[projecteur\\] projecteur : fin de FILM.AVI \\(6 images, 0 mauvaises\\)" "machines : projecteur, bobine passée"
verifier bureau1 "\\[registre\\] registre ecrit : document [0-9]+, 19 octets" "machines : exemple en C (liste et écriture de documents)"
verifier bureau2 "Monde : ecran [-0-9]+,[0-9]+,[-0-9]+ : projecteur lance" "machines : relancées au démarrage"
verifier bureau2 "\\[pupitre\\] pupitre pret, 1 carnet" "machines : leurs documents repris au démarrage"
verifier son "Son : Intel HD Audio, codec [0-9a-f]+:[0-9a-f]+, ligne [0-9]+ -> convertisseur [0-9]+" "son : carte Intel HD Audio, sortie réglée"
verifier son "WAV : son de 1\\.0[0-4] s, (43[5-9]|44[0-5]) Hz" "son : ton de 440 Hz pendant 1 s, mesuré dans l'enregistrement"
verifier sonv "Son : virtio-sound, flux [0-9]+ sur [0-9]+, 48 kHz" "son : carte virtio-sound, flux de sortie réglé"
verifier sonv "WAV : son de 1\\.0[0-4] s, (43[5-9]|44[0-5]) Hz" "son : ton de 440 Hz par virtio-sound, mesuré"
for v in "plan compile en code machine" "levier, cable, lampe" "jonction et" "horloge et bascule" "verin" "porte" "sceau" \
    "compteur" "code machine identique a l'interprete" "machine allumee par le circuit" "programme qui alimente le circuit" \
    "pas d'ecart pendant le jeu"; do
    verifier bureau1 "Circuits : essai : $v : ok" "circuits : $v"
done
verifier bureau1 "\\[console\\] commande : courant 1" "circuits : commande COURANT de la console"
verifier bureau2 "Circuits : 38 blocs, 1 reglages" "circuits : repris au démarrage (blocs et réglages)"
verifier bureau2 "Circuits : plan refait \\(40 blocs, [0-9]+ cases, [0-9]+ operations, compile en [0-9]+ octets" "circuits : recompilés au démarrage"
verifier bureau1 "Monde : son pret" "son : sons du monde calculés"
verifier bureau1 "Monde : son du programme [0-9]+ entendu depuis son ecran" "son : programme entendu depuis son écran"
verifier bureau1 "WAV : son de [0-9.]+ s" "son : le monde s'entend (enregistrement)"
verifier extinction "QEMU arrete seul" "test-extinction : machine éteinte"
verifier redemarrage "QEMU arrete seul" "test-redemarrage : machine redémarrée"
verifier panne "PANNE : Exception 6 : instruction invalide" "test-panne : écran d'erreur (exception)"
verifier panne "RIP 0xffffffff8" "test-panne : adresse de l'exception dans le noyau"
verifier panique "PANNE : Panique du noyau" "test-panique : écran d'erreur (panique)"
verifier panique "essai de l" "test-panique : message de la panique"
verifier ecriture "PANNE : Exception 14 : d.+faut de page" "test-ecriture : code du noyau protégé en écriture"
verifier ecriture "CR2 0xffffffff8" "test-ecriture : adresse fautive dans le code du noyau"
verifier pile "PANNE : Exception 8 : double faute" "test-pile : débordement de pile arrêté (pile de secours)"
# Réseau.
for c in reseau reseau-e1000 reseau-e1000e; do
    verifier $c "\[sonde\] adresse 10\.0\.2\.15 \(DHCP\)" "$c : adresse donnée par DHCP"
    verifier $c "\[sonde\] monde\.essai -> 10\.0\.2\.2, inconnu\.essai -> nom inconnu" "$c : noms (DNS), nom inconnu signalé"
    verifier $c "\[sonde\] HTTP : 1000000 octets re.+us en [0-9]+ ms, contenu juste" "$c : TCP, 1 Mo reçu intact"
    verifier $c "\[sonde\] UDP : 3 .+chos sur 3" "$c : UDP"
    verifier $c "\[sonde\] .+cho ICMP de 10\.0\.2\.2 en [0-9]+ ms" "$c : écho ICMP"
    verifier $c "\[sonde\] port ferm.+ : connexion refus" "$c : port fermé, connexion refusée"
    verifier $c "\[sonde\] re.+u de l'h.+te : .+bonjour de l'hote" "$c : connexion entrante (écoute)"
    verifier $c "\[sonde\] TLS 1\.3 : suite 130[123], garanti par .+Racine d'essai.+, 1500000 octets en [0-9]+ ms, contenu juste" "$c : TLS 1.3, chaîne vérifiée, 1,5 Mo intact"
    verifier $c "\[sonde\] essai du r.+seau r.+ussi" "$c : essai du réseau réussi (Rust)"
    verifier $c "\[reseauc\] page : Bonjour du serveur d'essai" "$c : programme C, page HTTP"
    verifier $c "\[busybox\] noms : nameserver 10\.0\.2\.2" "$c : Linux : /etc/resolv.conf donne le serveur de noms"
    verifier $c "\[busybox\] page : Bonjour du serveur d'essai" "$c : Linux : wget, par un nom"
    verifier $c "\[busybox\] gros : 8ec909b37ede20a342b0e6a724735425 " "$c : Linux : 3 Mo téléchargés, intacts"
    verifier $c "\[busybox\] Name:.+monde\.essai Address: 10\.0\.2\.2" "$c : Linux : nslookup"
    verifier $c "\[busybox\] NXDOMAIN" "$c : Linux : nom inconnu"
    verifier $c "\[busybox\] refus : .*Connection refused" "$c : Linux : connexion refusée"
    verifier $c "\[busybox\] udp : salut" "$c : Linux : nc en UDP"
    verifier $c "\[busybox\] boucle : 500000 20e8b0e1a8b71b908ed4fd2ec6ee57af " "$c : Linux : deux nc par la boucle locale"
    verifier $c "\[busybox\] 2 packets transmitted, 2 packets received, 0% packet loss" "$c : Linux : ping"
    verifier $c "\[busybox\] 1 packets transmitted, 1 packets received, 0% packet loss" "$c : Linux : ping de soi-même"
    verifier $c "\[busybox\] https : $(/sbin/md5 -q "$PKI/gros.bin") " "$c : Linux : wget en HTTPS, certificat vérifié"
    verifier $c "\[busybox\] https refuse : certificate verify failed" "$c : Linux : certificat inconnu refusé"
    verifier $c "linuxessai : reseau : echo TCP, 4 clients, 800006 octets justes" "$c : Linux : serveur et clients TCP (std de Rust)"
    verifier $c "linuxessai : reseau : non bloquant, delais et refus justes" "$c : Linux : prises non bloquantes, délais"
    verifier $c "linuxessai : reseau : UDP juste" "$c : Linux : UDP (std de Rust)"
    verifier $c "linuxessai : reseau : fini" "$c : Linux : socketpair"
    verifier $c "linuxessai : epoll : niveau, front, une fois, eventfd justes" "$c : Linux : epoll et eventfd"
    verifier $c "linuxessai : epoll : 20 clients servis par un seul fil, tours raisonnables" "$c : Linux : serveur epoll à un fil"
    verifier $c "\[busybox\] wget: socket.*Permission denied" "$c : Linux : pas de prise sans le droit réseau"
    verifier $c "R.+seau : heure NTP 10\.0\.2\.2:$((BASE + 123))" "$c : heure prise par NTP"
done
verifier reseau "R.+seau : virtio-net 52:54:00" "réseau : carte virtio-net"
verifier reseau-e1000 "R.+seau : Intel e1000 " "réseau : carte Intel e1000"
verifier reseau-e1000e "R.+seau : Intel e1000e " "réseau : carte Intel e1000e"
verifier reseau "Processus [0-9]+ : sonde lanc.+, droits 0x2[0-9a-f]," "réseau : droit DROIT_RESEAU donné au programme"
verifier reseau "\[antenne\] antenne : mise a jour refusee \(signature refusee" "antenne : mise à jour signée par une autre clé refusée"
verifier reseau "\[antenne\] antenne : mise a jour essai-1, 2 fichier\(s\), signature bonne" "antenne : mise à jour signée acceptée"
verifier reseau "\[antenne\] antenne : releve preparee \([1-9][0-9]* octets copies\)" "antenne : relève préparée (copie du système actif)"
verifier reseau "\[antenne\] antenne : ecrit et relu /RELEVE/PROGRAMMES/BONJOUR.ELF" "antenne : programme mis à jour dans la relève, écrit et relu"
verifier reseau "Systeme : mise a jour prete en B, essayee au prochain demarrage" "antenne : relève à l'essai au prochain démarrage"
verifier reseau "\[antenne\] antenne : mise a jour essai-1 prete, essayee au prochain demarrage" "antenne : mise à jour prête"
verifier reseau "\[antenne\] antenne : telecharge bonjour.html \(26 octets\)" "antenne : page téléchargée dans le coffre"
verifier hote "Antenne : monde ouvert aux visites \(port 7700\)" "antenne : monde ouvert aux visites"
verifier visiteur "\[antenne\] antenne : voisin 1 Hote \(192\.168\.77\.1:7700\)" "antenne : monde voisin annoncé sur le réseau local"
verifier hote "\[antenne\] antenne : recu lettre de Visiteur.txt de Visiteur" "antenne : lettre reçue, chiffrée, rangée dans le coffre"
verifier hote "\[antenne\] antenne : lettre refusee \(mauvais code\)" "antenne : lettre au mauvais code refusée"
verifier visiteur "\[antenne\] antenne : envoi refuse \(mauvais code\)" "antenne : l'expéditeur sait que le code est mauvais"
verifier hote "\[antenne\] antenne : recu boite.txt de Visiteur \(5 octets\)" "antenne : document envoyé d'un coffre à l'autre"
verifier visiteur "Antenne : visite commencee chez hote" "visite : monde de l'hôte reçu"
verifier hote "Antenne : visiteur change le bloc .* en briques" "visite : bloc posé par le visiteur, chez l'hôte"
verifier hote "Antenne : visiteur dit bonjour de la visite" "visite : parole du visiteur"
verifier visiteur "Antenne : essai, 1 joueurs vus" "visite : l'hôte vu par le visiteur"
verifier hote "Antenne : visiteur part" "visite : départ vu par l'hôte"
verifier visiteur "Antenne : essai fini, de retour chez soi" "visite : retour chez soi, son monde retrouvé"
verifier accueil1 "Accueil : 0 habitant\(s\), premier habitant a accueillir" "habitants : écran d'accueil d'un monde neuf"
verifier accueil1 "Securite : ada : premier habitant accueilli \(gardien\)" "habitants : premier habitant (gardien) accueilli au clavier"
verifier accueil1 "Habitants : ada entre \(gardien\), 1 habitant\(s\), .* magasin chiffre" "habitants : session ouverte, magasin chiffré"
verifier accueil2 "Securite : ada : connexion refusee \(mot de passe faux\)" "habitants : mauvais mot de passe refusé et noté"
verifier accueil2 "Accueil : mot de passe verifie en [0-9]+ ms" "habitants : bon mot de passe (PBKDF2, clé du monde ouverte)"
verifier accueil2 "Accueil : 1 tentative\(s\) manquee\(s\) depuis la derniere entree" "habitants : tentative manquée montrée à l'entrée suivante"
verifier accueil2 "Monde : partie reprise" "habitants : monde chiffré relu après redémarrage"
verifier accueil2 "En clair dans le magasin : habitants/ada [1-9]" "magasin : les noms des clés restent lisibles (contrôle de la recherche)"
verifier accueil2 "En clair dans le magasin : premier habitant accueilli 0 fois" "magasin : journal de sécurité chiffré"
verifier comptes "Securite : ada : habitant accueilli : bob" "habitants : le gardien accueille un habitant"
verifier comptes "Securite : ada : visionneuse .* : acces prive \(ada\) -> public" "accès : machine rendue publique par son propriétaire"
verifier comptes "Securite : ada : programme visionneuse \(machine .*\) : coffre .* \(prive \(ada\)\) refuse" "accès : programme d'une machine publique privé du coffre privé"
verifier comptes "Securite : ada : ecran .* : droits fichiers, coffre, reseau, son, programmes -> fichiers, coffre, reseau, programmes" "droits : son retiré à un écran par son propriétaire"
verifier comptes "Processus [0-9]+ : ardoise lanc.+, droits 0x37," "droits : programme relancé sans DROIT_SON"
verifier comptes "\[ardoise\] son refuse : droit manquant" "droits : son refusé au programme (EDROIT)"
verifier comptes "Securite : ada : programme ardoise \(machine .*\) : le son refuse" "droits : refus du noyau noté au journal de sécurité"
verifier comptes "Securite : bob : entree" "habitants : changement d'habitant"
verifier comptes "Habitants : bob reprend sa place" "habitants : chacun sa place et son sac"
verifier comptes "Securite : bob : coffre .* \(prive \(ada\)\) : ouverture refusee" "accès : coffre privé fermé à un autre habitant"
verifier comptes "Securite : bob : coffre .* \(prive \(ada\)\) : casse refusee" "accès : coffre privé incassable par un autre habitant"
verifier comptes "Comptes : ada revient \(entree\)" "habitants : le gardien revient (après un mot de passe faux)"
verifier comptes "Comptes : essai fini, [0-9]+ evenements au journal dont [5-9] refus, 2 habitants" "journal de sécurité : refus notés"
verifier comptes "En clair dans le magasin : COFFRE-SECRET-ADA 0 fois" "magasin : nom du coffre chiffré"
verifier comptes "En clair dans le magasin : habitant accueilli 0 fois" "magasin : journal de sécurité chiffré"
verifier comptes "En clair dans le magasin : lune-claire 0 fois" "magasin : mot de passe nulle part"
verifier ancien1 "En clair dans le magasin : MARQUE-EN-CLAIR [1-9]" "migration : monde d'avant les habitants en clair"
verifier ancien2 "Securite : ada : monde chiffre : [1-9][0-9]* valeurs scellees, [1-9][0-9]* blocs du passe effaces" "migration : monde chiffré à l'arrivée du premier habitant"
verifier ancien2 "Surete : marque d'essai relue apres chiffrement : marque-en-clair-1234" "migration : valeurs relues après chiffrement"
verifier ancien2 "En clair dans le magasin : MARQUE-EN-CLAIR 0 fois" "migration : plus rien en clair sur le disque (passé effacé)"
verifier ab-bon1 "Systeme : emplacement B \(essai d'une mise a jour" "A/B : le chargeur essaie la relève B"
verifier ab-bon1 "Systeme : emplacement B confirme, il devient l'actif" "A/B : le monde tourne, B confirmé"
verifier ab-bon1 "ETAT.TXT : actif B" "A/B : B noté comme actif (ETAT.TXT relu par macOS)"
verifier ab-bon2 "Systeme : emplacement B.?$" "A/B : B démarre ensuite comme l'actif"
verifier ab-bon2 "\[bonjour\] /SYSTEME contient" "A/B : programmes lancés depuis B"
verifier ab-noyau "la mise a jour en B .*retour a A" "A/B : noyau de B illisible, retour à A dès le chargeur"
verifier ab-noyau "Monde : la mise a jour en B n'a pas demarre" "A/B : le monde dit que la mise à jour n'a pas démarré"
verifier ab-monde "Systeme : l'essai de B echoue" "A/B : moteur du monde de B abîmé, l'essai échoue"
verifier ab-monde "Systeme : emplacement A" "A/B : redémarrage sur A"
verifier ab-monde "Monde : la mise a jour en B n'a pas demarre" "A/B : A tourne et le dit"
verifier ab-panique "Systeme : panne pendant l'essai d'une mise a jour, redemarrage" "A/B : panique pendant l'essai, redémarrage"
verifier ab-panique "la mise a jour en B .*retour a A" "A/B : après deux essais manqués, retour à A"
for mode in entier entier4k a-cote; do
    verifier installe-${mode}1 "Installation : essai fini" "installation $mode : finie"
    verifier installe-${mode}1 "Installation : systeme copie \([0-9]+ fichiers" "installation $mode : système copié (emplacement A, chargeur)"
    verifier installe-${mode}1 "Installation : monde copie \([0-9]+ secteurs\)" "installation $mode : monde copié (magasin chiffré)"
    verifier installe-${mode}1 "Installation : entree de demarrage Boot[0-9A-F]{4} en tete de BootOrder" "installation $mode : entrée de démarrage du firmware"
    verifier installe-${mode}2 "BdsDxe: starting Boot[0-9A-F]{4} \"VoxelAsm\" from HD\(1,GPT.*EFI.VOXELASM.BOOTX64.EFI" "installation $mode : le firmware démarre l'entrée VoxelAsm"
    verifier installe-${mode}2 "Magasin : ouvert, disque 0 partition [23]" "installation $mode : magasin du disque installé ouvert"
    verifier installe-${mode}2 "Securite : ada : entree" "installation $mode : l'habitant copié entre au clavier"
    verifier installe-${mode}2 "Monde : partie reprise" "installation $mode : le monde copié est repris"
    [ $mode = entier4k ] && continue
    verifier installe-${mode}2 "ETAT.TXT : actif A" "installation $mode : emplacement A actif"
    verifier installe-${mode}2 "Volume EFI : fsck_msdos sans erreur" "installation $mode : volume EFI vérifié par fsck_msdos"
done
verifier usb1 "Disque de demarrage : arrive apres [0-9]+ ms" "clé USB : le noyau attend le disque de démarrage"
verifier usb1 "Volume de demarrage : VOXELASM" "clé USB : volume de démarrage retrouvé"
verifier usb1 "\[bonjour\] /SYSTEME contient" "clé USB : programmes lancés depuis la clé"
verifier usb1 "Monde : nouvelle partie, enregistree dans le magasin" "clé USB : le monde est enregistré sur la clé"
verifier usb2 "Monde : partie reprise" "clé USB : monde repris au démarrage suivant"
verifier usb2 "Securite : essai : entree" "clé USB : son habitant y entre"
for mode in entier entier4k; do
    verifier installe-${mode}1 "Magasin : prepare \(neuf\), disque 1 partition 2, [0-9,]+ Mo" "installation $mode : le monde de la clé est petit"
    verifier installe-${mode}2 "Magasin : ouvert, disque 0 partition 2, 9,7 Go" "installation $mode : le monde copié prend tout le disque"
done
verifier installe-entier1 "Installation : table GPT ecrite \(2 partitions\)" "installation entier : table GPT (EFI et monde)"
verifier installe-entier1 "Installation : volume EFI prepare \(FAT32, 26[0-9]{4} clusters" "installation entier : volume EFI de 1 Gio formaté"
verifier installe-a-cote1 "Installation : table GPT ecrite \(3 partitions\)" "installation à côté : partition du monde ajoutée dans la place libre"
verifier installe-a-cote2 "partition de donnees intacte" "installation à côté : données de l'autre système intactes"
verifier installe-a-cote2 "AUTRE.TXT : un autre systeme" "installation à côté : fichiers de l'autre système intacts"
verifier caisson-essai "Hyperviseur : AMD-V, .*tables imbriquees" "caisson : AMD-V et tables imbriquées vus"
verifier caisson-essai "Caisson : Invite : bonjour du caisson" "caisson : l'invité d'essai écrit sur son port série"
verifier caisson-essai "Caisson : l'invite voit l'hyperviseur VoxelCaisson" "caisson : cpuid filtré (marque de l'hyperviseur)"
verifier caisson-essai "Caisson : registre special inconnu : 1 faute" "caisson : registre spécial inconnu, faute rattrapée par l'invité"
verifier caisson-essai "Caisson : 4 Mio ecrits et relus par l'invite : somme juste ; vus par l'hote : justes" "caisson : mémoire de l'invité (tables imbriquées)"
verifier caisson-linux "Caisson : \[ +0\.000000\] Linux version 6\." "Linux : le noyau démarre (protocole de démarrage x86, 64 bits)"
verifier caisson-linux "Caisson : \[ .*\] Run /init as init process" "Linux : disque mémoire déballé, init lancé"
verifier caisson-linux "Caisson : caisson : processeur .*hyperviseur vu" "Linux : processeur virtuel vu par Linux"
verifier caisson-linux "Caisson : caisson : fichier ecrit et relu : identique" "Linux : fichiers dans l'invité"
verifier caisson-linux "Caisson : caisson : deux fils : 25997 et 25997 nombres premiers" "Linux : fils et calcul flottant justes"
verifier caisson-linux "Caisson : Linux s'est arrete apres [0-9]+ s, [0-9]+ sorties \(arrete\)" "Linux : il s'éteint, la machine virtuelle s'arrête"
verifier caisson-linux "Caisson : carte reseau 02:56:[0-9a-f:]+ branchee sur le pont" "réseau du caisson : carte branchée sur le pont du noyau"
verifier caisson-linux "pci 0000:00:03.0: \[1af4:1000\] type 00 class 0x020000" "réseau du caisson : Linux voit la carte sur le bus PCI émulé"
verifier caisson-linux "Caisson : caisson : reseau : adresse 10\.0\.2\.[0-9]+, passerelle 10\.0\.2\.2" "réseau du caisson : modules chargés, sa propre adresse par DHCP"
verifier terminal "Processus [0-9]+ : terminal lanc.+, droits 0x77," "terminal : un écran posé a le droit de lancer des programmes"
verifier terminal "\[terminal\] terminal > bonjour" "terminal : tapé au clavier dans le monde, écrit avec vi, relu par cat"
verifier terminal "Monde : ecran lache" "terminal : Échap seul lâche l'écran (Ctrl + Échap va au programme)"
verifier terminal "En clair dans le magasin : machine/ [1-9]" "historique : rangé dans la machine"
verifier terminal "En clair dans le magasin : vi t 0 fois" "historique : chiffré dans le magasin"
verifier terminal2 "terminal : coquille lancee .*, historique de [2-9] lignes" "historique : gardé d'un démarrage à l'autre"
verifier terminal2 "\[terminal\] terminal > .*# cat t" "historique : la flèche en haut rappelle la dernière commande"
verifier terminal3 "Monde : ecran casse" "historique : écran cassé puis reposé au même endroit"
verifier terminal3 "terminal : coquille lancee .*, historique de 0 lignes" "historique : effacé avec l'écran"
verifier maison1 "terminal > /maison" "dossier personnel : /maison, où s'ouvre la coquille"
verifier maison1 "terminal > toutrange" "dossier personnel : sync attend que tout soit rangé dans le monde"
verifier maison2 "Monde : maison de essai ouverte" "dossier personnel : retrouvé au démarrage suivant"
verifier maison2 "terminal > gros: OK" "dossier personnel : fichier de 3 Mio retrouvé entier (somme)"
verifier maison2 "terminal > lettre-tres-secrete" "dossier personnel : sous-dossier et lien retrouvés"
verifier maison-clair "En clair dans le magasin : lettre-tres-secrete 0 fois" "dossier personnel : chiffré dans le magasin"
verifier maison-clair "En clair dans le magasin : maison/essai/index [1-9]" "dossier personnel : rangé sous le nom de l'habitant (contrôle de la recherche)"
verifier maison3 "Monde : ecran casse" "dossier personnel : écran cassé puis reposé"
verifier maison3 "terminal > gros: OK" "dossier personnel : entier après une coupure en pleine écriture"
verifier maison3 "terminal > fichiers 1 abimes 0" "dossier personnel : fichiers écrits pendant la coupure, tous entiers"
verifier maison3 "terminal > dd: error writing 'z': No space left on device" "dossier personnel : plein, l'erreur se voit"
verifier maison3 "terminal : pas de dossier personnel" "dossier personnel : un écran partagé n'y mène pas"
verifier paquets1 "\[busybox\] cle inconnue : [1-9][0-9]* 0$(printf '\r')?\$" "paquets : dépôt d'une clé inconnue refusé"
verifier paquets1 "\[busybox\] faux depot : [1-9][0-9]* 0$(printf '\r')?\$" "paquets : dépôt mal signé refusé"
verifier paquets1 "\[busybox\] voxel-abime.*invalid" "paquets : paquet abîmé refusé"
verifier paquets1 "\[busybox\] OK: .* in 18 packages" "paquets : apk installe un paquet et ce dont il dépend"
verifier paquets1 "\[busybox\] paquet lance : 02e373f4e618801d1beebcac3443c93c" "paquets : commande installée lancée par son lien, 3 Mo intacts"
verifier paquets1 "\[busybox\] script d'apres installation, version 1.0-r0" "paquets : script d'après installation lancé"
verifier paquets1 "\[busybox\] verrou tenu : 1" "Linux : flock refuse un verrou tenu"
verifier paquets1 "linuxessai : verrous de fcntl justes" "Linux : verrous de fcntl entre deux processus"
verifier paquets1 "linuxessai : locales : 8 clients par un nom, 2400000 octets justes" "Linux : prises AF_UNIX par un nom, huit clients à la fois"
verifier paquets1 "linuxessai : locales : nom abstrait, deux objets confies par un autre processus" "Linux : prises AF_UNIX : objets confiés (SCM_RIGHTS), qui parle"
verifier paquets1 "linuxessai : locales : datagrammes justes" "Linux : prises AF_UNIX à datagrammes"
verifier paquets1 "\[busybox\] locales : code 0" "Linux : prises AF_UNIX : paquets, refus, fin"
verifier paquets1 "\[busybox\] nom : srwxrwxrwx" "Linux : le nom d'une prise AF_UNIX vu par ls"
verifier paquets1 "linuxessai : locales : reponse BONJOUR" "Linux : prise AF_UNIX entre deux programmes"
verifier paquets1 "linuxessai : locales : reponse ENCORE" "Linux : prise AF_UNIX par un chemin relatif"
verifier paquets2 "\[busybox\] apres redemarrage : 2 paquets, paquet lance : 02e373f4e618801d1beebcac3443c93c" "paquets : toujours là au démarrage suivant"
verifier paquets2 "\[busybox\] retire : 0 0 0" "paquets : retirés"
verifier fsck-paquets "fsck sans erreur" "paquets : fsck_msdos sur le volume du système"
verifier caisson-monde "Processus [0-9]+ : caisson lanc.+, droits 0x33," "caisson : la machine lance son programme (fichiers, coffre, réseau)"
verifier caisson-monde "Linux demarre \(256 Mio, reseau branche, disque de 1024 Mio\)" "caisson : Linux branché sur le réseau (droit au réseau), avec un disque"
verifier caisson-monde "virtio_blk virtio[0-9]: \[vda\] 2097152 512-byte" "caisson : Linux voit son disque (virtio-blk émulé)"
verifier caisson-monde "\[caisson\] caisson : \| caisson : disque : formate, monte sur /disque" "caisson : disque vierge formaté en ext2 et monté"
verifier caisson-monde "\[caisson\] caisson : \| alpine : installe sur le disque \([0-9]+ entrees\)" "caisson : Alpine copié sur le disque"
verifier caisson-monde "\[caisson\] caisson : \| caisson : disque : monte sur /disque" "caisson : disque retrouvé au redémarrage de Linux"
verifier caisson-monde "\[caisson\] caisson : \| garde_sur_le_disque" "caisson : fichier écrit avant le redémarrage relu après (gardé dans le monde)"
verifier caisson-monde "EXT4-fs \(vda\): unmounting filesystem" "caisson : disque démonté proprement avant l'arrêt"
verifier caisson-monde "fb0: VESA VGA frame buffer device" "caisson : Linux prend l'écran graphique (mémoire d'image annoncée au démarrage)"
verifier caisson-monde "serio: i8042 KBD port at 0x60,0x64 irq 1" "caisson : Linux trouve le contrôleur de clavier émulé (8042)"
verifier caisson-monde "input: AT Translated Set 2 keyboard" "caisson : Linux trouve le clavier PS/2"
verifier caisson-monde "caisson : ecran graphique 1024x768 : [0-9]{4,} points allumes" "caisson : écran graphique montré par la machine (console tty1 dessinée)"
verifier caisson-monde "\[caisson\] caisson : \| vu_sur_l_ecran" "caisson : commande tapée au clavier PS/2 sur l'écran graphique, son fichier relu"
verifier caisson-monde "\[caisson\] caisson : \| eth0 : 02:56:[0-9a-f:]+ \(up\)" "caisson : commande reseau (carte allumée)"
verifier caisson-monde "\[caisson\] caisson : \| HTTP/1.0 200 OK \(26 octets\)" "caisson : page web lue par Linux (TCP par le pont)"
verifier caisson-monde "\[caisson\] caisson : \| Bonjour du serveur d'essai" "caisson : contenu de la page affiché"
verifier caisson-monde "Monde : programme [0-9]+ : cree essai.bin \(100000 octets" "caisson : fichier téléchargé par Linux rangé dans le coffre"
verifier caisson-serveur "http /essai/100000 200 OK 100000 octets" "caisson : le serveur d'essai a servi Linux"
verifier caisson-monde "\[caisson\] caisson : \| 3\.[0-9]+\.[0-9]+" "caisson : Alpine Linux (chroot du disque mémoire)"
verifier caisson-monde "\[caisson\] caisson : \| apk-tools [0-9]" "caisson : le gestionnaire de paquets d'Alpine répond"
verifier caisson-monde "\[caisson\] caisson : \| +1234" "caisson : wget d'Alpine par le réseau (1234 octets reçus)"
verifier caisson-serveur "http /essai/1234 200 OK 1234 octets" "caisson : le serveur d'essai a servi Alpine"
verifier caisson-monde "\[caisson\] caisson : \| web : TLS : certificat refuse" "caisson : HTTPS, certificat d'une racine inconnue refusé"
verifier caisson-monde "\[caisson\] caisson : \| /tmp/racine.der : racine de confiance ajoutee" "caisson : racine de confiance ajoutée (confiance)"
verifier caisson-monde "\[caisson\] caisson : \| TLS 1\.3 : suite 130[123], garanti par « Racine d'essai »" "caisson : HTTPS, TLS 1.3 du système dans Linux, chaîne vérifiée"
verifier caisson-monde "\[caisson\] caisson : \| HTTP/1.0 200 ok \(1500000 octets\)" "caisson : 1,5 Mo reçus par HTTPS"
verifier caisson-monde "Caisson : processeur virtuel sur le coeur" "caisson : processeur virtuel fixé sur un cœur"
verifier caisson-monde "\[caisson\] caisson : \| Caisson VoxelAsm : Linux 6\." "caisson : Linux démarre dans la machine du monde"
verifier caisson-monde "\[caisson\] caisson : linux regarde le coffre \(1 document" "caisson : Linux liste le coffre voisin (boîte d'échange)"
verifier caisson-monde "\[caisson\] caisson : \| Lettre au caisson -> /tmp/lettre.txt \(55 octets\)" "caisson : carnet du coffre copié dans Linux"
verifier caisson-monde "\[caisson\] caisson : \| Bonjour de la part du monde des blocs" "caisson : carnet relu dans Linux (cat)"
verifier caisson-monde "Monde : programme [0-9]+ : cree reponse.txt \(30 octets" "caisson : fichier de Linux rangé dans le coffre"
verifier caisson-monde "\[caisson\] caisson : \| Linux 6\..* #1 SMP" "caisson : commande tapée, réponse affichée (uname)"
verifier caisson-monde "\[caisson\] caisson : linux s'est arrete" "caisson : Linux éteint depuis la console"
verifier caisson-sans "\[caisson\] caisson : linux ne demarre pas : pas de virtualisation" "caisson : sans virtualisation, il le dit"
for c in demarrage demarrage-pc demarrage-6g partie2 machines bureau1 circuits antenne visite antenne-visiteur accueil accueil-refus journal-securite ab-repli installation-entier installation-a-cote caisson terminal panne panique ecriture pile; do
    if [ -f "$OUT/$c.png" ]; then echo "OK     capture $c"; ok=$((ok + 1)); else echo "ÉCHEC  capture $c"; echecs=$((echecs + 1)); fi
done
echo "Résultat : $ok OK, $echecs échec(s). Captures et journaux : $OUT/"
[ "$echecs" -eq 0 ]
