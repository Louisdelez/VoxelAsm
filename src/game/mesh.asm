; mesh.asm — maillage des tronçons et leur dessin.
;
;   eax = mesh_init()           alloue la réserve de faces ; 1 = réussi
;   mesh_column(ecx = case, edx = cx, r8d = cz)   maille les WORLD_CY tronçons d'une colonne générée
;   mesh_free_column(ecx = case)                  rend leurs pages à la réserve
;   world_draw(rcx = matrice vue-projection sans la translation de la caméra, rdx = position de la caméra)
;
; Maillage : seules les faces visibles (bloc plein contre de l'air) sont gardées, et les faces voisines de
; même orientation et de même texture sont fusionnées en rectangles (« maillage glouton ») : pour chaque
; orientation et chaque tranche de 16 × 16 faces, on prend la première face libre, on l'étend le plus
; loin possible sur la ligne, puis sur les lignes suivantes tant qu'elles sont pleines sur cette largeur.
; La texture se répète sur le rectangle (le rasteriseur fait boucler les coordonnées de texture).
;
; Une face (« quad », QUAD_SIZE octets) : coin de départ (x, y, z) dans le tronçon, étendue (sx, sy, sz)
; en blocs (1 sur l'axe de la normale), orientation (0 +X, 1 −X, 2 +Y, 3 −Y, 4 +Z, 5 −Z), texture.
;
; Les faces d'un tronçon sont rangées dans des pages de PAGE_BYTES octets chaînées entre elles (pointeur
; vers la suivante au début de la page), prises dans une réserve de MESH_PAGES pages et rendues quand le
; tronçon est remaillé ou s'éloigne : la mémoire suit ce qui est chargé, sans trous ni déplacements.
;
; Dessin : les colonnes sont parcourues du plus proche au plus lointain (table ring de world.asm), ce qui
; fait rejeter les pixels cachés par le test de profondeur avant qu'ils soient texturés ; un tronçon est
; éliminé si ses 8 coins sont du mauvais côté d'un même plan du champ de vision.
; Les positions sont relatives à la caméra (coordonnées entières des tronçons moins la position de la
; caméra) : les flottants restent précis même loin de l'origine ;
; une face est éliminée si la caméra est derrière son plan (avant toute transformation). Les coins d'une
; face sont transformés par la matrice vue-projection de façon incrémentale :
; P = M·(origine du tronçon) + x·colonne0 + y·colonne1 + z·colonne2.

%define QUAD_SIZE       8
%define Q_X             0
%define Q_Y             1
%define Q_Z             2
%define Q_SX            3
%define Q_SY            4
%define Q_SZ            5
%define Q_DIR           6
%define Q_TEX           7
%define PAGE_BYTES      4096
%define PAGE_QUADS      ((PAGE_BYTES - 8) / QUAD_SIZE)  ; 511 faces après le pointeur vers la page suivante
%define MESH_PAGES      4096                    ; réserve : 16 Mio

; Descripteur de tronçon (CH_SIZE octets) : tronçon cy de la case s au numéro s × WORLD_CY + cy
%define CH_PAGES        0                       ; u64 première page (0 : aucune face)
%define CH_COUNT        8                       ; u32 nombre de faces
%define CH_SIZE         16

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
        shl     edx, CHUNK_SHIFT
        mov     [mesh_ox], edx
        shl     r8d, CHUNK_SHIFT
        mov     [mesh_oz], r8d
        call    mesh_free_column                ; (ecx = case)
        mov     rdi, [chunk_desc]
        mov     eax, ebx
        shl     eax, 6                          ; × WORLD_CY × CH_SIZE
        add     rdi, rax
        xor     esi, esi                        ; cy
.chunk:
        mov     eax, esi
        shl     eax, CHUNK_SHIFT
        mov     [mesh_oy], eax
        lea     rax, [rdi + CH_PAGES]           ; la première page s'accrochera ici
        mov     [mesh_link], rax
        mov     qword [rdi + CH_PAGES], 0
        mov     dword [mesh_left], 0
        mov     dword [mesh_count], 0
        call    mesh_chunk
        mov     eax, [mesh_count]
        mov     [rdi + CH_COUNT], eax
        add     [mesh_quads], eax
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

; Feuille : utilise eax, ecx, edx, r8, r9.
mesh_free_column:
        mov     rax, [col_info]
        mov     edx, ecx
        shl     edx, 4
        and     byte [rax + rdx + CO_STATE], 0xFF ^ COL_MESHED
        mov     rdx, [chunk_desc]
        mov     eax, ecx
        shl     eax, 6
        add     rdx, rax
        mov     ecx, WORLD_CY
.chunk:
        mov     eax, [rdx + CH_COUNT]
        sub     [mesh_quads], eax
        mov     dword [rdx + CH_COUNT], 0
        mov     rax, [rdx + CH_PAGES]
        mov     qword [rdx + CH_PAGES], 0
.page:
        test    rax, rax
        jz      .next
        mov     r8, [rax]                       ; page suivante
        mov     r9, [page_free]
        mov     [rax], r9
        mov     [page_free], rax
        dec     dword [pages_used]
        mov     rax, r8
        jmp     .page
.next:
        add     rdx, CH_SIZE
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
        mov     [axis_n], ecx
        movzx   ecx, byte [rax + 1]
        mov     [axis_a], ecx
        movzx   ecx, byte [rax + 2]
        mov     [axis_b], ecx
        lea     rax, [dir_normal]
        lea     rax, [rax + r12*4]
        movsx   ecx, byte [rax]
        mov     [normal_x], ecx
        movsx   ecx, byte [rax + 1]
        mov     [normal_y], ecx
        movsx   ecx, byte [rax + 2]
        mov     [normal_z], ecx
        lea     rax, [dir_slot]
        movzx   eax, byte [rax + r12]
        mov     [face_slot_cur], eax
        xor     r13d, r13d                      ; tranche
.slice:
        ; 1. Masque 16 × 16 : texture + 1 des faces visibles de la tranche, 0 sinon
        lea     rdi, [mesh_mask]
        xor     r15d, r15d                      ; j (axe b)
.mask_row:
        xor     r14d, r14d                      ; i (axe a)
.mask_cell:
        lea     rsi, [mesh_pos]
        mov     eax, [axis_n]
        mov     [rsi + rax*4], r13d
        mov     eax, [axis_a]
        mov     [rsi + rax*4], r14d
        mov     eax, [axis_b]
        mov     [rsi + rax*4], r15d
        mov     ecx, [mesh_pos]
        add     ecx, [mesh_ox]
        mov     edx, [mesh_pos + 4]
        add     edx, [mesh_oy]
        mov     r8d, [mesh_pos + 8]
        add     r8d, [mesh_oz]
        call    world_get
        xor     ebx, ebx
        test    eax, eax
        jz      .store
        mov     esi, eax                        ; bloc
        add     ecx, [normal_x]
        add     edx, [normal_y]
        add     r8d, [normal_z]
        call    world_get                       ; voisin dans la direction de la face
        test    eax, eax
        jnz     .store                          ; couvert : face invisible
        lea     rax, [block_textures]
        lea     rax, [rax + rsi*4]
        mov     ecx, [face_slot_cur]
        movzx   ebx, byte [rax + rcx]
        inc     ebx
.store:
        mov     [rdi], bl
        inc     rdi
        inc     r14d
        cmp     r14d, CHUNK_SIZE
        jb      .mask_cell
        inc     r15d
        cmp     r15d, CHUNK_SIZE
        jb      .mask_row

        ; 2. Rectangles : première case non vide, étendue en largeur puis en hauteur
        lea     rsi, [mesh_mask]
        xor     r15d, r15d                      ; j
.greedy_row:
        xor     r14d, r14d                      ; i
.greedy_cell:
        mov     eax, r15d
        shl     eax, 4
        add     eax, r14d
        movzx   ebx, byte [rsi + rax]           ; texture + 1
        test    ebx, ebx
        jz      .greedy_next
        mov     ecx, 1                          ; largeur
.widen:
        lea     edx, [r14 + rcx]
        cmp     edx, CHUNK_SIZE
        jae     .heighten_start
        lea     edx, [rax + rcx]
        cmp     [rsi + rdx], bl
        jne     .heighten_start
        inc     ecx
        jmp     .widen
.heighten_start:
        mov     edi, 1                          ; hauteur
.heighten:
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
        ; écrit la face (dans une nouvelle page si la page en cours est pleine)
        cmp     dword [mesh_left], 0
        jne     .room
        mov     rdx, [page_free]
        test    rdx, rdx
        jz      .pool_full
        mov     r8, [rdx]
        mov     [page_free], r8
        mov     qword [rdx], 0
        mov     r8, [mesh_link]
        mov     [r8], rdx                       ; accrochée à la fin de la chaîne
        mov     [mesh_link], rdx
        add     rdx, 8
        mov     [mesh_write], rdx
        mov     dword [mesh_left], PAGE_QUADS
        inc     dword [pages_used]
.room:
        mov     rdx, [mesh_write]
        lea     r9, [mesh_pos]                  ; coin de départ : (n = tranche, a = i, b = j)
        mov     eax, [axis_n]
        mov     [r9 + rax*4], r13d
        mov     eax, [axis_a]
        mov     [r9 + rax*4], r14d
        mov     eax, [axis_b]
        mov     [r9 + rax*4], r15d
        lea     r9, [mesh_ext]                  ; étendue : (n = 1, a = largeur, b = hauteur)
        mov     eax, [axis_n]
        mov     dword [r9 + rax*4], 1
        mov     eax, [axis_a]
        mov     [r9 + rax*4], ecx
        mov     eax, [axis_b]
        mov     [r9 + rax*4], edi
        mov     al, [mesh_pos]
        mov     [rdx + Q_X], al
        mov     al, [mesh_pos + 4]
        mov     [rdx + Q_Y], al
        mov     al, [mesh_pos + 8]
        mov     [rdx + Q_Z], al
        mov     al, [mesh_ext]
        mov     [rdx + Q_SX], al
        mov     al, [mesh_ext + 4]
        mov     [rdx + Q_SY], al
        mov     al, [mesh_ext + 8]
        mov     [rdx + Q_SZ], al
        mov     [rdx + Q_DIR], r12b
        lea     eax, [rbx - 1]
        mov     [rdx + Q_TEX], al
        add     qword [mesh_write], QUAD_SIZE
        dec     dword [mesh_left]
        inc     dword [mesh_count]
        jmp     .greedy_next
.pool_full:
        mov     byte [mesh_full], 1             ; réserve pleine : face abandonnée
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

; --- Dessin ---------------------------------------------------------------------------------

; CORNER_CLIP : xmm0 = base + xmm1·col0 + xmm2·col1 + xmm3·col2 (xmm1..3 : scalaires en composante 0)
%macro CORNER_CLIP 0
        shufps  xmm1, xmm1, 0
        mulps   xmm1, [vp_col0]
        shufps  xmm2, xmm2, 0
        mulps   xmm2, [vp_col1]
        shufps  xmm3, xmm3, 0
        mulps   xmm3, [vp_col2]
        movaps  xmm0, [chunk_base]
        addps   xmm0, xmm1
        addps   xmm0, xmm2
        addps   xmm0, xmm3
%endmacro

world_draw:
        push    rbx
        push    rsi
        push    rdi
        push    r12
        push    r13
        push    r14
        push    r15
        sub     rsp, 32
        ; colonnes de la matrice (rangée par colonnes)
        movups  xmm0, [rcx]
        movaps  [vp_col0], xmm0
        movups  xmm0, [rcx + 16]
        movaps  [vp_col1], xmm0
        movups  xmm0, [rcx + 32]
        movaps  [vp_col2], xmm0
        movups  xmm0, [rcx + 48]
        movaps  [vp_col3], xmm0
        ; caméra : parties entière et fractionnaire
        movss   xmm0, [rdx]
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
        mov     dword [quads_drawn], 0
        mov     dword [chunks_drawn], 0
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
        mov     r12d, eax
        imul    r12d, eax
        add     r12d, eax                       ; distance² limite

        xor     ebx, ebx                        ; entrée de ring
.column:
        cmp     ebx, [ring_count]
        jae     .done
        lea     rax, [ring]
        mov     eax, [rax + rbx*4]
        RING_ENTRY r8d
        cmp     r8d, r12d
        ja      .done
        mov     [draw_cx], ecx
        mov     [draw_cz], edx
        call    column_state
        test    eax, COL_MESHED
        jz      .next_column
        mov     r13d, r10d                      ; case
        xor     r14d, r14d                      ; k : cy = k xor draw_flip
.chunk:
        mov     edx, r14d
        xor     edx, [draw_flip]
        mov     eax, r13d
        shl     eax, 2
        add     eax, edx
        shl     eax, 4
        mov     rdi, [chunk_desc]
        add     rdi, rax
        cmp     dword [rdi + CH_COUNT], 0
        je      .next_chunk
        mov     ecx, [draw_cx]
        mov     r8d, [draw_cz]
        call    chunk_setup
        ; élimination : les 8 coins du tronçon hors d'un même plan du champ de vision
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
        movaps  [box_vertex], xmm0
        push    rsi
        sub     rsp, 8
        lea     rsi, [box_vertex]
        call    outcode
        add     rsp, 8
        pop     rsi
        and     r15d, eax
        jz      .visible                        ; un coin du bon côté de chaque plan
        inc     esi
        cmp     esi, 8
        jb      .box_corner
        jmp     .next_chunk
.visible:
        inc     dword [chunks_drawn]
        movaps  xmm0, [chunk_origin]            ; caméra vue depuis le coin du tronçon
        xorps   xmm0, [sign_all]
        movaps  [camera_local], xmm0
        mov     r15d, [rdi + CH_COUNT]          ; faces restantes
        mov     rdi, [rdi + CH_PAGES]
.page:
        lea     rsi, [rdi + 8]
        mov     eax, PAGE_QUADS
        cmp     r15d, eax
        cmovb   eax, r15d
        sub     r15d, eax
        mov     [draw_left], eax
.quad:
        call    draw_quad
        add     rsi, QUAD_SIZE
        dec     dword [draw_left]
        jnz     .quad
        mov     rdi, [rdi]
        test    r15d, r15d
        jnz     .page
.next_chunk:
        inc     r14d
        cmp     r14d, WORLD_CY
        jb      .chunk
.next_column:
        inc     ebx
        jmp     .column
.done:
        add     rsp, 32
        pop     r15
        pop     r14
        pop     r13
        pop     r12
        pop     rdi
        pop     rsi
        pop     rbx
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
        movss   [chunk_origin], xmm1
        movss   [chunk_origin + 4], xmm2
        movss   [chunk_origin + 8], xmm3
        mov     dword [chunk_origin + 12], 0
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
        movaps  [chunk_base], xmm0
        ret

; draw_quad(rsi = face) : appelée par world_draw (préserve rbx, rsi, r12, r13 ; utilise rdi, r14, r15).
draw_quad:
        push    rdi
        push    r14
        push    r15
        sub     rsp, 32
        movzx   r14d, byte [rsi + Q_DIR]
        ; face tournée vers la caméra ? distance au plan = caméra[n] − (coin[n] + 1 si normale positive)
        lea     rax, [dir_axes]
        movzx   ecx, byte [rax + r14*4]         ; axe de la normale
        movzx   eax, byte [rsi + rcx]           ; coin[n]
        mov     edx, r14d
        and     edx, 1                          ; 0 : normale positive
        xor     edx, 1
        add     eax, edx
        cvtsi2ss xmm0, eax
        lea     rax, [camera_local]
        movss   xmm1, [rax + rcx*4]
        subss   xmm1, xmm0
        test    r14d, 1
        jz      .positive
        xorps   xmm1, [sign_mask]
.positive:
        xorps   xmm0, xmm0
        comiss  xmm1, xmm0
        jbe     .done                           ; caméra derrière (ou dans) le plan
        inc     dword [quads_drawn]
        ; les 4 coins : position projetée et coordonnées de texture
        lea     rdi, [quad_vertices]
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
        CORNER_CLIP
        movups  [rdi + CV_X], xmm0
        ; texture : 0 → bord (0.02), 1 → 16 × étendue − 0.02, selon les axes u et v de l'orientation
        lea     rax, [face_uv01]
        lea     rax, [rax + r14*8]
        lea     rax, [rax + r15*2]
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
        add     rdi, CV_SIZE
        inc     r15d
        cmp     r15d, 4
        jb      .corner
        ; deux triangles : (0, 1, 2) et (0, 2, 3)
        lea     rax, [dir_shade]
        movzx   r15d, word [rax + r14*2]        ; luminosité de l'orientation
        movzx   ecx, byte [rsi + Q_TEX]
        call    tex_address
        mov     r14, rax
        lea     rcx, [quad_vertices]
        mov     rdx, r14
        mov     r8d, r15d
        call    raster_triangle
        lea     rdi, [quad_vertices]            ; (2, 3, 0) : le sommet 0 est recopié après le 3
        movups  xmm0, [rdi]
        movups  xmm1, [rdi + 16]
        movups  [rdi + 4*CV_SIZE], xmm0
        movups  [rdi + 4*CV_SIZE + 16], xmm1
        lea     rcx, [rdi + 2*CV_SIZE]
        mov     rdx, r14
        mov     r8d, r15d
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
chunk_base:             times 4 dd 0
box_vertex:             times 4 dd 0
sign_mask:              dd 0x80000000, 0, 0, 0
sign_all:               times 4 dd 0x80000000
; 4 sommets de découpage, plus un 5e : le sommet 0 y est recopié pour former (2, 3, 0)
quad_vertices:          times 5 * CV_SIZE db 0
camera_local:           times 4 dd 0
chunk_origin:           times 4 dd 0
cam_int:                dd 0, 0, 0              ; position de la caméra : partie entière
cam_frac:               dd 0, 0, 0              ; … et fractionnaire
draw_cx:                dd 0
draw_cz:                dd 0
draw_flip:              dd 0
draw_left:              dd 0
f16:                    dd 16.0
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
face_uv01:              db 1,1, 1,0, 0,0, 0,1       ; +X
                        db 0,1, 1,1, 1,0, 0,0       ; −X
                        db 0,0, 0,1, 1,1, 1,0       ; +Y
                        db 0,0, 1,0, 1,1, 0,1       ; −Y
                        db 0,1, 1,1, 1,0, 0,0       ; +Z
                        db 1,1, 1,0, 0,0, 0,1       ; −Z

; Maillage
mesh_ox:                dd 0
mesh_oy:                dd 0
mesh_oz:                dd 0
mesh_pos:               dd 0, 0, 0
mesh_ext:               dd 0, 0, 0
axis_n:                 dd 0
axis_a:                 dd 0
axis_b:                 dd 0
normal_x:               dd 0
normal_y:               dd 0
normal_z:               dd 0
face_slot_cur:          dd 0
mesh_mask:              times CHUNK_SIZE * CHUNK_SIZE db 0
mesh_left:              dd 0                    ; places restantes dans la page en cours
mesh_count:             dd 0                    ; faces du tronçon en cours
        align   8
mesh_write:             dq 0                    ; prochaine face dans la page en cours
mesh_link:              dq 0                    ; où accrocher la prochaine page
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
