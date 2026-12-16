; light.asm — lumière des blocs : lumière du ciel, torches, occlusion ambiante.
;
;   light_compute(ecx = cx, edx = cz)   [rbp : contexte] lumière de la colonne (cx, cz) et de ses abords, dans
;                                       la région du contexte (C_light) ; appelée par mesh_column
;   rax = face_light(ecx = orientation) [rbp : contexte] lumière des 4 coins de la face en cours de maillage
;                                       (C_mesh_pos, C_normal_*, C_mesh_oy, C_axis_a, C_axis_b) ; edx = 0x80 si
;                                       elle varie le long de l'axe a, + 0x40 si elle varie le long de l'axe b
;
; Deux lumières par case, de 0 à 15 : celle du ciel (15 à l'air libre) et celle des torches (14 dans la
; torche). Chacune baisse de 1 par case parcourue (sans traverser les blocs opaques) ; le ciel descend
; aussi tout droit sans baisser, sauf dans l'eau (−1 par case). Le moment de la journée ne change que
; la lumière du ciel, au dessin (mesh.asm) : la nuit, seules les torches éclairent pleinement.
;
; La lumière n'est pas gardée : elle est recalculée à chaque maillage d'une colonne, sur une région de
; 3 × 3 colonnes autour d'elle (une lumière ne va pas à plus de 15 cases : rien au-delà ne l'atteint),
; avec une case de bord opaque tout autour (aucun test de limite pendant la propagation). Case de la
; région : octet (ciel × 16 + torches), ou LR_OPAQUE pour un bloc opaque.
;  1. Chaque colonne de cases, de haut en bas : 15 jusqu'au premier bloc opaque, puis 0 (et la torche).
;  2. Graines : les cases éclairées d'en haut qui touchent une colonne voisine plus haute (dessous d'un
;     surplomb, d'un arbre, entrée de grotte), et les torches.
;  3. Propagation en largeur (file circulaire) : une case qui gagne de la lumière la transmet à ses voisines.
;
; Lumière d'un coin de face (« lissage » et occlusion ambiante) : moyenne des cases transparentes parmi les
; 4 qui touchent ce coin devant la face, puis assombrie selon les blocs opaques sur les deux côtés et dans
; le coin (0 : coin fermé … 3 : rien autour). Résultat (2 octets par coin, de 0 à 255) : ciel, torches.

%define LR_W            50              ; cases de la région en x et en z (48 + 2 de bord)
%define LR_SZ           LR_W            ; pas en z
%define LR_SY           (LR_W * LR_W)   ; pas en y
%define LR_H            (WORLD_Y + 3)   ; y = −1 (bord opaque), 0 … 63, 64 (ciel), 65 (bord opaque)
%define LR_SIZE         (LR_SY * LR_H)
%define LR_ORIGIN       17              ; case de région du bloc 0 de la colonne du milieu (en x et en z)
%define LR_OPAQUE       0xFF
%define LR_QUEUE        (1 << 17)       ; file de propagation (cases)
%define TORCH_LIGHT     14

%ifdef PART_CODE

light_compute:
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
        ; tout opaque (bords), sauf la couche du ciel au-dessus du monde ; hauteurs à 0
        lea     rdi, [rbp + C_light]
        mov     ecx, LR_SIZE
        mov     al, LR_OPAQUE
        rep     stosb
        lea     rdi, [rbp + C_light + (WORLD_Y + 1) * LR_SY]
        mov     ecx, LR_SY
        mov     al, 0xF0
        rep     stosb
        lea     rdi, [rbp + C_light_top]
        mov     ecx, LR_SY
        xor     eax, eax
        rep     stosb
        mov     dword [rbp + C_light_head], 0
        mov     dword [rbp + C_light_tail], 0

        ; 1. Les 9 colonnes, case par case de haut en bas
        mov     dword [rsp + 32], -1            ; dz
