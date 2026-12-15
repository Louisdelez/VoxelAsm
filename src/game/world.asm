; world.asm — le monde : blocs rangés en tronçons (« chunks ») de 16 × 16 × 16, générés autour du joueur.
;
;   eax = world_init()                     alloue le monde (vide) ; 1 = réussi, 0 = mémoire insuffisante
;   world_start(ecx = graine)              oublie le monde chargé ; les colonnes seront générées avec cette graine
;   eax = world_update(ecx = x, edx = z, r8d = budget en µs)
;                                          génère, maille et libère les tronçons autour du point (x, z) (en blocs),
;                                          les plus proches d'abord ; budget 0 = sans limite ;
;                                          rend 1 si tout est prêt, 0 s'il reste du travail (pour l'image suivante)
;   eax = world_get(ecx = x, edx = y, r8d = z)  bloc à ces coordonnées (n'utilise que eax, r9, r10, r11)
;   eax = world_top(ecx = x, edx = z)           hauteur du dessus de la colonne (y du premier bloc d'air)
;   view_distance (u32) : distance de vue en tronçons (VIEW_MIN … VIEW_MAX)
;
; Le monde est infini à l'horizontale (coordonnées entières sur 32 bits) et haut de WORLD_Y blocs.
; Seule une fenêtre de WIN × WIN colonnes de tronçons est en mémoire (une colonne = WORLD_CY tronçons
; empilés) : la colonne (cx, cz) occupe la case (cx mod WIN, cz mod WIN) ; quand le joueur avance, les
; colonnes qui entrent d'un côté prennent la place de celles qui sortent de l'autre. Hors des colonnes
; chargées : de l'air ; sous y = 0 : de la pierre. Dans une colonne, le bloc (x, y, z) est à l'octet
; (y × 16 + z) × 16 + x (le tronçon cy commence donc à l'octet cy × 4096).
;
; Autour de la colonne du joueur, sur des cercles : les colonnes à moins de view_distance + 1 sont générées,
; celles à moins de view_distance sont maillées (il faut leurs 4 voisines pour savoir quelles faces du bord
; sont visibles) et dessinées ; les maillages au-delà de view_distance + 2 sont libérés. Une colonne se
; génère sans rien savoir des autres : c'est une fonction de la graine et de sa position (les arbres des
; colonnes voisines qui débordent sur elle sont recalculés), si bien qu'une colonne jetée puis regénérée
; revient à l'identique.
;
; Génération (bruits de gradient, noise.asm) :
;  1. Colonnes de blocs : relief = 30 + continent × 30 + collines × (6 + 16 × max(continent, 0)) ; biome selon
;     un bruit de température (froid : neige ; tempéré : herbe ; chaud : désert de sable) ; sommets en
;     pierre puis enneigés ; rivages et fonds de sable ou de gravier ; eau jusqu'au niveau de la mer.
;  2. Grottes : galeries là où deux bruits 3D indépendants sont tous deux proches de zéro.
;  3. Minerais dans la pierre, par amas : cristal (profond), fer (moyen), minerai sombre (partout).
;  4. Arbres sur l'herbe et la neige, plus nombreux là où un bruit de « forêt » est élevé.

%define CHUNK_SIZE      16
%define CHUNK_SHIFT     4
%define CHUNK_BYTES     4096
%define WORLD_CY        4
%define WORLD_Y         (WORLD_CY * CHUNK_SIZE)
%define COLUMN_SHIFT    14              ; octets par colonne : WORLD_CY × CHUNK_BYTES = 16 Kio
%define WIN             32              ; fenêtre de WIN × WIN colonnes
%define WIN_SHIFT       5
%define WIN_MASK        (WIN - 1)
%define WIN_COLUMNS     (WIN * WIN)
%define WORLD_CHUNKS    (WIN_COLUMNS * WORLD_CY)
%define SEA_LEVEL       26              ; l'eau remplit jusqu'à y = SEA_LEVEL − 1
%define WORLD_LIMIT     100000          ; la caméra reste dans ±WORLD_LIMIT blocs (précision des flottants)

; Distance de vue (en tronçons) ; la fenêtre doit contenir le cercle de génération : 2 × (MAX + 2) + 1 < WIN
%define VIEW_MIN        2
%define VIEW_MAX        12
%define VIEW_DEFAULT    6
%define RING_RADIUS     (VIEW_MAX + 2)
%define RING_SIDE       (2 * RING_RADIUS + 1)
%if 2 * RING_RADIUS + 1 >= WIN
  %error "fenêtre trop petite pour VIEW_MAX"
%endif

; Case d'une colonne (CO_SIZE octets), dans le tableau col_info
%define CO_CX           0               ; i32 coordonnées de la colonne qui occupe la case
%define CO_CZ           4
%define CO_STATE        8               ; u8 COL_GENERATED, COL_MESHED
%define CO_SIZE         16
%define COL_GENERATED   1
%define COL_MESHED      2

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
%define TREE_REACH      2               ; le feuillage déborde de 2 blocs autour du tronc
%define CH_CONTINENT    1               ; canaux de bruit indépendants
%define CH_HILLS        2
%define CH_TEMPERATURE  3
%define CH_FOREST       4
%define CH_CAVE_A       5
%define CH_CAVE_B       6

%ifdef PART_CODE                                ; macros : définies une seule fois
; FBM2 canal, échelle, octaves : xmm0 = fbm3(canal, x × échelle, 0, z × échelle, octaves), où x et z sont
; les flottants gen_fx, gen_fz (utilise xmm1..3, rcx et [rsp + 32]).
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

; RING_ENTRY reg32 : décode l'entrée de ring (déjà dans eax) : ecx = cx, edx = cz du centre + décalage,
; reg = distance². Utilise eax.
%macro RING_ENTRY 1
        mov     %1, eax
        shr     %1, 16
        mov     ecx, eax
        shl     ecx, 16
        sar     ecx, 24
        add     ecx, [center_cx]
        movsx   edx, al
        add     edx, [center_cz]
%endmacro

; BUDGET étiquette : saute à l'étiquette si le budget (r15, en µs ; 0 = illimité) depuis r14 est dépassé.
%macro BUDGET 1
        test    r15, r15
        jz      %%ok
        call    time_now_us
        sub     rax, r14
        cmp     rax, r15
        jae     %1
%%ok:
%endmacro
%endif

%ifdef PART_CODE

world_init:
        sub     rsp, 40
        mov     ecx, WIN_COLUMNS << COLUMN_SHIFT
        call    platform_alloc
        test    rax, rax
        jz      .fail
        mov     [world_blocks], rax
        mov     ecx, WIN_COLUMNS * CO_SIZE
        call    platform_alloc                  ; (mis à zéro : aucune colonne chargée)
        test    rax, rax
        jz      .fail
        mov     [col_info], rax
        call    mesh_init
        test    eax, eax
        jz      .fail
        call    ring_build
        mov     dword [view_distance], VIEW_DEFAULT
        mov     eax, 1
        add     rsp, 40
        ret
.fail:
        xor     eax, eax
        add     rsp, 40
        ret

; ring_build() : la table ring des décalages (dx, dz) de colonnes dans le cercle de rayon RING_RADIUS,
; triés par distance croissante. Entrée (u32) : distance² << 16 | (dx & 255) << 8 | (dz & 255).
ring_build:
        push    rbx
        push    rsi
        push    rdi
        xor     edi, edi                        ; entrées
        mov     esi, -RING_RADIUS               ; dx
.dx:
        mov     ebx, -RING_RADIUS               ; dz
.dz:
        mov     eax, esi
        imul    eax, eax
        mov     ecx, ebx
        imul    ecx, ecx
        add     eax, ecx
        cmp     eax, RING_RADIUS * RING_RADIUS + RING_RADIUS
        ja      .skip
        shl     eax, 16
        movzx   ecx, sil
        shl     ecx, 8
        or      eax, ecx
        movzx   ecx, bl
        or      eax, ecx
        lea     r8, [ring]                      ; insertion à sa place
        mov     ecx, edi
.shift:
        test    ecx, ecx
        jz      .insert
        mov     edx, [r8 + rcx*4 - 4]
        cmp     edx, eax
        jbe     .insert
        mov     [r8 + rcx*4], edx
        dec     ecx
        jmp     .shift
.insert:
        mov     [r8 + rcx*4], eax
        inc     edi
.skip:
        inc     ebx
        cmp     ebx, RING_RADIUS
        jle     .dz
        inc     esi
        cmp     esi, RING_RADIUS
        jle     .dx
        mov     [ring_count], edi
        pop     rdi
        pop     rsi
        pop     rbx
        ret

world_start:
        push    rbx
        sub     rsp, 32
        mov     [noise_seed], ecx
        xor     ebx, ebx
.slot:
        mov     ecx, ebx
        call    mesh_free_column
        mov     rax, [col_info]
        mov     ecx, ebx
        shl     ecx, 4
        mov     byte [rax + rcx + CO_STATE], 0
        inc     ebx
        cmp     ebx, WIN_COLUMNS
        jb      .slot
        mov     dword [gen_columns], 0
        add     rsp, 32
        pop     rbx
        ret

; eax = column_state(ecx = cx, edx = cz) : état de la colonne (0 si sa case en contient une autre) ;
; r11 = sa case, r10d = numéro de la case. Feuille ; utilise eax, r10, r11.
column_state:
        mov     eax, edx
        and     eax, WIN_MASK
        shl     eax, WIN_SHIFT
        mov     r10d, ecx
        and     r10d, WIN_MASK
        or      r10d, eax
        mov     r11d, r10d
        shl     r11d, 4                         ; × CO_SIZE
        add     r11, [col_info]
        xor     eax, eax
        cmp     [r11 + CO_CX], ecx
        jne     .done
        cmp     [r11 + CO_CZ], edx
        jne     .done
        movzx   eax, byte [r11 + CO_STATE]
.done:
        ret

world_get:
        test    edx, edx
        js      .below
        cmp     edx, WORLD_Y
        jae     .air
        mov     r9d, ecx
        sar     r9d, CHUNK_SHIFT                ; cx
        mov     r10d, r8d
        sar     r10d, CHUNK_SHIFT               ; cz
        mov     eax, r10d
        and     eax, WIN_MASK
        shl     eax, WIN_SHIFT
        mov     r11d, r9d
        and     r11d, WIN_MASK
        or      eax, r11d                       ; case
        mov     r11d, eax
        shl     r11d, 4
        add     r11, [col_info]
        cmp     [r11 + CO_CX], r9d
        jne     .air
        cmp     [r11 + CO_CZ], r10d
        jne     .air
        test    byte [r11 + CO_STATE], COL_GENERATED
        jz      .air
        shl     eax, COLUMN_SHIFT
        mov     r9d, edx
        shl     r9d, 8
        add     eax, r9d
        mov     r9d, r8d
        and     r9d, CHUNK_SIZE - 1
        shl     r9d, 4
        add     eax, r9d
        mov     r9d, ecx
        and     r9d, CHUNK_SIZE - 1
        add     eax, r9d
        add     rax, [world_blocks]
        movzx   eax, byte [rax]
        ret
.below:
        mov     eax, BLOCK_STONE
        ret
.air:
        xor     eax, eax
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

; --- Chargement autour du joueur -------------------------------------------------------------

world_update:
        push    rbx
        push    rsi
        push    rdi
        push    r12
        push    r13
        push    r14
        push    r15
        sub     rsp, 48
        sar     ecx, CHUNK_SHIFT
        mov     [center_cx], ecx
        sar     edx, CHUNK_SHIFT
        mov     [center_cz], edx
        mov     r15d, r8d                       ; budget
        call    time_now_us
        mov     r14, rax                        ; début

        ; 1. Libère les maillages des colonnes au-delà de view_distance + 2
        mov     eax, [view_distance]
        add     eax, 2
        mov     ecx, eax
        imul    eax, eax
        add     eax, ecx
        mov     r12d, eax                       ; distance² limite
        xor     ebx, ebx
.sweep:
        mov     rsi, [col_info]
        mov     eax, ebx
        shl     eax, 4
        add     rsi, rax
        test    byte [rsi + CO_STATE], COL_MESHED
        jz      .sweep_next
        mov     eax, [rsi + CO_CX]
        sub     eax, [center_cx]
        movsxd  rax, eax
        imul    rax, rax
        mov     ecx, [rsi + CO_CZ]
        sub     ecx, [center_cz]
        movsxd  rcx, ecx
        imul    rcx, rcx
        add     rax, rcx
        cmp     rax, r12
        jbe     .sweep_next
        mov     ecx, ebx
        call    mesh_free_column
.sweep_next:
        inc     ebx
        cmp     ebx, WIN_COLUMNS
        jb      .sweep

        ; 2. Génère les colonnes manquantes à moins de view_distance + 1, les plus proches d'abord
        mov     eax, [view_distance]
        inc     eax
        mov     ecx, eax
        imul    eax, eax
        add     eax, ecx
        mov     r12d, eax
        xor     ebx, ebx                        ; entrée de ring
.generate:
        cmp     ebx, [ring_count]
        jae     .mesh_pass
        lea     rax, [ring]
        mov     eax, [rax + rbx*4]
        RING_ENTRY r8d
        cmp     r8d, r12d
        ja      .mesh_pass
        mov     esi, ecx
        mov     edi, edx
        call    column_state
        test    eax, COL_GENERATED
        jnz     .generate_next
        mov     ecx, esi
        mov     edx, edi
        call    generate_column
        BUDGET  .unfinished
.generate_next:
        inc     ebx
        jmp     .generate

        ; 3. Maille les colonnes à moins de view_distance dont les 4 voisines sont générées
.mesh_pass:
        mov     eax, [view_distance]
        mov     ecx, eax
        imul    eax, eax
        add     eax, ecx
        mov     r12d, eax
        xor     ebx, ebx
.mesh:
        cmp     ebx, [ring_count]
        jae     .finished
        lea     rax, [ring]
        mov     eax, [rax + rbx*4]
        RING_ENTRY r8d
        cmp     r8d, r12d
        ja      .finished
        mov     esi, ecx
        mov     edi, edx
        call    column_state
        cmp     eax, COL_GENERATED              ; générée et pas encore maillée
        jne     .mesh_next
        xor     r13d, r13d                      ; voisine
.neighbor:
        lea     rax, [neighbor_offsets]
        movsx   ecx, byte [rax + r13*2]
        add     ecx, esi
        movsx   edx, byte [rax + r13*2 + 1]
        add     edx, edi
        call    column_state
        test    eax, COL_GENERATED
        jz      .mesh_next
        inc     r13d
        cmp     r13d, 4
        jb      .neighbor
        mov     ecx, esi
        mov     edx, edi
        call    column_state                    ; r10d = case
        mov     ecx, r10d
        mov     edx, esi
        mov     r8d, edi
        call    mesh_column
        BUDGET  .unfinished
.mesh_next:
        inc     ebx
        jmp     .mesh
.finished:
        mov     eax, 1
        jmp     .return
.unfinished:
        xor     eax, eax
.return:
        add     rsp, 48
        pop     r15
        pop     r14
        pop     r13
        pop     r12
        pop     rdi
        pop     rsi
        pop     rbx
        ret

; --- Génération d'une colonne ----------------------------------------------------------------

; generate_column(ecx = cx, edx = cz) : génère la colonne dans sa case (en remplaçant celle qui s'y trouvait).
generate_column:
        push    rbx
        push    rsi
        push    rdi
        push    r12
        push    r13
        push    r14
        push    r15
        sub     rsp, 48
        mov     r12d, ecx
        mov     r13d, edx
        call    column_state
        mov     ebx, r10d                       ; case
        mov     rsi, r11
        ; la colonne remplacée : ses maillages et ceux de ses voisines (qui comptaient sur elle) sont faux
        test    byte [rsi + CO_STATE], COL_GENERATED
        jz      .fresh
        mov     ecx, ebx
        call    mesh_free_column
        xor     edi, edi
.old_neighbor:
        lea     rax, [neighbor_offsets]
        movsx   ecx, byte [rax + rdi*2]
        add     ecx, [rsi + CO_CX]
        movsx   edx, byte [rax + rdi*2 + 1]
        add     edx, [rsi + CO_CZ]
        call    column_state
        test    eax, COL_MESHED
        jz      .old_next
        mov     ecx, r10d
        call    mesh_free_column
.old_next:
        inc     edi
        cmp     edi, 4
        jb      .old_neighbor
.fresh:
        mov     [rsi + CO_CX], r12d
        mov     [rsi + CO_CZ], r13d
        mov     byte [rsi + CO_STATE], 0
        mov     eax, ebx
        shl     rax, COLUMN_SHIFT
        add     rax, [world_blocks]
        mov     [gen_base], rax
        mov     rdi, rax
        mov     ecx, (1 << COLUMN_SHIFT) / 8
        xor     eax, eax
        rep     stosq                           ; tout en air
        shl     r12d, CHUNK_SHIFT
        mov     [gen_ox], r12d
        shl     r13d, CHUNK_SHIFT
        mov     [gen_oz], r13d

        ; 1. Colonnes de blocs
        xor     r13d, r13d                      ; z dans le tronçon
.fill_z:
        xor     r12d, r12d                      ; x
.fill_x:
        mov     ecx, [gen_ox]
        add     ecx, r12d
        mov     edx, [gen_oz]
        add     edx, r13d
        call    column_info
        mov     r14d, eax                       ; h = nombre de blocs pleins
        mov     eax, r13d
        shl     eax, 4
        add     eax, r12d
        lea     rcx, [gen_heights]
        mov     [rcx + rax], r14b
        mov     rdi, [gen_base]
        add     rdi, rax                        ; bloc (x, 0, z) ; y avance de 256 octets
        xor     r15d, r15d                      ; y
.fill:
        mov     eax, BLOCK_STONE
        lea     ecx, [r14 - 4]
        cmp     r15d, ecx
        jl      .put
        movzx   eax, byte [ci_under]
        lea     ecx, [r14 - 1]
        cmp     r15d, ecx
        jl      .put
        movzx   eax, byte [ci_top]
        je      .put
        mov     eax, BLOCK_WATER                ; au-dessus du sol : eau sous le niveau de la mer
        cmp     r15d, SEA_LEVEL
        jge     .fill_done
.put:
        mov     [rdi], al
        add     rdi, 256
        inc     r15d
        cmp     r15d, WORLD_Y
        jb      .fill
.fill_done:
        inc     r12d
        cmp     r12d, CHUNK_SIZE
        jb      .fill_x
        inc     r13d
        cmp     r13d, CHUNK_SIZE
        jb      .fill_z

        ; 2. Grottes (la couche du fond reste pleine ; sous l'eau et sur les rivages, un toit de 4 blocs)
        xor     r13d, r13d
.cave_z:
        xor     r12d, r12d
.cave_x:
        mov     eax, r13d
        shl     eax, 4
        add     eax, r12d
        lea     rcx, [gen_heights]
        movzx   r14d, byte [rcx + rax]
        mov     rdi, [gen_base]
        add     rdi, rax
        mov     ebx, r14d                       ; plus haut y creusable (exclu) ; (rsi : la case)
        cmp     r14d, SEA_LEVEL + 1
        jg      .cave_column
        sub     ebx, 4
.cave_column:
        mov     r15d, 1
.cave_y:
        cmp     r15d, ebx
        jge     .cave_next
        mov     ecx, [gen_ox]
        add     ecx, r12d
        mov     edx, r15d
        mov     r8d, [gen_oz]
        add     r8d, r13d
        call    cave_at
        test    eax, eax
        jz      .cave_solid
        mov     eax, r15d
        shl     eax, 8
        mov     byte [rdi + rax], BLOCK_AIR
.cave_solid:
        inc     r15d
        jmp     .cave_y
.cave_next:
        inc     r12d
        cmp     r12d, CHUNK_SIZE
        jb      .cave_x
        inc     r13d
        cmp     r13d, CHUNK_SIZE
        jb      .cave_z

        ; 3. Minerais : amas sur une grille de 2 blocs, irréguliers (un bloc sur quatre manque)
        xor     r15d, r15d                      ; y
.ore_y:
        xor     r13d, r13d
.ore_z:
        xor     r12d, r12d
.ore_x:
        mov     eax, r15d
        shl     eax, 8
        mov     ecx, r13d
        shl     ecx, 4
        add     eax, ecx
        add     eax, r12d
        mov     rdi, [gen_base]
        add     rdi, rax
        cmp     byte [rdi], BLOCK_STONE
        jne     .ore_next
        mov     ecx, [gen_ox]
        add     ecx, r12d
        mov     edx, r15d
        mov     r8d, [gen_oz]
        add     r8d, r13d
        mov     r9d, [noise_seed]
        add     r9d, 0x5A17
        call    noise_hash
        test    eax, 3
        jz      .ore_next
        mov     ecx, [gen_ox]
        add     ecx, r12d
        sar     ecx, 1
        mov     edx, r15d
        sar     edx, 1
        mov     r8d, [gen_oz]
        add     r8d, r13d
        sar     r8d, 1
        mov     r9d, [noise_seed]
        add     r9d, 0x0BE5
        call    noise_hash
        and     eax, 1023
        mov     cl, BLOCK_CRYSTAL
        cmp     eax, 3
        jae     .not_crystal
        cmp     r15d, 14
        jb      .ore_put
.not_crystal:
        mov     cl, BLOCK_IRON
        cmp     eax, 11
        jae     .not_iron
        cmp     r15d, 36
        jb      .ore_put
.not_iron:
        mov     cl, BLOCK_COAL
        cmp     eax, 26
        jae     .ore_next
.ore_put:
        mov     [rdi], cl
.ore_next:
        inc     r12d
        cmp     r12d, CHUNK_SIZE
        jb      .ore_x
        inc     r13d
        cmp     r13d, CHUNK_SIZE
        jb      .ore_z
        inc     r15d
        cmp     r15d, WORLD_Y
        jb      .ore_y

        ; 4. Arbres : ceux de la colonne et ceux des voisines dont le feuillage déborde dessus
        mov     r12d, [gen_ox]
        sub     r12d, TREE_REACH                ; x du tronc
.tree_x:
        mov     r13d, [gen_oz]
        sub     r13d, TREE_REACH                ; z du tronc
.tree_z:
        mov     ecx, r12d
        mov     edx, r13d
        call    tree_at
        test    eax, eax
        jz      .tree_next
        mov     ecx, r12d
        mov     edx, eax
        mov     r8d, r13d
        call    place_tree
.tree_next:
        inc     r13d
        mov     eax, [gen_oz]
        add     eax, CHUNK_SIZE + TREE_REACH
        cmp     r13d, eax
        jl      .tree_z
        inc     r12d
        mov     eax, [gen_ox]
        add     eax, CHUNK_SIZE + TREE_REACH
        cmp     r12d, eax
        jl      .tree_x

        or      byte [rsi + CO_STATE], COL_GENERATED
        inc     dword [gen_columns]
        add     rsp, 48
        pop     r15
        pop     r14
        pop     r13
        pop     r12
        pop     rdi
        pop     rsi
        pop     rbx
        ret

; eax = column_info(ecx = x, edx = z) : hauteur du sol (nombre de blocs pleins) de la colonne de blocs ;
; ci_top, ci_under, ci_biome : bloc du dessus, blocs juste en dessous (3), biome.
column_info:
        push    rbx
        push    rsi
        push    rdi
        push    r14
        sub     rsp, 40
        cvtsi2ss xmm0, ecx
        movss   [gen_fx], xmm0
        cvtsi2ss xmm0, edx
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
        cmovg   r14d, eax
        ; biome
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
        mov     [ci_top], sil
        mov     [ci_under], dil
        mov     [ci_biome], bl
        mov     eax, r14d
        add     rsp, 40
        pop     r14
        pop     rdi
        pop     rsi
        pop     rbx
        ret

; eax = cave_at(ecx = x, edx = y, r8d = z) : 1 si une galerie passe par ce bloc.
cave_at:
        sub     rsp, 40
        cvtsi2ss xmm1, ecx
        mulss   xmm1, [scale_cave_xz]
        cvtsi2ss xmm2, edx
        mulss   xmm2, [scale_cave_y]
        cvtsi2ss xmm3, r8d
        mulss   xmm3, [scale_cave_xz]
        movss   [gen_cave_x], xmm1
        movss   [gen_cave_y], xmm2
        movss   [gen_cave_z], xmm3
        mov     ecx, CH_CAVE_A
        call    noise3
        mulss   xmm0, xmm0
        movss   [gen_cave_a], xmm0
        comiss  xmm0, [cave_radius2]
        jae     .solid                          ; déjà trop loin de la première surface
        mov     ecx, CH_CAVE_B
        movss   xmm1, [gen_cave_x]
        movss   xmm2, [gen_cave_y]
        movss   xmm3, [gen_cave_z]
        call    noise3
        mulss   xmm0, xmm0
        addss   xmm0, [gen_cave_a]
        comiss  xmm0, [cave_radius2]
        jae     .solid
        mov     eax, 1
        add     rsp, 40
        ret
.solid:
        xor     eax, eax
        add     rsp, 40
        ret

; eax = tree_at(ecx = x, edx = z) : y du pied de l'arbre s'il en pousse un sur cette colonne de blocs, 0 sinon.
; Ne dépend que de la graine et de (x, z) : chaque colonne voisine retrouve les mêmes arbres.
tree_at:
        push    rbx
        push    rsi
        push    rdi
        sub     rsp, 48
        mov     ebx, ecx
        mov     esi, edx
        xor     r8d, r8d
        mov     r9d, [noise_seed]
        add     r9d, 0x73EE
        call    noise_hash
        xor     edx, edx
        mov     ecx, 1000
        div     ecx
        cmp     edx, TREES_FOREST
        jae     .none                           ; (test rapide avant de calculer le terrain)
        mov     edi, edx                        ; tirage sur 1000
        mov     ecx, ebx
        mov     edx, esi
        call    column_info
        mov     [rsp + 40], eax                 ; h
        movzx   ecx, byte [ci_top]
        cmp     ecx, BLOCK_GRASS
        je      .soil
        cmp     ecx, BLOCK_SNOW
        jne     .none
.soil:
        cmp     eax, WORLD_Y - 8
        jae     .none
        mov     ecx, ebx                        ; pas sur le toit percé d'une grotte
        lea     edx, [rax - 1]
        mov     r8d, esi
        call    cave_at
        test    eax, eax
        jnz     .none
        cvtsi2ss xmm0, ebx
        movss   [gen_fx], xmm0
        cvtsi2ss xmm0, esi
        movss   [gen_fz], xmm0
        FBM2    CH_FOREST, scale_forest, 2
        mov     ecx, TREES_SPARSE
        comiss  xmm0, [forest_threshold]
        jbe     .density
        mov     ecx, TREES_FOREST
.density:
        cmp     edi, ecx
        jae     .none
        mov     eax, [rsp + 40]
        jmp     .done
.none:
        xor     eax, eax
.done:
        add     rsp, 48
        pop     rdi
        pop     rsi
        pop     rbx
        ret

; rax = gen_block(ecx = x, edx = y, r8d = z) : adresse du bloc s'il est dans la colonne en cours de
; génération, 0 sinon. Feuille ; utilise eax, r9, r10.
gen_block:
        xor     eax, eax
        cmp     edx, WORLD_Y
        jae     .done                           ; (y négatif : très grand en non signé)
        mov     r9d, ecx
        sub     r9d, [gen_ox]
        cmp     r9d, CHUNK_SIZE
        jae     .done
        mov     r10d, r8d
        sub     r10d, [gen_oz]
        cmp     r10d, CHUNK_SIZE
        jae     .done
        shl     r10d, 4
        or      r9d, r10d
        mov     eax, edx
        shl     eax, 8
        or      eax, r9d
        add     rax, [gen_base]
.done:
        ret

; place_tree(ecx = x, edx = y du pied, r8d = z) : tronc de 5 blocs, feuillage autour du sommet ; seuls les
; blocs de la colonne en cours de génération sont écrits.
place_tree:
        push    rbx
        push    rsi
        push    r12
        push    r13
        push    r14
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
        call    gen_block
        test    rax, rax
        jz      .leaf_next
        cmp     byte [rax], BLOCK_AIR
        jne     .leaf_next                      ; ne remplace que de l'air
        mov     byte [rax], BLOCK_LEAVES
.leaf_next:
        add     rsi, 3
        jmp     .leaf
.trunk:
        xor     ebx, ebx
.log:
        mov     ecx, r12d
        lea     edx, [r13 + rbx]
        mov     r8d, r14d
        call    gen_block
        test    rax, rax
        jz      .log_next
        mov     byte [rax], BLOCK_LOG
.log_next:
        inc     ebx
        cmp     ebx, 5
        jb      .log
        add     rsp, 32
        pop     r14
        pop     r13
        pop     r12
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

; Feuillage d'un arbre : décalages (x, y, z) depuis le pied du tronc, terminés par −128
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

neighbor_offsets:       db 1, 0,  -1, 0,  0, 1,  0, -1          ; (dx, dz) des 4 colonnes voisines

; Génération : réglages (échelles = 1 / taille des motifs en blocs)
        align   4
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
gen_ox:                 dd 0                    ; coin (x, z) de la colonne en cours de génération
gen_oz:                 dd 0
gen_columns:            dd 0                    ; colonnes générées depuis le début de la partie
ci_top:                 db 0                    ; résultats de column_info
ci_under:               db 0
ci_biome:               db 0
gen_heights:            times CHUNK_SIZE * CHUNK_SIZE db 0
        align   8
gen_base:               dq 0                    ; blocs de la colonne en cours de génération
world_blocks:           dq 0                    ; WIN_COLUMNS colonnes de 16 Kio
col_info:               dq 0                    ; WIN_COLUMNS cases de CO_SIZE octets
view_distance:          dd 0
center_cx:              dd 0                    ; colonne du joueur (world_update)
center_cz:              dd 0
ring_count:             dd 0
ring:                   times RING_SIDE * RING_SIDE dd 0
%endif
