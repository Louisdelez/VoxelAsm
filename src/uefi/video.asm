; video.asm — mémoire et affichage.
;
;   rax = platform_alloc(rcx = octets)   pages mises à zéro (AllocatePages), 0 en cas d'échec
;   eax = video_init()                   prépare la vue interne VIEW_W × VIEW_H ; 1 = réussi
;   video_present()                      copie la vue à l'écran, agrandie d'un facteur entier
;
; Le jeu dessine toujours dans `view` (VIEW_W × VIEW_H, BGRX). video_present l'agrandit du plus
; grand facteur entier qui tient à l'écran, la centre, et convertit en RGBX si l'écran l'exige.
; On n'écrit dans la mémoire vidéo que ligne par ligne, sans jamais la relire (elle est lente à lire).

%ifdef PART_CODE

platform_alloc:
        push    rdi
        sub     rsp, 48                         ; 32 d'espace fantôme + adresse + nombre de pages
        add     rcx, 4095
        shr     rcx, 12
        mov     [rsp + 40], rcx
        mov     r8, rcx                         ; pages
        mov     ecx, ALLOCATE_ANY_PAGES
        mov     edx, EFI_LOADER_DATA
        lea     r9, [rsp + 32]
        mov     rax, [boot_services]
        call    [rax + BS_ALLOCATE_PAGES]
        test    rax, rax
        jnz     .fail
        mov     rdi, [rsp + 32]
        mov     rcx, [rsp + 40]
        shl     rcx, 9                          ; pages × 4096 / 8
        xor     eax, eax
        rep     stosq
        mov     rax, [rsp + 32]
        jmp     .return
.fail:
        xor     eax, eax
.return:
        add     rsp, 48
        pop     rdi
        ret

video_init:
        push    rbx
        push    rdi
        sub     rsp, 40
        mov     ecx, VIEW_W * VIEW_H * 4
        call    platform_alloc
        test    rax, rax
        jz      .fail
        mov     [view + SURF_BASE], rax

        ; facteur = min(largeur / VIEW_W, hauteur / VIEW_H)
        mov     eax, [screen + SURF_WIDTH]
        xor     edx, edx
        mov     ecx, VIEW_W
        div     ecx
        mov     ebx, eax
        mov     eax, [screen + SURF_HEIGHT]
        xor     edx, edx
        mov     ecx, VIEW_H
        div     ecx
        cmp     eax, ebx
        jae     .scale_ok
        mov     ebx, eax
.scale_ok:
        test    ebx, ebx
        jz      .fail                           ; écran plus petit que la vue : non géré
        mov     [video_scale], ebx
        imul    eax, ebx, VIEW_W
        mov     ecx, [screen + SURF_WIDTH]
        sub     ecx, eax
        shr     ecx, 1
        mov     [video_ox], ecx
        imul    eax, ebx, VIEW_H
        mov     ecx, [screen + SURF_HEIGHT]
        sub     ecx, eax
        shr     ecx, 1
        mov     [video_oy], ecx

        imul    ecx, ebx, VIEW_W * 4            ; une ligne agrandie
        call    platform_alloc
        test    rax, rax
        jz      .fail
        mov     [video_line], rax

        ; Écran entier en noir (les bandes autour de la vue restent noires).
        mov     rdx, [screen + SURF_BASE]
        mov     r8d, [screen + SURF_HEIGHT]
        mov     r9d, [screen + SURF_PITCH]
        shl     r9, 2
.clear:
        mov     rdi, rdx
        mov     ecx, [screen + SURF_WIDTH]
        xor     eax, eax
        rep     stosd
        add     rdx, r9
        dec     r8d
        jnz     .clear

        mov     eax, 1
        jmp     .return
.fail:
        xor     eax, eax
.return:
        add     rsp, 40
        pop     rdi
        pop     rbx
        ret

video_present:
        push    rbx
        push    rsi
        push    rdi
        push    r12
        push    r13
        push    r14
        push    r15
        mov     r12, [view + SURF_BASE]         ; ligne source
        mov     r13d, [video_scale]
        mov     r14d, [screen + SURF_PITCH]
        shl     r14, 2                          ; octets par ligne d'écran
        mov     eax, [video_oy]
        imul    rax, r14
        mov     ecx, [video_ox]
        lea     rax, [rax + rcx*4]
        add     rax, [screen + SURF_BASE]
        mov     r15, rax                        ; ligne de destination
        mov     r11d, [screen + SURF_FORMAT]
        mov     ebx, VIEW_H
.row:
        ; 1) agrandit la ligne horizontalement dans video_line (et convertit le format)
        mov     rsi, r12
        mov     rdi, [video_line]
        mov     r9d, VIEW_W
.pixel:
        mov     eax, [rsi]
        add     rsi, 4
        cmp     r11d, PIXEL_RGBX
        jne     .bgrx
        bswap   eax                             ; 00RRGGBB → BBGGRR00
        shr     eax, 8                          ; → 00BBGGRR
.bgrx:
        mov     ecx, r13d
.dup:
        mov     [rdi], eax
        add     rdi, 4
        dec     ecx
        jnz     .dup
        dec     r9d
        jnz     .pixel
        ; 2) la recopie `facteur` fois à l'écran
        mov     r10d, r13d
.copy:
        mov     rsi, [video_line]
        mov     rdi, r15
        imul    ecx, r13d, VIEW_W / 2           ; en mots de 8 octets
        rep     movsq
        add     r15, r14
        dec     r10d
        jnz     .copy
        add     r12, VIEW_W * 4
        dec     ebx
        jnz     .row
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
        align   8
view:                                           ; surface où le jeu dessine
        dq      0
        dd      VIEW_W, VIEW_H, VIEW_W, PIXEL_BGRX
video_line:             dq 0
video_scale:            dd 0
video_ox:               dd 0
video_oy:               dd 0
%endif