.col_z:
        mov     dword [rsp + 36], -1            ; dx
.col_x:
        mov     ecx, r12d
        add     ecx, [rsp + 36]
        mov     edx, r13d
        add     edx, [rsp + 32]
        call    column_state
        xor     esi, esi                        ; blocs (0 : colonne absente, vue comme de l'air)
        test    eax, COL_GENERATED
        jz      .blocks
        mov     esi, r10d
        shl     rsi, COLUMN_SHIFT
        add     rsi, [world_blocks]
.blocks:
        mov     eax, [rsp + 32]                 ; case de région du bloc (0, ·, 0) de cette colonne
        inc     eax
        shl     eax, CHUNK_SHIFT
        inc     eax
        imul    eax, eax, LR_SZ
        mov     ecx, [rsp + 36]
        inc     ecx
        shl     ecx, CHUNK_SHIFT
        inc     ecx
        add     eax, ecx
        mov     r14d, eax
        xor     r15d, r15d                      ; z * 16 + x
.cell_column:
        mov     ebx, r15d
        and     ebx, CHUNK_SIZE - 1             ; x
        mov     eax, r15d
        shr     eax, CHUNK_SHIFT                ; z
        imul    eax, eax, LR_SZ
        add     ebx, eax
        add     ebx, r14d                       ; case de région (x, y = −1, z)
        lea     rdi, [rbp + C_light]
        add     rdi, rbx
        mov     r8d, 15                         ; lumière du ciel qui descend
        mov     r9d, WORLD_Y - 1                ; y
        xor     r11d, r11d                      ; hauteur : y + 1 du plus haut bloc opaque
.cell:
        xor     eax, eax
        test    rsi, rsi
        jz      .got_block
        mov     eax, r9d
        shl     eax, 8
        add     eax, r15d
        movzx   eax, byte [rsi + rax]
.got_block:
        lea     r10d, [r9 + 1]
        imul    r10d, r10d, LR_SY
        lea     rcx, [block_opaque]
        cmp     byte [rcx + rax], 0
        je      .clear
        mov     byte [rdi + r10], LR_OPAQUE
        xor     r8d, r8d
        test    r11d, r11d
        jnz     .next_y
        lea     r11d, [r9 + 1]
        jmp     .next_y
.clear:
        cmp     eax, BLOCK_WATER
        jne     .not_water
        test    r8d, r8d
        jz      .not_water
        dec     r8d
.not_water:
        mov     ecx, r8d
        shl     ecx, 4
        cmp     eax, BLOCK_TORCH
        jne     .store
        or      ecx, TORCH_LIGHT
        lea     edx, [rbx + r10]
        call    light_push
.store:
        mov     [rdi + r10], cl
.next_y:
        dec     r9d
        jns     .cell
        lea     rax, [rbp + C_light_top]
        mov     [rax + rbx], r11b
        inc     r15d
        cmp     r15d, CHUNK_SIZE * CHUNK_SIZE
        jb      .cell_column
        inc     dword [rsp + 36]
        cmp     dword [rsp + 36], 1
        jle     .col_x
        inc     dword [rsp + 32]
        cmp     dword [rsp + 32], 1
        jle     .col_z

        ; 2. Graines du ciel : cases entre la hauteur de leur colonne et la plus grande des 4 voisines
        lea     rsi, [rbp + C_light_top]
        lea     rdi, [rbp + C_light]
        mov     ebx, LR_SZ + 1                  ; (x, z) = (1, 1)
.seed_column:
        mov     eax, ebx
        xor     edx, edx
        mov     ecx, LR_W
        div     ecx                             ; edx = x
        test    edx, edx
        jz      .seed_next
        cmp     edx, LR_W - 1
        je      .seed_next
        movzx   r8d, byte [rsi + rbx - 1]       ; plus grande hauteur voisine
        movzx   eax, byte [rsi + rbx + 1]
        cmp     eax, r8d
        cmova   r8d, eax
        movzx   eax, byte [rsi + rbx - LR_SZ]
        cmp     eax, r8d
        cmova   r8d, eax
        movzx   eax, byte [rsi + rbx + LR_SZ]
        cmp     eax, r8d
        cmova   r8d, eax
        movzx   r9d, byte [rsi + rbx]           ; y = hauteur de la colonne … hauteur voisine − 1
.seed_y:
        cmp     r9d, r8d
        jae     .seed_next
        lea     edx, [r9 + 1]
        imul    edx, edx, LR_SY
        add     edx, ebx
        movzx   eax, byte [rdi + rdx]
        cmp     eax, LR_OPAQUE
        je      .seed_skip
        cmp     eax, 0x20
        jb      .seed_skip                      ; trop faible pour éclairer plus loin
        call    light_push
.seed_skip:
        inc     r9d
        jmp     .seed_y
.seed_next:
        inc     ebx
        cmp     ebx, LR_SY - LR_SZ - 1
        jb      .seed_column

        ; 3. Propagation
        lea     rsi, [rbp + C_light]
        lea     rdi, [light_steps]
.pop:
        mov     eax, [rbp + C_light_head]
        cmp     eax, [rbp + C_light_tail]
        je      .done
        inc     dword [rbp + C_light_head]
        and     eax, LR_QUEUE - 1
        lea     rcx, [rbp + C_light_queue]
        mov     ebx, [rcx + rax*4]              ; case
        movzx   eax, byte [rsi + rbx]
        mov     r8d, eax
        shr     r8d, 4                          ; ciel − 1 (≥ 0)
        jz      .sky_zero
        dec     r8d
.sky_zero:
        mov     r9d, eax
        and     r9d, 15                         ; torches − 1 (≥ 0)
        jz      .block_zero
        dec     r9d
.block_zero:
        mov     eax, r8d
        or      eax, r9d
        jz      .pop                            ; plus rien à transmettre
        xor     r10d, r10d                      ; voisine
.neighbor:
        movsxd  rax, dword [rdi + r10*4]
        lea     rdx, [rbx + rax]                ; case voisine
        movzx   eax, byte [rsi + rdx]
        cmp     eax, LR_OPAQUE
        je      .neighbor_next
        mov     ecx, eax
        shr     ecx, 4
        cmp     ecx, r8d
        cmovb   ecx, r8d                        ; max(ciel, ciel transmis)
        mov     r11d, eax
        and     r11d, 15
        cmp     r11d, r9d
        cmovb   r11d, r9d
        shl     ecx, 4
        or      ecx, r11d
        cmp     ecx, eax
        je      .neighbor_next
        mov     [rsi + rdx], cl
        call    light_push
.neighbor_next:
        inc     r10d
        cmp     r10d, 6
        jb      .neighbor
        jmp     .pop
.done:
        add     rsp, 48
        pop     r15
        pop     r14
        pop     r13
        pop     r12
        pop     rdi
        pop     rsi
        pop     rbx
        ret

; light_push(edx = case) [rbp] : ajoute la case à la file (rien si elle est pleine). Feuille : n'utilise que rax,
; rcx (rendu intact), r11 n'est pas touché.
light_push:
        push    rcx
        mov     eax, [rbp + C_light_tail]
        mov     ecx, eax
        sub     ecx, [rbp + C_light_head]
        cmp     ecx, LR_QUEUE
        jae     .full
        inc     dword [rbp + C_light_tail]
        and     eax, LR_QUEUE - 1
        lea     rcx, [rbp + C_light_queue]
        mov     [rcx + rax*4], edx
.full:
        pop     rcx
        ret

face_light:
        push    rbx
        push    rsi
        push    rdi
        push    r12
        push    r13
        push    r14
        push    r15
        sub     rsp, 24                         ; [rsp] occlusion, [rsp + 8] coins rangés par (a, b)
        ; case devant la face
        mov     eax, [rbp + C_mesh_pos + 4]
        add     eax, [rbp + C_normal_y]
        add     eax, [rbp + C_mesh_oy]
        inc     eax
        imul    eax, eax, LR_SY
        mov     edx, [rbp + C_mesh_pos + 8]
        add     edx, [rbp + C_normal_z]
        add     edx, LR_ORIGIN
        imul    edx, edx, LR_SZ
        add     eax, edx
        mov     edx, [rbp + C_mesh_pos]
        add     edx, [rbp + C_normal_x]
        add     edx, LR_ORIGIN
        add     eax, edx
        lea     rsi, [rbp + C_light]
        add     rsi, rax
        lea     rax, [axis_stride]
        mov     edx, [rbp + C_axis_a]
        movsxd  r12, dword [rax + rdx*4]        ; pas de l'axe a
        mov     edx, [rbp + C_axis_b]
        movsxd  r13, dword [rax + rdx*4]        ; pas de l'axe b
        lea     rdi, [cube_faces]
        lea     rdi, [rdi + rcx*4]              ; coins de la face
        xor     r15d, r15d                      ; résultat
        xor     r14d, r14d                      ; coin
.corner:
        movzx   eax, byte [rdi + r14]           ; bits x, y, z du coin
        mov     ecx, [rbp + C_axis_a]
        mov     r8, r12
        bt      eax, ecx
        jc      .a_plus
        neg     r8
.a_plus:
        mov     ecx, [rbp + C_axis_b]
        mov     r9, r13
        bt      eax, ecx
        jc      .b_plus
        neg     r9
.b_plus:
        movzx   r10d, byte [rsi + r8]           ; côté a
        movzx   r11d, byte [rsi + r9]           ; côté b
        add     r8, r9
        movzx   ebx, byte [rsi + r8]            ; coin
        ; occlusion : 0 (deux côtés opaques) … 3
        xor     eax, eax
        cmp     r10d, LR_OPAQUE
        jne     .side_a_open
        inc     eax
.side_a_open:
        cmp     r11d, LR_OPAQUE
        jne     .side_b_open
        inc     eax
.side_b_open:
        cmp     eax, 2
        jne     .corner_count
        mov     ebx, LR_OPAQUE                  ; coin fermé : sa case ne compte pas
        jmp     .ao
.corner_count:
        cmp     ebx, LR_OPAQUE
        jne     .ao
        inc     eax
.ao:
        mov     ecx, 3
        sub     ecx, eax
        cmp     ecx, 0
        jge     .ao_ok
        xor     ecx, ecx
.ao_ok:
        mov     [rsp], ecx
        ; moyenne des cases transparentes (la case devant la face l'est toujours)
        lea     r9, [light_curve]
        movzx   eax, byte [rsi]
        mov     r8d, eax
        shr     r8d, 4
        movzx   ecx, byte [r9 + r8]             ; somme ciel
        and     eax, 15
        movzx   edx, byte [r9 + rax + 16]       ; somme torches
        mov     r8d, 1                          ; nombre
%macro LIGHT_SAMPLE 1
        cmp     %1, LR_OPAQUE
        je      %%skip
        mov     eax, %1
        shr     eax, 4
        movzx   eax, byte [r9 + rax]
        add     ecx, eax
        mov     eax, %1
        and     eax, 15
        movzx   eax, byte [r9 + rax + 16]
        add     edx, eax
        inc     r8d
%%skip:
%endmacro
        LIGHT_SAMPLE r10d
        LIGHT_SAMPLE r11d
        LIGHT_SAMPLE ebx
        lea     rax, [light_inverse]
        movzx   r8d, word [rax + r8*2]          ; 256 / nombre
        imul    ecx, r8d
        imul    edx, r8d
        mov     eax, [rsp]
        lea     r9, [ao_factor]
        movzx   eax, word [r9 + rax*2]
        imul    ecx, eax
        shr     ecx, 16                         ; ciel du coin
        imul    edx, eax
        shr     edx, 16                         ; torches du coin
        cmp     ecx, 255
        jbe     .sky_ok
        mov     ecx, 255
.sky_ok:
        cmp     edx, 255
        jbe     .block_ok
        mov     edx, 255
.block_ok:
        shl     edx, 8
        or      ecx, edx
        mov     eax, ecx
        movzx   r8d, byte [rdi + r14]           ; rang du coin selon (a, b) : a + 2b
        mov     ecx, [rbp + C_axis_b]
        mov     r9d, r8d
        shr     r9d, cl
        and     r9d, 1
        add     r9d, r9d
        mov     ecx, [rbp + C_axis_a]
        shr     r8d, cl
        and     r8d, 1
        add     r8d, r9d
        mov     [rsp + 8 + r8*2], ax
        mov     ecx, r14d
        shl     ecx, 4                          ; coin × 16 bits
        shl     rax, cl
        or      r15, rax
        inc     r14d
        cmp     r14d, 4
        jb      .corner
        xor     edx, edx                        ; la lumière varie-t-elle le long de a, de b ?
        mov     r8w, [rsp + 8]
        cmp     r8w, [rsp + 10]
        jne     .varies_a
        mov     r8w, [rsp + 12]
        cmp     r8w, [rsp + 14]
        je      .along_b
.varies_a:
        or      edx, 0x80
.along_b:
        mov     r8w, [rsp + 8]
        cmp     r8w, [rsp + 12]
        jne     .varies_b
        mov     r8w, [rsp + 10]
        cmp     r8w, [rsp + 14]
        je      .flags_done
.varies_b:
        or      edx, 0x40
.flags_done:
        mov     rax, r15
        add     rsp, 24
        pop     r15
        pop     r14
        pop     r13
        pop     r12
        pop     rdi
        pop     rsi
        pop     rbx
        ret

; eax = cell_light(ecx = x, edx = y, r8d = z) [rbp] : case de la région pour le bloc (x, y, z) de la colonne
; maillée (x, z locaux, y absolu) — octet ciel × 16 + torches. Feuille (eax, edx).
cell_light:
        inc     edx
        imul    edx, edx, LR_SY
        lea     eax, [r8 + LR_ORIGIN]
        imul    eax, eax, LR_SZ
        add     edx, eax
        lea     eax, [rcx + LR_ORIGIN]
        add     edx, eax
        movzx   eax, byte [rbp + C_light + rdx]
        ret

%endif

%ifdef PART_DATA
        align   4
light_steps:            dd 1, -1, LR_SZ, -LR_SZ, LR_SY, -LR_SY
axis_stride:            dd 1, LR_SY, LR_SZ      ; pas de région des axes x, y, z
; Luminosité de chaque niveau : ciel (× 0,85 par niveau, jamais tout à fait noir), puis torches (linéaire,
; jusqu'à 0 : la lumière d'une torche s'éteint sans bord visible dans le noir)
light_curve:            db 22, 26, 31, 36, 43, 50, 59, 69, 82, 96, 113, 133, 157, 184, 217, 255
                        db 0, 18, 36, 54, 72, 90, 108, 126, 144, 162, 180, 198, 216, 234, 252, 255
        align   2
light_inverse:          dw 0, 256, 128, 85, 64
ao_factor:              dw 140, 180, 218, 256   ; occlusion 0 … 3
; Blocs opaques (arrêtent la lumière, cachent les faces derrière eux)
block_opaque:           db 0, 1, 1, 1, 1, 1, 1, 1, 1, 1      ; air … briques
                        db 0, 1, 1, 1, 1, 1                  ; eau … cristal
                        db 0                                 ; torche
%if BLOCK_COUNT != 17
  %error "light.asm : block_opaque à compléter"
%endif
%endif
