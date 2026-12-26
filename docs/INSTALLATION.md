# Installer VoxelAsm sur un disque (SSD, disque dur)

La clé USB (voir [DEMARRAGE.md](DEMARRAGE.md)) suffit pour jouer. Pour que la machine démarre sans clé, VoxelAsm
s'installe **depuis le monde**, sur un disque interne ou externe : **disque entier** (tout ce qu'il contient est
effacé) ou **à côté d'un autre système** (double démarrage). Le monde de la clé (habitants, coffres, documents)
vient avec, chiffré comme sur la clé.

> **Prudence.** Faire une sauvegarde de l'ordinateur avant d'installer. « Disque entier » efface vraiment tout
> le disque choisi. « À côté » ne fait qu'ajouter : un dossier dans la partition EFI de l'autre système, une
> partition pour le monde dans la place libre du disque, une entrée de démarrage.

## 1. Préparer le firmware

- **Mode UEFI** : VoxelAsm ne démarre pas en mode « Legacy » / BIOS / CSM. Sur les PC récents, c'est le réglage
  par défaut.
- **Secure Boot** : VoxelAsm n'est pas signé, le firmware le refuse tant que Secure Boot est actif. Le désactiver
  dans les réglages du firmware (touche F2, Suppr ou F10 au démarrage, selon le fabricant ; onglet *Security*
  ou *Boot*). Windows et la plupart des Linux démarrent aussi sans Secure Boot, mais BitLocker peut alors
  demander sa clé de récupération : la noter avant (ou suspendre BitLocker le temps du changement).
  Pour garder Secure Boot, il faudrait signer `BOOTX64.EFI` avec sa propre clé et l'inscrire dans le firmware
  (outil `sbsign` de Linux, par exemple), ce que ce guide ne couvre pas.
- **Fast Boot** : s'il est actif, le firmware peut ne pas lister les clés USB ni les nouvelles entrées. Le
  désactiver si VoxelAsm n'apparaît pas dans le menu de démarrage.

### Mac Intel avec puce T2 (2018–2020)

Une fois pour toutes : démarrer en mode récupération (**Cmd+R** à l'allumage), menu **Utilitaires ›
Utilitaire Sécurité au démarrage**, puis :

- **Démarrage sécurisé** : **Aucune sécurité** (« sécurité moyenne » n'accepte que les systèmes signés par
  Apple ou Microsoft) ;
- **Démarrage externe** : **Autoriser le démarrage à partir de supports externes ou amovibles** (clé USB,
  disque externe).

Les Mac Intel plus anciens (sans T2) n'ont rien à régler. Les Mac Apple Silicon ne peuvent pas le démarrer.

## 2. Installer depuis le monde

1. Démarrer sur la clé, entrer dans le monde (le gardien du monde, s'il y a des habitants).
2. **Échap** (pause), puis **I : installer**. La liste montre les disques de la machine, leur taille et ce
   qu'ils contiennent ; le disque de la clé et celui du monde ouvert ne peuvent pas être choisis.
3. Choisir le disque (flèches, Entrée), puis :
   - **1 : disque entier** — une table GPT neuve : partition EFI de 1 Gio (FAT32 ; un
     huitième du disque s'il fait moins de 8 Gio), le reste pour le monde ;
   - **2 : à côté de l'autre système** — le disque doit avoir une table GPT et une partition EFI (c'est le cas de
     tout système installé en mode UEFI). Le monde prend la plus grande place libre du disque (64 Mio au moins) :
     pour lui en faire, réduire d'abord une partition de l'autre système avec ses propres outils (Gestion des
     disques de Windows, GParted, Utilitaire de disque). Une installation précédente est remplacée. La partition
     EFI de l'autre système garde sa taille (souvent 100 à 500 Mo) : la place pour les logiciels et les mises à
     jour y est plus petite.
4. Confirmer (**O**). L'installation écrit la table des partitions, prépare le volume EFI (disque entier),
   copie le chargeur dans `\EFI\VOXELASM\BOOTX64.EFI` (et `\EFI\BOOT\BOOTX64.EFI` pour un disque entier), le
   système dans `\VOXELASM\A\`, les options de la clé (sans celles des essais), puis le monde (qui
   s'agrandit à toute la place prévue pour lui ; celui de la clé reste tel quel), et ajoute une
   entrée « VoxelAsm » **en tête** de l'ordre de démarrage du firmware.
5. Retirer la clé et redémarrer.

Le système habituel reste dans le menu de démarrage du firmware (F12, F11, F8 ou Échap selon le fabricant). Pour
qu'il redevienne celui par défaut : `sudo efibootmgr --bootorder XXXX,YYYY` sous Linux, `bcdedit /set
{fwbootmgr} displayorder {bootmgr} /addfirst` sous Windows (en administrateur), ou les réglages du firmware.

**Mac Intel.** Le gestionnaire de démarrage du Mac (touche **Option ⌥** à l'allumage) montre les volumes qui ont
un `EFI/BOOT/BOOTX64.EFI` : le plus simple est d'installer sur un disque entier (un disque externe, par exemple),
qui apparaît alors comme « EFI Boot ».

## 3. Mises à jour

Le système est rangé en deux **emplacements**, `\VOXELASM\A\` et `\VOXELASM\B\` (noyau, moteur du monde,
programmes, racines de confiance) ; `\VOXELASM\ETAT.TXT` dit lequel est actif. Une mise à jour (l'antenne :
manifeste signé) s'écrit dans l'autre, la **relève**, sans toucher à celui qui tourne. Au démarrage suivant, le
chargeur l'essaie ; elle devient l'active quand le monde a tourné 5 secondes. Si elle ne démarre pas (noyau
illisible, moteur du monde abîmé, panne pendant l'essai, ou rien au bout de 3 minutes), la machine redémarre
sur la version d'avant, après deux essais au plus, et le monde le dit.

## 4. Désinstaller

- Supprimer `\EFI\VOXELASM\` et `\VOXELASM\` de la partition EFI, et la partition du monde (type
  `87febcf9-4b6e-4ad0-acbe-800c2a7d7970`, nommée « Monde VoxelAsm ») avec les outils de l'autre système.
- Linux : `sudo efibootmgr` pour trouver le numéro de l'entrée, puis `sudo efibootmgr --delete-bootnum
  --bootnum XXXX`.
- Windows : `bcdedit /enum firmware` pour retrouver l'identifiant, puis `bcdedit /delete {identifiant}`.
- Réactiver Secure Boot si on l'avait désactivé.

## Notes

- Claviers et souris USB (xHCI) ou PS/2 ; disques NVMe, SATA (AHCI) et USB. Sur les Mac avec puce T2, le clavier
  et le pavé intégrés passent par cette puce et ne sont pas vus : il faut un clavier USB.
- La version 1 (le jeu en assembleur, `make v1`) s'installait à la main : son guide est dans l'historique du
  dépôt (étiquette `v1-assembleur`).
