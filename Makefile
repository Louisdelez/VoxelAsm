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

QEMU      := tools/qemu/bin/qemu-system-x86_64
OVMF      := tools/qemu/share/qemu/edk2-x86_64-code.fd

.PHONY: all systeme image clean rust-deps deps qemu-deps qemu qemu-test v1 v1-%

all: systeme

rust-deps:
	./tools/fetch-rust.sh

# NASM, pour la version 1.
deps:
	./tools/fetch-deps.sh

# Émulateur QEMU + firmware UEFI OVMF, compilés dans tools/qemu (une seule fois, ~20 min).
qemu-deps:
	./tools/fetch-qemu.sh

# Chargeur UEFI et noyau (Cargo sait ce qui est à refaire), puis l'arborescence de la partition EFI :
#   EFI/BOOT/BOOTX64.EFI  le chargeur        VOXELASM/NOYAU.ELF  le noyau
systeme: | $(BUILD)
	@test -x $(CARGO) || { echo "Rust absent : lancez 'make rust-deps'."; exit 1; }
	$(CARGO) build $(CARGO_FLAGS) -p chargeur --target x86_64-unknown-uefi
	$(CARGO) build $(CARGO_FLAGS) -p noyau --target x86_64-unknown-none
	mkdir -p $(ESP)/EFI/BOOT $(ESP)/VOXELASM
	cp $(CHARGEUR) $(ESP)/EFI/BOOT/BOOTX64.EFI
	cp $(NOYAU) $(ESP)/VOXELASM/NOYAU.ELF

# Image disque brute (MBR + partition FAT32), prête à copier sur une clé USB.
image: systeme
	rm -f $(IMAGE) $(BUILD)/voxelasm.cdr
	hdiutil create -quiet -srcfolder $(ESP) -volname VOXELASM -fs "MS-DOS FAT32" \
		-layout MBRSPUD -size 64m -format UDTO $(BUILD)/voxelasm
	mv $(BUILD)/voxelasm.cdr $(IMAGE)
	@echo "Image prête : $(IMAGE)"

# Processeur virtualisé par macOS (hvf) si le Mac le permet, sinon émulé (tcg) ; ACCEL=tcg pour forcer l'émulation.
ACCEL ?= $(shell [ "$$(sysctl -n kern.hv_support 2>/dev/null)" = 1 ] && echo hvf || echo tcg)
SMP ?= 4

# Démarre la clé virtuelle dans QEMU avec un vrai firmware UEFI, dans une fenêtre (journal du noyau sur le terminal).
qemu: image
	@test -x $(QEMU) || { echo "QEMU absent : lancez 'make qemu-deps'."; exit 1; }
	$(QEMU) -machine q35 -accel $(ACCEL) -smp $(SMP) -m 256 -net none -display cocoa -serial stdio \
		-drive if=pflash,format=raw,readonly=on,file=$(OVMF) \
		-drive format=raw,file=$(IMAGE),snapshot=on

# Test automatique dans QEMU (sans fenêtre) : démarrage, écran d'erreur. Captures et journaux dans build/qemu/.
qemu-test: systeme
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
