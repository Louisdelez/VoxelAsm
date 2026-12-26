# VoxelAsm — le système (Rust), construit entièrement dans le projet.
# Outils : Rust installé dans tools/rust (make rust-deps), QEMU + OVMF dans tools/qemu (make qemu-deps),
# et ceux de macOS (hdiutil, python3). La version 1 (le jeu en assembleur) vit dans v1/ : make v1, make v1-run…

BUILD     := build
ESP       := $(BUILD)/esp
IMAGE     := $(BUILD)/voxelasm.img

# Rust du projet, sans rustup ni dossier personnel : tout reste dans tools/rust et build/.
CARGO     := tools/rust/bin/cargo
export RUSTC            := $(CURDIR)/tools/rust/bin/rustc
export CARGO_HOME       := $(CURDIR)/tools/rust/cargo-home
export CARGO_TARGET_DIR := $(CURDIR)/$(BUILD)/cargo
CARGO_FLAGS := --offline --locked --release
CHARGEUR  := $(CARGO_TARGET_DIR)/x86_64-unknown-uefi/release/chargeur.efi
NOYAU     := $(CARGO_TARGET_DIR)/x86_64-unknown-none/release/noyau
MONDE     := $(CARGO_TARGET_DIR)/x86_64-unknown-linux-musl/release/monde

QEMU      := tools/qemu/bin/qemu-system-x86_64
OVMF      := tools/qemu/share/qemu/edk2-x86_64-code.fd

.PHONY: all systeme programmes caisson image clean rust-deps deps qemu-deps racines-deps linux-deps qemu qemu-test monde-test magasin-test medias-test \
	reseau-test chiffre-test installation-test v1 v1-%

all: systeme

rust-deps:
	./tools/fetch-rust.sh

# NASM, pour la version 1.
deps:
	./tools/fetch-deps.sh

# Émulateur QEMU + firmware UEFI OVMF, compilés dans tools/qemu (une seule fois, ~20 min).
qemu-deps:
	./tools/fetch-qemu.sh

# Racines de confiance du client TLS (paquet de Mozilla publié par curl.se, daté et vérifié), une seule fois.
racines-deps:
	./tools/fetch-racines.sh
tools/racines/cacert.pem:
	./tools/fetch-racines.sh

# Un noyau Linux pour le caisson (noyau de Debian 13, archive figée, empreinte vérifiée), une seule fois.
linux-deps:
	./tools/fetch-linux.sh

# Chargeur UEFI, noyau et programmes (Cargo sait ce qui est à refaire), puis l'arborescence de la partition EFI :
#   EFI/BOOT/BOOTX64.EFI  le chargeur
#   VOXELASM/A/  l'emplacement A du système (le B reçoit les mises à jour : demarrage/src/ab.rs) :
#     NOYAU.ELF  le noyau
#     MONDE.ELF  le moteur du monde (compilé à part, avec SSE : cible x86_64-unknown-linux-musl, sans Linux)
#     PROGRAMMES/*.ELF  les programmes (Rust et C)
#     RACINES.BIN  les racines de confiance de TLS (certificats DER bout à bout)
#     CAISSON/  ce que le caisson démarre : LINUX.BIN (si make linux-deps l'a téléchargé), INITRD.IMG
#     LINUX/  la racine des programmes Linux (busybox et musl d'Alpine, si make linux-deps l'a téléchargé)
systeme: tools/racines/cacert.pem | $(BUILD)
	@test -x $(CARGO) || { echo "Rust absent : lancez 'make rust-deps'."; exit 1; }
	$(CARGO) build $(CARGO_FLAGS) -p chargeur --target x86_64-unknown-uefi
	$(CARGO) build $(CARGO_FLAGS) -p noyau --target x86_64-unknown-none
	$(CARGO) build $(CARGO_FLAGS) -p monde --target x86_64-unknown-linux-musl
	@# Le monde tourne avec les droits du noyau : rien ne doit être rangé sous le pointeur de pile (zone rouge),
	@# une interruption l'écraserait.
	@! tools/rust/lib/rustlib/x86_64-apple-darwin/bin/llvm-objdump -d --no-show-raw-insn $(MONDE) \
		| grep -qE -- '-0x[0-9a-f]+\(%rsp\)' || { echo "MONDE.ELF utilise la zone rouge"; exit 1; }
	rm -rf $(ESP)/VOXELASM/NOYAU.ELF $(ESP)/VOXELASM/MONDE.ELF $(ESP)/VOXELASM/RACINES.BIN $(ESP)/VOXELASM/PROGRAMMES
	mkdir -p $(ESP)/EFI/BOOT $(ESP)/VOXELASM/A
	cp $(CHARGEUR) $(ESP)/EFI/BOOT/BOOTX64.EFI
	cp $(NOYAU) $(ESP)/VOXELASM/A/NOYAU.ELF
	cp $(MONDE) $(ESP)/VOXELASM/A/MONDE.ELF
	/usr/bin/python3 -I tools/racines.py tools/racines/cacert.pem $(ESP)/VOXELASM/A/RACINES.BIN
	$(MAKE) --no-print-directory programmes
	$(MAKE) --no-print-directory caisson

