; game.inc — structures partagées entre la plateforme (UEFI) et le cœur du jeu.

%ifndef GAME_INC
%define GAME_INC

; Résolution interne du rendu ; la plateforme l'agrandit d'un facteur entier pour remplir l'écran.
%define VIEW_W          640
%define VIEW_H          360

; Surface : zone de pixels 32 bits où l'on dessine (toujours BGRX pour la vue interne).
%define SURF_BASE       0       ; u64 adresse du premier pixel
%define SURF_WIDTH      8       ; u32 largeur en pixels
%define SURF_HEIGHT     12      ; u32 hauteur en pixels
%define SURF_PITCH      16      ; u32 pixels par ligne (≥ largeur)
%define SURF_FORMAT     20      ; u32 PIXEL_BGRX ou PIXEL_RGBX (voir efi.inc)
%define SURF_SIZE       24

; Touches du jeu (indices dans INPUT). Lettres : QWERTY et AZERTY (W/Z, A/Q).
%define KEY_UP              0   ; flèche haut
%define KEY_DOWN            1   ; flèche bas
%define KEY_LEFT            2   ; flèche gauche
%define KEY_RIGHT           3   ; flèche droite
%define KEY_FORWARD         4   ; W ou Z
%define KEY_BACK            5   ; S
%define KEY_STRAFE_LEFT     6   ; A ou Q
%define KEY_STRAFE_RIGHT    7   ; D
%define KEY_SPACE           8
%define KEY_ESC             9
%define KEY_F3              10
%define KEY_ENTER           11
%define KEY_DESCEND         12  ; C
%define KEY_FLY             13  ; V : marche ou vol
%define KEY_COUNT           16

; INPUT : état du clavier et de la souris, rempli par la plateforme à chaque image.
%define IN_DOWN         0               ; u8[KEY_COUNT] 1 = touche tenue
%define IN_PRESSED      KEY_COUNT       ; u8[KEY_COUNT] 1 = enfoncée pendant cette image
%define IN_CHAR         (2 * KEY_COUNT) ; u16 dernier caractère tapé pendant l'image (lettres en minuscule), 0 sinon
%define IN_MOUSE        (IN_CHAR + 2)   ; u8  1 = une souris est présente
%define IN_BUTTONS      (IN_CHAR + 3)   ; u8  boutons tenus : bit 0 gauche, bit 1 droit
%define IN_CLICKS       (IN_CHAR + 4)   ; u8  boutons enfoncés pendant cette image
%define IN_MOUSE_DX     (IN_CHAR + 8)   ; i32 déplacement depuis l'image précédente, en 1/8 mm
%define IN_MOUSE_DY     (IN_CHAR + 12)  ; i32 (positif vers le bas)
%define IN_STROKES      (IN_CHAR + 16)  ; u8[KEY_COUNT] frappes reçues pendant l'image, répétitions comprises (menus)
%define IN_SIZE         (IN_STROKES + KEY_COUNT)
%if KEY_COUNT != 16
  %error "game.inc : input_poll remet IN_PRESSED et IN_STROKES à zéro par 2 × 8 octets"
%endif
%define MOUSE_LEFT      1
%define MOUSE_RIGHT     2

; FRAME : informations de temps, remplies par la plateforme à chaque image.
%define FR_TIME_US      0               ; u64 temps écoulé depuis le démarrage (µs)
%define FR_DT_US        8               ; u32 durée de l'image précédente (µs, bornée à 100 ms)
%define FR_FPS          12              ; u32 images par seconde (mesure sur la dernière seconde)
%define FR_WORK_US      16              ; u32 durée du dessin de l'image précédente (µs) : game_draw + copie à l'écran
%define FR_SIZE         24

; Ce que game_update demande à la plateforme.
%define GAME_EXIT       0               ; revenir au firmware
%define GAME_CONTINUE   1
%define GAME_SHUTDOWN   2               ; éteindre la machine
%define GAME_REBOOT     3               ; redémarrer
%define GAME_SAVE       4               ; sauvegarder (automatiquement), puis continuer

; Menus (menu.asm) ; le jeu démarre sur START_MENU (les essais construits avec -DSTART_MENU=0 démarrent en jeu).
%define MENU_NONE       0               ; on joue
%define MENU_TITLE      1
%define MENU_PAUSE      2
%define MENU_SETTINGS   3
%define MENU_CONFIRM    4               ; nouveau monde ?
%ifndef START_MENU
  %define START_MENU    MENU_TITLE
%endif
%define SENS_MIN        1               ; sensibilité de la souris (× SENS_UNIT radian par 1/8 mm)
%define SENS_MAX        10
%define SENS_DEFAULT    5

; Plusieurs cœurs : la plateforme en utilise au plus MAX_CORES (parallel_run, platform_cores).
%define MAX_CORES       16
%define HOTBAR_SLOTS    9               ; cases de la barre d'objets (interact.asm)

; Sauvegarde : game_save remplit au plus SAVE_MAX octets ; la plateforme les écrit sur le volume de démarrage.
%define SAVE_MAX        256

%endif
