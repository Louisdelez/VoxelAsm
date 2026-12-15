# VoxelAsm

Jeu voxel original (monde en cubes, minage, construction), écrit en assembleur x86-64 pour macOS.

## Isolation du projet (règle absolue)

- Ce projet est **totalement indépendant**. Il n'a aucun lien avec les autres dossiers du disque Dev
  (EpicubeCraft, EpicubeHub, EpicubeSons, atelier-epicube, etc.) ni avec aucun autre projet de cette machine.
- Ne jamais lire, copier, référencer ou importer quoi que ce soit en dehors de ce dossier.
- Tout ce dont le projet a besoin (sources, ressources, scripts, outils, sorties de build) vit dans ce dossier.
- Dépendances externes autorisées :
  - la chaîne d'outils système de macOS (Xcode : `clang`, `as`, `ld`) et les frameworks système
    (libSystem, Cocoa/AppKit, QuartzCore, Metal) ;
  - les composants Vulkan listés ci-dessous, téléchargés **dans** `third_party/` par `tools/fetch-deps.sh`.
- Aucun gestionnaire de paquets global (pas de `brew install`, `pip install`, `npm -g`…), aucun SDK installé
  dans le système (pas de SDK LunarG dans `/usr/local`, pas de variable d'environnement globale).
  Si un outil supplémentaire devient nécessaire, il est placé dans `tools/` ou `third_party/` à l'intérieur du projet.

## Jeu original

On fait un jeu du genre voxel, pas une copie : nom, textures, sons, blocs et interface sont créés pour ce projet.
Aucun asset ni nom repris d'un jeu existant.

## Cible technique

- Machine : macOS 26, processeur Intel (`x86_64`).
- Assembleur : assembleur intégré de clang, syntaxe Intel (`.intel_syntax noprefix`), fichiers `.s`.
- Format binaire : Mach-O 64 bits, lié avec `ld` via `clang` contre libSystem.
- Convention d'appel : System V AMD64 (args : rdi, rsi, rdx, rcx, r8, r9 ; pile alignée sur 16 octets avant `call`).
- Symboles C sur macOS : préfixe `_` (ex. `_main`, `_write`).

## Rendu : Vulkan via MoltenVK

macOS n'a pas de pilote Vulkan natif. Vulkan passe par MoltenVK (couche Khronos qui traduit Vulkan vers Metal).

- MoltenVK v1.4.2 (`MoltenVK-macos.tar`) → `third_party/moltenvk/` : `libMoltenVK.dylib` + en-têtes Vulkan.
  Le jeu se lie **directement** à `libMoltenVK.dylib` (pas de loader Vulkan, pas de fichier ICD système).
  La dylib est cherchée via un `rpath` relatif à l'exécutable, jamais dans un dossier système.
- glslang 16.7.0 (`glslang-…-macos-universal-release.tar.gz`) → `third_party/glslang/` : compile les shaders
  GLSL (`shaders/*.vert`, `*.frag`) en SPIR-V (`build/*.spv`). Seul code non assembleur du projet : les shaders.
- Fenêtre : AppKit (`NSApplication`, `NSWindow`) appelé depuis l'assembleur via `_objc_msgSend` ;
  surface Vulkan créée sur un `CAMetalLayer` (`VK_EXT_metal_surface`).
- Les en-têtes C servent seulement de référence pour les constantes et la disposition des structures ;
  ces valeurs sont recopiées à la main dans les fichiers `.s`.
- `third_party/` est ignoré par git : on le recrée avec `tools/fetch-deps.sh`, qui vérifie les SHA-256.

## Arborescence

- `src/` — sources assembleur (`.s`)
- `assets/` — ressources originales du jeu (textures, sons)
- `docs/` — notes de conception
- `shaders/` — shaders GLSL, compilés en SPIR-V
- `tools/` — scripts et outils locaux au projet (`fetch-deps.sh`)
- `third_party/` — MoltenVK et glslang téléchargés (ignoré par git)
- `build/` — sorties de compilation (ignoré par git)

## Commandes

- `make deps` (ou `tools/fetch-deps.sh`) — télécharge MoltenVK et glslang dans `third_party/` (une seule fois)
- `make` — compile dans `build/voxelasm`
- `make run` — compile et lance
- `make clean` — supprime `build/`
