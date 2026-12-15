; world.asm — le monde : blocs rangés en tronçons (« chunks ») de 16 × 16 × 16, terrain d'essai.
;
;   eax = world_init()                          alloue le monde (vide) ; 1 = réussi, 0 = mémoire insuffisante
;   world_build(ecx = graine)                   génère le monde à partir de la graine, puis le maille
;   eax = world_get(ecx = x, edx = y, r8d = z)  bloc à ces coordonnées (n'utilise que eax, r9, r10)
;   world_set(ecx = x, edx = y, r8d = z, r9d = bloc)
;   eax = world_top(ecx = x, edx = z)           hauteur du dessus de la colonne (y du premier bloc d'air)
;
; Le monde chargé est une région de WORLD_CX × WORLD_CY × WORLD_CZ tronçons. Hors de la région : de l'air,
; sauf sous y = 0 où le monde est plein (aucune face du dessous du monde n'est dessinée).
; Dans un tronçon, le bloc (x, y, z) est à l'octet ((y × 16) + z) × 16 + x ; les tronçons se suivent dans
; l'ordre (cy, cz, cx), comme leurs descripteurs (voir mesh.asm).
;
; Génération (world_generate) : bruits de gradient (noise.asm) ; la même graine donne toujours le même monde.

%define CHUNK_SIZE      16
%define CHUNK_SHIFT     4
%define CHUNK_BYTES     4096
%define WORLD_CX        8
%define WORLD_CY        4
%define WORLD_CZ        8
%define WORLD_CHUNKS    (WORLD_CX * WORLD_CY * WORLD_CZ)
%define WORLD_X         (WORLD_CX * CHUNK_SIZE)
%define WORLD_Y         (WORLD_CY * CHUNK_SIZE)
%define WORLD_Z         (WORLD_CZ * CHUNK_SIZE)
%define SEA_LEVEL       26              ; l'eau remplit jusqu'à y = SEA_LEVEL − 1

; Blocs (0 = air). La table block_textures donne leurs textures.
%define BLOCK_AIR       0
%define BLOCK_GRASS     1
%define BLOCK_DIRT      2
%define BLOCK_STONE     3
%define BLOCK_SAND      4
%define BLOCK_LOG       5
%define BLOCK_LEAVES    6
%define BLOCK_PLANKS    7
%define BLOCK_COBBLE    8
%define BLOCK_BRICK     9
%define BLOCK_WATER     10
%define BLOCK_SNOW      11              ; terre couverte de neige
%define BLOCK_GRAVEL    12
%define BLOCK_COAL      13              ; minerais
%define BLOCK_IRON      14
%define BLOCK_CRYSTAL   15
%define BLOCK_COUNT     16

; Génération
%define BIOME_TEMPERATE 0
%define BIOME_COLD      1
%define BIOME_HOT       2
%define ROCK_LINE       45              ; dessus à partir de cette hauteur : pierre nue
%define SNOW_LINE       50              ; … puis neige
%define TREES_SPARSE    6               ; arbres pour 1000 colonnes, hors forêt
%define TREES_FOREST    45              ; … et en forêt
%define CH_CONTINENT    1               ; canaux de bruit indépendants
%define CH_HILLS        2
%define CH_TEMPERATURE  3
%define CH_FOREST       4
%define CH_CAVE_A       5
%define CH_CAVE_B       6

%ifdef PART_CODE                                ; macros : définies une seule fois
; BLOCK_ADDRESS : rax = adresse du bloc (ecx = x, edx = y, r8d = z, dans la région) ; utilise r9, r10
%macro BLOCK_ADDRESS 0
        mov     eax, edx
        shr     eax, CHUNK_SHIFT
        imul    eax, eax, WORLD_CZ
        mov     r9d, r8d
        shr     r9d, CHUNK_SHIFT
        add     eax, r9d
        imul    eax, eax, WORLD_CX
        mov     r9d, ecx
        shr     r9d, CHUNK_SHIFT
        add     eax, r9d
        shl     eax, 12                         ; × CHUNK_BYTES
        mov     r9d, edx
        and     r9d, CHUNK_SIZE - 1
        shl     r9d, 8
        mov     r10d, r8d
        and     r10d, CHUNK_SIZE - 1
        shl     r10d, 4
        or      r9d, r10d
        mov     r10d, ecx
        and     r10d, CHUNK_SIZE - 1
        or      r9d, r10d
        add     eax, r9d
        add     rax, [world_blocks]
%endmacro

; FBM2 canal, échelle, octaves : xmm0 = fbm3(canal, x × échelle, 0, z × échelle, octaves), où x et z sont
; les flottants gen_fx, gen_fz de la colonne courante (utilise xmm1..3, rcx et la pile d'appel).
%macro FBM2 3
        mov     ecx, %1
        movss   xmm1, [gen_fx]
        mulss   xmm1, [%2]
        xorps   xmm2, xmm2
        movss   xmm3, [gen_fz]
        mulss   xmm3, [%2]
        mov     dword [rsp + 32], %3
        call    fbm3
%endmacro

%endif

%ifdef PART_CODE

world_init:
        sub     rsp, 40
        mov     ecx, WORLD_CHUNKS * CHUNK_BYTES
        call    platform_alloc                  ; (pages mises à zéro : tout est de l'air)
        test    rax, rax
        jz      .fail
        mov     [world_blocks], rax
        call    mesh_init
        test    eax, eax
        jz      .fail
        mov     eax, 1
        add     rsp, 40
        ret
.fail:
        xor     eax, eax
        add     rsp, 40
        ret

world_build:
        sub     rsp, 40
        call    world_generate
        call    mesh_build_all
        add     rsp, 40
        ret

world_get:
        test    edx, edx
        js      .below
        cmp     ecx, WORLD_X
        jae     .air
        cmp     edx, WORLD_Y
        jae     .air
        cmp     r8d, WORLD_Z
        jae     .air
        BLOCK_ADDRESS
        movzx   eax, byte [rax]
        ret
.below:
        mov     eax, BLOCK_STONE
        ret
.air:
        xor     eax, eax
        ret

world_set:
        cmp     ecx, WORLD_X
        jae     .outside
        cmp     edx, WORLD_Y
        jae     .outside
        cmp     r8d, WORLD_Z
        jae     .outside
        mov     r11d, r9d
        BLOCK_ADDRESS
        mov     [rax], r11b
.outside:
        ret

world_top:
        push    rbx
        push    rsi
        sub     rsp, 40
        mov     ebx, ecx
        mov     esi, edx
        mov     edx, WORLD_Y
.down:
        dec     edx
        js      .floor
        mov     ecx, ebx
        mov     r8d, esi
        push    rdx
        sub     rsp, 8
        call    world_get
        add     rsp, 8
        pop     rdx
        test    eax, eax
        jz      .down
.floor:
        lea     eax, [rdx + 1]
        add     rsp, 40
        pop     rsi
        pop     rbx
        ret

; world_generate(ecx = graine) : remplit tout le monde à partir de la graine.
;  1. Colonnes : relief = 30 + continent × 30 + collines × (6 + 16 × max(continent, 0)) (bruits à grande
;     et moyenne échelle) ; biome selon un bruit de température (froid : neige ; tempéré : herbe ;
;     chaud : désert de sable) ; sommets en pierre puis enneigés ; rivages et fonds de sable ou de gravier ;
;     eau jusqu'au niveau de la mer.
;  2. Grottes : galeries là où deux bruits 3D indépendants sont tous deux proches de zéro.
;  3. Minerais dans la pierre, par amas : cristal (profond), fer (moyen), charbon (partout).
;  4. Arbres sur l'herbe et la neige, plus nombreux là où un bruit de « forêt » est élevé.
world_generate:
        push    rbx
        push    rsi
        push    rdi
        push    r12
        push    r13
        push    r14
        push    r15
        sub     rsp, 48
        mov     [noise_seed], ecx
        mov     dword [gen_carved], 0
        mov     dword [gen_ores], 0
        mov     dword [gen_trees], 0
        ; tout effacer (une régénération part d'un monde vide)
        mov     rdi, [world_blocks]
        mov     ecx, WORLD_CHUNKS * CHUNK_BYTES / 8
        xor     eax, eax
        rep     stosq

        ; --- 1. Colonnes ---
        xor     r12d, r12d                      ; x
.column_x:
        xor     r13d, r13d                      ; z
.column_z:
        cvtsi2ss xmm0, r12d
        movss   [gen_fx], xmm0
        cvtsi2ss xmm0, r13d
        movss   [gen_fz], xmm0
        FBM2    CH_CONTINENT, scale_continent, 3
        movss   [gen_cont], xmm0
        FBM2    CH_HILLS, scale_hills, 4
        movss   [gen_hills], xmm0
        FBM2    CH_TEMPERATURE, scale_temperature, 2
        movss   [gen_temp], xmm0
        ; hauteur
        movss   xmm0, [gen_cont]
        xorps   xmm1, xmm1
        maxss   xmm1, xmm0
        mulss   xmm1, [hills_boost]
        addss   xmm1, [hills_base]
        mulss   xmm1, [gen_hills]               ; collines, plus marquées sur les hauteurs
        mulss   xmm0, [cont_amp]
        addss   xmm0, xmm1
        addss   xmm0, [base_height]
        cvtss2si r14d, xmm0
        mov     eax, 4
        cmp     r14d, eax
        cmovl   r14d, eax
        mov     eax, WORLD_Y - 10
        cmp     r14d, eax
        cmovg   r14d, eax                       ; h = nombre de blocs pleins de la colonne
        ; biome : 0 tempéré, 1 froid, 2 chaud
        xor     ebx, ebx
        movss   xmm0, [gen_temp]
        comiss  xmm0, [temp_cold]
        jae     .not_cold
        mov     ebx, BIOME_COLD
.not_cold:
        comiss  xmm0, [temp_hot]
        jbe     .biome_done
        mov     ebx, BIOME_HOT
.biome_done:
        imul    eax, r13d, WORLD_X
        add     eax, r12d
        lea     rcx, [col_height]
        mov     [rcx + rax], r14b
        lea     rcx, [col_biome]
        mov     [rcx + rax], bl
        ; matières du dessus (esi) et de dessous (edi)
        lea     eax, [r14 - 1]                  ; y du bloc du dessus
        cmp     eax, SEA_LEVEL - 3
        jg      .not_seabed
        mov     esi, BLOCK_SAND                 ; fond de l'eau : sable, ou gravier si les collines s'y prêtent
        mov     edi, BLOCK_DIRT
        movss   xmm0, [gen_hills]
        xorps   xmm1, xmm1
        comiss  xmm0, xmm1
        jbe     .materials
        mov     esi, BLOCK_GRAVEL
        jmp     .materials
.not_seabed:
        cmp     eax, SEA_LEVEL + 1
        jg      .inland
        mov     esi, BLOCK_SAND                 ; rivage
        mov     edi, BLOCK_SAND
        cmp     ebx, BIOME_COLD
        jne     .materials
        mov     esi, BLOCK_GRAVEL
        mov     edi, BLOCK_DIRT
        jmp     .materials
.inland:
        cmp     eax, SNOW_LINE
        jl      .not_peak
        mov     esi, BLOCK_SNOW                 ; sommets enneigés
        mov     edi, BLOCK_STONE
        jmp     .materials
.not_peak:
        cmp     eax, ROCK_LINE
        jl      .lowland
        mov     esi, BLOCK_STONE                ; pentes rocheuses
        mov     edi, BLOCK_STONE
        cmp     ebx, BIOME_COLD
        jne     .materials
        mov     esi, BLOCK_SNOW
        jmp     .materials
.lowland:
        mov     esi, BLOCK_GRASS
        mov     edi, BLOCK_DIRT
        cmp     ebx, BIOME_COLD
        jne     .not_snowy
        mov     esi, BLOCK_SNOW
.not_snowy:
        cmp     ebx, BIOME_HOT
        jne     .materials
        mov     esi, BLOCK_SAND                 ; désert
        mov     edi, BLOCK_SAND
.materials:
        xor     r15d, r15d                      ; y
.fill:
        mov     r9d, BLOCK_STONE
        lea     eax, [r14 - 4]
        cmp     r15d, eax
        jl      .put
        mov     r9d, edi
        lea     eax, [r14 - 1]
        cmp     r15d, eax
        jl      .put
        mov     r9d, esi
        je      .put
        mov     r9d, BLOCK_WATER                ; au-dessus du sol : eau sous le niveau de la mer
        cmp     r15d, SEA_LEVEL
        jge     .next_column
.put:
        mov     ecx, r12d
        mov     edx, r15d
        mov     r8d, r13d
        call    world_set
        inc     r15d
        cmp     r15d, WORLD_Y
        jb      .fill
.next_column:
        inc     r13d
        cmp     r13d, WORLD_Z
        jb      .column_z
        inc     r12d
        cmp     r12d, WORLD_X
        jb      .column_x

        ; --- 2. Grottes ---
        xor     r12d, r12d                      ; x
.cave_x:
        xor     r13d, r13d                      ; z
.cave_z:
        imul    eax, r13d, WORLD_X
        add     eax, r12d
        lea     rcx, [col_height]
        movzx   r14d, byte [rcx + rax]          ; h
        mov     esi, r14d                       ; plus haut y creusable (exclu)
        cmp     r14d, SEA_LEVEL + 1
        jg      .cave_column
        sub     esi, 4                          ; sous l'eau ou au bord : garder un toit épais
.cave_column:
        mov     r15d, 1                         ; y (la couche du fond reste pleine)
.cave_y:
        cmp     r15d, esi
        jge     .cave_next_column
        cvtsi2ss xmm1, r12d
        mulss   xmm1, [scale_cave_xz]
        cvtsi2ss xmm2, r15d
        mulss   xmm2, [scale_cave_y]
        cvtsi2ss xmm3, r13d
        mulss   xmm3, [scale_cave_xz]
        movss   [gen_cave_x], xmm1
        movss   [gen_cave_y], xmm2
        movss   [gen_cave_z], xmm3
        mov     ecx, CH_CAVE_A
        call    noise3
        mulss   xmm0, xmm0
        movss   [gen_cave_a], xmm0
        comiss  xmm0, [cave_radius2]
        jae     .cave_next_y                    ; déjà trop loin de la première surface
        mov     ecx, CH_CAVE_B
        movss   xmm1, [gen_cave_x]
        movss   xmm2, [gen_cave_y]
        movss   xmm3, [gen_cave_z]
        call    noise3
        mulss   xmm0, xmm0
        addss   xmm0, [gen_cave_a]
        comiss  xmm0, [cave_radius2]
        jae     .cave_next_y
        mov     ecx, r12d
        mov     edx, r15d
        mov     r8d, r13d
        xor     r9d, r9d
        call    world_set
        inc     dword [gen_carved]
.cave_next_y:
        inc     r15d
        jmp     .cave_y
.cave_next_column:
        inc     r13d
        cmp     r13d, WORLD_Z
        jb      .cave_z
        inc     r12d
        cmp     r12d, WORLD_X
        jb      .cave_x

        ; --- 3. Minerais : amas sur une grille de 2 blocs, irréguliers (un bloc sur quatre manque) ---
        xor     r12d, r12d
.ore_x:
        xor     r13d, r13d
.ore_z:
        xor     r15d, r15d
.ore_y:
        mov     ecx, r12d
        mov     edx, r15d
        mov     r8d, r13d
        call    world_get
        cmp     eax, BLOCK_STONE
        jne     .ore_next
        mov     ecx, r12d
        mov     edx, r15d
        mov     r8d, r13d
        mov     r9d, [noise_seed]
        add     r9d, 0x5A17
        call    noise_hash
        test    eax, 3
        jz      .ore_next
        mov     ecx, r12d
        shr     ecx, 1
        mov     edx, r15d
        shr     edx, 1
        mov     r8d, r13d
        shr     r8d, 1
        mov     r9d, [noise_seed]
        add     r9d, 0x0BE5
        call    noise_hash
        and     eax, 1023
        mov     r9d, BLOCK_CRYSTAL
        cmp     eax, 3
        jae     .not_crystal
        cmp     r15d, 14
        jb      .ore_put
.not_crystal:
        mov     r9d, BLOCK_IRON
        cmp     eax, 11
        jae     .not_iron
        cmp     r15d, 36
        jb      .ore_put
.not_iron:
        mov     r9d, BLOCK_COAL
        cmp     eax, 26
        jae     .ore_next
.ore_put:
        mov     ecx, r12d
        mov     edx, r15d
        mov     r8d, r13d
        call    world_set
        inc     dword [gen_ores]
.ore_next:
        inc     r15d
        cmp     r15d, WORLD_Y
        jb      .ore_y
        inc     r13d
        cmp     r13d, WORLD_Z
        jb      .ore_z
        inc     r12d
        cmp     r12d, WORLD_X
        jb      .ore_x

        ; --- 4. Arbres ---
        mov     r12d, 3
.tree_x:
        mov     r13d, 3
.tree_z:
        imul    eax, r13d, WORLD_X
        add     eax, r12d
        lea     rcx, [col_biome]
        movzx   ebx, byte [rcx + rax]
        cmp     ebx, BIOME_HOT
        je      .no_tree                        ; pas d'arbre dans le désert
        lea     rcx, [col_height]
        movzx   r14d, byte [rcx + rax]
        ; le dessus doit être de l'herbe ou de la neige avec de l'air au-dessus (pas une grotte ouverte)
        mov     ecx, r12d
        lea     edx, [r14 - 1]
        mov     r8d, r13d
        call    world_get
        cmp     eax, BLOCK_GRASS
        je      .soil_ok
        cmp     eax, BLOCK_SNOW
        jne     .no_tree
.soil_ok:
        cmp     r14d, WORLD_Y - 8
        jae     .no_tree
        cvtsi2ss xmm0, r12d
        movss   [gen_fx], xmm0
        cvtsi2ss xmm0, r13d
        movss   [gen_fz], xmm0
        FBM2    CH_FOREST, scale_forest, 2
        mov     esi, TREES_SPARSE               ; arbres pour 1000 colonnes
        comiss  xmm0, [forest_threshold]
        jbe     .density
        mov     esi, TREES_FOREST
.density:
        mov     ecx, r12d
        mov     edx, r13d
        xor     r8d, r8d
        mov     r9d, [noise_seed]
        add     r9d, 0x73EE
        call    noise_hash
        xor     edx, edx
        mov     ecx, 1000
        div     ecx
        cmp     edx, esi
        jae     .no_tree
        mov     ecx, r12d
        mov     edx, r14d
        mov     r8d, r13d
        call    place_tree
        inc     dword [gen_trees]
.no_tree:
        inc     r13d
        cmp     r13d, WORLD_Z - 3
        jb      .tree_z
        inc     r12d
        cmp     r12d, WORLD_X - 3
        jb      .tree_x
        add     rsp, 48
        pop     r15
        pop     r14
        pop     r13
        pop     r12
        pop     rdi
        pop     rsi
        pop     rbx
        ret

; place_tree(ecx = x, edx = y du pied, r8d = z) : tronc de 4 blocs, feuillage autour du sommet.
place_tree:
        push    rbx
        push    rsi
        push    rdi
        push    r12
        push    r13
        push    r14
        push    r15
        sub     rsp, 32
        mov     r12d, ecx
        mov     r13d, edx
        mov     r14d, r8d
        ; feuillage : rayon 2 (sans les coins) sur 2 couches, rayon 1 au-dessus, croix au sommet
        lea     rsi, [tree_leaves]
.leaf:
        movsx   eax, byte [rsi]
        cmp     eax, -128
        je      .trunk
        lea     ecx, [r12 + rax]
        movsx   eax, byte [rsi + 1]
        lea     edx, [r13 + rax]
        movsx   eax, byte [rsi + 2]
        lea     r8d, [r14 + rax]
        mov     ebx, ecx
        mov     edi, edx
        mov     r15d, r8d
        call    world_get
        test    eax, eax
        jnz     .leaf_next                      ; ne remplace que de l'air
        mov     ecx, ebx
        mov     edx, edi
        mov     r8d, r15d
        mov     r9d, BLOCK_LEAVES
        call    world_set
.leaf_next:
        add     rsi, 3
        jmp     .leaf
.trunk:
        xor     ebx, ebx
.log:
        mov     ecx, r12d
        lea     edx, [r13 + rbx]
        mov     r8d, r14d
        mov     r9d, BLOCK_LOG
        call    world_set
        inc     ebx
        cmp     ebx, 5
        jb      .log
        add     rsp, 32
        pop     r15
        pop     r14
        pop     r13
        pop     r12
        pop     rdi
        pop     rsi
        pop     rbx
        ret

%endif

%ifdef PART_DATA
; Textures de chaque bloc : dessus, côtés, dessous (et un octet de remplissage) ; l'air n'en a pas.
block_textures:         db 0, 0, 0, 0                                        ; air
                        db TEX_GRASS_TOP, TEX_GRASS_SIDE, TEX_DIRT, 0        ; herbe
                        db TEX_DIRT, TEX_DIRT, TEX_DIRT, 0                   ; terre
                        db TEX_STONE, TEX_STONE, TEX_STONE, 0                ; pierre
                        db TEX_SAND, TEX_SAND, TEX_SAND, 0                   ; sable
                        db TEX_LOG_TOP, TEX_LOG_SIDE, TEX_LOG_TOP, 0         ; tronc
                        db TEX_LEAVES, TEX_LEAVES, TEX_LEAVES, 0             ; feuillage
                        db TEX_PLANKS, TEX_PLANKS, TEX_PLANKS, 0             ; planches
                        db TEX_COBBLE, TEX_COBBLE, TEX_COBBLE, 0             ; pavés
                        db TEX_BRICK, TEX_BRICK, TEX_BRICK, 0                ; briques
                        db TEX_WATER, TEX_WATER, TEX_WATER, 0                ; eau
                        db TEX_SNOW, TEX_SNOW_SIDE, TEX_DIRT, 0              ; neige
                        db TEX_GRAVEL, TEX_GRAVEL, TEX_GRAVEL, 0             ; gravier
                        db TEX_COAL, TEX_COAL, TEX_COAL, 0                   ; minerai sombre
                        db TEX_IRON, TEX_IRON, TEX_IRON, 0                   ; minerai de fer
                        db TEX_CRYSTAL, TEX_CRYSTAL, TEX_CRYSTAL, 0          ; cristal

; Feuillage d'un arbre, décalages (x, y, z) depuis le pied du tronc ; fin : −128
tree_leaves:
%assign ly 3
%rep 2
  %assign lz -2
  %rep 5
    %assign lx -2
    %rep 5
      %if !((lx == -2 || lx == 2) && (lz == -2 || lz == 2))
        db lx, ly, lz
      %endif
      %assign lx lx+1
    %endrep
    %assign lz lz+1
  %endrep
  %assign ly ly+1
%endrep
%assign lz -1
%rep 3
  %assign lx -1
  %rep 3
        db lx, 5, lz
    %assign lx lx+1
  %endrep
  %assign lz lz+1
%endrep
        db 0, 6, 0,  -1, 6, 0,  1, 6, 0,  0, 6, -1,  0, 6, 1
        db -128

world_blocks:           dq 0

; Génération : réglages (échelles = 1 / taille des motifs en blocs)
scale_continent:        dd 0.0078125            ; 1/128
scale_hills:            dd 0.025                ; 1/40
scale_temperature:      dd 0.0058824            ; 1/170
scale_forest:           dd 0.02                 ; 1/50
scale_cave_xz:          dd 0.0625               ; 1/16
scale_cave_y:           dd 0.0909091            ; 1/11 (galeries plus plates que hautes)
cave_radius2:           dd 0.012                ; galerie : a² + b² sous ce seuil
base_height:            dd 30.0
cont_amp:               dd 30.0
hills_base:             dd 6.0
hills_boost:            dd 16.0
temp_cold:              dd -0.15
temp_hot:               dd 0.18
forest_threshold:       dd 0.08
gen_fx:                 dd 0
gen_fz:                 dd 0
gen_cont:               dd 0
gen_hills:              dd 0
gen_temp:               dd 0
gen_cave_x:             dd 0
gen_cave_y:             dd 0
gen_cave_z:             dd 0
gen_cave_a:             dd 0
gen_carved:             dd 0                    ; statistiques : blocs creusés, minerais, arbres
gen_ores:               dd 0
gen_trees:              dd 0
col_height:             times WORLD_X * WORLD_Z db 0
col_biome:              times WORLD_X * WORLD_Z db 0
%endif
