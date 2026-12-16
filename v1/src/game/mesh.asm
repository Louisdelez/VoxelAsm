; mesh.asm — maillage des tronçons et leur dessin.
;
;   eax = mesh_init()           alloue la réserve de faces ; 1 = réussi
;   mesh_column(ecx = case, edx = cx, r8d = cz)   [rbp : contexte] maille les WORLD_CY tronçons d'une
;                               colonne générée et pas encore maillée (plusieurs cœurs à la fois possible)
;   mesh_free_column(ecx = case)                  rend leurs pages à la réserve
;   world_draw(rcx = matrice vue-projection sans la translation de la caméra, rdx = position de la caméra)
;                               dessine sur tous les cœurs (parallel_run) : l'écran est découpé en bandes
;                               de lignes, que les cœurs se partagent au fur et à mesure (draw_job)
;
; Maillage : la lumière de la colonne est d'abord calculée (light.asm) ; seules les faces visibles sont gardées
; (bloc opaque contre un bloc transparent : air, eau, torche ; eau contre de l'air, dans une seconde liste,
; maillée seulement si le tronçon contient de l'eau), avec la lumière de leurs 4 coins. Les faces voisines de
; même orientation, de même texture et de même lumière sont fusionnées en rectangles, le long d'un axe
; seulement si leur lumière ne varie pas le long de cet axe (un rectangle ne peut pas répéter un dégradé)
; (« maillage glouton ») : pour chaque
; orientation et chaque tranche de 16 × 16 faces, on prend la première face libre, on l'étend le plus
; loin possible sur la ligne, puis sur les lignes suivantes tant qu'elles sont pleines sur cette largeur.
; La texture se répète sur le rectangle (le rasteriseur fait boucler les coordonnées de texture).
;
; Une face (« quad », QUAD_SIZE octets) : coin de départ (x, y, z) dans le tronçon, étendue (sx, sy, sz)
; en blocs (1 sur l'axe de la normale), orientation (0 +X, 1 −X, 2 +Y, 3 −Y, 4 +Z, 5 −Z), texture, puis
; la lumière de ses 4 coins (ciel, torches : 0 … 255, dans l'ordre des coins de cube_faces).
; Torches : 5 faces d'orientation 6 + (0, 1, 2, 4, 5), d'étendue nulle, dessinées comme un bâton de
; 2/16 × 10/16 × 2/16 au milieu de la case (torch_box).
;
; Les faces d'un tronçon sont rangées dans des pages de PAGE_BYTES octets chaînées entre elles (pointeur
; vers la suivante au début de la page), prises dans une réserve de MESH_PAGES pages et rendues quand le
; tronçon est remaillé ou s'éloigne : la mémoire suit ce qui est chargé, sans trous ni déplacements.
;
; Dessin : les colonnes sont parcourues du plus proche au plus lointain (table ring de world.asm), ce qui
; fait rejeter les pixels cachés par le test de profondeur avant qu'ils soient texturés ; un tronçon est
; éliminé si ses 8 coins sont du mauvais côté d'un même plan du champ de vision.
; Chaque cœur parcourt tous les tronçons pour sa bande, avec un champ de vision réduit à la bande : les
; tronçons et les triangles hors de la bande sont éliminés tôt.
; Les positions sont relatives à la caméra (coordonnées entières des tronçons moins la position de la
; caméra) : les flottants restent précis même loin de l'origine ;
; une face est éliminée si la caméra est derrière son plan (avant toute transformation). Les coins d'une
; face sont transformés par la matrice vue-projection de façon incrémentale :
; P = M·(origine du tronçon) + x·colonne0 + y·colonne1 + z·colonne2.

%define QUAD_SIZE       16
%define Q_X             0
%define Q_Y             1
%define Q_Z             2
%define Q_SX            3
%define Q_SY            4
%define Q_SZ            5
%define Q_DIR           6
%define Q_TEX           7
%define Q_LIGHT         8                       ; 4 × (ciel, torches)
%define DIR_TORCH       6                       ; orientations 6 … 11 : faces de torche
%define PAGE_BYTES      4096
%define PAGE_QUADS      ((PAGE_BYTES - 8) / QUAD_SIZE)  ; 255 faces après le pointeur vers la page suivante
%define MESH_PAGES      8192                    ; réserve : 32 Mio

; Descripteur de tronçon (CH_SIZE octets) : tronçon cy de la case s au numéro s × WORLD_CY + cy.
; Deux listes de faces de même forme : les blocs pleins, puis l'eau (dessinée à part, transparente).
%define CH_PAGES        0                       ; u64 première page (0 : aucune face)
%define CH_COUNT        8                       ; u32 nombre de faces
%define CH_LIST         16                      ; taille d'une liste
%define CH_WATER        CH_LIST                 ; liste de l'eau (CH_WATER + CH_PAGES, CH_WATER + CH_COUNT)
%define CH_SIZE         (2 * CH_LIST)
%define BANDS_PER_CORE  2                       ; bandes d'écran par cœur (partage du travail)
%define BANDS_MAX       24

%ifdef PART_CODE                                ; macros : définies une seule fois
; PAGE_LOCK : prend le verrou de la réserve de pages (utilise r10)
%macro PAGE_LOCK 0
%%try:
        mov     r10d, 1
        xchg    r10d, [page_lock]               ; (xchg avec la mémoire est verrouillé)
        test    r10d, r10d
        jz      %%taken
        pause
        jmp     %%try
%%taken:
%endmacro
%endif

%ifdef PART_CODE

mesh_init:
        sub     rsp, 40
        mov     ecx, WORLD_CHUNKS * CH_SIZE
        call    platform_alloc
        test    rax, rax
        jz      .fail
        mov     [chunk_desc], rax
        mov     ecx, MESH_PAGES * PAGE_BYTES
        call    platform_alloc
        test    rax, rax
        jz      .fail
        ; toutes les pages dans la liste des pages libres
        mov     ecx, MESH_PAGES
        xor     edx, edx
.page:
        mov     [rax], rdx
        mov     rdx, rax
        add     rax, PAGE_BYTES
        dec     ecx
        jnz     .page
        mov     [page_free], rdx
        mov     eax, 1
        add     rsp, 40
        ret
.fail:
        xor     eax, eax
        add     rsp, 40
        ret

mesh_column:
        push    rbx
        push    rsi
        push    rdi
        push    r12
        sub     rsp, 40
        mov     ebx, ecx
        push    rdx
        push    r8
        mov     ecx, edx
        mov     edx, r8d
        sub     rsp, 32
        call    light_compute
        add     rsp, 32
        pop     r8
        pop     rdx
        shl     edx, CHUNK_SHIFT
        mov     [rbp + C_mesh_ox], edx
        shl     r8d, CHUNK_SHIFT
        mov     [rbp + C_mesh_oz], r8d
        mov     rdi, [chunk_desc]
        mov     eax, ebx
        shl     eax, 7                          ; × WORLD_CY × CH_SIZE
        add     rdi, rax
        xor     esi, esi                        ; cy
.chunk:
        mov     eax, esi
        shl     eax, CHUNK_SHIFT
        mov     [rbp + C_mesh_oy], eax
        mov     dword [rbp + C_mesh_water], 0
        xor     r12d, r12d                      ; passe : 0 blocs pleins, 1 eau
.pass:
        mov     [rbp + C_mesh_pass], r12d
        mov     eax, r12d
        shl     eax, 4                          ; × CH_LIST
        lea     rax, [rdi + rax + CH_PAGES]     ; la première page s'accrochera ici
        mov     [rbp + C_mesh_link], rax
        mov     qword [rax], 0
        mov     dword [rax + CH_COUNT - CH_PAGES], 0
        mov     dword [rbp + C_mesh_left], 0
        mov     dword [rbp + C_mesh_count], 0
        test    r12d, r12d
        jz      .mesh
        cmp     dword [rbp + C_mesh_water], 0
        je      .passes_done                    ; pas d'eau dans ce tronçon
.mesh:
        call    mesh_chunk
        mov     eax, r12d
        shl     eax, 4
        mov     ecx, [rbp + C_mesh_count]
        mov     [rdi + rax + CH_COUNT], ecx
        lock add [mesh_quads], ecx
        inc     r12d
        cmp     r12d, 2
        jb      .pass
.passes_done:
        add     rdi, CH_SIZE
        inc     esi
        cmp     esi, WORLD_CY
        jb      .chunk
        mov     rax, [col_info]
        shl     ebx, 4
        or      byte [rax + rbx + CO_STATE], COL_MESHED
        add     rsp, 40
        pop     r12
        pop     rdi
        pop     rsi
        pop     rbx
        ret

; Feuille : utilise eax, ecx, edx, r8, r9, r10. (Cœur principal seulement, mais sous verrou comme
; l'allocation.)
mesh_free_column:
        mov     rax, [col_info]
        mov     edx, ecx
        shl     edx, 4
        and     byte [rax + rdx + CO_STATE], 0xFF ^ COL_MESHED
        mov     rdx, [chunk_desc]
        mov     eax, ecx
        shl     eax, 7                          ; × WORLD_CY × CH_SIZE
        add     rdx, rax
        mov     ecx, WORLD_CY * 2               ; listes (blocs pleins et eau de chaque tronçon)
.chunk:
        mov     eax, [rdx + CH_COUNT]
        lock sub [mesh_quads], eax
        mov     dword [rdx + CH_COUNT], 0
        mov     rax, [rdx + CH_PAGES]
        mov     qword [rdx + CH_PAGES], 0
        test    rax, rax
        jz      .next
        PAGE_LOCK
.page:
        mov     r8, [rax]                       ; page suivante
        mov     r9, [page_free]
        mov     [rax], r9
        mov     [page_free], rax
        dec     dword [pages_used]
        mov     rax, r8
        test    rax, rax
        jnz     .page
        mov     dword [page_lock], 0
.next:
        add     rdx, CH_LIST
        dec     ecx
        jnz     .chunk
        ret

; mesh_chunk() : maille le tronçon d'origine (mesh_ox, mesh_oy, mesh_oz) ; ajoute ses faces à la chaîne de
; pages commencée en mesh_link (mesh_left places dans la page en cours, à mesh_write).
mesh_chunk:
        push    rbx
        push    rsi
        push    rdi
        push    r12
        push    r13
        push    r14
        push    r15
        sub     rsp, 32
        xor     r12d, r12d                      ; orientation
.direction:
        lea     rax, [dir_axes]
        lea     rax, [rax + r12*4]
        movzx   ecx, byte [rax]
        mov     [rbp + C_axis_n], ecx
        movzx   ecx, byte [rax + 1]
        mov     [rbp + C_axis_a], ecx
        movzx   ecx, byte [rax + 2]
        mov     [rbp + C_axis_b], ecx
        lea     rax, [dir_normal]
        lea     rax, [rax + r12*4]
        movsx   ecx, byte [rax]
        mov     [rbp + C_normal_x], ecx
        movsx   ecx, byte [rax + 1]
        mov     [rbp + C_normal_y], ecx
        movsx   ecx, byte [rax + 2]
        mov     [rbp + C_normal_z], ecx
        lea     rax, [dir_slot]
        movzx   eax, byte [rax + r12]
        mov     [rbp + C_face_slot_cur], eax
        xor     r13d, r13d                      ; tranche
.slice:
        ; 1. Masque 16 × 16 : texture + 1 des faces visibles de la tranche (+ 0x80 si la lumière de ses coins
        ;    varie le long de l'axe a, + 0x40 le long de b), 0 sinon ; lumière des coins dans C_mesh_light
        lea     rdi, [rbp + C_mesh_mask]
        xor     r15d, r15d                      ; j (axe b)
.mask_row:
        xor     r14d, r14d                      ; i (axe a)
.mask_cell:
        lea     rsi, [rbp + C_mesh_pos]
        mov     eax, [rbp + C_axis_n]
        mov     [rsi + rax*4], r13d
        mov     eax, [rbp + C_axis_a]
        mov     [rsi + rax*4], r14d
        mov     eax, [rbp + C_axis_b]
        mov     [rsi + rax*4], r15d
        mov     ecx, [rbp + C_mesh_pos]
        add     ecx, [rbp + C_mesh_ox]
        mov     edx, [rbp + C_mesh_pos + 4]
        add     edx, [rbp + C_mesh_oy]
        mov     r8d, [rbp + C_mesh_pos + 8]
        add     r8d, [rbp + C_mesh_oz]
        call    world_get
        xor     ebx, ebx
        test    eax, eax
        jz      .store
        mov     esi, eax                        ; bloc
        cmp     esi, BLOCK_TORCH
        je      .torch
        add     ecx, [rbp + C_normal_x]
        add     edx, [rbp + C_normal_y]
        add     r8d, [rbp + C_normal_z]
        cmp     esi, BLOCK_WATER
        je      .water_block
        cmp     dword [rbp + C_mesh_pass], 0
        jne     .store                          ; passe de l'eau : rien d'autre
        call    world_get                       ; voisin dans la direction de la face
        lea     rcx, [block_opaque]
        cmp     byte [rcx + rax], 0
        jne     .store                          ; couvert : face invisible
        jmp     .visible                        ; (vue à travers l'air, l'eau, une torche)
.water_block:
        mov     dword [rbp + C_mesh_water], 1
        cmp     dword [rbp + C_mesh_pass], 0
        je      .store                          ; l'eau a sa propre passe
        call    world_get
        test    eax, eax
        jz      .visible
        cmp     eax, BLOCK_TORCH
        jne     .store                          ; seulement contre de l'air (ou une torche)
        jmp     .visible
.torch:                                         ; ses faces, une fois (première orientation, première passe)
        test    r12d, r12d
        jnz     .store
        cmp     dword [rbp + C_mesh_pass], 0
        jne     .store
        call    emit_torch
        jmp     .store
.visible:
        mov     ecx, r12d
        call    face_light
        mov     r8d, edx                        ; axes le long desquels la lumière varie
        mov     edx, r15d
        shl     edx, 4
        add     edx, r14d
        mov     [rbp + C_mesh_light + rdx*8], rax
        lea     rax, [block_textures]
        lea     rax, [rax + rsi*4]
        mov     ecx, [rbp + C_face_slot_cur]
        movzx   ebx, byte [rax + rcx]
        inc     ebx
        or      ebx, r8d
.store:
        mov     [rdi], bl
        inc     rdi
        inc     r14d
        cmp     r14d, CHUNK_SIZE
        jb      .mask_cell
        inc     r15d
        cmp     r15d, CHUNK_SIZE
        jb      .mask_row

        ; 2. Rectangles : première case non vide, étendue en largeur puis en hauteur (même masque, même lumière)
        lea     rsi, [rbp + C_mesh_mask]
        xor     r15d, r15d                      ; j
.greedy_row:
        xor     r14d, r14d                      ; i
.greedy_cell:
        mov     eax, r15d
        shl     eax, 4
        add     eax, r14d
        movzx   ebx, byte [rsi + rax]           ; texture + 1 (+ 0x80)
        test    ebx, ebx
        jz      .greedy_next
        mov     r11, [rbp + C_mesh_light + rax*8]
        mov     ecx, 1                          ; largeur
        mov     edi, 1                          ; hauteur
        test    bl, 0x80
        jnz     .heighten                       ; la lumière varie le long de a : pas d'élargissement
.widen:
        lea     edx, [r14 + rcx]
        cmp     edx, CHUNK_SIZE
        jae     .heighten
        lea     edx, [rax + rcx]
        cmp     [rsi + rdx], bl
        jne     .heighten
        cmp     [rbp + C_mesh_light + rdx*8], r11
        jne     .heighten
        inc     ecx
        jmp     .widen
.heighten:
        test    bl, 0x40
        jnz     .emit                           ; … le long de b : une seule ligne
        lea     edx, [r15 + rdi]
        cmp     edx, CHUNK_SIZE
        jae     .emit
        shl     edx, 4
        add     edx, r14d                       ; début de la ligne candidate
        xor     r8d, r8d
.check_row:
        lea     r9d, [rdx + r8]
        cmp     [rsi + r9], bl
        jne     .emit
        cmp     [rbp + C_mesh_light + r9*8], r11
        jne     .emit
        inc     r8d
        cmp     r8d, ecx
        jb      .check_row
        inc     edi
        jmp     .heighten
.emit:
        ; efface le rectangle du masque
        xor     r8d, r8d                        ; ligne
.clear_row:
        lea     edx, [r15 + r8]
        shl     edx, 4
        add     edx, r14d
        xor     r9d, r9d
.clear_cell:
        lea     r10d, [rdx + r9]
        mov     byte [rsi + r10], 0
        inc     r9d
        cmp     r9d, ecx
        jb      .clear_cell
        inc     r8d
        cmp     r8d, edi
        jb      .clear_row
        lea     r9, [rbp + C_mesh_pos]                  ; coin de départ : (n = tranche, a = i, b = j)
        mov     eax, [rbp + C_axis_n]
        mov     [r9 + rax*4], r13d
        mov     eax, [rbp + C_axis_a]
        mov     [r9 + rax*4], r14d
        mov     eax, [rbp + C_axis_b]
        mov     [r9 + rax*4], r15d
        lea     r9, [rbp + C_mesh_ext]                  ; étendue : (n = 1, a = largeur, b = hauteur)
        mov     eax, [rbp + C_axis_n]
        mov     dword [r9 + rax*4], 1
        mov     eax, [rbp + C_axis_a]
        mov     [r9 + rax*4], ecx
        mov     eax, [rbp + C_axis_b]
        mov     [r9 + rax*4], edi
        mov     ecx, r12d
        mov     edx, ebx
        and     edx, 0x3F
        dec     edx
        mov     r8, r11
        call    emit_quad
.greedy_next:
        inc     r14d
        cmp     r14d, CHUNK_SIZE
        jb      .greedy_cell
        inc     r15d
        cmp     r15d, CHUNK_SIZE
        jb      .greedy_row

        inc     r13d
        cmp     r13d, CHUNK_SIZE
        jb      .slice
        inc     r12d
        cmp     r12d, 6
        jb      .direction
        add     rsp, 32
        pop     r15
        pop     r14
        pop     r13
        pop     r12
        pop     rdi
        pop     rsi
        pop     rbx
        ret

; emit_quad(ecx = orientation, edx = texture, r8 = lumière des coins) [rbp : C_mesh_pos, C_mesh_ext] : ajoute une
; face à la chaîne du tronçon (nouvelle page si la page en cours est pleine). Feuille : rax, r9 … r11.
emit_quad:
        cmp     dword [rbp + C_mesh_left], 0
        jne     .room
        PAGE_LOCK
        mov     r11, [page_free]
        test    r11, r11
        jz      .pool_full
        mov     r9, [r11]
        mov     [page_free], r9
        inc     dword [pages_used]
        mov     dword [page_lock], 0
        mov     qword [r11], 0
        mov     r9, [rbp + C_mesh_link]
        mov     [r9], r11                       ; accrochée à la fin de la chaîne
        mov     [rbp + C_mesh_link], r11
        add     r11, 8
        mov     [rbp + C_mesh_write], r11
        mov     dword [rbp + C_mesh_left], PAGE_QUADS
.room:
        mov     r11, [rbp + C_mesh_write]
        mov     al, [rbp + C_mesh_pos]
        mov     [r11 + Q_X], al
        mov     al, [rbp + C_mesh_pos + 4]
        mov     [r11 + Q_Y], al
        mov     al, [rbp + C_mesh_pos + 8]
        mov     [r11 + Q_Z], al
        mov     al, [rbp + C_mesh_ext]
        mov     [r11 + Q_SX], al
        mov     al, [rbp + C_mesh_ext + 4]
        mov     [r11 + Q_SY], al
        mov     al, [rbp + C_mesh_ext + 8]
        mov     [r11 + Q_SZ], al
        mov     [r11 + Q_DIR], cl
        mov     [r11 + Q_TEX], dl
        mov     [r11 + Q_LIGHT], r8
        add     qword [rbp + C_mesh_write], QUAD_SIZE
        dec     dword [rbp + C_mesh_left]
        inc     dword [rbp + C_mesh_count]
        ret
.pool_full:
        mov     dword [page_lock], 0
        mov     byte [mesh_full], 1             ; réserve pleine : face abandonnée
        ret

; emit_torch() [rbp : C_mesh_pos = case de la torche dans le tronçon] : ses 5 faces, éclairées par la torche.
emit_torch:
        push    rbx
        push    rsi
        sub     rsp, 40
        mov     ecx, [rbp + C_mesh_pos]
        mov     edx, [rbp + C_mesh_pos + 4]
        add     edx, [rbp + C_mesh_oy]
        mov     r8d, [rbp + C_mesh_pos + 8]
        call    cell_light
        shr     eax, 4
        lea     rcx, [light_curve]
        movzx   esi, byte [rcx + rax]           ; ciel
        or      esi, 0xFF00                     ; torche : pleine lumière
        mov     rax, 0x0001000100010001
        imul    rsi, rax                        ; les 4 coins
        xor     eax, eax
        mov     [rbp + C_mesh_ext], eax
        mov     [rbp + C_mesh_ext + 4], eax
        mov     [rbp + C_mesh_ext + 8], eax
        lea     rbx, [torch_dirs]
.face:
        movzx   ecx, byte [rbx]
        mov     edx, TEX_TORCH
        mov     r8, rsi
        call    emit_quad
        inc     rbx
        cmp     byte [rbx], 0
        jne     .face
        add     rsp, 40
        pop     rsi
        pop     rbx
        ret

; --- Dessin ---------------------------------------------------------------------------------

; CORNER_CLIP : xmm0 = base + xmm1·col0 + xmm2·col1 + xmm3·col2 (xmm1..3 : scalaires en composante 0)
%macro CORNER_CLIP 0
        shufps  xmm1, xmm1, 0
        mulps   xmm1, [vp_col0]
        shufps  xmm2, xmm2, 0
        mulps   xmm2, [vp_col1]
        shufps  xmm3, xmm3, 0
        mulps   xmm3, [vp_col2]
        movaps  xmm0, [rbp + C_chunk_base]
        addps   xmm0, xmm1
        addps   xmm0, xmm2
        addps   xmm0, xmm3
%endmacro

world_draw:
        push    rbx
        push    rsi
        sub     rsp, 40
        ; données communes à tous les cœurs : matrice, caméra, ordre des tronçons, bandes
        movups  xmm0, [rcx]
        movaps  [vp_col0], xmm0
        movups  xmm0, [rcx + 16]
        movaps  [vp_col1], xmm0
        movups  xmm0, [rcx + 32]
        movaps  [vp_col2], xmm0
        movups  xmm0, [rcx + 48]
        movaps  [vp_col3], xmm0
        movss   xmm0, [rdx]                     ; caméra : parties entière et fractionnaire
        FLOOR   xmm0, eax, xmm1
        mov     [cam_int], eax
        movss   [cam_frac], xmm0
        movss   xmm0, [rdx + 4]
        FLOOR   xmm0, eax, xmm1
        mov     [cam_int + 4], eax
        movss   [cam_frac + 4], xmm0
        movss   xmm0, [rdx + 8]
        FLOOR   xmm0, eax, xmm1
        mov     [cam_int + 8], eax
        movss   [cam_frac + 8], xmm0
        mov     eax, [cam_int]
        sar     eax, CHUNK_SHIFT
        mov     [center_cx], eax
        mov     eax, [cam_int + 8]
        sar     eax, CHUNK_SHIFT
        mov     [center_cz], eax
        ; tronçons d'une colonne : du haut vers le bas si la caméra est dans la moitié haute du monde
        xor     eax, eax
        cmp     dword [cam_int + 4], WORLD_Y / 2
        jl      .order
        mov     eax, WORLD_CY - 1
.order:
        mov     [draw_flip], eax
        mov     eax, [view_distance]
        mov     ecx, eax
        imul    ecx, eax
        add     ecx, eax
        mov     [draw_limit], ecx               ; distance² limite
        call    platform_cores
        mov     ebx, eax
        cmp     eax, 1
        je      .bands                          ; un seul cœur : une seule bande
        imul    eax, eax, BANDS_PER_CORE
        mov     ecx, BANDS_MAX
        cmp     eax, ecx
        cmova   eax, ecx
.bands:
        mov     [band_count], eax
        mov     ecx, eax
        mov     eax, VIEW_H + 0
        add     eax, ecx
        dec     eax
        xor     edx, edx
        div     ecx
        mov     [band_rows], eax                ; ⌈VIEW_H / bandes⌉
        mov     dword [band_next], 0
        lea     rcx, [draw_job]
        xor     edx, edx
        call    parallel_run
        ; sommes des compteurs des cœurs (affichage)
        xor     eax, eax
        mov     [raster_drawn], eax
        mov     [raster_culled], eax
        mov     [raster_clipped], eax
        mov     [chunks_drawn], eax
        mov     [quads_drawn], eax
        xor     esi, esi
.sum:
        mov     ecx, esi
        call    context_of
        mov     ecx, [rax + C_raster_drawn]
        add     [raster_drawn], ecx
        mov     ecx, [rax + C_raster_culled]
        add     [raster_culled], ecx
        mov     ecx, [rax + C_raster_clipped]
        add     [raster_clipped], ecx
        mov     ecx, [rax + C_chunks_drawn]
        add     [chunks_drawn], ecx
        mov     ecx, [rax + C_quads_drawn]
        add     [quads_drawn], ecx
        inc     esi
        cmp     esi, ebx
        jb      .sum
        add     rsp, 40
        pop     rsi
        pop     rbx
        ret

; draw_job(rcx = inutilisé, edx = numéro du cœur) : prend des bandes d'écran tant qu'il en reste et y
; dessine les tronçons visibles, du plus proche au plus lointain.
draw_job:
        push    rbx
        push    rbp
        push    rsi
        push    rdi
        push    r12
        push    r13
        push    r14
        push    r15
        sub     rsp, 40
        mov     ecx, edx
        call    context_of
        mov     rbp, rax
        xor     eax, eax
        mov     [rbp + C_chunks_drawn], eax     ; compteurs de ce cœur, cumulés sur ses bandes
        mov     [rbp + C_quads_drawn], eax
        mov     [rbp + C_raster_drawn], eax
        mov     [rbp + C_raster_culled], eax
        mov     [rbp + C_raster_clipped], eax
.band:
        mov     eax, 1
        lock xadd [band_next], eax
        cmp     eax, [band_count]
        jae     .finished
        mov     ecx, eax
        imul    ecx, [band_rows]                ; première ligne
        lea     edx, [rcx - 1]
        add     edx, [band_rows]
        mov     eax, VIEW_H - 1
        cmp     edx, eax
        cmova   edx, eax                        ; dernière ligne
        ; (raster_band remet les compteurs du rasteriseur à zéro : on garde ceux des bandes précédentes)
        mov     r12d, [rbp + C_raster_drawn]
        mov     r13d, [rbp + C_raster_culled]
        mov     r14d, [rbp + C_raster_clipped]
        call    raster_band
        add     [rbp + C_raster_drawn], r12d
        add     [rbp + C_raster_culled], r13d
        add     [rbp + C_raster_clipped], r14d
        call    draw_band
        jmp     .band
.finished:
        add     rsp, 40
        pop     r15
        pop     r14
        pop     r13
        pop     r12
        pop     rdi
        pop     rsi
        pop     rbp
        pop     rbx
        ret

; draw_band() [rbp : contexte, bande déjà choisie] : les tronçons maillés à moins de la distance de vue,
; colonne par colonne en s'éloignant de la caméra ; puis l'eau, des colonnes lointaines aux proches
; (mélangée à ce qui est derrière, sans écrire la profondeur).
draw_band:
        push    rbx
        push    rsi
        push    rdi
        push    r12
        push    r13
        push    r14
        push    r15
        sub     rsp, 32
        mov     r12d, [draw_limit]
        mov     dword [rbp + C_raster_blend], 0
        xor     ebx, ebx                        ; entrée de ring
.column:
        cmp     ebx, [ring_count]
        jae     .water
        lea     rax, [ring]
        mov     eax, [rax + rbx*4]
        RING_ENTRY r8d
        cmp     r8d, r12d
        ja      .water
        mov     [rbp + C_draw_cx], ecx
        mov     [rbp + C_draw_cz], edx
        call    column_state
        test    eax, COL_MESHED
        jz      .next_column
        mov     [rbp + C_draw_slot], r10d
        xor     r14d, r14d                      ; k : cy = k xor draw_flip
.chunk:
        mov     ecx, r14d
        xor     ecx, [draw_flip]
        xor     edx, edx                        ; liste des blocs pleins
        call    draw_chunk
        inc     r14d
        cmp     r14d, WORLD_CY
        jb      .chunk
.next_column:
        inc     ebx
        jmp     .column
.water:                                         ; ebx = colonnes à portée
        mov     dword [rbp + C_raster_blend], 1
.water_column:
        dec     ebx
        js      .done
        lea     rax, [ring]
        mov     eax, [rax + rbx*4]
        RING_ENTRY r8d
        mov     [rbp + C_draw_cx], ecx
        mov     [rbp + C_draw_cz], edx
        call    column_state
        test    eax, COL_MESHED
        jz      .water_column
        mov     [rbp + C_draw_slot], r10d
        mov     r14d, WORLD_CY - 1
.water_chunk:
        mov     ecx, r14d
        xor     ecx, [draw_flip]
        mov     edx, CH_WATER
        call    draw_chunk
        dec     r14d
        jns     .water_chunk
        jmp     .water_column
.done:
        mov     dword [rbp + C_raster_blend], 0
        add     rsp, 32
        pop     r15
        pop     r14
        pop     r13
        pop     r12
        pop     rdi
        pop     rsi
        pop     rbx
        ret

; draw_chunk(ecx = cy, edx = liste : 0 ou CH_WATER) [rbp : C_draw_cx, C_draw_slot, C_draw_cz] : les faces de
; cette liste du tronçon, s'il est dans le champ de vision de la bande.
draw_chunk:
        push    rsi
        push    rdi
        push    r15
        sub     rsp, 32
        mov     r8d, ecx
        mov     eax, [rbp + C_draw_slot]
        shl     eax, 2
        add     eax, ecx
        shl     eax, 5                          ; × CH_SIZE
        mov     rdi, [chunk_desc]
        add     rdi, rax
        add     rdi, rdx
        cmp     dword [rdi + CH_COUNT], 0
        je      .done
        mov     ecx, [rbp + C_draw_cx]
        mov     edx, r8d
        mov     r8d, [rbp + C_draw_cz]
        call    chunk_setup
        ; élimination : les 8 coins du tronçon hors d'un même plan du champ de vision (de la bande)
        mov     r15d, 0xFFFF                    ; ET des codes de sortie des coins
        xor     esi, esi                        ; coin
.box_corner:
        xorps   xmm1, xmm1
        xorps   xmm2, xmm2
        xorps   xmm3, xmm3
        test    esi, 1
        jz      .box_y
        movss   xmm1, [f16]
.box_y:
        test    esi, 2
        jz      .box_z
        movss   xmm2, [f16]
.box_z:
        test    esi, 4
        jz      .box_clip
        movss   xmm3, [f16]
.box_clip:
        CORNER_CLIP
        movaps  [rbp + C_box_vertex], xmm0
        push    rsi
        sub     rsp, 8
        lea     rsi, [rbp + C_box_vertex]
        call    outcode
        add     rsp, 8
        pop     rsi
        and     r15d, eax
        jz      .visible                        ; un coin du bon côté de chaque plan
        inc     esi
        cmp     esi, 8
        jb      .box_corner
        jmp     .done
.visible:
        cmp     dword [rbp + C_raster_blend], 0
        jne     .counted
        inc     dword [rbp + C_chunks_drawn]
.counted:
        movaps  xmm0, [rbp + C_chunk_origin]    ; caméra vue depuis le coin du tronçon
        xorps   xmm0, [sign_all]
        movaps  [rbp + C_camera_local], xmm0
        mov     r15d, [rdi + CH_COUNT]          ; faces restantes
        mov     rdi, [rdi + CH_PAGES]
.page:
        lea     rsi, [rdi + 8]
        mov     eax, PAGE_QUADS
        cmp     r15d, eax
        cmovb   eax, r15d
        sub     r15d, eax
        mov     [rbp + C_draw_left], eax
.quad:
        call    draw_quad
        add     rsi, QUAD_SIZE
        dec     dword [rbp + C_draw_left]
        jnz     .quad
        mov     rdi, [rdi]
        test    r15d, r15d
        jnz     .page
.done:
        add     rsp, 32
        pop     r15
        pop     rdi
        pop     rsi
        ret

; chunk_setup(ecx = cx, edx = cy, r8d = cz) : chunk_origin = coin du tronçon relatif à la caméra (x, y, z, 0),
; chunk_base = M·(origine, 1). Feuille ; utilise ecx, edx, r8, xmm0..xmm3.
chunk_setup:
        shl     ecx, CHUNK_SHIFT
        sub     ecx, [cam_int]
        cvtsi2ss xmm1, ecx
        subss   xmm1, [cam_frac]
        shl     edx, CHUNK_SHIFT
        sub     edx, [cam_int + 4]
        cvtsi2ss xmm2, edx
        subss   xmm2, [cam_frac + 4]
        shl     r8d, CHUNK_SHIFT
        sub     r8d, [cam_int + 8]
        cvtsi2ss xmm3, r8d
        subss   xmm3, [cam_frac + 8]
        movss   [rbp + C_chunk_origin], xmm1
        movss   [rbp + C_chunk_origin + 4], xmm2
        movss   [rbp + C_chunk_origin + 8], xmm3
        mov     dword [rbp + C_chunk_origin + 12], 0
        shufps  xmm1, xmm1, 0
        mulps   xmm1, [vp_col0]
        shufps  xmm2, xmm2, 0
        mulps   xmm2, [vp_col1]
        shufps  xmm3, xmm3, 0
        mulps   xmm3, [vp_col2]
        movaps  xmm0, [vp_col3]
        addps   xmm0, xmm1
        addps   xmm0, xmm2
        addps   xmm0, xmm3
        movaps  [rbp + C_chunk_base], xmm0
        ret

; draw_quad(rsi = face) : appelée par world_draw (préserve rbx, rsi, r12, r13 ; utilise rdi, r14, r15).
draw_quad:
        push    rdi
        push    r14
        push    r15
        sub     rsp, 32
        movzx   r14d, byte [rsi + Q_DIR]
        mov     dword [rbp + C_quad_torch], 0
        cmp     r14d, DIR_TORCH
        jb      .cube
        sub     r14d, DIR_TORCH
        mov     dword [rbp + C_quad_torch], 1
.cube:
        ; face tournée vers la caméra ? distance au plan = caméra[n] − (coin[n] + 1 si normale positive)
        lea     rax, [dir_axes]
        movzx   ecx, byte [rax + r14*4]         ; axe de la normale
        movzx   eax, byte [rsi + rcx]           ; coin[n]
        cmp     dword [rbp + C_quad_torch], 0
        jne     .torch_plane
        mov     edx, r14d
        and     edx, 1                          ; 0 : normale positive
        xor     edx, 1
        add     eax, edx
        cvtsi2ss xmm0, eax
        jmp     .plane
.torch_plane:                                   ; (plan d'une face de la torche, à l'intérieur de la case)
        cvtsi2ss xmm0, eax
        lea     rax, [torch_plane]
        addss   xmm0, [rax + r14*4]
.plane:
        lea     rax, [rbp + C_camera_local]
        movss   xmm1, [rax + rcx*4]
        subss   xmm1, xmm0
        test    r14d, 1
        jz      .positive
        xorps   xmm1, [sign_mask]
.positive:
        xorps   xmm0, xmm0
        comiss  xmm1, xmm0
        jbe     .done                           ; caméra derrière (ou dans) le plan
        ; les 4 coins : position projetée et coordonnées de texture
        mov     dword [rbp + C_quad_out], 0xFFFF
        lea     rdi, [rbp + C_quad_vertices]
        xor     r15d, r15d
.corner:
        lea     rax, [cube_faces]
        lea     rax, [rax + r14*4]
        movzx   eax, byte [rax + r15]           ; coin du cube : bits x, y, z
        movzx   ecx, byte [rsi + Q_X]
        movzx   edx, byte [rsi + Q_SX]
        test    eax, 1
        jz      .cx
        add     ecx, edx
.cx:
        cvtsi2ss xmm1, ecx
        movzx   ecx, byte [rsi + Q_Y]
        movzx   edx, byte [rsi + Q_SY]
        test    eax, 2
        jz      .cy
        add     ecx, edx
.cy:
        cvtsi2ss xmm2, ecx
        movzx   ecx, byte [rsi + Q_Z]
        movzx   edx, byte [rsi + Q_SZ]
        test    eax, 4
        jz      .cz
        add     ecx, edx
.cz:
        cvtsi2ss xmm3, ecx
        cmp     dword [rbp + C_quad_torch], 0
        je      .box_done
        lea     rcx, [torch_box]                ; torche : coin du bâton
        mov     edx, eax
        and     edx, 1
        addss   xmm1, [rcx + rdx*4]
        mov     edx, eax
        shr     edx, 1
        and     edx, 1
        addss   xmm2, [rcx + 8 + rdx*4]
        mov     edx, eax
        shr     edx, 2
        and     edx, 1
        addss   xmm3, [rcx + 16 + rdx*4]
.box_done:
        ; brouillard : (distance à la caméra − fog_start) × fog_scale
        movss   xmm4, xmm1
        addss   xmm4, [rbp + C_chunk_origin]
        mulss   xmm4, xmm4
        movss   xmm5, xmm2
        addss   xmm5, [rbp + C_chunk_origin + 4]
        mulss   xmm5, xmm5
        addss   xmm4, xmm5
        movss   xmm5, xmm3
        addss   xmm5, [rbp + C_chunk_origin + 8]
        mulss   xmm5, xmm5
        addss   xmm4, xmm5
        sqrtss  xmm4, xmm4
        subss   xmm4, [fog_start]
        mulss   xmm4, [fog_scale]
        CORNER_CLIP
        movups  [rdi + CV_X], xmm0
        movss   [rdi + CV_S], xmm4
        push    rsi
        mov     rsi, rdi
        call    outcode                         ; (hors de la bande de ce cœur ?)
        pop     rsi
        and     [rbp + C_quad_out], eax
        ; texture : 0 → bord (0.02), 1 → 16 × étendue − 0.02, selon les axes u et v de l'orientation
        lea     rax, [face_uv01]
        lea     rax, [rax + r14*8]
        lea     rax, [rax + r15*2]
        cmp     dword [rbp + C_quad_torch], 0
        je      .cube_uv
        lea     rcx, [torch_uv]                 ; torche : bâton et flamme au milieu de la texture
        mov     edx, r14d
        shl     edx, 4
        add     rcx, rdx
        movzx   edx, byte [rax]
        movss   xmm0, [rcx + rdx*4]
        movss   [rdi + CV_U], xmm0
        movzx   edx, byte [rax + 1]
        movss   xmm0, [rcx + 8 + rdx*4]
        movss   [rdi + CV_V], xmm0
        jmp     .light
.cube_uv:
        lea     r8, [dir_uv_axes]
        movzx   ecx, byte [r8 + r14*2]          ; axe de u
        movzx   ecx, byte [rsi + Q_SX + rcx]
        movzx   edx, byte [rax]
        call    uv_coordinate
        movss   [rdi + CV_U], xmm0
        lea     r8, [dir_uv_axes]
        movzx   ecx, byte [r8 + r14*2 + 1]      ; axe de v
        movzx   ecx, byte [rsi + Q_SX + rcx]
        movzx   edx, byte [rax + 1]
        call    uv_coordinate
        movss   [rdi + CV_V], xmm0
.light:
        ; lumière du coin : max(ciel × lumière du moment, torches) × luminosité de l'orientation
        movzx   eax, byte [rsi + Q_LIGHT + r15*2]
        imul    eax, [light_level]
        shr     eax, 8
        movzx   edx, byte [rsi + Q_LIGHT + r15*2 + 1]
        cmp     eax, edx
        cmovb   eax, edx
        lea     rcx, [dir_shade]
        movzx   edx, word [rcx + r14*2]
        imul    eax, edx
        shr     eax, 8
        cvtsi2ss xmm0, eax
        movss   [rdi + CV_L], xmm0
        add     rdi, CV_SIZE
        inc     r15d
        cmp     r15d, 4
        jb      .corner
        cmp     dword [rbp + C_quad_out], 0
        jne     .done                           ; les 4 coins hors d'un même plan : rien à dessiner
        inc     dword [rbp + C_quads_drawn]
        ; deux triangles : (0, 1, 2) et (0, 2, 3)
        movzx   ecx, byte [rsi + Q_TEX]
        call    tex_address
        mov     r14, rax
        lea     rcx, [rbp + C_quad_vertices]
        mov     rdx, r14
        call    raster_triangle
        lea     rdi, [rbp + C_quad_vertices]            ; (2, 3, 0) : le sommet 0 est recopié après le 3
        movups  xmm0, [rdi]
        movups  xmm1, [rdi + 16]
        movups  [rdi + 4*CV_SIZE], xmm0
        movups  [rdi + 4*CV_SIZE + 16], xmm1
        lea     rcx, [rdi + 2*CV_SIZE]
        mov     rdx, r14
        call    raster_triangle
.done:
        add     rsp, 32
        pop     r15
        pop     r14
        pop     rdi
        ret

; xmm0 = uv_coordinate(ecx = étendue en blocs, edx = 0 ou 1) — feuille ; garde rax.
uv_coordinate:
        movss   xmm0, [uv_inset]
        test    edx, edx
        jz      .done
        shl     ecx, 4
        cvtsi2ss xmm0, ecx
        subss   xmm0, [uv_inset]
.done:
        ret

%endif

%ifdef PART_DATA
        align   16
vp_col0:                times 4 dd 0
vp_col1:                times 4 dd 0
vp_col2:                times 4 dd 0
vp_col3:                times 4 dd 0
sign_mask:              dd 0x80000000, 0, 0, 0
sign_all:               times 4 dd 0x80000000
; 4 sommets de découpage, plus un 5e : le sommet 0 y est recopié pour former (2, 3, 0)
cam_int:                dd 0, 0, 0              ; position de la caméra : partie entière
cam_frac:               dd 0, 0, 0              ; … et fractionnaire
draw_flip:              dd 0
draw_limit:             dd 0                    ; distance² des colonnes dessinées
band_count:             dd 0
band_rows:              dd 0
band_next:              dd 0                    ; prochaine bande à prendre (lock xadd)
page_lock:              dd 0
f16:                    dd 16.0
fog_start:              dd 1000.0               ; brouillard (ambiance.asm) : distance où il commence …
fog_scale:              dd 0.0                  ; … et 128 / (fin − début)
light_level:            dd 256                  ; lumière du moment (ambiance.asm), sur 256
uv_inset:               dd 0.02

; Orientations 0 +X, 1 −X, 2 +Y, 3 −Y, 4 +Z, 5 −Z
dir_axes:               db 0, 2, 1, 0,  0, 2, 1, 0      ; axe de la normale, axe a, axe b (du masque)
                        db 1, 0, 2, 0,  1, 0, 2, 0
                        db 2, 0, 1, 0,  2, 0, 1, 0
dir_normal:             db 1, 0, 0, 0,  -1, 0, 0, 0,  0, 1, 0, 0,  0, -1, 0, 0,  0, 0, 1, 0,  0, 0, -1, 0
dir_slot:               db 1, 1, 0, 2, 1, 1             ; texture du bloc : 0 dessus, 1 côtés, 2 dessous
dir_uv_axes:            db 2, 1,  2, 1,  0, 2,  0, 2,  0, 1,  0, 1      ; axes de u et de v
dir_shade:              dw 218, 178, 256, 128, 198, 158 ; luminosité de chaque orientation (sur 256)
; Coins de chaque face (bits x, y, z du cube unité), dans le sens direct vus de l'extérieur
cube_faces:             db 1, 3, 7, 5,  0, 4, 6, 2,  2, 6, 7, 3,  0, 1, 5, 4,  4, 5, 7, 6,  0, 2, 3, 1
; Coordonnées de texture de ces coins : (u, v) valant 0 ou 1 ; côtés : v = 0 en haut, u vers la droite
; Torche : plans de ses faces dans la case, bornes du bâton (x, y, z : bas, haut), et coordonnées de texture
; (u bas, u haut, v bas, v haut) de chaque orientation ; orientations des faces (terminées par 0)
torch_plane:            dd 0.5625, 0.4375, 0.625, 0.0, 0.5625, 0.4375
torch_box:              dd 0.4375, 0.5625,  0.0, 0.625,  0.4375, 0.5625
torch_uv:               dd 7.02, 8.98, 6.02, 15.98      ; +X
                        dd 7.02, 8.98, 6.02, 15.98      ; −X
                        dd 7.02, 8.98, 7.02, 8.98       ; +Y (flamme)
                        dd 7.02, 8.98, 7.02, 8.98       ; −Y (pas dessinée)
                        dd 7.02, 8.98, 6.02, 15.98      ; +Z
                        dd 7.02, 8.98, 6.02, 15.98      ; −Z
%if TEX_COUNT >= 64
  %error "mesh.asm : le masque garde la texture sur 6 bits"
%endif
torch_dirs:             db DIR_TORCH + 0, DIR_TORCH + 1, DIR_TORCH + 2, DIR_TORCH + 4, DIR_TORCH + 5, 0
face_uv01:              db 1,1, 1,0, 0,0, 0,1       ; +X
                        db 0,1, 1,1, 1,0, 0,0       ; −X
                        db 0,0, 0,1, 1,1, 1,0       ; +Y
                        db 0,0, 1,0, 1,1, 0,1       ; −Y
                        db 0,1, 1,1, 1,0, 0,0       ; +Z
                        db 1,1, 1,0, 0,0, 0,1       ; −Z

; Maillage
        align   8
page_free:              dq 0                    ; liste des pages libres
chunk_desc:             dq 0                    ; WORLD_CHUNKS descripteurs

; Statistiques (infos F3)
mesh_quads:             dd 0                    ; faces en mémoire (rectangles après fusion)
pages_used:             dd 0
mesh_full:              db 0                    ; 1 = réserve de pages épuisée (faces abandonnées)
        align   4
chunks_drawn:           dd 0
quads_drawn:            dd 0
%endif
