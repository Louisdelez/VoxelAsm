# VoxelAsm — feuille de route

Jeu voxel original en assembleur x86-64 (macOS Intel), rendu Vulkan via MoltenVK.
Chaque phase se termine par un programme qui se lance et montre quelque chose de nouveau.

Légende : ✅ fait · 🚧 en cours · ⬜ à faire

## Fondations

### Phase 0 — Chaîne d'outils ✅
- Assemblage et liaison Mach-O x86-64 avec clang, Makefile.
- MoltenVK 1.4.2 et glslang 16.7.0 dans `third_party/`, vérifiés par SHA-256.

### Phase 1 — Fenêtre et Vulkan ✅
- Fenêtre AppKit appelée depuis l'assembleur (`objc_msgSend`), boucle d'événements manuelle.
- `CAMetalLayer` dans la vue, surface Vulkan (`VK_EXT_metal_surface`).
- Instance, GPU, file d'attente, device, swapchain, render pass, framebuffers.
- Boucle d'images : acquisition, enregistrement des commandes, soumission, présentation.
- Résultat : une fenêtre qui affiche une couleur animée ; Échap ou fermeture quitte proprement.

### Phase 2 — Premier triangle 🚧
- Shaders GLSL → SPIR-V (`shaders/`), chargement des `.spv` depuis l'assembleur.
- Pipeline graphique, layout, viewport/scissor dynamiques.
- Tampon de sommets en mémoire GPU (choix du type de mémoire, `vkMapMemory`).

### Phase 3 — Mathématiques et caméra ⬜
- Bibliothèque vecteurs/matrices 4×4 en SSE (`src/math.s`) : multiplication, perspective, look-at.
- Temps réel (`mach_absolute_time`) et delta par image.
- Push constants (matrice vue-projection), cube 3D qui tourne.
- Tampon de profondeur (image de profondeur, format D32).

### Phase 4 — Entrées et caméra libre ⬜
- Clavier (ZQSD/WASD, espace, maj) et souris relative (curseur capturé).
- Caméra à la première personne en vol libre.
- Redimensionnement de la fenêtre et recréation de la swapchain, Retina.

## Monde voxel

### Phase 5 — Chunks et maillage ⬜
- Chunk de 16×16×16 blocs (1 octet par bloc), stockage des chunks dans une table.
- Génération du maillage : seules les faces visibles (voisin vide) sont émises.
- Sommets compacts (position + normale + id de bloc dans 8 octets).
- Allocateur simple de mémoire GPU (gros blocs sous-alloués).

### Phase 6 — Textures originales ⬜
- Atlas de textures généré **procéduralement** en assembleur au démarrage (herbe, terre, pierre,
  sable, bois, feuilles, eau…) : aucune image externe à dessiner, style propre au jeu.
- Image Vulkan, transfert via tampon intermédiaire, sampler en filtrage « nearest ».

### Phase 7 — Génération de terrain ⬜
- Bruit de Perlin/simplex 2D et 3D en assembleur (SSE), graine aléatoire.
- Relief (collines, plaines, montagnes), couches terre/pierre, plages, niveau de l'eau.
- Grottes (bruit 3D), arbres, minerais.
- Biomes simples (température/humidité).

### Phase 8 — Monde infini ⬜
- Chargement/déchargement des chunks autour du joueur, distance de rendu réglable.
- File de génération et de maillage étalée sur plusieurs images (pas de saccades).
- Élimination hors du champ de vision (frustum culling) par chunk.
- Option : génération sur un fil séparé (`pthread`).

## Gameplay

### Phase 9 — Physique du joueur ⬜
- Boîte de collision, gravité, saut, collisions bloc par bloc axe par axe.
- Modes marche / vol.

### Phase 10 — Interaction avec les blocs ⬜
- Lancer de rayon DDA pour viser un bloc, contour du bloc visé.
- Casser et poser des blocs, remaillage du chunk (et des voisins en bordure).
- Réticule et barre d'objets (interface 2D dessinée par un second pipeline).

### Phase 11 — Lumière et ambiance ⬜
- Occlusion ambiante par sommet, lumière du ciel propagée, torches.
- Brouillard de distance, cycle jour/nuit, ciel en dégradé.
- Eau et blocs transparents (passe de rendu triée).

### Phase 12 — Sauvegarde ⬜
- Enregistrement des chunks modifiés dans `saves/` (format binaire propre au jeu, compression RLE).
- Chargement au démarrage, position du joueur.

### Phase 13 — Finitions ⬜
- Sons générés en assembleur (synthèse simple) via AudioToolbox/CoreAudio.
- Menu, réglages, affichage des FPS et coordonnées (police bitmap originale).
- Paquet `.app` macOS.

## Organisation du code

| Fichier | Rôle |
|---|---|
| `src/main.s` | Point d'entrée, boucle principale |
| `src/window.s` | Fenêtre AppKit, événements, `CAMetalLayer` |
| `src/vulkan.s` | Initialisation Vulkan, swapchain, rendu d'une image |
| `src/util.s` | Erreurs fatales, journal |
| `src/vk.inc` | Constantes Vulkan recopiées de la spécification |
| `src/math.s` | (phase 3) vecteurs, matrices |
| `src/world.s`, `src/mesh.s`, `src/noise.s` | (phases 5–7) monde, maillage, bruit |

Conventions : System V AMD64, pile alignée sur 16 octets avant chaque `call`, état global dans `__DATA`,
une fonction = un bloc commenté ; les structures Vulkan sont décrites avec leurs décalages en commentaire.
