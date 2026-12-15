; game.inc — structures partagées entre la plateforme (UEFI) et le cœur du jeu.

%ifndef GAME_INC
%define GAME_INC

; Surface : zone de pixels 32 bits où le jeu dessine.
%define SURF_BASE       0       ; u64 adresse du premier pixel
%define SURF_WIDTH      8       ; u32 largeur en pixels
%define SURF_HEIGHT     12      ; u32 hauteur en pixels
%define SURF_PITCH      16      ; u32 pixels par ligne (≥ largeur)
%define SURF_FORMAT     20      ; u32 PIXEL_BGRX ou PIXEL_RGBX (voir efi.inc)
%define SURF_SIZE       24

%endif
