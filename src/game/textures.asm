; textures.asm — textures des blocs, générées au démarrage (aucun fichier d'image).
;
;   eax = tex_init()        alloue et dessine les TEX_COUNT textures ; 1 = réussi, 0 = mémoire insuffisante
;   rax = tex_address(ecx = numéro de texture)   adresse de ses 16 × 16 pixels (0x00RRGGBB, ligne par ligne)
;
; Chaque texture suit une « recette » : deux couleurs, un motif et une quantité de grain. Pour chaque
; pixel, un hachage de (texture, x, y) donne des nombres pseudo-aléatoires mais toujours les mêmes ;
; le motif choisit la couleur et une luminosité, puis le grain assombrit un peu chaque pixel.
; Les motifs se raccordent d'un bord à l'autre (les textures se répètent sans couture).

%define TEX_SIZE        16              ; pixels de côté
%define TEX_SHIFT       10              ; octets par texture = 1 << TEX_SHIFT (16 × 16 × 4)

; Textures
%define TEX_GRASS_TOP   0
%define TEX_GRASS_SIDE  1
%define TEX_DIRT        2
%define TEX_STONE       3
%define TEX_SAND        4
%define TEX_LOG_SIDE    5
%define TEX_LOG_TOP     6
%define TEX_LEAVES      7
%define TEX_PLANKS      8
%define TEX_COBBLE      9
%define TEX_BRICK       10
%define TEX_WATER       11
%define TEX_SNOW        12
%define TEX_SNOW_SIDE   13
%define TEX_GRAVEL      14
%define TEX_COAL        15
%define TEX_IRON        16
%define TEX_CRYSTAL     17
%define TEX_TORCH       18
%define TEX_COUNT       19
%define TORCH_BACK      0x1A2230        ; fond de la texture de torche (= PANEL de game.asm : fond des cases)

; Recette (16 octets)
%define R_COLOR_A       0               ; u32 couleur principale
%define R_COLOR_B       4               ; u32 couleur secondaire
%define R_PATTERN       8               ; u8 motif
%define R_GRAIN         9               ; u8 grain : assombrissement maximal par pixel (sur 256)
%define R_PARAM         10              ; u8 réglage du motif
%define R_PARAM2        11              ; u8 second réglage

; Motifs
%define P_PLAIN         0               ; couleur A
%define P_SPECKLE       1               ; A, taches B (proportion R_PARAM / 256)
%define P_GRASS_SIDE    2               ; A (terre), bord supérieur B (herbe) de hauteur irrégulière
%define P_BARK          3               ; A en bandes verticales (écorce)
%define P_RINGS         4               ; cernes carrés de A, pourtour B (écorce)
%define P_PLANKS        5               ; A en planches horizontales décalées
%define P_CELLS         6               ; pierres A de largeur R_PARAM, joints B, teinte par pierre (R_PARAM2)
%define P_WAVES         7               ; A, reflets B en tirets
%define P_BLOTCH        8               ; A par plaques irrégulières de 4 pixels, taches B
%define P_ORE           9               ; pierre (A) en plaques, amas de minerai B (densité R_PARAM / 256)
%define P_TORCH         10              ; bâton A (colonnes 7 et 8, lignes 9 à 15), flamme B (lignes 6 à 8), fond

%ifdef PART_CODE

tex_init:
        push    rbx
        push    rsi
        push    rdi
        push    r12
        push    r13
        push    r14
        push    r15
        sub     rsp, 32
        mov     ecx, TEX_COUNT << TEX_SHIFT
        call    platform_alloc
        test    rax, rax
        jz      .return
        mov     [tex_data], rax
        mov     rbx, rax                        ; pixel écrit
        xor     r12d, r12d                      ; texture
.texture:
        lea     r15, [tex_recipes]
        mov     eax, r12d
        shl     eax, 4
        add     r15, rax                        ; recette
        xor     r13d, r13d                      ; y
.row:
        xor     r14d, r14d                      ; x
.pixel:
        mov     ecx, r12d
        mov     edx, r14d
        mov     r8d, r13d
        call    tex_hash
        mov     esi, eax                        ; hasard de ce pixel
        call    tex_pattern                     ; ecx = couleur, edx = luminosité
        mov     eax, esi
        shr     eax, 24
        movzx   r8d, byte [r15 + R_GRAIN]
        imul    eax, r8d
        shr     eax, 8                          ; assombrissement 0 … grain
        mov     r8d, 256
        sub     r8d, eax
        imul    edx, r8d
        shr     edx, 8
        call    color_scale
        mov     [rbx], eax
        add     rbx, 4
        inc     r14d
        cmp     r14d, TEX_SIZE
        jb      .pixel
        inc     r13d
        cmp     r13d, TEX_SIZE
        jb      .row
        inc     r12d
        cmp     r12d, TEX_COUNT
        jb      .texture
        mov     eax, 1
.return:
        add     rsp, 32
        pop     r15
        pop     r14
        pop     r13
        pop     r12
        pop     rdi
        pop     rsi
        pop     rbx
        ret

tex_address:
        shl     ecx, TEX_SHIFT
        mov     rax, [tex_data]
        add     rax, rcx
        ret

; eax = tex_hash(ecx = texture, edx = x, r8d = y) : mélange des bits (n'utilise que eax, ecx, edx, r8).
tex_hash:
        imul    eax, edx, 0x8DA6B343
        imul    r8d, r8d, 0xD8163841
        add     eax, r8d
        imul    ecx, ecx, 0xCB1AB31F
        add     eax, ecx
        mov     ecx, eax
        shr     ecx, 13
        xor     eax, ecx
        imul    eax, eax, 0x5BD1E995
        mov     ecx, eax
        shr     ecx, 15
        xor     eax, ecx
        ret

; tex_pattern : r12d = texture, r13d = y, r14d = x, esi = hasard du pixel, r15 = recette
;               → ecx = couleur, edx = luminosité (256 = normale)
tex_pattern:
        mov     ecx, [r15 + R_COLOR_A]
        mov     edx, 256
        movzx   eax, byte [r15 + R_PATTERN]
        cmp     eax, P_SPECKLE
        je      .speckle
        cmp     eax, P_GRASS_SIDE
        je      .grass_side
        cmp     eax, P_BARK
        je      .bark
        cmp     eax, P_RINGS
        je      .rings
        cmp     eax, P_PLANKS
        je      .planks
        cmp     eax, P_CELLS
        je      .cells
        cmp     eax, P_WAVES
        je      .waves
        cmp     eax, P_BLOTCH
        je      .blotch
        cmp     eax, P_ORE
        je      .ore
        cmp     eax, P_TORCH
        je      .torch
        ret                                     ; P_PLAIN

.torch:
        mov     ecx, TORCH_BACK
        cmp     r14d, 7
        jb      .torch_done
        cmp     r14d, 8
        ja      .torch_done
        cmp     r13d, 6
        jb      .torch_done
        mov     ecx, 0xFFF6C0                   ; pointe de la flamme
        je      .torch_done
        mov     ecx, [r15 + R_COLOR_B]
        cmp     r13d, 8
        jbe     .torch_done
        mov     ecx, [r15 + R_COLOR_A]
        cmp     r14d, 8
        jne     .torch_done
        mov     edx, 190                        ; côté ombré du bâton
.torch_done:
        ret

.speckle:
        mov     eax, esi
        cmp     al, [r15 + R_PARAM]
        jae     .return
        mov     ecx, [r15 + R_COLOR_B]
.return:
        ret

.grass_side:                                    ; herbe sur 2 à 5 pixels selon la colonne, bord effiloché
        mov     ecx, r12d
        mov     edx, r14d
        mov     r8d, 99
        call    tex_hash
        and     eax, 3
        add     eax, 2                          ; hauteur de l'herbe dans cette colonne
        mov     ecx, [r15 + R_COLOR_A]
        mov     edx, 256
        cmp     r13d, eax
        jb      .grass
        ja      .soil
        test    esi, 0x100                      ; sur la limite : un pixel sur deux
        jnz     .grass
.soil:
        mov     eax, esi
        cmp     al, [r15 + R_PARAM]
        jae     .return
        mov     edx, 190                        ; cailloux plus sombres
        ret
.grass:
        mov     ecx, [r15 + R_COLOR_B]
        ret

.bark:                                          ; teinte par colonne, sillon toutes les 4 colonnes
        mov     ecx, r12d
        mov     edx, r14d
        mov     r8d, 77
        call    tex_hash
        and     eax, 63
        mov     edx, 256
        sub     edx, eax
        mov     ecx, [r15 + R_COLOR_A]
        test    r14d, 3
        jnz     .return
        sub     edx, 60
        ret

.rings:                                         ; d = distance « carrée » au centre, 0 … 7
        lea     eax, [r14 + r14 - 15]
        mov     edx, eax
        neg     eax
        cmovl   eax, edx                        ; |2x − 15|
        lea     r8d, [r13 + r13 - 15]
        mov     edx, r8d
        neg     r8d
        cmovl   r8d, edx                        ; |2y − 15|
        cmp     eax, r8d
        cmovl   eax, r8d
        shr     eax, 1
        mov     ecx, [r15 + R_COLOR_A]
        mov     edx, 256
        cmp     eax, 7
        jb      .ring
        mov     ecx, [r15 + R_COLOR_B]          ; pourtour : écorce
        ret
.ring:
        test    eax, 1
        jnz     .return
        mov     edx, 212                        ; un cerne sur deux plus sombre
        ret

.planks:                                        ; 4 planches de 4 pixels, joint en bas de chacune
        mov     eax, r13d
        and     eax, 3
        cmp     eax, 3
        je      .plank_gap
        mov     eax, r13d
        shr     eax, 2                          ; planche
        imul    r8d, eax, 7
        add     r8d, 3
        and     r8d, 15                         ; bout de planche décalé d'une rangée à l'autre
        cmp     r14d, r8d
        je      .plank_gap
        mov     ecx, r12d
        mov     edx, eax
        mov     r8d, 55
        call    tex_hash
        and     eax, 31
        mov     edx, 256
        sub     edx, eax                        ; teinte propre à la planche
        mov     ecx, [r15 + R_COLOR_A]
        mov     eax, esi
        cmp     al, [r15 + R_PARAM]
        jae     .return
        sub     edx, 24                         ; fil du bois
        ret
.plank_gap:
        mov     ecx, [r15 + R_COLOR_A]
        mov     edx, 165
        ret

.cells:                                         ; rangées de 4 pixels, décalées d'une demi-pierre
        movzx   r9d, byte [r15 + R_PARAM]       ; largeur (puissance de 2)
        mov     r10d, r13d
        shr     r10d, 2                         ; rangée
        mov     edx, r14d
        test    r10d, 1
        jz      .cell_x
        mov     eax, r9d
        shr     eax, 1
        add     edx, eax
.cell_x:
        and     edx, TEX_SIZE - 1
        lea     r8d, [r9 - 1]
        mov     eax, edx
        and     eax, r8d
        cmp     eax, r8d
        je      .mortar                         ; dernière colonne de la pierre
        mov     eax, r13d
        and     eax, 3
        cmp     eax, 3
        je      .mortar                         ; dernière ligne de la rangée
        not     r8d
        and     edx, r8d                        ; début de la pierre : l'identifie
        mov     ecx, r12d
        lea     r8d, [r10 + 200]
        call    tex_hash
        movzx   ecx, byte [r15 + R_PARAM2]
        and     eax, ecx
        mov     edx, 256
        sub     edx, eax
        mov     ecx, [r15 + R_COLOR_A]
        ret
.mortar:
        mov     ecx, [r15 + R_COLOR_B]
        mov     edx, 256
        ret

.waves:                                         ; tirets clairs en diagonale, une ligne sur deux
        test    r13d, 1
        jnz     .return
        mov     eax, r13d
        shr     eax, 1
        lea     eax, [rax + rax*2]
        add     eax, r14d
        and     eax, 7
        cmp     eax, 2
        jae     .return
        mov     ecx, [r15 + R_COLOR_B]
        ret

.blotch:                                        ; plaques de 4 × 4 aux bords irréguliers
        mov     edx, r14d
        mov     eax, esi
        shr     eax, 8
        and     eax, 1
        add     edx, eax
        shr     edx, 2
        and     edx, 3
        mov     r8d, r13d
        mov     eax, esi
        shr     eax, 9
        and     eax, 1
        add     r8d, eax
        shr     r8d, 2
        and     r8d, 3
        mov     ecx, r12d
        call    tex_hash
        and     eax, 47
        mov     edx, 256
        sub     edx, eax
        mov     ecx, [r15 + R_COLOR_A]
        mov     eax, esi
        cmp     al, [r15 + R_PARAM]
        jae     .return
        mov     ecx, [r15 + R_COLOR_B]
        ret

.ore:                                           ; amas sur une grille de 2 × 2 décalée d'une ligne à l'autre
        mov     edx, r14d
        mov     eax, r13d
        shr     eax, 1
        and     eax, 1
        add     edx, eax
        shr     edx, 1
        and     edx, 7
        mov     r8d, r13d
        shr     r8d, 1
        add     r8d, 300
        mov     ecx, r12d
        call    tex_hash
        mov     ecx, [r15 + R_COLOR_A]
        mov     edx, 236                        ; pierre un peu plus sombre autour du minerai
        cmp     al, [r15 + R_PARAM]
        jae     .stone
        mov     ecx, [r15 + R_COLOR_B]
        mov     eax, esi
        shr     eax, 16
        and     eax, 63
        mov     edx, 256
        sub     edx, eax                        ; reflets variés dans l'amas
        ret
.stone:
        mov     eax, esi
        shr     eax, 8
        and     eax, 31
        sub     edx, eax
        ret

%endif

%ifdef PART_DATA
        align   16
; RECIPE couleur A, couleur B, motif, grain, réglage, second réglage
%macro RECIPE 6
        dd      %1, %2
        db      %3, %4, %5, %6
        dd      0
%endmacro
tex_recipes:
        RECIPE  0x62AB47, 0x52973B, P_SPECKLE,    44, 70, 0     ; herbe (dessus)
        RECIPE  0x8C613D, 0x62AB47, P_GRASS_SIDE, 44, 40, 0     ; herbe (côté)
        RECIPE  0x8C613D, 0x6E4A2D, P_SPECKLE,    44, 45, 0     ; terre
        RECIPE  0x8E9298, 0x6C7076, P_BLOTCH,     30, 26, 0     ; pierre
        RECIPE  0xDDCC90, 0xC6B275, P_SPECKLE,    26, 50, 0     ; sable
        RECIPE  0x6E4C30, 0,        P_BARK,       30, 0,  0     ; tronc (côté)
        RECIPE  0xB78F5B, 0x6E4C30, P_RINGS,      20, 0,  0     ; tronc (coupe)
        RECIPE  0x438F35, 0x2C6A25, P_SPECKLE,    64, 90, 0     ; feuillage
        RECIPE  0xB88A50, 0,        P_PLANKS,     22, 40, 0     ; planches
        RECIPE  0x91959B, 0x55595F, P_CELLS,      30, 4,  63    ; pavés
        RECIPE  0xA9523E, 0xC9C1B5, P_CELLS,      24, 8,  31    ; briques
        RECIPE  0x3071C6, 0x5C97DF, P_WAVES,      16, 0,  0     ; eau
        RECIPE  0xF1F5FA, 0xD9E3EE, P_SPECKLE,    18, 70, 0     ; neige (dessus)
        RECIPE  0x8C613D, 0xF1F5FA, P_GRASS_SIDE, 44, 40, 0     ; neige (côté)
        RECIPE  0x8D8782, 0x5E5853, P_BLOTCH,     70, 90, 0     ; gravier
        RECIPE  0x8E9298, 0x2B2B30, P_ORE,        30, 70, 0     ; minerai sombre (charbon)
        RECIPE  0x8E9298, 0xD09A6C, P_ORE,        30, 60, 0     ; minerai de fer
        RECIPE  0x8E9298, 0x5FD6EC, P_ORE,        24, 50, 0     ; cristal
        RECIPE  0x7A5432, 0xFFB43C, P_TORCH,      0,  0,  0     ; torche
tex_data:               dq 0
%endif
