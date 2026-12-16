; devices.asm — périphériques simples du mode système : port série (console), clavier et souris PS/2.
;
;   serial_init()                     COM1 (0x3F8) à 115 200 bauds, 8N1 ; absent : la console se tait
;   serial_print_wide(rcx = CHAR16*)  chaîne UTF-16 (les messages de la console), octet bas de chaque caractère
;   serial_print_ascii(rcx = char*)   chaîne ASCII ; « \n » devient « \r\n »
;   eax = ps2_detect()                1 si un contrôleur PS/2 (i8042) répond
;   ps2_init()                        contrôleur sans interruptions, codes traduits (jeu 1), clavier et souris
;   ps2_poll()                        lit les octets en attente : touches (kb_event) et souris (mouse_event)
;
; Le clavier PS/2 signale l'appui et le relâchement de chaque touche : l'état des touches est exact (pas de
; « touche tenue » déduite des répétitions comme en mode firmware). Ses codes sont convertis en usages USB
; (positions des touches), traités ensuite comme ceux d'un clavier USB (keyboard.asm).
; Souris PS/2 : paquets de 3 octets (boutons, dx, dy), 4 pas par mm par défaut.

%define COM1            0x3F8
%define SERIAL_SPINS    100000
%define PS2_DATA        0x60
%define PS2_STATUS      0x64
%define PS2_SPINS       1000000

%ifdef PART_CODE

serial_init:
        mov     byte [serial_ok], 0
        mov     dx, COM1 + 5                    ; état de la ligne : 0xFF = pas de port
        in      al, dx
        cmp     al, 0xFF
        je      .return
        mov     dx, COM1 + 1
        xor     eax, eax
        out     dx, al                          ; pas d'interruptions
        mov     dx, COM1 + 3
        mov     al, 0x80
        out     dx, al                          ; diviseur…
        mov     dx, COM1
        mov     al, 1
        out     dx, al                          ; … 115 200 bauds
        mov     dx, COM1 + 1
        xor     eax, eax
        out     dx, al
        mov     dx, COM1 + 3
        mov     al, 0x03
        out     dx, al                          ; 8 bits, sans parité, 1 bit d'arrêt
        mov     dx, COM1 + 2
        mov     al, 0xC7
        out     dx, al                          ; tampons
        mov     dx, COM1 + 4
        mov     al, 0x03
        out     dx, al
        mov     byte [serial_ok], 1
.return:
        ret

; serial_put(cl = octet) (feuille : rax, rdx, r8)
serial_put:
        cmp     byte [serial_ok], 0
        je      .return
        mov     r8d, SERIAL_SPINS
        mov     dx, COM1 + 5
.ready:
        in      al, dx
        test    al, 0x20
        jnz     .send
        pause
        dec     r8d
        jnz     .ready
.send:
        mov     dx, COM1
        mov     al, cl
        out     dx, al
.return:
        ret

serial_print_wide:
        push    rsi
        mov     rsi, rcx
.char:
        movzx   ecx, word [rsi]
        test    ecx, ecx
        jz      .return
        add     rsi, 2
        call    serial_put
        jmp     .char
.return:
        pop     rsi
        ret

serial_print_ascii:
        push    rsi
        mov     rsi, rcx
.char:
        movzx   ecx, byte [rsi]
        test    ecx, ecx
        jz      .return
        inc     rsi
        cmp     ecx, 10
        jne     .put
        mov     ecx, 13
        call    serial_put
        mov     ecx, 10
.put:
        call    serial_put
        jmp     .char
.return:
        pop     rsi
        ret

; ps2_write(cl = octet, dx = port) : attend que le contrôleur accepte, puis écrit (feuille : rax, r8)
ps2_write:
        mov     r8d, PS2_SPINS
.ready:
        in      al, PS2_STATUS
        test    al, 2
        jz      .send
        pause
        dec     r8d
        jnz     .ready
.send:
        mov     al, cl
        out     dx, al
        ret

; al = ps2_read() : attend un octet (0xFF si rien ne vient) (feuille : rax, r8)
ps2_read:
        mov     r8d, PS2_SPINS
.ready:
        in      al, PS2_STATUS
        test    al, 1
        jnz     .take
        pause
        dec     r8d
        jnz     .ready
        mov     al, 0xFF
        ret
