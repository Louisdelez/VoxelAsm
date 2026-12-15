; mesh.asm — maillage des tronçons et leur dessin.
;
;   eax = mesh_init()           alloue la réserve de faces ; 1 = réussi
;   mesh_build_all()            maille tous les tronçons du monde
;   world_draw(rcx = matrice vue-projection, rdx = position de la caméra (x, y, z))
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
; Dessin : un tronçon est éliminé si ses 8 coins sont du mauvais côté d'un même plan du champ de vision ;
; les autres sont dessinés du plus proche au plus lointain (les pixels cachés sont alors rejetés par le
; test de profondeur avant d'être texturés) ;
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
%define QUAD_POOL       (1 << 21)               ; octets réservés aux faces de tout le monde (2 Mio)

; Descripteur de tronçon (CH_SIZE octets), dans l'ordre (cy, cz, cx)
%define CH_QUADS        0                       ; u64 première face
%define CH_COUNT        8                       ; u32 nombre de faces
%define CH_SIZE         16

%ifdef PART_CODE

mesh_init:
        sub     rsp, 40
        mov     ecx, QUAD_POOL
        call    platform_alloc
        mov     [quad_pool], rax
        test    rax, rax
        setnz   al
        movzx   eax, al
        add     rsp, 40
        ret

mesh_build_all:
        push    rbx
        push    rsi
        sub     rsp, 40
        mov     rax, [quad_pool]
        mov     [quad_next], rax
        mov     dword [mesh_faces], 0
        mov     dword [mesh_quads], 0
        mov     byte [mesh_full], 0
        xor     ebx, ebx                        ; tronçon
.chunk:
        ; coordonnées du tronçon depuis son numéro : (cy × WORLD_CZ + cz) × WORLD_CX + cx
        xor     edx, edx
        mov     eax, ebx
        mov     ecx, WORLD_CX
        div     ecx
        shl     edx, CHUNK_SHIFT
        mov     [mesh_ox], edx
        xor     edx, edx
        mov     ecx, WORLD_CZ
        div     ecx
        shl     edx, CHUNK_SHIFT
        mov     [mesh_oz], edx
        shl     eax, CHUNK_SHIFT
        mov     [mesh_oy], eax
        lea     rsi, [world_chunks]
        mov     eax, ebx
        shl     eax, 4                          ; × CH_SIZE
        add     rsi, rax
        mov     rax, [quad_next]
        mov     [rsi + CH_QUADS], rax
        call    mesh_chunk
        mov     rax, [quad_next]
        sub     rax, [rsi + CH_QUADS]
        shr     rax, 3                          ; / QUAD_SIZE
        mov     [rsi + CH_COUNT], eax
        inc     ebx
        cmp     ebx, WORLD_CHUNKS
        jb      .chunk
        add     rsp, 40
        pop     rsi
        pop     rbx
        ret

; mesh_chunk() : maille le tronçon d'origine (mesh_ox, mesh_oy, mesh_oz) ; ajoute ses faces à quad_next.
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
        inc     dword [mesh_faces]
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
        ; écrit la face
        mov     rdx, [quad_next]
        mov     r8, [quad_pool]
        add     r8, QUAD_POOL - QUAD_SIZE
        cmp     rdx, r8
        ja      .pool_full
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
        add     qword [quad_next], QUAD_SIZE
        inc     dword [mesh_quads]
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
        ; colonnes de la matrice (rangée par colonnes) et position de la caméra
        movups  xmm0, [rcx]
        movaps  [vp_col0], xmm0
        movups  xmm0, [rcx + 16]
        movaps  [vp_col1], xmm0
        movups  xmm0, [rcx + 32]
        movaps  [vp_col2], xmm0
        movups  xmm0, [rcx + 48]
        movaps  [vp_col3], xmm0
        mov     eax, [rdx]
        mov     [camera_pos], eax
        mov     eax, [rdx + 4]
        mov     [camera_pos + 4], eax
        mov     eax, [rdx + 8]
        mov     [camera_pos + 8], eax
        mov     dword [quads_drawn], 0

        ; 1. Tronçons non vides dans le champ de vision, avec le carré de leur distance à la caméra
        xor     edi, edi                        ; nombre retenu
        xor     ebx, ebx                        ; tronçon
.select:
        lea     r12, [world_chunks]
        mov     eax, ebx
        shl     eax, 4
        cmp     dword [r12 + rax + CH_COUNT], 0
        je      .select_next
        mov     ecx, ebx
        call    chunk_setup
        mov     r14d, 0xFFFF                    ; ET des codes de sortie des coins
        xor     r15d, r15d                      ; coin
.box_corner:
        xorps   xmm1, xmm1
        xorps   xmm2, xmm2
        xorps   xmm3, xmm3
        test    r15d, 1
        jz      .box_y
        movss   xmm1, [f16]
.box_y:
        test    r15d, 2
        jz      .box_z
        movss   xmm2, [f16]
.box_z:
        test    r15d, 4
        jz      .box_clip
        movss   xmm3, [f16]
.box_clip:
        CORNER_CLIP
        movaps  [box_vertex], xmm0
        lea     rsi, [box_vertex]
        call    outcode
        and     r14d, eax
        jz      .keep                           ; un coin du bon côté de chaque plan
        inc     r15d
        cmp     r15d, 8
        jb      .box_corner
        jmp     .select_next                    ; tous hors d'un même plan : invisible
.keep:
        ; distance² entre la caméra et le centre du tronçon (flottant positif : se trie comme un entier)
        movaps  xmm0, [chunk_origin]
        addps   xmm0, [chunk_half]
        subps   xmm0, [camera_pos]
        mulps   xmm0, xmm0
        movaps  xmm1, xmm0
        shufps  xmm1, xmm1, 0x55
        addss   xmm0, xmm1
        movhlps xmm1, xmm1
        addss   xmm0, xmm1                      ; (la 4e composante est nulle)
        movd    eax, xmm0
        shl     rax, 32
        or      rax, rbx                        ; clé : distance, puis numéro du tronçon
        lea     rcx, [draw_order]
        mov     [rcx + rdi*8], rax
        inc     edi
.select_next:
        inc     ebx
        cmp     ebx, WORLD_CHUNKS
        jb      .select
        mov     [chunks_drawn], edi

        ; 2. Tri par insertion, du plus proche au plus lointain
        lea     rcx, [draw_order]
        mov     r8d, 1
.sort:
        cmp     r8d, edi
        jae     .draw
        mov     rax, [rcx + r8*8]               ; clé à insérer
        mov     r9d, r8d
.shift:
        test    r9d, r9d
        jz      .insert
        mov     rdx, [rcx + r9*8 - 8]
        cmp     rdx, rax
        jbe     .insert
        mov     [rcx + r9*8], rdx
        dec     r9d
        jmp     .shift
.insert:
        mov     [rcx + r9*8], rax
        inc     r8d
        jmp     .sort

        ; 3. Dessin dans cet ordre : les pixels cachés échouent au test de profondeur sans être texturés
.draw:
        xor     r15d, r15d
.draw_chunk:
        cmp     r15d, edi
        jae     .done
        lea     rcx, [draw_order]
        mov     ebx, [rcx + r15*8]              ; numéro du tronçon (32 bits bas de la clé)
        mov     ecx, ebx
        call    chunk_setup
        movaps  xmm0, [camera_pos]
        subps   xmm0, [chunk_origin]
        movaps  [camera_local], xmm0
        lea     r12, [world_chunks]
        mov     eax, ebx
        shl     eax, 4
        add     r12, rax
        mov     r13d, [r12 + CH_COUNT]
        mov     rsi, [r12 + CH_QUADS]
.quad:
        call    draw_quad
        add     rsi, QUAD_SIZE
        dec     r13d
        jnz     .quad
        inc     r15d
        jmp     .draw_chunk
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

; chunk_setup(ecx = numéro du tronçon) : chunk_origin = coin du tronçon (x, y, z, 0),
; chunk_base = M·(origine, 1). Feuille ; utilise eax, ecx, edx, xmm0..xmm3.
chunk_setup:
        xor     edx, edx
        mov     eax, ecx
        mov     ecx, WORLD_CX
        div     ecx
        shl     edx, CHUNK_SHIFT
        cvtsi2ss xmm1, edx
        xor     edx, edx
        mov     ecx, WORLD_CZ
        div     ecx
        shl     edx, CHUNK_SHIFT
        cvtsi2ss xmm3, edx
        shl     eax, CHUNK_SHIFT
        cvtsi2ss xmm2, eax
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
; 4 sommets de découpage, plus un 5e : le sommet 0 y est recopié pour former (2, 3, 0)
quad_vertices:          times 5 * CV_SIZE db 0
camera_pos:             times 4 dd 0              ; (4e composante nulle)
camera_local:           times 4 dd 0
chunk_origin:           times 4 dd 0
chunk_half:             dd 8.0, 8.0, 8.0, 0.0     ; centre d'un tronçon depuis son coin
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
quad_pool:              dq 0
quad_next:              dq 0
world_chunks:           times WORLD_CHUNKS * CH_SIZE db 0

; Statistiques (infos F3)
mesh_faces:             dd 0                    ; faces visibles avant fusion
mesh_quads:             dd 0                    ; rectangles après fusion
mesh_full:              db 0                    ; 1 = réserve de faces pleine (monde incomplet)
        align   4
chunks_drawn:           dd 0
        align   8
draw_order:             times WORLD_CHUNKS dq 0       ; tronçons à dessiner : (distance² << 32) | numéro
quads_drawn:            dd 0
%endif
