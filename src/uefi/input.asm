; input.asm — état des touches à partir de l'entrée texte UEFI.
;
;   input_poll(rcx = INPUT)   lit toutes les frappes en attente et met à jour l'état des touches
;
; L'entrée texte UEFI ne signale que des frappes (et leurs répétitions automatiques), jamais le
; relâchement. On considère donc une touche tenue tant que des frappes arrivent :
;   - première frappe : tenue pendant FIRST_HOLD_US (couvre le délai avant la répétition automatique) ;
;   - répétition       : tenue encore REPEAT_HOLD_US.
; Conséquence : un appui bref compte comme tenu environ une demi-seconde. Une lecture directe du clavier
; USB (prévue plus tard) donnera l'état exact.

%define FIRST_HOLD_US   550000
%define REPEAT_HOLD_US  120000

%ifdef PART_CODE

input_poll:
        push    rbx
        push    rsi
        push    rdi
        push    r12
        sub     rsp, 40
        mov     rbx, rcx

        xor     eax, eax                        ; « enfoncée pendant cette image » remis à zéro
        mov     [rbx + IN_PRESSED], rax
        mov     [rbx + IN_PRESSED + 8], rax
        call    time_now_us
        mov     r12, rax

.read:
        mov     rcx, [con_in]
        lea     rdx, [key_stroke]
        call    [rcx + CONIN_READ_KEY_STROKE]
        test    rax, rax
        jnz     .expire                         ; EFI_NOT_READY : plus rien en attente
        movzx   ecx, word [key_stroke]          ; ScanCode
        movzx   edx, word [key_stroke + 2]      ; UnicodeChar
        call    key_map
        cmp     eax, -1
        je      .read
        mov     esi, eax
        cmp     byte [rbx + IN_DOWN + rsi], 0
        jne     .repeat
        mov     byte [rbx + IN_DOWN + rsi], 1
        mov     byte [rbx + IN_PRESSED + rsi], 1
        lea     rax, [r12 + FIRST_HOLD_US]
        jmp     .deadline
.repeat:
        lea     rax, [r12 + REPEAT_HOLD_US]
.deadline:
        lea     rcx, [key_deadline]
        mov     [rcx + rsi*8], rax
        jmp     .read

.expire:                                        ; relâche les touches sans frappe récente
        xor     esi, esi
        lea     rdi, [key_deadline]
.check:
        cmp     byte [rbx + IN_DOWN + rsi], 0
        je      .next
        cmp     r12, [rdi + rsi*8]
        jbe     .next
        mov     byte [rbx + IN_DOWN + rsi], 0
.next:
        inc     esi
        cmp     esi, KEY_COUNT
        jb      .check

        add     rsp, 40
        pop     r12
        pop     rdi
        pop     rsi
        pop     rbx
        ret

; eax = key_map(ecx = ScanCode, edx = UnicodeChar) : touche du jeu, ou -1.
key_map:
        lea     r8, [scan_map]
        test    ecx, ecx
        jnz     .search
        lea     r8, [char_map]
        mov     ecx, edx
        cmp     ecx, 'A'
        jb      .search
        cmp     ecx, 'Z'
        ja      .search
        add     ecx, 'a' - 'A'                  ; minuscule
.search:
        movzx   eax, byte [r8]
        test    eax, eax
        jz      .none
        cmp     eax, ecx
        je      .found
        add     r8, 2
        jmp     .search
.found:
        movzx   eax, byte [r8 + 1]
        ret
.none:
        mov     eax, -1
        ret

%endif

%ifdef PART_DATA
        align   8
key_deadline:           times KEY_COUNT dq 0
key_stroke:             dd 0                    ; EFI_INPUT_KEY

; Paires (code, touche du jeu), terminées par 0.
scan_map:
        db SCAN_UP, KEY_UP, SCAN_DOWN, KEY_DOWN, SCAN_LEFT, KEY_LEFT, SCAN_RIGHT, KEY_RIGHT
        db SCAN_ESC, KEY_ESC, SCAN_F3, KEY_F3, 0
char_map:
        db 'w', KEY_FORWARD, 'z', KEY_FORWARD, 's', KEY_BACK
        db 'a', KEY_STRAFE_LEFT, 'q', KEY_STRAFE_LEFT, 'd', KEY_STRAFE_RIGHT
        db ' ', KEY_SPACE, 0
%endif