.take:
        in      al, PS2_DATA
        ret

; al = ps2_aux(cl = octet) : envoie un octet à la souris, rend sa réponse (0xFA : reçu)
ps2_aux:
        push    rbx
        mov     bl, cl
        mov     dx, PS2_STATUS
        mov     cl, 0xD4                        ; l'octet suivant va au second port
        call    ps2_write
        mov     dx, PS2_DATA
        mov     cl, bl
        call    ps2_write
        call    ps2_read
        pop     rbx
        ret

ps2_flush:
        mov     ecx, 64
.byte:
        in      al, PS2_STATUS
        test    al, 1
        jz      .return
        in      al, PS2_DATA
        dec     ecx
        jnz     .byte
.return:
        ret

; eax = ps2_present() : 1 si un contrôleur PS/2 répond (à appeler avant ps2_init)
ps2_detect:
        in      al, PS2_STATUS
        cmp     al, 0xFF
        setne   al
        movzx   eax, al
        mov     [ps2_ok], al
        ret

ps2_init:
        push    rbx
        sub     rsp, 32
        cmp     byte [ps2_ok], 0
        je      .return
        lea     rdx, [ps2_set1_ext]             ; codes étendus (après E0) → usages
        lea     rcx, [ps2_ext_pairs]
.ext:
        movzx   eax, byte [rcx]
        test    eax, eax
        jz      .controller
        movzx   r8d, byte [rcx + 1]
        mov     [rdx + rax], r8b
        add     rcx, 2
        jmp     .ext
.controller:
        ; ports désactivés le temps du réglage
        mov     dx, PS2_STATUS
        mov     cl, 0xAD
        call    ps2_write
        mov     cl, 0xA7
        call    ps2_write
        call    ps2_flush
        mov     dx, PS2_STATUS                  ; octet de configuration
        mov     cl, 0x20
        call    ps2_write
        call    ps2_read
        mov     bl, al
        and     bl, 0x8C                        ; sans interruptions (bits 0, 1), horloges actives (4, 5)
        or      bl, 0x40                        ; traduction en jeu 1
        mov     dx, PS2_STATUS
        mov     cl, 0x60
        call    ps2_write
        mov     dx, PS2_DATA
        mov     cl, bl
        call    ps2_write
        mov     dx, PS2_STATUS
        mov     cl, 0xAE                        ; clavier actif
        call    ps2_write
        mov     cl, 0xA8                        ; second port (souris) actif
        call    ps2_write
        mov     dx, PS2_DATA
        mov     cl, 0xF4                        ; le clavier envoie ses touches
        call    ps2_write
        call    ps2_read                        ; (accusé 0xFA)
        call    ps2_flush
        mov     cl, 0xF6                        ; souris : réglages par défaut (4 pas par mm)…
        call    ps2_aux
        cmp     al, 0xFA
        jne     .done
        mov     cl, 0xF4                        ; … et envoi des mouvements
        call    ps2_aux
        cmp     al, 0xFA
        jne     .done
        mov     byte [ps2_mouse], 1
.done:
        call    ps2_flush
        mov     byte [ps2_prefix], 0
        mov     byte [ps2_packet_index], 0
.return:
        add     rsp, 32
        pop     rbx
        ret

ps2_poll:
        push    rbx
        push    rsi
        sub     rsp, 40
        cmp     byte [ps2_ok], 0
        je      .return
.byte:
        in      al, PS2_STATUS
        test    al, 1
        jz      .return
        mov     bl, al
        in      al, PS2_DATA
        test    bl, 0x20
        jnz     .mouse
        cmp     al, 0xE0
        je      .extended
        cmp     al, 0xE1
        je      .pause_key
        cmp     byte [ps2_prefix], 0x80
        ja      .swallow                        ; reste de la touche Pause
        movzx   ecx, al
        and     ecx, 0x7F                       ; code
        movzx   edx, byte [ps2_prefix]          ; 0 ou 128 (étendu)
        mov     byte [ps2_prefix], 0
        add     ecx, edx
        lea     rdx, [ps2_set1]
        movzx   ecx, byte [rdx + rcx]           ; usage USB
        test    ecx, ecx
        jz      .byte
        not     al
        shr     al, 7
        movzx   edx, al                         ; 1 = enfoncée (bit 7 à 0)
        xor     r8d, r8d                        ; source : PS/2
        call    kb_event
        jmp     .byte
