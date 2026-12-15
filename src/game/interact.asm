; interact.asm — le joueur et les blocs : bloc visé, casser, poser, barre d'objets.
;
;   interact_update(rcx = INPUT)   choix du bloc (1 à 9), bloc visé, casser (clic gauche ou X) et poser
;                                  (clic droit ou E) ; une touche ou un bouton tenu répète l'action
;   interact_draw(rcx = surface)   contour du bloc visé (matrice m_vp de l'image), barre d'objets, nom du bloc
;   rax = block_name(ecx = bloc)   nom à afficher (ASCII)
;
; Bloc visé : on suit le rayon du regard de case en case (algorithme DDA : à chaque étape, on passe la
; frontière de case la plus proche, sur x, y ou z) jusqu'à REACH blocs ; le premier bloc ni air ni eau
; est visé, et la case d'avant est celle où l'on pose. On ne pose pas un bloc là où se tient le joueur.
;
; Après un changement, la colonne du bloc est remaillée tout de suite (sur le cœur principal), ainsi
; que la colonne voisine si le bloc est au bord (ses faces contre le bloc changent aussi).
; Les changements vivent tant que la colonne reste en mémoire : leur sauvegarde viendra plus tard.
;
; Contour : les 12 arêtes du cube projetées avec la matrice de l'image ; une arête n'est tracée que si
; l'une de ses deux faces est tournée vers la caméra (les arêtes de derrière resteraient cachées).

%define REACH           5               ; portée, en blocs
%define SLOT_PITCH      22              ; pixels entre deux cases de la barre
%define SLOT_SIZE       20
%define HOTBAR_Y        (VIEW_H - 46)   ; au-dessus des deux lignes d'aide
%define OUTLINE_COLOR   0x0E1116
%define SLOT_BORDER     0x505A66
%define SLOT_SELECTED   0xFFFFFF

%ifdef PART_CODE

block_name:
        and     ecx, BLOCK_COUNT - 1
        shl     ecx, 4
        lea     rax, [block_names]
        add     rax, rcx
        ret

; raycast() : bloc visé depuis les yeux du joueur (target_*, place_*, target_valid).
raycast:
        push    rbx
        push    rsi
        push    rdi
        sub     rsp, 32
        mov     byte [target_valid], 0
        ; origine : les yeux (double précision, comme la physique)
        movsd   xmm0, [pl_pos]
        movsd   [ray_o], xmm0
        movsd   xmm0, [pl_pos + 8]
        addsd   xmm0, [eye_height]
        movsd   [ray_o + 8], xmm0
        movsd   xmm0, [pl_pos + 16]
        movsd   [ray_o + 16], xmm0
        ; direction : (−sin lacet · cos tangage, sin tangage, −cos lacet · cos tangage)
        movss   xmm0, [cam_pitch]
        call    sincos
        cvtss2sd xmm0, xmm0
        movsd   [ray_d + 8], xmm0
        cvtss2sd xmm1, xmm1
        movsd   [ray_tmp], xmm1                 ; cos tangage
        movss   xmm0, [cam_yaw]
        call    sincos
        cvtss2sd xmm0, xmm0
        cvtss2sd xmm1, xmm1
        mulsd   xmm0, [ray_tmp]
        mulsd   xmm1, [ray_tmp]
        xorpd   xmm2, xmm2
        subsd   xmm2, xmm0
        movsd   [ray_d], xmm2
        xorpd   xmm2, xmm2
        subsd   xmm2, xmm1
        movsd   [ray_d + 16], xmm2
        ; par axe : case de départ, sens, distance (en longueur de rayon) jusqu'à la frontière suivante
        xor     ebx, ebx
.axis:
        lea     rsi, [ray_o]
        movsd   xmm0, [rsi + rbx*8]
        DFLOOR  eax, xmm0
        lea     rdi, [ray_cell]
        mov     [rdi + rbx*4], eax
        cvtsi2sd xmm2, eax                      ; case (en double)
        lea     rsi, [ray_d]
        movsd   xmm1, [rsi + rbx*8]
        xorpd   xmm3, xmm3
        lea     rdi, [ray_step]
        comisd  xmm1, xmm3
        ja      .forward
        jb      .backward
        mov     dword [rdi + rbx*4], 0          ; parallèle à cet axe : jamais de frontière
        movsd   xmm4, [ray_inf]
        lea     rsi, [ray_tdelta]
        movsd   [rsi + rbx*8], xmm4
        lea     rsi, [ray_tmax]
        movsd   [rsi + rbx*8], xmm4
        jmp     .axis_next
.forward:
        mov     dword [rdi + rbx*4], 1
        movsd   xmm4, [one_d]
        divsd   xmm4, xmm1                      ; 1 / d
        addsd   xmm2, [one_d]
        subsd   xmm2, xmm0                      ; case + 1 − o
        jmp     .axis_store
.backward:
        mov     dword [rdi + rbx*4], -1
        xorpd   xmm4, xmm4
        subsd   xmm4, xmm1
        movsd   xmm5, [one_d]
        divsd   xmm5, xmm4
        movsd   xmm4, xmm5                      ; 1 / |d|
        subsd   xmm0, xmm2
        movsd   xmm2, xmm0                      ; o − case
.axis_store:
        lea     rsi, [ray_tdelta]
        movsd   [rsi + rbx*8], xmm4
        mulsd   xmm2, xmm4
        lea     rsi, [ray_tmax]
        movsd   [rsi + rbx*8], xmm2
.axis_next:
        inc     ebx
        cmp     ebx, 3
        jb      .axis

        mov     esi, 3 * REACH + 3              ; étapes au plus
.step:
        mov     eax, [ray_cell]                 ; case d'avant (où l'on poserait)
        mov     [place_x], eax
        mov     eax, [ray_cell + 4]
        mov     [place_y], eax
        mov     eax, [ray_cell + 8]
        mov     [place_z], eax
        ; axe de la frontière la plus proche
        xor     ebx, ebx
        movsd   xmm0, [ray_tmax]
        comisd  xmm0, [ray_tmax + 8]
        jbe     .min_xy
        mov     ebx, 1
        movsd   xmm0, [ray_tmax + 8]