# Le caisson : son disque mémoire (le programme init de caisson/, sous Linux : cible x86_64-unknown-linux-musl,
# statique ; RUSTFLAGS remplace les réglages de cette cible, faits pour le moteur du monde) et le noyau Linux.
CAISSON_CARGO := $(CURDIR)/$(BUILD)/cargo-caisson
CAISSON_ESP   := $(ESP)/VOXELASM/A/CAISSON
caisson:
	RUSTFLAGS="-C linker-flavor=ld.lld -C link-self-contained=yes -C target-feature=+crt-static -C relocation-model=static" \
		CARGO_TARGET_DIR=$(CAISSON_CARGO) $(CARGO) build $(CARGO_FLAGS) --manifest-path caisson/Cargo.toml --target x86_64-unknown-linux-musl
	mkdir -p $(CAISSON_ESP) $(PROG_ESP)
	@# Un programme Linux lancé par VoxelAsm lui-même, sans machine virtuelle (compatibilité Linux du noyau).
	cp $(CAISSON_CARGO)/x86_64-unknown-linux-musl/release/linuxessai $(PROG_ESP)/LINUXESSAI.ELF
	/usr/bin/python3 -I tools/initramfs.py creer $(CAISSON_ESP)/INITRD.IMG $(CAISSON_CARGO)/x86_64-unknown-linux-musl/release/init tools/linux/modules \
		$(ESP)/VOXELASM/A/RACINES.BIN tools/linux/alpine.tar.gz
	@if [ -f tools/linux/linux ]; then cp tools/linux/linux $(CAISSON_ESP)/LINUX.BIN; \
	else rm -f $(CAISSON_ESP)/LINUX.BIN; echo "Linux absent (make linux-deps) : le caisson n'aura pas de systeme"; fi
	@# Quelques fichiers d'Alpine (busybox, musl) pour les programmes Linux lancés sans machine virtuelle.
	@if [ -f tools/linux/alpine.tar.gz ]; then /usr/bin/python3 -I tools/racine-linux.py tools/linux/alpine.tar.gz $(ESP)/VOXELASM/A/LINUX; \
	else rm -rf $(ESP)/VOXELASM/A/LINUX; fi

# Programmes : en Rust (espace de travail programmes/, bibliothèque voxel), et en C (bibliothèque C de
# programmes/libc, compilée par le clang de Xcode et liée par le rust-lld de tools/rust). Placés à 4 Mio
# (programmes/programme.ld), sans code relogeable.
LLD        := tools/rust/lib/rustlib/x86_64-apple-darwin/bin/rust-lld
PROG_CARGO := $(CURDIR)/$(BUILD)/cargo-programmes
PROG_RUST  := bonjour fils plante messager echo gardien ardoise console pupitre calculateur chevalet visionneuse \
              phonographe projecteur sonde antenne caisson terminal
