; keyboard.asm — touches et souris du mode système, quelle que soit leur source (PS/2 ou USB).
;
; Les claviers donnent des positions de touches, en « usages » USB (le PS/2 est converti dans devices.asm).
;   kb_init()                          tables des touches et des dispositions
;   kb_begin(rcx = INPUT)              début de la lecture d'une image (input_poll)
;   kb_event(ecx = usage, edx = 1 enfoncée / 0 relâchée, r8d = source : 0 PS/2, 1 USB)
;   mouse_event(ecx = dx, edx = dy (vers le bas), r8d = boutons, r9d = source)   en 1/8 mm environ
;   kb_finish(rcx = INPUT)             fin de la lecture : état des touches, répétition, boutons
;   kb_layout (u8)                     disposition : 0 AZERTY (France), 1 QWERTZ (Suisse), 2 QWERTY (US)
;
; Les touches du jeu suivent la position (celle de W, A, S, D d'un clavier QWERTY : Z, Q, S, D en AZERTY) ;
; les caractères (chiffres, lettres, + et −) suivent la disposition choisie dans les réglages.
; Une touche du jeu est tenue tant qu'une touche physique qui la donne est enfoncée, sur n'importe quel clavier.
; Le clavier PS/2 répète lui-même une touche tenue ; pour l'USB, la répétition (menus) est faite ici.
; kb_event et mouse_event ne touchent que rax, rcx, rdx et r8 à r11.

%define KB_SOURCES      2
%define LAYOUT_COUNT    3
%define REPEAT_DELAY_US 500000
%define REPEAT_RATE_US  40000

%ifdef PART_CODE

kb_init:
        push    rdi
        lea     rdx, [usage_keys]
        mov     rdi, rdx
        mov     ecx, 256
        mov     al, 0xFF
        rep     stosb
        lea     rcx, [usage_key_pairs]
.key:
        movzx   eax, byte [rcx]
        test    eax, eax
        jz      .layouts
        movzx   r8d, byte [rcx + 1]
        mov     [rdx + rax], r8b
        add     rcx, 2
        jmp     .key
.layouts:                                       ; lettres a à z (QWERTY), puis ce qui change
        lea     rdx, [layout_chars]
        lea     r9, [layout_pairs]
        xor     r10d, r10d
.layout:
        xor     ecx, ecx
.letter:
        lea     eax, [rcx + 'a']
        mov     [rdx + rcx + 4], al
        inc     ecx
        cmp     ecx, 26
        jb      .letter
        lea     rcx, [common_char_pairs]
        call    .pairs
        movzx   ecx, word [r9 + r10*2]
        lea     rax, [layout_pairs_base]
        add     rcx, rax
        call    .pairs
        add     rdx, 128
        inc     r10d
        cmp     r10d, LAYOUT_COUNT
        jb      .layout
        pop     rdi
        ret
.pairs:                                         ; (rcx = paires usage, caractère ; rdx = table)
        movzx   eax, byte [rcx]
        test    eax, eax
        jz      .pairs_done
        movzx   r8d, byte [rcx + 1]
        mov     [rdx + rax], r8b
        add     rcx, 2
        jmp     .pairs
.pairs_done:
        ret

kb_begin:
        mov     [kb_input], rcx
        ret

kb_event:
        mov     r10, [kb_input]
        test    r10, r10
        jz      .return
        cmp     ecx, 255
        ja      .return
        lea     r9, [kb_bits]
        mov     eax, r8d
        shl     eax, 5                          ; 256 bits par source
        add     r9, rax
        lea     r11, [usage_keys]
        test    edx, edx
        jz      .up
        bts     dword [r9], ecx
        jc      .repeat
        movzx   eax, byte [r11 + rcx]
        cmp     eax, 0xFF
        je      .char
        lea     r11, [kb_counts]
        inc     byte [r11 + rax]
        cmp     byte [r11 + rax], 1
        jne     .stroke
        mov     byte [r10 + IN_PRESSED + rax], 1
.stroke:
        inc     byte [r10 + IN_STROKES + rax]
        test    r8d, r8d
        jz      .char                           ; (le PS/2 répète lui-même)
        mov     [kb_repeat_usage], ecx
        mov     [kb_repeat_key], eax
        mov     qword [kb_repeat_at], 0         ; (l'heure est prise dans kb_finish)
.char:
        cmp     ecx, 128
        jae     .return
        movzx   eax, byte [kb_layout]
        cmp     eax, LAYOUT_COUNT
        jb      .layout
        xor     eax, eax
.layout:
        shl     eax, 7
        lea     r11, [layout_chars]
        add     r11, rax
        movzx   eax, byte [r11 + rcx]
        test    eax, eax
        jz      .return
        mov     [r10 + IN_CHAR], ax
.return:
        ret
.repeat:                                        ; répétition du clavier PS/2
        movzx   eax, byte [r11 + rcx]
        cmp     eax, 0xFF
        je      .return
        inc     byte [r10 + IN_STROKES + rax]
        ret
.up:
        btr     dword [r9], ecx
        jnc     .return
        cmp     [kb_repeat_usage], ecx
        jne     .count
        mov     dword [kb_repeat_usage], 0
.count:
        movzx   eax, byte [r11 + rcx]
        cmp     eax, 0xFF
        je      .return
        lea     r11, [kb_counts]
        cmp     byte [r11 + rax], 0
        je      .return
        dec     byte [r11 + rax]
        ret

mouse_event:
        mov     r10, [kb_input]
        test    r10, r10
        jz      .return
        add     [r10 + IN_MOUSE_DX], ecx
        add     [r10 + IN_MOUSE_DY], edx
        lea     r11, [mouse_buttons]
        movzx   eax, byte [r11 + r9]
        not     eax
        and     eax, r8d
        or      [kb_clicks], al                 ; enfoncés depuis la lecture précédente
        mov     [r11 + r9], r8b
.return:
        ret

kb_finish:
        push    rbx
        sub     rsp, 32
        mov     rbx, rcx
        cmp     dword [kb_repeat_usage], 0
        je      .state
        call    time_now_us
        mov     rdx, [kb_repeat_at]
        test    rdx, rdx
        jnz     .due
        add     rax, REPEAT_DELAY_US
        mov     [kb_repeat_at], rax
        jmp     .state
.due:
        cmp     rax, rdx
        jb      .state
        add     rdx, REPEAT_RATE_US
        cmp     rdx, rax
        jae     .next
        lea     rdx, [rax + REPEAT_RATE_US]
.next:
        mov     [kb_repeat_at], rdx
        mov     eax, [kb_repeat_key]
        inc     byte [rbx + IN_STROKES + rax]
.state:
        lea     rdx, [kb_counts]
        xor     ecx, ecx
.key:
        cmp     byte [rdx + rcx], 0
        setne   al
        mov     [rbx + IN_DOWN + rcx], al
        inc     ecx
        cmp     ecx, KEY_COUNT
        jb      .key
        mov     al, [mouse_buttons]
        or      al, [mouse_buttons + 1]
        mov     [rbx + IN_BUTTONS], al
        mov     al, [kb_clicks]
        mov     [rbx + IN_CLICKS], al
        mov     byte [kb_clicks], 0
        mov     al, [ps2_mouse]
        or      al, [usb_mice]
        setnz   al
        mov     [rbx + IN_MOUSE], al
        add     rsp, 32
        pop     rbx
        ret

%endif

%ifdef PART_DATA
        align   8
kb_input:               dq 0
kb_repeat_at:           dq 0
kb_repeat_usage:        dd 0
kb_repeat_key:          dd 0
kb_bits:                times KB_SOURCES * 32 db 0
kb_counts:              times KEY_COUNT db 0
mouse_buttons:          times KB_SOURCES db 0
kb_clicks:              db 0
kb_layout:              db 0
usage_keys:             times 256 db 0
layout_chars:           times LAYOUT_COUNT * 128 db 0
; Usages USB des touches du jeu (positions)
usage_key_pairs:
        db 0x1A, KEY_FORWARD, 0x16, KEY_BACK, 0x04, KEY_STRAFE_LEFT, 0x07, KEY_STRAFE_RIGHT
        db 0x2C, KEY_SPACE, 0x29, KEY_ESC, 0x3C, KEY_F3, 0x28, KEY_ENTER, 0x58, KEY_ENTER
        db 0x06, KEY_DESCEND, 0x19, KEY_FLY
        db 0x52, KEY_UP, 0x51, KEY_DOWN, 0x50, KEY_LEFT, 0x4F, KEY_RIGHT
        db 0x60, KEY_UP, 0x5A, KEY_DOWN, 0x5C, KEY_LEFT, 0x5E, KEY_RIGHT          ; pavé numérique
        db 0
; Caractères sans Maj (Latin-1) : communs, puis par disposition
common_char_pairs:      db 0x2C, ' ', 0x54, '/', 0x55, '*', 0x56, '-', 0x57, '+', 0
layout_pairs:           dw pairs_azerty - layout_pairs_base, pairs_qwertz - layout_pairs_base
                        dw pairs_qwerty - layout_pairs_base
layout_pairs_base:
pairs_azerty:
        db 0x04, 'q', 0x14, 'a', 0x1A, 'z', 0x1D, 'w', 0x10, ','
        db 0x1E, '&', 0x1F, 0xE9, 0x20, '"', 0x21, "'", 0x22, '(', 0x23, '-', 0x24, 0xE8, 0x25, '_'
        db 0x26, 0xE7, 0x27, 0xE0, 0x2D, ')', 0x2E, '=', 0x2F, '^', 0x30, '$', 0x31, '*', 0x32, '*'
        db 0x33, 'm', 0x34, 0xF9, 0x35, 0xB2, 0x36, ';', 0x37, ':', 0x38, '!', 0x64, '<', 0
pairs_qwertz:
        db 0x1C, 'z', 0x1D, 'y'
        db 0x1E, '1', 0x1F, '2', 0x20, '3', 0x21, '4', 0x22, '5', 0x23, '6', 0x24, '7', 0x25, '8'
        db 0x26, '9', 0x27, '0', 0x2D, "'", 0x2E, '^', 0x2F, 0xE8, 0x30, 0xA8, 0x31, '$', 0x32, '$'
        db 0x33, 0xE9, 0x34, 0xE0, 0x35, 0xA7, 0x36, ',', 0x37, '.', 0x38, '-', 0x64, '<', 0
pairs_qwerty:
        db 0x1E, '1', 0x1F, '2', 0x20, '3', 0x21, '4', 0x22, '5', 0x23, '6', 0x24, '7', 0x25, '8'
        db 0x26, '9', 0x27, '0', 0x2D, '-', 0x2E, '=', 0x2F, '[', 0x30, ']', 0x31, '\', 0x32, '\'
        db 0x33, ';', 0x34, "'", 0x35, '`', 0x36, ',', 0x37, '.', 0x38, '/', 0x64, '\', 0
layout_names:           db "AZERTY (France)", 0, "QWERTZ (Suisse)", 0, "QWERTY (US)", 0
%endif