.min_xy:
        comisd  xmm0, [ray_tmax + 16]
        jbe     .min
        mov     ebx, 2
        movsd   xmm0, [ray_tmax + 16]
.min:
        comisd  xmm0, [reach_d]
        ja      .done                           ; trop loin
        lea     rdi, [ray_tmax]
        addsd   xmm0, [rdi + rbx*8 + (ray_tdelta - ray_tmax)]
        movsd   [rdi + rbx*8], xmm0
        lea     rdi, [ray_step]
        mov     eax, [rdi + rbx*4]
        lea     rdi, [ray_cell]
        add     [rdi + rbx*4], eax
        mov     edx, [ray_cell + 4]
        test    edx, edx
        js      .done                           ; sous le monde
        cmp     edx, WORLD_Y
        jge     .next                           ; au-dessus : de l'air
        mov     ecx, [ray_cell]
        sar     ecx, CHUNK_SHIFT
        mov     edx, [ray_cell + 8]
        sar     edx, CHUNK_SHIFT
        call    column_state
        test    al, COL_GENERATED
        jz      .done                           ; pas encore générée
        mov     ecx, [ray_cell]
        mov     edx, [ray_cell + 4]
        mov     r8d, [ray_cell + 8]
        call    world_get
        test    eax, eax
        jz      .next
        cmp     eax, BLOCK_WATER
        je      .next
        mov     [target_block], eax
        mov     eax, [ray_cell]
        mov     [target_x], eax
        mov     eax, [ray_cell + 4]
        mov     [target_y], eax
        mov     eax, [ray_cell + 8]
        mov     [target_z], eax
        mov     byte [target_valid], 1
        jmp     .done
.next:
        dec     esi
        jnz     .step
.done:
        add     rsp, 32
        pop     rdi
        pop     rsi
        pop     rbx
        ret

; remesh_column(ecx = cx, edx = cz) : refait le maillage de la colonne si elle en a un.
remesh_column:
        push    rbx
        push    rsi
        push    rdi
        push    rbp
        sub     rsp, 40
        mov     ebx, ecx
        mov     esi, edx
        call    column_state
        test    al, COL_MESHED
        jz      .done
        mov     edi, r10d                       ; case
        mov     ecx, edi
        call    mesh_free_column
        xor     ecx, ecx
        call    context_of                      ; contexte du cœur principal
        mov     rbp, rax
        mov     ecx, edi
        mov     edx, ebx
        mov     r8d, esi
        call    mesh_column