PROG_C     := $(basename $(notdir $(wildcard programmes/c/*.c)))
PROG_ESP   := $(ESP)/VOXELASM/A/PROGRAMMES
CFLAGS_PROG := -target x86_64-unknown-none-elf -ffreestanding -fno-pic -fno-pie -fno-stack-protector -nostdlibinc \
	-O2 -std=c11 -Wall -Wextra -Iprogrammes/libc/include
LIBC_OBJ   := $(patsubst programmes/libc/src/%.c,$(BUILD)/programmes-c/libc/%.o,$(wildcard programmes/libc/src/*.c))
LIBC_H     := $(wildcard programmes/libc/include/*.h programmes/libc/include/sys/*.h programmes/libc/src/*.h)

programmes: $(LIBC_OBJ) $(PROG_C:%=$(BUILD)/programmes-c/%.o)
	@# La clé des mises à jour : la privée reste dans cles/ (ignoré par git), la publique va dans l'antenne.
	/usr/bin/python3 -I tools/maj.py cle cles/maj.cle $(BUILD)/maj.pub
	RUSTFLAGS="-C relocation-model=static -C link-arg=-T$(CURDIR)/programmes/programme.ld" CARGO_TARGET_DIR=$(PROG_CARGO) \
		$(CARGO) build $(CARGO_FLAGS) --manifest-path programmes/Cargo.toml --target x86_64-unknown-none
	mkdir -p $(PROG_ESP)
	for p in $(PROG_RUST); do cp $(PROG_CARGO)/x86_64-unknown-none/release/$$p $(PROG_ESP)/$$(echo $$p | tr a-z A-Z).ELF; done
	for p in $(PROG_C); do $(LLD) -flavor gnu -T programmes/programme.ld -static -nostdlib -e _start \
		-o $(PROG_ESP)/$$(echo $$p | tr a-z A-Z).ELF $(BUILD)/programmes-c/$$p.o $(LIBC_OBJ) || exit 1; done

$(BUILD)/programmes-c/libc/%.o: programmes/libc/src/%.c $(LIBC_H)
	@mkdir -p $(dir $@)
	clang $(CFLAGS_PROG) -c $< -o $@

$(BUILD)/programmes-c/%.o: programmes/c/%.c $(LIBC_H)
	@mkdir -p $(dir $@)
	clang $(CFLAGS_PROG) -c $< -o $@

# Image disque brute (MBR + partition FAT32), prête à copier sur une clé USB.
# Table MBR : partition 1 = volume FAT32 de démarrage, partition 2 = magasin du monde (type 0x7F, vide : le
# noyau le prépare au premier démarrage), de MAGASIN_MIO Mio. Le système a SYSTEME_MIO Mio : ses deux emplacements,
# les logiciels d'Alpine installés (recopiés par une mise à jour) ; sur le Mac, la place vide n'est pas occupée.
MAGASIN_MIO ?= 256
SYSTEME_MIO ?= 1024
image: systeme
	rm -f $(IMAGE) $(BUILD)/voxelasm.cdr
	/usr/bin/python3 -I tools/fat32.py $(ESP) $(BUILD)/voxelasm.cdr $(SYSTEME_MIO) VOXELASM
	/usr/bin/python3 -I tools/image.py $(IMAGE) $(BUILD)/voxelasm.cdr $(MAGASIN_MIO)
	rm -f $(BUILD)/voxelasm.cdr
	@echo "Image prête : $(IMAGE)"

# Processeur virtualisé par macOS (hvf) si le Mac le permet, sinon émulé (tcg) ; ACCEL=tcg pour forcer l'émulation.
ACCEL ?= $(shell [ "$$(sysctl -n kern.hv_support 2>/dev/null)" = 1 ] && echo hvf || echo tcg)
SMP ?= 4

# Démarre la clé virtuelle dans QEMU avec un vrai firmware UEFI, dans une fenêtre (journal du noyau sur le terminal).
# Le disque (build/qemu.img) est gardé d'une fois sur l'autre : le système y est remis à jour, le magasin (le
# monde) reste. QEMU_NEUF=1 repart d'un magasin vide.
qemu: systeme
	@test -x $(QEMU) || { echo "QEMU absent : lancez 'make qemu-deps'."; exit 1; }
	rm -f $(BUILD)/qemu-fat.cdr $(if $(QEMU_NEUF),$(BUILD)/qemu.img)
	/usr/bin/python3 -I tools/fat32.py $(ESP) $(BUILD)/qemu-fat.cdr $(SYSTEME_MIO) VOXELASM
	/usr/bin/python3 -I tools/image.py $(BUILD)/qemu.img $(BUILD)/qemu-fat.cdr $(MAGASIN_MIO) garder
	rm -f $(BUILD)/qemu-fat.cdr
	$(QEMU) -machine q35 -accel $(ACCEL) -smp $(SMP) -m 256 -net none -display cocoa -serial stdio \
		-drive if=pflash,format=raw,readonly=on,file=$(OVMF) \
		-drive format=raw,file=$(BUILD)/qemu.img

# Logique du moteur du monde (génération, lumière, maillage, tramage, joueur), vérifiée sur le Mac.
# MONDE_IMAGE=chemin.ppm : écrit aussi une image du monde dessinée par le moteur ; MONDE_SON=chemin.wav : tous
# les sons du monde à la suite.
monde-test:
	VOXEL_IMAGE=$(MONDE_IMAGE) VOXEL_SON=$(MONDE_SON) $(CARGO) test --offline --locked --release -p monde --lib --target x86_64-apple-darwin

# Tests du magasin du monde sur le Mac (dont des milliers de coupures de courant simulées) ; la longue chasse
# aux cas rares : MAGASIN_LONG=1.
magasin-test:
	$(CARGO) test --offline --locked --release -p magasin --target x86_64-apple-darwin $(if $(MAGASIN_LONG),-- --include-ignored)

# Tests de la bibliothèque des médias (PNG, JPEG, WAV, FLAC, AVI) sur ses fichiers d'essai (medias/essais,
# refaits par tools/medias-essais.py), et sur des milliers de copies abîmées : une erreur, jamais une panique.
medias-test:
	$(CARGO) test --offline --locked --release -p medias --target x86_64-apple-darwin

# Tests de la pile réseau (IP, ARP, ICMP, UDP, TCP avec pertes, DHCP, DNS, NTP) sur un réseau simulé.
reseau-test:
	$(CARGO) test --offline --locked --release -p reseau --target x86_64-apple-darwin

# Tests de l'installation (table GPT relue par Python, volume FAT32 vérifié par fsck_msdos, entrée de démarrage)
# et des emplacements A/B du système (essai d'une mise à jour, retour à la version d'avant).
installation-test:
	$(CARGO) test --offline --locked --release -p installation -p demarrage --target x86_64-apple-darwin

# Tests du chiffrement (vecteurs des normes, valeurs de Python), des certificats (PKI faite par l'openssl de
# macOS) et du client TLS 1.3 contre le serveur TLS d'openssl ; les racines de Mozilla doivent toutes se lire.
chiffre-test: tools/racines/cacert.pem
	VOXEL_RACINES=$(CURDIR)/tools/racines/cacert.pem $(CARGO) test --offline --locked --release -p chiffre --target x86_64-apple-darwin

# Test automatique dans QEMU (sans fenêtre) : démarrage, écran d'erreur. Captures et journaux dans build/qemu/.
qemu-test: linux-deps monde-test magasin-test medias-test reseau-test chiffre-test installation-test systeme
	ACCEL=$(ACCEL) SMP=$(SMP) ./tools/qemu-test.sh

# Version 1 : make v1 (construire), make v1-run, make v1-qemu-test, make v1-qemu-test-systeme…
v1:
	$(MAKE) -C v1
v1-%:
	$(MAKE) -C v1 $*

$(BUILD):
	mkdir -p $@

clean:
	rm -rf $(BUILD)
