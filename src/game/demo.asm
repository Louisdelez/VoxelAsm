; demo.asm — animation de démonstration (phase 1), indépendante de la plateforme.
;
;   demo_draw(rcx = surface, edx = temps)
;
; Motif : dégradés et « XOR » qui défilent ; prouve qu'on contrôle chaque pixel de l'écran.
; Fonction feuille (n'appelle rien) : pas d'espace fantôme nécessaire.

%ifdef PART_CODE

demo_draw:
        push    rbx
        push    rbp
        push    rsi
        push    rdi
        push    r12
        push    r13
        push    r14
        push    r15
        sub     rsp, 8                          ; [rsp] = pas vertical

        mov     r8, [rcx + SURF_BASE]
        mov     r9d, [rcx + SURF_WIDTH]
        mov     r10d, [rcx + SURF_HEIGHT]
        mov     r11d, [rcx + SURF_PITCH]
        shl     r11, 2                          ; octets par ligne
        mov     edi, [rcx + SURF_FORMAT]
        mov     esi, edx                        ; temps
        test    r9d, r9d
        jz      .done
        test    r10d, r10d
        jz      .done

        ; Pas en virgule fixe 16.16 pour parcourir 0..255 sur la largeur et la hauteur.
        mov     eax, 0x1000000
        xor     edx, edx
        div     r9d
        mov     ebx, eax                        ; pas horizontal
        mov     eax, 0x1000000
        xor     edx, edx
        div     r10d
        mov     [rsp], eax                      ; pas vertical

        xor     r13d, r13d                      ; y en 16.16
.row:
        mov     r15d, r13d
        shr     r15d, 16                        ; fy = 0..255
        mov     eax, esi
        shr     eax, 1
        add     eax, r15d
        and     eax, 0xFF
        shl     eax, 8
        mov     r14d, eax                       ; vert, constant sur la ligne
        mov     rcx, r8
        mov     r12d, r9d
        xor     edx, edx                        ; x en 16.16
.pixel:
        mov     ebp, edx
        shr     ebp, 16                         ; fx = 0..255
        mov     eax, ebp
        xor     eax, r15d
        add     eax, esi
        and     eax, 0xFF                       ; bleu = (fx xor fy) + t
        add     ebp, esi
        and     ebp, 0xFF
        shl     ebp, 16                         ; rouge = fx + t
        or      eax, ebp
        or      eax, r14d                       ; 0x00RRGGBB (ordre BGRX en mémoire)
        cmp     edi, PIXEL_RGBX
        jne     .store
        bswap   eax                             ; 0xBBGGRR00
        shr     eax, 8                          ; 0x00BBGGRR (ordre RGBX en mémoire)
.store:
        mov     [rcx], eax
        add     rcx, 4
        add     edx, ebx
        dec     r12d
        jnz     .pixel

        add     r8, r11
        add     r13d, [rsp]
        dec     r10d
        jnz     .row

.done:
        add     rsp, 8
        pop     r15
        pop     r14
        pop     r13
        pop     r12
        pop     rdi
        pop     rsi
        pop     rbp
        pop     rbx
        ret

%endif
