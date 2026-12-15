; world.asm — le monde : blocs rangés en tronçons (« chunks ») de 16 × 16 × 16, terrain d'essai.
;
;   eax = world_init()                          alloue le monde et le génère ; 1 = réussi, 0 = mémoire insuffisante
;   eax = world_get(ecx = x, edx = y, r8d = z)  bloc à ces coordonnées (n'utilise que eax, r9, r10)
;   world_set(ecx = x, edx = y, r8d = z, r9d = bloc)
;   eax = world_top(ecx = x, edx = z)           hauteur du dessus de la colonne (y du premier bloc d'air)
;
; Le monde chargé est une région de WORLD_CX × WORLD_CY × WORLD_CZ tronçons. Hors de la région : de l'air,
; sauf sous y = 0 où le monde est plein (aucune face du dessous du monde n'est dessinée).
; Dans un tronçon, le bloc (x, y, z) est à l'octet ((y × 16) + z) × 16 + x ; les tronçons se suivent dans
; l'ordre (cy, cz, cx), comme leurs descripteurs (voir mesh.asm).
;
; Terrain d'essai (en attendant le bruit de la phase 6) : collines faites de sommes d'ondes triangulaires,
; pierre, terre, herbe ; sable et eau sous le niveau de la mer ; arbres placés au hasard.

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
%define BLOCK_COUNT     11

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
%endif

%ifdef PART_CODE

world_init:
        sub     rsp, 40
        mov     ecx, WORLD_CHUNKS * CHUNK_BYTES
        call    platform_alloc                  ; (pages mises à zéro : tout est de l'air)
        test    rax, rax
        jz      .fail
        mov     [world_blocks], rax
        call    world_generate
        call    mesh_init
        test    eax, eax
        jz      .fail
        call    mesh_build_all
        mov     eax, 1
        add     rsp, 40
        ret
.fail:
        xor     eax, eax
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

; eax = terrain_height(ecx = x, edx = z) : hauteur du sol (nombre de blocs pleins de la colonne).
; tri(v, p) = |(v mod 2p) − p|, onde triangulaire de 0 à p.
%macro TRI 3                                    ; TRI registre 32 bits (v ≥ 0), période p, amplitude a
        xor     edx, edx
        mov     eax, %1
        mov     r11d, 2 * %2
        div     r11d
        mov     eax, edx
        sub     eax, %2
        mov     edx, eax
        neg     eax
        cmovl   eax, edx                        ; |v mod 2p − p|
        imul    eax, eax, %3
        xor     edx, edx
        mov     r11d, %2
        div     r11d
        add     r8d, eax
%endmacro
terrain_height:
        push    rbx
        push    rsi
        mov     ebx, ecx                        ; x
        mov     esi, edx                        ; z
        mov     r8d, 16                         ; somme
        TRI     ebx, 40, 11
        lea     r9d, [rsi + 7]
        TRI     r9d, 28, 7
        lea     r9d, [rbx + rsi*2]
        TRI     r9d, 52, 9
        lea     r9d, [rbx + 200]
        sub     r9d, esi
        TRI     r9d, 18, 4
        lea     r9d, [rsi + rbx*2 + 31]
        TRI     r9d, 11, 2
        mov     eax, r8d
        pop     rsi
        pop     rbx
        ret

world_generate:
        push    rbx
        push    rsi
        push    rdi
        push    r12
        push    r13
        push    r14
        push    r15
        sub     rsp, 32
        ; Colonnes : pierre, 3 de terre (ou de sable près de l'eau), dessus d'herbe ; eau jusqu'à la mer
        xor     r12d, r12d                      ; x
.column_x:
        xor     r13d, r13d                      ; z
.column_z:
        mov     ecx, r12d
        mov     edx, r13d
        call    terrain_height
        mov     r14d, eax                       ; h
        mov     esi, BLOCK_GRASS                ; dessus
        mov     edi, BLOCK_DIRT                 ; sous le dessus
        cmp     r14d, SEA_LEVEL + 1
        ja      .materials
        mov     esi, BLOCK_SAND
        mov     edi, BLOCK_SAND
.materials:
        xor     r15d, r15d                      ; y
.fill:
        mov     r9d, BLOCK_STONE
        lea     eax, [r14 - 4]
        cmp     r15d, eax
        jb      .put
        mov     r9d, edi
        lea     eax, [r14 - 1]
        cmp     r15d, eax
        jb      .put
        mov     r9d, esi
        je      .put
        mov     r9d, BLOCK_WATER                ; au-dessus du sol : eau sous le niveau de la mer
        cmp     r15d, SEA_LEVEL
        jae     .next_column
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

        ; Arbres : environ une colonne d'herbe sur 150, loin des bords de la région
        mov     r12d, 3
.tree_x:
        mov     r13d, 3
.tree_z:
        mov     ecx, 1000
        mov     edx, r12d
        mov     r8d, r13d
        call    tex_hash
        xor     edx, edx
        mov     ecx, 150
        div     ecx
        test    edx, edx
        jnz     .no_tree
        mov     ecx, r12d
        mov     edx, r13d
        call    terrain_height
        cmp     eax, SEA_LEVEL + 1
        jbe     .no_tree                        ; pas d'arbre sur le sable
        cmp     eax, WORLD_Y - 8
        jae     .no_tree
        mov     ecx, r12d
        mov     edx, eax
        mov     r8d, r13d
        call    place_tree
.no_tree:
        inc     r13d
        cmp     r13d, WORLD_Z - 3
        jb      .tree_z
        inc     r12d
        cmp     r12d, WORLD_X - 3
        jb      .tree_x
        add     rsp, 32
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
%endif
