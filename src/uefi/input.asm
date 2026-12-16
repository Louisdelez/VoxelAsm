; input.asm — clavier (entrée texte UEFI) et souris (Simple Pointer).
;
;   eax = input_init()        cherche les périphériques de pointage (souris, pavés) ; renvoie leur nombre
;   input_poll(rcx = INPUT)   lit les frappes en attente et la souris, met à jour INPUT
;
; L'entrée texte UEFI ne signale que des frappes (et leurs répétitions automatiques), jamais le
; relâchement. On considère donc une touche tenue tant que des frappes arrivent :
;   - première frappe : tenue pendant FIRST_HOLD_US (couvre le délai avant la répétition automatique) ;
;   - répétition       : tenue encore REPEAT_HOLD_US.
; Conséquence : un appui bref compte comme tenu environ une demi-seconde. Une lecture directe du clavier
; USB (prévue plus tard) donnera l'état exact.

%define FIRST_HOLD_US   550000
%define REPEAT_HOLD_US  120000
%define MOUSE_UNITS_PER_MM 8            ; unité de déplacement transmise au jeu : 1/8 mm
%define MAX_POINTERS    8
%define BY_PROTOCOL     2               ; LocateHandleBuffer : toutes les poignées d'un protocole

; Souris : la position relative est convertie de « pas » en 1/8 mm grâce à la résolution annoncée ;
; le reste de la division est gardé pour ne perdre aucun petit mouvement. Résolution inconnue (0) :
; les pas sont transmis tels quels.

%ifdef PART_CODE

input_init:
        push    rbx
        push    rsi
        push    rdi
        sub     rsp, 48                         ; 32 + 5e argument + nombre de poignées
        mov     dword [pointer_count], 0
        mov     ecx, BY_PROTOCOL
        lea     rdx, [pointer_guid]
        xor     r8d, r8d
        lea     r9, [rsp + 40]
        lea     rax, [pointer_handles]
        mov     [rsp + 32], rax
        mov     rax, [boot_services]
        call    [rax + BS_LOCATE_HANDLE_BUFFER]
        test    rax, rax
        jnz     .done
        xor     esi, esi                        ; poignée examinée
.handle:
        cmp     rsi, [rsp + 40]
        jae     .free
        cmp     dword [pointer_count], MAX_POINTERS
        jae     .free
        mov     rcx, [pointer_handles]
        mov     rcx, [rcx + rsi*8]
        lea     rdx, [pointer_guid]
        lea     r8, [rsp + 32]
        mov     rax, [boot_services]
        call    [rax + BS_HANDLE_PROTOCOL]
        test    rax, rax
        jnz     .next
        mov     ebx, [pointer_count]
        mov     rcx, [rsp + 32]
        lea     rdi, [pointers]
        mov     [rdi + rbx*8], rcx
        mov     rax, [rcx + POINTER_MODE]
        mov     rdx, [rax + PMODE_RESOLUTION_X]
        lea     rdi, [pointer_res_x]
        mov     [rdi + rbx*8], rdx
        mov     rdx, [rax + PMODE_RESOLUTION_Y]
        lea     rdi, [pointer_res_y]
        mov     [rdi + rbx*8], rdx
        inc     dword [pointer_count]
        xor     edx, edx                        ; Reset sans test approfondi du matériel
        call    [rcx + POINTER_RESET]
.next:
        inc     rsi
        jmp     .handle
.free:
        mov     rcx, [pointer_handles]
        mov     rax, [boot_services]
        call    [rax + BS_FREE_POOL]
.done:
        mov     eax, [pointer_count]
        add     rsp, 48
        pop     rdi
        pop     rsi
        pop     rbx
        ret

; eax = mouse_scale(ecx = pas, rdx = &reste, r8 = résolution) : déplacement en 1/8 mm
mouse_scale:
        test    r8, r8
        jz      .raw
        movsxd  rax, ecx
        imul    rax, rax, MOUSE_UNITS_PER_MM
        add     rax, [rdx]
        mov     r9, rdx
        cqo
        idiv    r8                              ; quotient vers zéro, reste du même signe
        mov     [r9], rdx
        ret
.raw:
        mov     eax, ecx
        ret

input_poll:
        push    rbx
        push    rsi
        push    rdi
        push    r12
        sub     rsp, 40
        mov     rbx, rcx

        xor     eax, eax                        ; valeurs propres à cette image remises à zéro
        mov     [rbx + IN_PRESSED], rax
        mov     [rbx + IN_PRESSED + 8], rax
        mov     [rbx + IN_STROKES], rax
        mov     [rbx + IN_STROKES + 8], rax
        mov     word [rbx + IN_CHAR], ax
        mov     byte [rbx + IN_CLICKS], al
        mov     [rbx + IN_MOUSE_DX], rax        ; DX et DY
        cmp     byte [system_mode], 0
        je      .firmware
        mov     rcx, rbx                        ; mode système : PS/2 et USB
        call    kb_begin
        call    ps2_poll
        call    usb_poll
        mov     rcx, rbx
        call    kb_finish
        jmp     .return
