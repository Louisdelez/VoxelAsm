# VoxelAsm — build entièrement local au projet.
# Outils : NASM compilé dans tools/nasm (make deps) + outils fournis par macOS (clang, hdiutil).

NASM      := ../tools/nasm/bin/nasm
BUILD     := build
EFI       := $(BUILD)/BOOTX64.EFI
ESP       := $(BUILD)/esp
HOST      := $(BUILD)/uefi-host
IMAGE     := $(BUILD)/voxelasm.img

GAME_SRCS := $(shell find src -name '*.asm' -o -name '*.inc')

QEMU      := ../tools/qemu/bin/qemu-system-x86_64
OVMF      := ../tools/qemu/share/qemu/edk2-x86_64-code.fd

.PHONY: all run profile image clean deps qemu-deps qemu qemu-test qemu-test-systeme

all: $(EFI) $(ESP)/EFI/BOOT/BOOTX64.EFI $(HOST)

deps:
	../tools/fetch-deps.sh

# Émulateur QEMU + firmware UEFI OVMF, compilés dans tools/qemu (optionnel, ~20 min).
qemu-deps:
	../tools/fetch-qemu.sh

# Processeur virtualisé par macOS (hvf) si le Mac le permet, sinon émulé (tcg) ; ACCEL=tcg pour forcer l'émulation.
ACCEL ?= $(shell [ "$$(sysctl -n kern.hv_support 2>/dev/null)" = 1 ] && echo hvf || echo tcg)
# Nombre de cœurs de la machine virtuelle (SMP=1 : un seul cœur).
SMP ?= 4

# Démarre la clé USB virtuelle dans QEMU avec un vrai firmware UEFI, dans une fenêtre.
qemu: image
	@test -x $(QEMU) || { echo "QEMU absent : lancez 'make qemu-deps'."; exit 1; }
	$(QEMU) -machine q35 -accel $(ACCEL) -smp $(SMP) -m 256 -net none -display cocoa \
		-drive if=pflash,format=raw,readonly=on,file=$(OVMF) \
		-drive format=raw,file=$(IMAGE),snapshot=on

# Test automatique dans QEMU (sans fenêtre) : captures dans build/qemu/.
qemu-test: image
	ACCEL=$(ACCEL) SMP=$(SMP) ./tools/qemu-test.sh

# Mode système (le jeu pilote la machine) dans QEMU : jeu au clavier PS/2, extinction, écran d'erreur
# (avec BOOTX64-panne.efi, qui provoque une exception exprès). Captures dans build/qemu-systeme/.
qemu-test-systeme: $(EFI) $(BUILD)/BOOTX64-panne.efi
	ACCEL=$(ACCEL) SMP=$(SMP) ./tools/qemu-test-systeme.sh

$(BUILD)/BOOTX64-panne.efi: $(GAME_SRCS) | $(BUILD) $(NASM)
	$(NASM) -f bin -I src/ -DTEST_PANNE -o $@ src/uefi/image.asm

# Le jeu : image PE32+ construite par NASM en sortie brute.
$(EFI): $(GAME_SRCS) | $(BUILD) $(NASM)
	$(NASM) -f bin -I src/ -o $@ src/uefi/image.asm
	/usr/bin/python3 -I tools/check-pic.py $@ || { rm -f $@; exit 1; }

# Arborescence de la partition EFI, telle qu'elle doit être sur la clé USB.
$(ESP)/EFI/BOOT/BOOTX64.EFI: $(EFI)
	mkdir -p $(dir $@)
	cp $< $@

# Banc d'essai macOS (imitation de l'UEFI).
$(BUILD)/host.o: host/host.asm src/inc/efi.inc | $(BUILD) $(NASM)
	$(NASM) -f macho64 -I src/ -o $@ host/host.asm

$(HOST): $(BUILD)/host.o
	clang -arch x86_64 -o $@ $< -framework AppKit -framework QuartzCore -framework CoreGraphics -lobjc

run: all
	./$(HOST) $(EFI)

# Profil : où le jeu passe son temps sur le banc d'essai, par fonction (outil sample de macOS).
profile: all
	/usr/bin/python3 -I tools/profile-host.py

# Image disque brute (MBR + partition FAT32) contenant EFI/BOOT/BOOTX64.EFI.
image: $(ESP)/EFI/BOOT/BOOTX64.EFI
	rm -f $(IMAGE) $(BUILD)/voxelasm.cdr
	hdiutil create -quiet -srcfolder $(ESP) -volname VOXELASM -fs "MS-DOS FAT32" \
		-layout MBRSPUD -size 64m -format UDTO $(BUILD)/voxelasm
	mv $(BUILD)/voxelasm.cdr $(IMAGE)
	@echo "Image prête : $(IMAGE)"

$(BUILD):
	mkdir -p $@

$(NASM):
	@echo "NASM absent : lancez 'make deps'." && exit 1

clean:
	rm -rf $(BUILD)