.done:
        add     rsp, 40
        pop     rbp
        pop     rdi
        pop     rsi
        pop     rbx
        ret

; block_changed(ecx = x, edx = z) : remaille la colonne du bloc, et la voisine s'il est au bord.
block_changed:
        push    rbx
        push    rsi
        sub     rsp, 40
        mov     ebx, ecx
        mov     esi, edx
        sar     ecx, CHUNK_SHIFT
        sar     edx, CHUNK_SHIFT
        call    remesh_column
%macro NEIGHBOR 4                               ; coordonnée, valeur au bord, décalage cx, décalage cz
        mov     eax, %1
        and     eax, CHUNK_SIZE - 1
        cmp     eax, %2
        jne     %%skip
        mov     ecx, ebx
        sar     ecx, CHUNK_SHIFT
        add     ecx, %3
        mov     edx, esi
        sar     edx, CHUNK_SHIFT
        add     edx, %4
        call    remesh_column
%%skip:
%endmacro
        NEIGHBOR ebx, 0, -1, 0
        NEIGHBOR ebx, CHUNK_SIZE - 1, 1, 0
        NEIGHBOR esi, 0, 0, -1
        NEIGHBOR esi, CHUNK_SIZE - 1, 0, 1
        add     rsp, 40
        pop     rsi
        pop     rbx
        ret

; eax = player_overlaps(ecx = x, edx = y, r8d = z) : 1 si la boîte du joueur touche cette case.
player_overlaps:
        mov     [ray_tmp_cell], ecx
        mov     [ray_tmp_cell + 4], edx
        mov     [ray_tmp_cell + 8], r8d
        xor     ecx, ecx
.axis:
        lea     rax, [ray_tmp_cell]
        cvtsi2sd xmm2, dword [rax + rcx*4]      ; case : [c, c + 1]
        lea     rax, [pl_pos]
        movsd   xmm0, [rax + rcx*8]
        lea     rax, [lo_off]
        addsd   xmm0, [rax + rcx*8]             ; bas de la boîte
        movsd   xmm1, [rax + rcx*8 + (hi_off - lo_off)]
        lea     rax, [pl_pos]
        addsd   xmm1, [rax + rcx*8]             ; haut de la boîte
        addsd   xmm0, [box_eps]
        subsd   xmm1, [box_eps]
        comisd  xmm1, xmm2
        jbe     .apart                          ; haut ≤ c
        addsd   xmm2, [one_d]
        comisd  xmm0, xmm2
        jae     .apart                          ; bas ≥ c + 1
        inc     ecx
        cmp     ecx, 3
        jb      .axis
        mov     eax, 1
        ret
.apart:
        xor     eax, eax
        ret

; ACTION bouton (bit), caractère, étiquette : saute à l'étiquette si l'action est demandée à cette image
; (clic : tout de suite ; bouton tenu ou frappe de la touche, répétée par le clavier : au plus toutes les
; ACTION_REPEAT secondes). rbx = INPUT.
%macro ACTION 3
        test    byte [rbx + IN_CLICKS], %1
        jnz     %3
        xorps   xmm0, xmm0
        comiss  xmm0, [action_timer]
        jb      %%no                            ; pas encore
        test    byte [rbx + IN_BUTTONS], %1
        jnz     %3
        cmp     word [rbx + IN_CHAR], %2
        je      %3
%%no:
%endmacro

