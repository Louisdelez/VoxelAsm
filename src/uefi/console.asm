; console.asm — texte sur la console UEFI (ConOut).
;
;   console_print(rcx = chaîne CHAR16 terminée par 0)
;   console_print_u32(ecx = nombre)        affiche en décimal
;   console_clear()

%ifdef PART_CODE

console_print:
        sub     rsp, 40
        mov     rdx, rcx
        mov     rcx, [con_out]
        call    [rcx + CONOUT_OUTPUT_STRING]
        add     rsp, 40
        ret

console_clear:
        sub     rsp, 40
        mov     rcx, [con_out]
        call    [rcx + CONOUT_CLEAR_SCREEN]
        add     rsp, 40
        ret

console_print_u32:
        sub     rsp, 40
        lea     r8, [number_buffer + 20]        ; on remplit de droite à gauche
        mov     word [r8], 0
        mov     eax, ecx
        mov     r9d, 10
.digit:
        xor     edx, edx
        div     r9d
        add     edx, '0'
        sub     r8, 2
        mov     [r8], dx
        test    eax, eax
        jnz     .digit
        mov     rcx, r8
        call    console_print
        add     rsp, 40
        ret

%endif

%ifdef PART_DATA
        align   2
number_buffer:          times 11 dw 0
%endif
