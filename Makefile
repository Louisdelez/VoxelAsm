# VoxelAsm — build entièrement local au projet.
# Outils : NASM compilé dans tools/nasm (make deps) + outils fournis par macOS (clang, hdiutil).

NASM      := tools/nasm/bin/nasm
BUILD     := build
EFI       := $(BUILD)/BOOTX64.EFI
ESP       := $(BUILD)/esp
HOST      := $(BUILD)/uefi-host
IMAGE     := $(BUILD)/voxelasm.img

GAME_SRCS := $(shell find src -name '*.asm' -o -name '*.inc')

.PHONY: all run image clean deps

all: $(EFI) $(ESP)/EFI/BOOT/BOOTX64.EFI $(HOST)

deps:
	./tools/fetch-deps.sh

# Le jeu : image PE32+ construite par NASM en sortie brute.
$(EFI): $(GAME_SRCS) | $(BUILD) $(NASM)
	$(NASM) -f bin -I src/ -o $@ src/uefi/image.asm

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
