# VoxelAsm — build entièrement local au projet.
# Outils : chaîne Xcode du système + MoltenVK/glslang dans third_party/ (voir tools/fetch-deps.sh).

ARCH    := x86_64
CC      := clang

MVK_DIR := third_party/moltenvk/MoltenVK/MoltenVK
MVK_LIB := $(MVK_DIR)/dynamic/dylib/macOS
GLSLANG := third_party/glslang/bin/glslang

ASFLAGS := -arch $(ARCH) -c -g -Isrc
# rpath relatif à l'exécutable (build/) : la dylib est toujours prise dans le projet.
LDFLAGS := -arch $(ARCH) -L$(MVK_LIB) -lMoltenVK \
           -Wl,-rpath,@executable_path/../$(MVK_LIB) \
           -framework AppKit -framework QuartzCore -lobjc

SRC_DIR    := src
SHADER_DIR := shaders
BUILD_DIR  := build
TARGET     := $(BUILD_DIR)/voxelasm

SRCS    := $(wildcard $(SRC_DIR)/*.s)
INCS    := $(wildcard $(SRC_DIR)/*.inc)
OBJS    := $(patsubst $(SRC_DIR)/%.s,$(BUILD_DIR)/%.o,$(SRCS))
SHADERS := $(wildcard $(SHADER_DIR)/*.vert $(SHADER_DIR)/*.frag)
SPVS    := $(patsubst $(SHADER_DIR)/%,$(BUILD_DIR)/%.spv,$(SHADERS))

.PHONY: all run clean deps

all: $(TARGET) $(SPVS)

deps:
	./tools/fetch-deps.sh

$(TARGET): $(OBJS) | $(MVK_LIB)
	$(CC) $(LDFLAGS) -o $@ $(OBJS)

$(BUILD_DIR)/%.o: $(SRC_DIR)/%.s $(INCS) | $(BUILD_DIR)
	$(CC) $(ASFLAGS) -o $@ $<

$(BUILD_DIR)/%.spv: $(SHADER_DIR)/% | $(BUILD_DIR) $(GLSLANG)
	$(GLSLANG) -V $< -o $@

$(MVK_LIB) $(GLSLANG):
	@echo "Dépendances absentes : lancez 'make deps'." && exit 1

$(BUILD_DIR):
	mkdir -p $@

run: all
	./$(TARGET)

clean:
	rm -rf $(BUILD_DIR)
