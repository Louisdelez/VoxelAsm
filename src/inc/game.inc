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
%define KEY_COUNT           16

; INPUT : état du clavier, rempli par la plateforme à chaque image.
%define IN_DOWN         0               ; u8[KEY_COUNT] 1 = touche tenue
%define IN_PRESSED      KEY_COUNT       ; u8[KEY_COUNT] 1 = enfoncée pendant cette image
%define IN_SIZE         (2 * KEY_COUNT)

; FRAME : informations de temps, remplies par la plateforme à chaque image.
%define FR_TIME_US      0               ; u64 temps écoulé depuis le démarrage (µs)
%define FR_DT_US        8               ; u32 durée de l'image précédente (µs, bornée à 100 ms)
%define FR_FPS          12              ; u32 images par seconde (mesure sur la dernière seconde)
%define FR_SIZE         16

%endif
