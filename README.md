# VoxelAsm

Jeu voxel original écrit en assembleur x86-64 pour macOS (Intel).

Rendu avec Vulkan, via MoltenVK (Vulkan vers Metal).

```
make deps   # télécharge MoltenVK et glslang dans third_party/ (une seule fois)
make run
```

Projet autonome : tout vit dans ce dossier. Seuls la chaîne d'outils Xcode du système et les composants
téléchargés dans `third_party/` sont utilisés ; rien n'est installé dans le système.
Voir `CLAUDE.md` pour les règles du projet.

## Licence

MIT — voir [LICENSE](LICENSE). MoltenVK et glslang, téléchargés dans `third_party/`, gardent leurs propres licences.
