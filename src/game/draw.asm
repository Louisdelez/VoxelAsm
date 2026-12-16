; draw.asm — primitives de dessin sur une surface BGRX (couleur = 0x00RRGGBB).
;
;   draw_rect(rcx = surface, edx = x, r8d = y, r9d = largeur, [pile] hauteur, [pile] couleur)
;   draw_vgradient(rcx = surface, edx = y, r8d = hauteur, r9d = couleur du haut, [pile] couleur du bas)
;   draw_line(rcx = surface, edx = x0, r8d = y0, r9d = x1, [pile] y1, [pile] couleur)   segment d'un pixel
;                                        d'épaisseur (Bresenham), extrémités comprises
;   draw_dim(rcx = surface)              assombrit toute la surface de moitié (fond d'un menu)
;   eax = color_scale(ecx = couleur, edx = facteur 0…256)   chaque composante × facteur / 256
;   eax = color_lerp(ecx = couleur a, edx = couleur b, r8d = t 0…256)   a + (b − a) × t / 256, par composante
;
; Coordonnées signées ; tout ce qui sort de la surface est coupé.

%ifdef PART_CODE

; eax = color_scale(ecx = couleur 0x00RRGGBB, edx = facteur 0…256) : chaque composante × facteur / 256.
color_scale:
        mov     eax, ecx
        and     eax, 0xFF
        imul    eax, edx
        shr     eax, 8                          ; bleu
        mov     r8d, ecx
        shr     r8d, 8
        and     r8d, 0xFF
        imul    r8d, edx
        shr     r8d, 8
        shl     r8d, 8
        or      eax, r8d                        ; vert
        mov     r8d, ecx
        shr     r8d, 16
        and     r8d, 0xFF
        imul    r8d, edx
        shr     r8d, 8
        shl     r8d, 16
        or      eax, r8d                        ; rouge
        ret

draw_rect:
        push    rbx
        push    rdi
        mov     r10d, [rsp + 16 + 40]           ; hauteur
        mov     eax, [rsp + 16 + 48]            ; couleur
        lea     r11d, [rdx + r9]                ; x1 = x + largeur
        add     r10d, r8d                       ; y1 = y + hauteur
        test    edx, edx
        jns     .x0
        xor     edx, edx
.x0:
        test    r8d, r8d
        jns     .y0
        xor     r8d, r8d
.y0:
        cmp     r11d, [rcx + SURF_WIDTH]
        jle     .x1
        mov     r11d, [rcx + SURF_WIDTH]
.x1:
        cmp     r10d, [rcx + SURF_HEIGHT]
        jle     .y1
        mov     r10d, [rcx + SURF_HEIGHT]
.y1:
        sub     r11d, edx                       ; largeur visible
        jle     .done
        sub     r10d, r8d                       ; hauteur visible
        jle     .done
        mov     ebx, [rcx + SURF_PITCH]
        mov     r9d, r8d
        imul    r9, rbx
        add     r9, rdx
        shl     r9, 2
        add     r9, [rcx + SURF_BASE]           ; premier pixel
        shl     rbx, 2                          ; octets par ligne
.row:
        mov     rdi, r9
        mov     ecx, r11d
        rep     stosd
        add     r9, rbx
        dec     r10d
        jnz     .row
.done:
        pop     rdi
        pop     rbx
        ret

; Canal %1 (décalage 16, 8 ou 0) : haut + (bas − haut) × ligne / hauteur, ajouté à r10d.
%macro LERP_CHANNEL 1
        mov     eax, r15d
        shr     eax, %1
        and     eax, 255
        mov     r8d, eax
        mov     eax, esi
        shr     eax, %1
        and     eax, 255
        sub     eax, r8d
        imul    eax, ebx
        cdq
        idiv    r14d
        add     eax, r8d
        shl     eax, %1
        or      r10d, eax
%endmacro

draw_vgradient:
        push    rbx
        push    rsi
        push    rdi
        push    r12
        push    r13
        push    r14
        push    r15
        mov     r12, rcx
        mov     r13d, edx
        mov     r14d, r8d
        mov     r15d, r9d
        mov     esi, [rsp + 56 + 40]            ; couleur du bas
        test    r14d, r14d
        jle     .done
        xor     ebx, ebx                        ; ligne dans le dégradé
.row:
        lea     eax, [r13 + rbx]
        test    eax, eax
        js      .next
        cmp     eax, [r12 + SURF_HEIGHT]
        jge     .done
        mov     r11d, eax
        xor     r10d, r10d
        LERP_CHANNEL 16
        LERP_CHANNEL 8
        LERP_CHANNEL 0
        mov     ecx, [r12 + SURF_PITCH]
        imul    rcx, r11
        shl     rcx, 2
        mov     rdi, [r12 + SURF_BASE]
        add     rdi, rcx
        mov     ecx, [r12 + SURF_WIDTH]
        mov     eax, r10d
        rep     stosd
.next:
        inc     ebx
        cmp     ebx, r14d
        jb      .row
.done:
        pop     r15
        pop     r14
        pop     r13
        pop     r12
        pop     rdi
        pop     rsi
        pop     rbx
        ret

color_lerp:
        push    rbx
        xor     eax, eax
        mov     r11d, 16                        ; décalage de la composante (rouge, vert, bleu)
.channel:
        mov     r9d, ecx
        mov     r10d, edx
        push    rcx
        mov     ecx, r11d
        shr     r9d, cl
        shr     r10d, cl
        pop     rcx
        and     r9d, 0xFF
        and     r10d, 0xFF
        sub     r10d, r9d
        imul    r10d, r8d
        sar     r10d, 8
        add     r9d, r10d
        push    rcx
        mov     ecx, r11d
        shl     r9d, cl
        pop     rcx
        or      eax, r9d
        sub     r11d, 8
        jns     .channel
        pop     rbx
        ret

draw_line:
        push    rbx
        push    rsi
        push    rdi
        push    r12
        push    r13
        push    r14
        push    r15
        mov     r12, rcx
        mov     ebx, edx                        ; x
        mov     esi, r8d                        ; y
        mov     edi, r9d                        ; x1
        mov     r13d, [rsp + 56 + 40]           ; y1
        mov     r14d, [rsp + 56 + 48]           ; couleur
        mov     r8d, edi
        sub     r8d, ebx
        mov     r10d, 1                         ; pas en x
        jns     .dx
        neg     r8d
        neg     r10d
.dx:                                            ; r8d = |x1 − x0|
        mov     r9d, r13d
        sub     r9d, esi
        mov     r11d, 1                         ; pas en y
        jns     .dy
        neg     r9d
        neg     r11d
.dy:
        neg     r9d                             ; r9d = −|y1 − y0|
        lea     r15d, [r8 + r9]                 ; erreur
.pixel:
        cmp     ebx, [r12 + SURF_WIDTH]
        jae     .step                           ; (non signé : négatif aussi)
        cmp     esi, [r12 + SURF_HEIGHT]
        jae     .step
        mov     eax, [r12 + SURF_PITCH]
        imul    eax, esi
        add     eax, ebx
        mov     rcx, [r12 + SURF_BASE]
        mov     [rcx + rax*4], r14d
.step:
        cmp     ebx, edi
        jne     .move
        cmp     esi, r13d
        je      .done
.move:
        lea     eax, [r15 + r15]                ; 2 × erreur
        cmp     eax, r9d
        jl      .no_x
        add     r15d, r9d
        add     ebx, r10d
.no_x:
        cmp     eax, r8d
        jg      .pixel
        add     r15d, r8d
        add     esi, r11d
        jmp     .pixel
.done:
        pop     r15
        pop     r14
        pop     r13
        pop     r12
        pop     rdi
        pop     rsi
        pop     rbx
        ret

draw_dim:
        push    rdi
        mov     r8, [rcx + SURF_BASE]
        mov     r9d, [rcx + SURF_HEIGHT]
        mov     r10d, [rcx + SURF_PITCH]
        shl     r10, 2
        mov     r11d, [rcx + SURF_WIDTH]
.row:
        mov     rdi, r8
        mov     edx, r11d
.pixel:
        mov     eax, [rdi]
        shr     eax, 1
        and     eax, 0x7F7F7F
        mov     [rdi], eax
        add     rdi, 4
        dec     edx
        jnz     .pixel
        add     r8, r10
        dec     r9d
        jnz     .row
        pop     rdi
        ret

%endif
