; video.asm — mémoire et affichage.
;
;   rax = platform_alloc(rcx = octets)   pages mises à zéro (AllocatePages), 0 en cas d'échec
;   eax = video_init()                   trouve l'écran, prépare la vue VIEW_W × VIEW_H ;
;                                        VIDEO_OK ou un code d'erreur (voir main.asm)
;   video_present()                      copie la vue à l'écran, agrandie d'un facteur entier
;
; Le jeu dessine toujours dans `view` (VIEW_W × VIEW_H, BGRX). video_present l'agrandit du plus
; grand facteur entier qui tient à l'écran, la centre, et convertit en RGBX si l'écran l'exige.
; Mode vidéo : on garde celui du firmware (en général la résolution native de l'écran) s'il convient ;
; sinon on prend, parmi les modes proposés, celui qui permet le plus grand agrandissement.
; On n'écrit dans la mémoire vidéo que ligne par ligne, sans jamais la relire (elle est lente à lire).

%ifdef PART_CODE

platform_alloc:
        xor     eax, eax
        cmp     byte [system_mode], 0           ; mode système : tout est réservé avant (kernel.asm)
        jne     .none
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
.none:
        ret

video_init:
        push    rbx
        push    rsi
        push    rdi
        push    r12
        push    r13
        sub     rsp, 48                         ; 32 + taille de l'info + adresse de l'info
        lea     rcx, [gop_guid]
        xor     edx, edx
        lea     r8, [gop]
        mov     rax, [boot_services]
        call    [rax + BS_LOCATE_PROTOCOL]
        test    rax, rax
        jnz     .no_gop

        mov     rax, [gop]
        mov     rax, [rax + GOP_MODE]
        mov     rcx, [rax + GOPMODE_INFO]
        call    mode_scale
        test    eax, eax
        jnz     .mode_ready

        ; Mode actuel inutilisable : on cherche le meilleur.
        mov     rax, [gop]
        mov     rax, [rax + GOP_MODE]
        mov     esi, [rax + GOPMODE_MAX_MODE]
        xor     r12d, r12d                      ; mode examiné
        mov     r13d, -1                        ; meilleur mode
        xor     ebx, ebx                        ; son facteur
.query:
        cmp     r12d, esi
        jae     .chosen
        mov     rcx, [gop]
        mov     edx, r12d
        lea     r8, [rsp + 32]
        lea     r9, [rsp + 40]
        call    [rcx + GOP_QUERY_MODE]
        test    rax, rax
        jnz     .next
        mov     rcx, [rsp + 40]
        call    mode_scale
        cmp     eax, ebx
        jbe     .free
        mov     ebx, eax
        mov     r13d, r12d
.free:
        mov     rcx, [rsp + 40]
        mov     rax, [boot_services]
        call    [rax + BS_FREE_POOL]
.next:
        inc     r12d
        jmp     .query
.chosen:
        cmp     r13d, -1
        je      .no_mode
        mov     rcx, [gop]
        mov     edx, r13d
        call    [rcx + GOP_SET_MODE]
        test    rax, rax
        jnz     .no_mode

.mode_ready:
        mov     rax, [gop]
        mov     rax, [rax + GOP_MODE]
        mov     rcx, [rax + GOPMODE_FB_BASE]
        mov     [screen + SURF_BASE], rcx
        mov     rdx, [rax + GOPMODE_INFO]
        mov     ecx, [rdx + GOPINFO_HRES]
        mov     [screen + SURF_WIDTH], ecx
        mov     ecx, [rdx + GOPINFO_VRES]
        mov     [screen + SURF_HEIGHT], ecx
        mov     ecx, [rdx + GOPINFO_PIXELS_PER_LINE]
        mov     [screen + SURF_PITCH], ecx
        mov     ecx, [rdx + GOPINFO_PIXEL_FORMAT]
        mov     [screen + SURF_FORMAT], ecx
        mov     rcx, rdx
        call    mode_scale
        mov     ebx, eax
        mov     [video_scale], ebx

        mov     ecx, VIEW_W * VIEW_H * 4
        call    platform_alloc
        test    rax, rax
        jz      .no_memory
        mov     [view + SURF_BASE], rax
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
        jz      .no_memory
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

        mov     eax, VIDEO_OK
        jmp     .return
.no_gop:
        mov     eax, VIDEO_NO_GOP
        jmp     .return
.no_mode:
        mov     eax, VIDEO_NO_MODE
        jmp     .return
.no_memory:
        mov     eax, VIDEO_NO_MEMORY
.return:
        add     rsp, 48
        pop     r13
        pop     r12
        pop     rdi
        pop     rsi
        pop     rbx
        ret

; eax = mode_scale(rcx = EFI_GRAPHICS_OUTPUT_MODE_INFORMATION) : facteur d'agrandissement possible,
; 0 si le mode ne convient pas (format de pixels non géré ou écran plus petit que la vue).
mode_scale:
        cmp     dword [rcx + GOPINFO_PIXEL_FORMAT], PIXEL_BGRX
        ja      .unusable
        mov     eax, [rcx + GOPINFO_HRES]
        xor     edx, edx
        mov     r8d, VIEW_W
        div     r8d
        mov     r9d, eax
        mov     eax, [rcx + GOPINFO_VRES]
        xor     edx, edx
        mov     r8d, VIEW_H
        div     r8d
        cmp     eax, r9d
        cmova   eax, r9d
        ret
.unusable:
        xor     eax, eax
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
gop:                    dq 0
video_line:             dq 0
video_scale:            dd 0
video_ox:               dd 0
video_oy:               dd 0
gop_guid:               GUID GOP_GUID_VALUE
%endif