.extended:
        mov     byte [ps2_prefix], 0x80
        jmp     .byte
.pause_key:
        mov     byte [ps2_prefix], 0x80 + 5     ; E1 1D 45 E1 9D C5 : cinq octets à ignorer
        jmp     .byte
.swallow:
        dec     byte [ps2_prefix]
        cmp     byte [ps2_prefix], 0x80
        jne     .byte
        mov     byte [ps2_prefix], 0
        jmp     .byte
.mouse:                                         ; paquets de 3 octets
        movzx   edx, byte [ps2_packet_index]
        test    edx, edx
        jnz     .store
        test    al, 8                           ; le premier octet a toujours le bit 3 : sinon, décalé
        jz      .byte
.store:
        lea     rsi, [ps2_packet]
        mov     [rsi + rdx], al
        inc     edx
        mov     [ps2_packet_index], dl
        cmp     edx, 3
        jb      .byte
        mov     byte [ps2_packet_index], 0
        movzx   r9d, byte [rsi]
        movzx   ecx, byte [rsi + 1]             ; dx sur 9 bits (signe dans le premier octet)
        test    r9b, 0x10
        jz      .x
        sub     ecx, 256
.x:
        movzx   edx, byte [rsi + 2]
        test    r9b, 0x20
        jz      .y
        sub     edx, 256
.y:
        neg     edx                             ; (vers le haut pour la souris PS/2)
        test    r9b, 0xC0                       ; débordement : mouvement ignoré
        jz      .scale
        xor     ecx, ecx
        xor     edx, edx
.scale:
        add     ecx, ecx                        ; 4 pas par mm → 1/8 mm
        add     edx, edx
        mov     r8d, r9d
        and     r8d, 3                          ; bit 0 gauche, bit 1 droit
        xor     r9d, r9d
        call    mouse_event
        jmp     .byte
.return:
        add     rsp, 40
        pop     rsi
        pop     rbx
        ret

%endif

%ifdef PART_DATA
serial_ok:              db 0
ps2_ok:                 db 0                    ; contrôleur présent
ps2_mouse:              db 0                    ; souris PS/2 présente
ps2_prefix:             db 0                    ; 0x80 après E0 ; 0x81 … 0x85 : octets de Pause à ignorer
ps2_packet_index:       db 0
ps2_packet:             times 4 db 0
; Codes PS/2 (jeu 1) → usages USB (positions des touches) ; puis codes étendus (après E0)
ps2_set1:
        db 0x00, 0x29, 0x1E, 0x1F, 0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x2D, 0x2E, 0x2A, 0x2B
        db 0x14, 0x1A, 0x08, 0x15, 0x17, 0x1C, 0x18, 0x0C, 0x12, 0x13, 0x2F, 0x30, 0x28, 0xE0, 0x04, 0x16
        db 0x07, 0x09, 0x0A, 0x0B, 0x0D, 0x0E, 0x0F, 0x33, 0x34, 0x35, 0xE1, 0x32, 0x1D, 0x1B, 0x06, 0x19
        db 0x05, 0x11, 0x10, 0x36, 0x37, 0x38, 0xE5, 0x55, 0xE2, 0x2C, 0x39, 0x3A, 0x3B, 0x3C, 0x3D, 0x3E
        db 0x3F, 0x40, 0x41, 0x42, 0x43, 0x53, 0x47, 0x5F, 0x60, 0x61, 0x56, 0x5C, 0x5D, 0x5E, 0x57, 0x59
        db 0x5A, 0x5B, 0x62, 0x63, 0x00, 0x00, 0x64, 0x44, 0x45
        times 128 - ($ - ps2_set1) db 0
ps2_set1_ext:           times 128 db 0
ps2_ext_pairs:
        db 0x1C, 0x58, 0x1D, 0xE4, 0x35, 0x54, 0x38, 0xE6, 0x47, 0x4A, 0x48, 0x52, 0x49, 0x4B, 0x4B, 0x50
        db 0x4D, 0x4F, 0x4F, 0x4D, 0x50, 0x51, 0x51, 0x4E, 0x52, 0x49, 0x53, 0x4C, 0x5B, 0xE3, 0x5C, 0xE7
        db 0x5D, 0x65, 0
%endif
