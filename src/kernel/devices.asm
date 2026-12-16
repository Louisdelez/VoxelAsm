; devices.asm — périphériques simples du mode système : port série (console) et clavier PS/2.
;
;   serial_init()                     COM1 (0x3F8) à 115 200 bauds, 8N1 ; absent : la console se tait
;   serial_print_wide(rcx = CHAR16*)  chaîne UTF-16 (les messages de la console), octet bas de chaque caractère
;   serial_print_ascii(rcx = char*)   chaîne ASCII ; « \n » devient « \r\n »
;   ps2_init()                        contrôleur i8042 : sans interruptions, codes de touches traduits (jeu 1),
;                                     clavier actif ; la souris PS/2 viendra en phase 14
;   ps2_poll(rcx = INPUT)             lit les octets en attente et met à jour INPUT
;
; Le clavier PS/2 signale l'appui et le relâchement de chaque touche : l'état des touches est exact (pas de
; « touche tenue » déduite des répétitions comme en mode firmware). Les touches du jeu sont prises par leur
; position (celle de W, A, S, D sur un clavier QWERTY : Z, Q, S, D sur un clavier AZERTY) ; les caractères
; transmis au jeu (chiffres, +, −, lettres) suivent la disposition QWERTY (au choix en phase 14).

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

ps2_init:
        push    rbx
        ; tables : touche du jeu et caractère de chaque code (0xFF : aucune touche, 0 : aucun caractère)
        lea     rdx, [ps2_keys]
        xor     ecx, ecx
.clear:
        mov     byte [rdx + rcx], 0xFF
        mov     byte [rdx + rcx + 128], 0xFF
        mov     byte [rdx + rcx + 256], 0
        inc     ecx
        cmp     ecx, 128
        jb      .clear
        lea     rcx, [ps2_key_list]
.key:
        movzx   eax, byte [rcx]
        test    eax, eax
        jz      .chars
        movzx   r8d, byte [rcx + 1]
        mov     [rdx + rax], r8b                ; (les codes étendus sont rangés à + 128)
        add     rcx, 2
        jmp     .key
.chars:
        lea     rcx, [ps2_char_list]
.char:
        movzx   eax, byte [rcx]
        test    eax, eax
        jz      .controller
        movzx   r8d, byte [rcx + 1]
        mov     [rdx + rax + 256], r8b
        add     rcx, 2
        jmp     .char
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
        and     bl, 0xAC                        ; sans interruptions (bits 0, 1), horloge du clavier active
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
        mov     dx, PS2_DATA
        mov     cl, 0xF4                        ; le clavier envoie ses touches
        call    ps2_write
        call    ps2_read                        ; (accusé 0xFA)
        call    ps2_flush
        mov     byte [ps2_prefix], 0
        pop     rbx
        ret

ps2_poll:
        push    rbx
        mov     r9, rcx                         ; INPUT
        lea     r10, [ps2_keys]
.byte:
        in      al, PS2_STATUS
        test    al, 1
        jz      .return
        mov     bl, al
        in      al, PS2_DATA
        test    bl, 0x20
        jnz     .byte                           ; octet de la souris (phase 14)
        cmp     al, 0xE0
        je      .extended
        cmp     al, 0xE1
        je      .pause_key
        cmp     byte [ps2_prefix], 0x80
        ja      .swallow                        ; reste de la touche Pause
        movzx   edx, al
        and     edx, 0x7F                       ; code
        movzx   ecx, byte [ps2_prefix]          ; 0 ou 128 (étendu)
        mov     byte [ps2_prefix], 0
        mov     r11d, eax                       ; bit 7 : relâchée
        lea     r8d, [rdx + rcx]
        movzx   r8d, byte [r10 + r8]            ; touche du jeu
        cmp     r8d, 0xFF
        je      .character
        test    r11b, 0x80
        jz      .down
        mov     byte [r9 + IN_DOWN + r8], 0
        jmp     .byte
.down:
        inc     byte [r9 + IN_STROKES + r8]
        cmp     byte [r9 + IN_DOWN + r8], 0
        jne     .character
        mov     byte [r9 + IN_DOWN + r8], 1
        mov     byte [r9 + IN_PRESSED + r8], 1
.character:
        test    r11b, 0x80
        jnz     .byte
        test    ecx, ecx
        jnz     .byte                           ; (pas de caractère pour les touches étendues)
        movzx   eax, byte [r10 + rdx + 256]
        test    eax, eax
        jz      .byte
        mov     [r9 + IN_CHAR], ax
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
.return:
        pop     rbx
        ret

%endif

%ifdef PART_DATA
serial_ok:              db 0
ps2_prefix:             db 0                    ; 0x80 après E0 ; 0x81 … 0x85 : octets de Pause à ignorer
; Codes (jeu 1) → touches du jeu ; codes étendus (après E0) + 128. Paires terminées par 0.
ps2_key_list:
        db 0x01, KEY_ESC, 0x11, KEY_FORWARD, 0x1F, KEY_BACK, 0x1E, KEY_STRAFE_LEFT, 0x20, KEY_STRAFE_RIGHT
        db 0x2E, KEY_DESCEND, 0x2F, KEY_FLY, 0x39, KEY_SPACE, 0x1C, KEY_ENTER, 0x3D, KEY_F3
        db 0x48, KEY_UP, 0x50, KEY_DOWN, 0x4B, KEY_LEFT, 0x4D, KEY_RIGHT        ; pavé numérique
        db 0x80 + 0x48, KEY_UP, 0x80 + 0x50, KEY_DOWN, 0x80 + 0x4B, KEY_LEFT, 0x80 + 0x4D, KEY_RIGHT
        db 0x80 + 0x1C, KEY_ENTER, 0
; Codes → caractères (disposition QWERTY ; chiffres de la rangée du haut quelle que soit la disposition)
ps2_char_list:
        db 0x02, '1', 0x03, '2', 0x04, '3', 0x05, '4', 0x06, '5', 0x07, '6', 0x08, '7', 0x09, '8', 0x0A, '9'
        db 0x0B, '0', 0x0C, '-', 0x0D, '=', 0x10, 'q', 0x11, 'w', 0x12, 'e', 0x13, 'r', 0x14, 't', 0x15, 'y'
        db 0x16, 'u', 0x17, 'i', 0x18, 'o', 0x19, 'p', 0x1E, 'a', 0x1F, 's', 0x20, 'd', 0x21, 'f', 0x22, 'g'
        db 0x23, 'h', 0x24, 'j', 0x25, 'k', 0x26, 'l', 0x2C, 'z', 0x2D, 'x', 0x2E, 'c', 0x2F, 'v', 0x30, 'b'
        db 0x31, 'n', 0x32, 'm', 0x39, ' ', 0x4A, '-', 0x4E, '+', 0
ps2_keys:               times 384 db 0          ; 128 touches, 128 touches étendues, 128 caractères
%endif