.firmware:
        call    input_mouse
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
        test    edx, edx
        jz      .map
        mov     eax, edx                        ; caractère tapé (lettres en minuscule)
        cmp     eax, 'A'
        jb      .char
        cmp     eax, 'Z'
        ja      .char
        add     eax, 'a' - 'A'
.char:
        mov     [rbx + IN_CHAR], ax
.map:
        call    key_map
        cmp     eax, -1
        je      .read
        mov     esi, eax
        inc     byte [rbx + IN_STROKES + rsi]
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

.return:
        add     rsp, 40
        pop     r12
        pop     rdi
        pop     rsi
        pop     rbx
        ret

; input_mouse(rbx = INPUT) : lit tous les périphériques de pointage et additionne leurs mouvements.
; (Le firmware en présente souvent un « virtuel » qui regroupe les autres ; chaque lecture vide l'état
; lu, donc rien n'est compté deux fois.)
input_mouse:
        push    rsi
        push    rdi
        push    r12
        sub     rsp, 32
        mov     ecx, [pointer_count]
        test    ecx, ecx
        jz      .done
        mov     byte [rbx + IN_MOUSE], 1
        xor     esi, esi                        ; périphérique
        xor     r12d, r12d                      ; boutons tenus, tous périphériques
.device:
        cmp     esi, [pointer_count]
        jae     .buttons
        lea     rax, [pointers]
        mov     rcx, [rax + rsi*8]
        lea     rdx, [pointer_state]
        call    [rcx + POINTER_GET_STATE]
        test    rax, rax
        jnz     .held                           ; EFI_NOT_READY : rien de nouveau sur celui-ci
        mov     ecx, [pointer_state + PSTATE_DX]
        lea     rdx, [pointer_rem_x]
        lea     rdx, [rdx + rsi*8]             ; (une étiquette + un index ne peut pas être relatif à RIP)
        lea     rax, [pointer_res_x]
        mov     r8, [rax + rsi*8]
        call    mouse_scale
        add     [rbx + IN_MOUSE_DX], eax
        mov     ecx, [pointer_state + PSTATE_DY]
        lea     rdx, [pointer_rem_y]
        lea     rdx, [rdx + rsi*8]             ; (une étiquette + un index ne peut pas être relatif à RIP)
        lea     rax, [pointer_res_y]
        mov     r8, [rax + rsi*8]
        call    mouse_scale
        add     [rbx + IN_MOUSE_DY], eax
        xor     eax, eax
        cmp     byte [pointer_state + PSTATE_LEFT], 0
        je      .right
        or      eax, MOUSE_LEFT
.right:
        cmp     byte [pointer_state + PSTATE_RIGHT], 0
        je      .store
        or      eax, MOUSE_RIGHT
.store:
        lea     rdx, [pointer_buttons]
        mov     [rdx + rsi], al
.held:
        lea     rdx, [pointer_buttons]
        or      r12b, [rdx + rsi]
        inc     esi
        jmp     .device
.buttons:
        movzx   ecx, byte [rbx + IN_BUTTONS]
        not     ecx
        and     ecx, r12d                       ; enfoncés maintenant, pas avant
        mov     [rbx + IN_CLICKS], cl
        mov     [rbx + IN_BUTTONS], r12b
.done:
        add     rsp, 32
        pop     r12
        pop     rdi
        pop     rsi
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
pointer_handles:        dq 0
pointers:               times MAX_POINTERS dq 0 ; EFI_SIMPLE_POINTER_PROTOCOL de chaque périphérique
pointer_res_x:          times MAX_POINTERS dq 0
pointer_res_y:          times MAX_POINTERS dq 0
pointer_rem_x:          times MAX_POINTERS dq 0
pointer_rem_y:          times MAX_POINTERS dq 0
pointer_count:          dd 0
pointer_buttons:        times MAX_POINTERS db 0
        align   8
pointer_state:          times PSTATE_SIZE db 0
pointer_guid:           GUID POINTER_GUID_VALUE
key_stroke:             dd 0                    ; EFI_INPUT_KEY

; Paires (code, touche du jeu), terminées par 0.
scan_map:
        db SCAN_UP, KEY_UP, SCAN_DOWN, KEY_DOWN, SCAN_LEFT, KEY_LEFT, SCAN_RIGHT, KEY_RIGHT
        db SCAN_ESC, KEY_ESC, SCAN_F3, KEY_F3, 0
char_map:
        db 'w', KEY_FORWARD, 'z', KEY_FORWARD, 's', KEY_BACK
        db 'a', KEY_STRAFE_LEFT, 'q', KEY_STRAFE_LEFT, 'd', KEY_STRAFE_RIGHT
        db 'c', KEY_DESCEND, 'v', KEY_FLY, ' ', KEY_SPACE, CHAR_CARRIAGE_RETURN, KEY_ENTER, 0
%endif