interact_update:
        push    rbx
        push    rsi
        push    rdi
        sub     rsp, 32
        mov     rbx, rcx                        ; INPUT

        ; Choix du bloc : 1 à 9 (et les mêmes touches d'un clavier français sans Maj, sauf 6 : « - »)
        movzx   eax, word [rbx + IN_CHAR]
        lea     ecx, [rax - '1']
        cmp     ecx, HOTBAR_SLOTS
        jb      .select
        lea     rdx, [azerty_digits]
        xor     ecx, ecx
.azerty:
        movzx   r8d, byte [rdx + rcx]
        test    r8d, r8d
        jz      .azerty_next                    ; (case sans touche)
        cmp     eax, r8d
        je      .select
.azerty_next:
        inc     ecx
        cmp     ecx, HOTBAR_SLOTS
        jb      .azerty
        jmp     .aim
.select:
        mov     [hotbar_slot], ecx
.aim:
        movss   xmm0, [action_timer]
        subss   xmm0, [dt]
        maxss   xmm0, [zero_f]
        movss   [action_timer], xmm0
        call    raycast
        ACTION  1, 'x', .break
        ACTION  2, 'e', .place
        jmp     .done

.break:
        cmp     byte [target_valid], 0
        je      .acted
        mov     ecx, [target_x]
        mov     edx, [target_y]
        mov     r8d, [target_z]
        mov     r9d, BLOCK_AIR
        call    world_set
        test    eax, eax
        jz      .acted
        mov     ecx, [target_x]
        mov     edx, [target_z]
        call    block_changed
        jmp     .acted

.place:
        cmp     byte [target_valid], 0
        je      .acted
        mov     ecx, [place_x]
        mov     edx, [place_y]
        mov     r8d, [place_z]
        call    world_get
        test    eax, eax
        jz      .free
        cmp     eax, BLOCK_WATER
        jne     .acted                          ; déjà occupée
.free:
        mov     ecx, [place_x]
        mov     edx, [place_y]
        mov     r8d, [place_z]
        call    player_overlaps
        test    eax, eax
        jnz     .acted                          ; le joueur est là
        mov     eax, [hotbar_slot]
        lea     rcx, [hotbar]
        movzx   r9d, byte [rcx + rax]
        mov     ecx, [place_x]
        mov     edx, [place_y]
        mov     r8d, [place_z]
        call    world_set
        test    eax, eax
        jz      .acted
        mov     ecx, [place_x]
        mov     edx, [place_z]
        call    block_changed

.acted:
        mov     eax, [action_repeat]
        mov     [action_timer], eax
        call    raycast                         ; le bloc visé a pu changer
.done:
        add     rsp, 32
        pop     rdi
        pop     rsi
        pop     rbx
        ret

; --- Dessin ------------------------------------------------------------------------------

interact_draw:
        push    rbx
        push    rsi
        push    rdi
        push    r12
        push    r13
        push    r14
        push    r15
        sub     rsp, 64
        mov     r12, rcx                        ; surface
        cmp     byte [target_valid], 0
        je      .hotbar

        ; Contour : coins du bloc relatifs à la caméra, projetés (espace de découpe)
        xor     ebx, ebx                        ; axe
.relative:
        lea     rax, [target_x]
        cvtsi2sd xmm0, dword [rax + rbx*4]
        lea     rax, [cam_x]
        cvtss2sd xmm1, [rax + rbx*4]
        subsd   xmm0, xmm1
        cvtsd2ss xmm0, xmm0
        lea     rax, [outline_rel]
        movss   [rax + rbx*4], xmm0
        ; faces tournées vers la caméra : − si le bloc est devant (rel > 0), + si derrière (rel + 1 < 0)
        lea     rax, [outline_faces]
        xorps   xmm1, xmm1
        comiss  xmm0, xmm1
        seta    byte [rax + rbx*2]
        addss   xmm0, [one_f]
        comiss  xmm1, xmm0
        seta    byte [rax + rbx*2 + 1]
        inc     ebx
        cmp     ebx, 3
        jb      .relative
        ; … et découvertes : la case voisine de l'autre côté de la face n'est ni pleine ni hors du monde chargé
        xor     esi, esi                        ; face : axe × 2 + côté
.exposed:
        lea     rax, [outline_faces]
        cmp     byte [rax + rsi], 0
        je      .exposed_next
        mov     eax, [target_x]
        mov     [outline_cell], eax
        mov     eax, [target_y]
        mov     [outline_cell + 4], eax
        mov     eax, [target_z]
        mov     [outline_cell + 8], eax
        mov     ecx, esi
        shr     ecx, 1                          ; axe
        mov     eax, esi
        and     eax, 1
        lea     eax, [rax*2 - 1]                ; côté − : −1, côté + : +1
        lea     rdx, [outline_cell]
        add     [rdx + rcx*4], eax
        mov     ecx, [outline_cell]
        mov     edx, [outline_cell + 4]
        mov     r8d, [outline_cell + 8]
        call    block_solid                     ; (player.asm : colonne absente = pleine)
        lea     rcx, [outline_faces]
        test    eax, eax
        jz      .exposed_next
        mov     byte [rcx + rsi], 0             ; cachée par la case voisine
.exposed_next:
        inc     esi
        cmp     esi, 6
        jb      .exposed
        xor     ebx, ebx                        ; coin : bits x, y, z
.corner:
        xor     eax, eax
.corner_axis:
        lea     rcx, [outline_rel]
        movss   xmm0, [rcx + rax*4]
        bt      ebx, eax
        jnc     .low
        addss   xmm0, [one_f]
.low:
        lea     rcx, [outline_v]
        movss   [rcx + rax*4], xmm0
        inc     eax
        cmp     eax, 3
        jb      .corner_axis
        mov     eax, [one_f]
        mov     [outline_v + 12], eax           ; w = 1
        mov     ecx, ebx
        shl     ecx, 4
        lea     rax, [outline_clip]
        add     rcx, rax
        lea     rdx, [m_vp]
        lea     r8, [outline_v]
        call    mat4_mul_vec4
        inc     ebx
        cmp     ebx, 8
        jb      .corner

        xor     esi, esi                        ; arête
.edge:
        lea     rax, [cube_edges]
        movzx   r13d, byte [rax + rsi*2]        ; coin de départ
        movzx   r14d, byte [rax + rsi*2 + 1]    ; coin d'arrivée
        mov     eax, r13d
        xor     eax, r14d
        bsf     edi, eax                        ; axe de l'arête
        xor     ecx, ecx                        ; autre axe : ses faces
        xor     r15d, r15d                      ; visible ?
.face:
        cmp     ecx, edi
        je      .face_next
        mov     eax, r13d
        shr     eax, cl
        and     eax, 1                          ; côté
        lea     edx, [rcx*2 + rax]
        lea     rax, [outline_faces]
        or      r15b, [rax + rdx]
.face_next:
        inc     ecx
        cmp     ecx, 3
        jb      .face
        test    r15b, r15b
        jz      .edge_next
        mov     ecx, r13d
        mov     edx, r14d
        call    outline_segment
.edge_next:
        inc     esi
        cmp     esi, 12
        jb      .edge

.hotbar:
        ; Barre d'objets, centrée
        xor     ebx, ebx
.slot:
        imul    r13d, ebx, SLOT_PITCH
        add     r13d, (VIEW_W - HOTBAR_SLOTS * SLOT_PITCH + SLOT_PITCH - SLOT_SIZE) / 2
        cmp     ebx, [hotbar_slot]
        jne     .plain
        lea     edx, [r13 - 1]
        mov     r8d, HOTBAR_Y - 1
        mov     r9d, SLOT_SIZE + 2
        mov     dword [rsp + 32], SLOT_SIZE + 2
        mov     dword [rsp + 40], SLOT_SELECTED
        mov     rcx, r12
        call    draw_rect
        jmp     .inner
.plain:
        mov     edx, r13d
        mov     r8d, HOTBAR_Y
        mov     r9d, SLOT_SIZE
        mov     dword [rsp + 32], SLOT_SIZE
        mov     dword [rsp + 40], SLOT_BORDER
        mov     rcx, r12
        call    draw_rect
.inner:
        lea     edx, [r13 + 1]
        mov     r8d, HOTBAR_Y + 1
        mov     r9d, SLOT_SIZE - 2
        mov     dword [rsp + 32], SLOT_SIZE - 2
        mov     dword [rsp + 40], PANEL
        mov     rcx, r12
        call    draw_rect
        ; image du bloc : sa texture de côté, 16 × 16
        lea     rax, [hotbar]
        movzx   ecx, byte [rax + rbx]
        lea     rax, [block_textures]
        movzx   ecx, byte [rax + rcx*4 + 1]
        call    tex_address
        mov     rsi, rax
        mov     eax, [r12 + SURF_PITCH]
        imul    eax, eax, HOTBAR_Y + 2
        lea     eax, [rax + r13 + 2]
        mov     rdi, [r12 + SURF_BASE]
        lea     rdi, [rdi + rax*4]
        mov     r14d, TEX_SIZE
.icon_row:
        mov     ecx, TEX_SIZE
        rep     movsd
        mov     eax, [r12 + SURF_PITCH]
        sub     eax, TEX_SIZE
        lea     rdi, [rdi + rax*4]
        dec     r14d
        jnz     .icon_row
        inc     ebx
        cmp     ebx, HOTBAR_SLOTS
        jb      .slot

        ; Nom du bloc choisi, centré au-dessus
        mov     eax, [hotbar_slot]
        lea     rcx, [hotbar]
        movzx   ecx, byte [rcx + rax]
        call    block_name
        mov     rsi, rax
        xor     ecx, ecx
.length:
        cmp     byte [rsi + rcx], 0
        je      .measured
        inc     ecx
        jmp     .length
.measured:
        imul    ecx, ecx, 6
        mov     ebx, VIEW_W
        sub     ebx, ecx
        sar     ebx, 1
        lea     edx, [rbx + 1]
        mov     r8d, HOTBAR_Y - 11
        mov     r9, rsi
        mov     dword [rsp + 32], TEXT_SHADOW
        mov     dword [rsp + 40], 1
        mov     rcx, r12
        call    draw_text
        mov     edx, ebx
        mov     r8d, HOTBAR_Y - 12
        mov     r9, rsi
        mov     dword [rsp + 32], TEXT_COLOR
        mov     dword [rsp + 40], 1
        mov     rcx, r12
        call    draw_text

        add     rsp, 64
        pop     r15
        pop     r14
        pop     r13
        pop     r12
        pop     rdi
        pop     rsi
        pop     rbx
        ret

; outline_segment(ecx = coin, edx = coin) : arête du contour, coupée devant la caméra (w ≥ near_w de
; raster.asm, comme les triangles), sur la
; surface r12.
outline_segment:
        push    rbx
        sub     rsp, 48
        shl     ecx, 4
        shl     edx, 4
        lea     rax, [outline_clip]
        movaps  xmm0, [rax + rcx]               ; A (x, y, z, w)
        movaps  xmm1, [rax + rdx]               ; B
        movss   xmm2, [near_w]
        movaps  xmm3, xmm0
        shufps  xmm3, xmm3, 0xFF                ; wA
        movaps  xmm4, xmm1
        shufps  xmm4, xmm4, 0xFF                ; wB
        comiss  xmm3, xmm2
        jae     .a_in
        comiss  xmm4, xmm2
        jb      .done                           ; les deux derrière
        ; A derrière : A ← A + t (B − A), t = (NEAR − wA) / (wB − wA)
        movss   xmm5, xmm2
        subss   xmm5, xmm3
        subss   xmm4, xmm3
        divss   xmm5, xmm4
        shufps  xmm5, xmm5, 0
        movaps  xmm4, xmm1
        subps   xmm4, xmm0
        mulps   xmm4, xmm5
        addps   xmm0, xmm4
        jmp     .project
.a_in:
        comiss  xmm4, xmm2
        jae     .project
        movss   xmm5, xmm2                      ; B derrière : B ← B + t (A − B)
        subss   xmm5, xmm4
        subss   xmm3, xmm4
        divss   xmm5, xmm3
        shufps  xmm5, xmm5, 0
        movaps  xmm3, xmm0
        subps   xmm3, xmm1
        mulps   xmm3, xmm5
        addps   xmm1, xmm3
.project:
        movaps  [outline_a], xmm0
        movaps  [outline_b], xmm1
        lea     rcx, [outline_a]
        call    to_screen
        mov     ebx, eax
        mov     [rsp + 32], edx                 ; (y de A)
        lea     rcx, [outline_b]
        call    to_screen
        mov     r9d, eax
        mov     [rsp + 32 + 8], edx
        mov     eax, [rsp + 32]
        mov     r8d, eax
        mov     eax, [rsp + 40]
        mov     [rsp + 32], eax                 ; 5e argument : y1
        mov     dword [rsp + 40], OUTLINE_COLOR ; 6e : couleur
        mov     edx, ebx
        mov     rcx, r12
        call    draw_line
.done:
        add     rsp, 48
        pop     rbx
        ret

; eax = x, edx = y ← to_screen(rcx = point (x, y, z, w) en espace de découpe, w > 0) : pixel de la vue,
; borné à ±4096 (une arête qui sort de l'écran reste courte à parcourir).
to_screen:
        movss   xmm0, [one_f]
        divss   xmm0, [rcx + 12]
        movss   xmm1, [rcx]
        mulss   xmm1, xmm0
        addss   xmm1, [one_f]
        mulss   xmm1, [half_view_w]
        maxss   xmm1, [screen_min]
        minss   xmm1, [screen_max]
        cvtss2si eax, xmm1
        movss   xmm1, [rcx + 4]
        mulss   xmm1, xmm0
        movss   xmm2, [one_f]
        subss   xmm2, xmm1
        mulss   xmm2, [half_view_h]
        maxss   xmm2, [screen_min]
        minss   xmm2, [screen_max]
        cvtss2si edx, xmm2
        ret

%endif

%ifdef PART_DATA
        align   16
outline_clip:           times 8 * 4 dd 0        ; coins projetés
outline_v:              dd 0, 0, 0, 0
outline_a:              dd 0, 0, 0, 0
outline_b:              dd 0, 0, 0, 0
outline_rel:            dd 0, 0, 0              ; bloc visé moins la caméra
outline_faces:          db 0, 0, 0, 0, 0, 0     ; [axe × 2 + côté] : face tournée vers la caméra
; Arêtes du cube : paires de coins (bit 0 = x, bit 1 = y, bit 2 = z)
cube_edges:             db 0, 1, 2, 3, 4, 5, 6, 7       ; le long de x
                        db 0, 2, 1, 3, 4, 6, 5, 7       ; le long de y
                        db 0, 4, 1, 5, 2, 6, 3, 7       ; le long de z
        align   8
ray_o:                  dq 0.0, 0.0, 0.0        ; origine du rayon (yeux)
ray_d:                  dq 0.0, 0.0, 0.0        ; direction (unitaire)
ray_tmax:               dq 0.0, 0.0, 0.0        ; longueur de rayon jusqu'à la prochaine frontière, par axe
ray_tdelta:             dq 0.0, 0.0, 0.0        ; longueur de rayon pour traverser une case
ray_tmp:                dq 0.0
ray_inf:                dq 1.0e30
reach_d:                dq 5.0                  ; REACH
one_d:                  dq 1.0
ray_cell:               dd 0, 0, 0
ray_step:               dd 0, 0, 0
ray_tmp_cell:           dd 0, 0, 0
outline_cell:           dd 0, 0, 0              ; case voisine d'une face du bloc visé
target_x:               dd 0                    ; bloc visé (target_x, _y, _z se suivent)
target_y:               dd 0
target_z:               dd 0
target_block:           dd 0
place_x:                dd 0                    ; case où poser
place_y:                dd 0
place_z:                dd 0
hotbar_slot:            dd 0                    ; case choisie (0 à 8)
action_timer:           dd 0.0                  ; secondes avant la prochaine répétition
action_repeat:          dd 0.25
zero_f:                 dd 0.0
one_f:                  dd 1.0
half_view_w:            dd 320.0                ; VIEW_W / 2
half_view_h:            dd 180.0                ; VIEW_H / 2
screen_min:             dd -4096.0
screen_max:             dd 4096.0
target_valid:           db 0
hotbar:                 db BLOCK_STONE, BLOCK_COBBLE, BLOCK_DIRT, BLOCK_GRASS, BLOCK_PLANKS
                        db BLOCK_LOG, BLOCK_BRICK, BLOCK_SAND, BLOCK_LEAVES
azerty_digits:          db '&', 0xE9, '"', "'", '(', 0, 0xE8, '_', 0xE7   ; 1 à 9 sans Maj (6 : aucun)
%macro BLOCK_NAME 1
%%name: db %1, 0
        times 16 - ($ - %%name) db 0
%endmacro
block_names:
        BLOCK_NAME "Air"
        BLOCK_NAME "Herbe"
        BLOCK_NAME "Terre"
        BLOCK_NAME "Pierre"
        BLOCK_NAME "Sable"
        BLOCK_NAME "Tronc"
        BLOCK_NAME "Feuillage"
        BLOCK_NAME "Planches"
        BLOCK_NAME "Paves"
        BLOCK_NAME "Briques"
        BLOCK_NAME "Eau"
        BLOCK_NAME "Neige"
        BLOCK_NAME "Gravier"
        BLOCK_NAME "Minerai sombre"
        BLOCK_NAME "Minerai de fer"
        BLOCK_NAME "Cristal"
%if VIEW_W != 640 || VIEW_H != 360
  %error "interact.asm : half_view_w/half_view_h à mettre à jour avec VIEW_W/VIEW_H"
%endif
%endif
