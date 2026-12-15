; font.asm — texte : police 5×7 dessinée pour VoxelAsm, et petites fonctions sur les chaînes.
;
;   eax = draw_text(rcx = surface, edx = x, r8d = y, r9 = chaîne ASCII terminée par 0,
;                   [pile] couleur, [pile] taille)        → renvoie le x après le texte
;   rax = str_append(rcx = destination, rdx = source)     → renvoie la fin (le 0 final)
;   rax = str_append_u32(rcx = destination, edx = nombre) → idem, nombre écrit en décimal
;   rax = str_append_i32(rcx = destination, edx = nombre signé)
;
; La police couvre l'ASCII de l'espace à « Z » ; les minuscules s'affichent en capitales, les autres
; caractères en « ? ». Un caractère occupe 6 × 10 pixels × taille ; « \n » passe à la ligne.

%ifdef PART_CODE

draw_text:
        push    rbp
        mov     rbp, rsp
        push    rbx
        push    rsi
        push    rdi
        push    r12
        push    r13
        push    r14
        push    r15
        sub     rsp, 56                         ; 8 de variables + 32 d'espace fantôme + 2 arguments
        ; [rbp + 48] couleur, [rbp + 56] taille ; [rbp - 64] x de départ et [rbp - 60] bits de la ligne,
        ; entre les registres sauvegardés et la zone des arguments sortants ([rsp + 32..47])
        mov     r12, rcx
        mov     r13d, edx                       ; x courant
        mov     r14d, r8d                       ; y courant
        mov     rsi, r9
        mov     [rbp - 64], edx
.char:
        movzx   eax, byte [rsi]
        inc     rsi
        test    eax, eax
        jz      .end
        cmp     eax, 10
        jne     .printable
        mov     r13d, [rbp - 64]
        mov     eax, [rbp + 56]
        imul    eax, eax, 10                    ; hauteur de ligne
        add     r14d, eax
        jmp     .char
.printable:
        cmp     eax, 'a'
        jb      .range
        cmp     eax, 'z'
        ja      .range
        sub     eax, 'a' - 'A'
.range:
        cmp     eax, ' '
        jb      .unknown
        cmp     eax, 'Z'
        jbe     .glyph
.unknown:
        mov     eax, '?'
.glyph:
        sub     eax, ' '
        imul    eax, eax, 7
        lea     rbx, [font_5x7]
        add     rbx, rax
        xor     edi, edi                        ; ligne 0..6
.row:
        movzx   eax, byte [rbx + rdi]
        mov     [rbp - 60], eax
        xor     r15d, r15d                      ; colonne 0..4 (bit 4 = colonne de gauche)
.col:
        mov     eax, [rbp - 60]
        mov     ecx, 4
        sub     ecx, r15d
        bt      eax, ecx
        jnc     .skip
        mov     r9d, [rbp + 56]                 ; taille
        mov     edx, r15d
        imul    edx, r9d
        add     edx, r13d
        mov     r8d, edi
        imul    r8d, r9d
        add     r8d, r14d
        mov     [rsp + 32], r9d
        mov     eax, [rbp + 48]
        mov     [rsp + 40], eax
        mov     rcx, r12
        call    draw_rect
.skip:
        inc     r15d
        cmp     r15d, 5
        jb      .col
        inc     edi
        cmp     edi, 7
        jb      .row
        mov     eax, [rbp + 56]
        imul    eax, eax, 6
        add     r13d, eax
        jmp     .char
.end:
        mov     eax, r13d
        lea     rsp, [rbp - 56]
        pop     r15
        pop     r14
        pop     r13
        pop     r12
        pop     rdi
        pop     rsi
        pop     rbx
        pop     rbp
        ret

str_append:
        mov     al, [rdx]
        mov     [rcx], al
        test    al, al
        jz      .end
        inc     rcx
        inc     rdx
        jmp     str_append
.end:
        mov     rax, rcx
        ret

str_append_i32:
        test    edx, edx
        jns     str_append_u32
        mov     byte [rcx], '-'
        inc     rcx
        neg     edx
        ; (suite dans str_append_u32)
str_append_u32:
        mov     r8, rcx
        mov     eax, edx
        lea     r9, [rsp + 24]                  ; chiffres écrits à l'envers dans l'espace fantôme
        mov     r11, r9
        mov     r10d, 10
.digit:
        xor     edx, edx
        div     r10d
        add     dl, '0'
        dec     r9
        mov     [r9], dl
        test    eax, eax
        jnz     .digit
.copy:
        mov     al, [r9]
        mov     [r8], al
        inc     r8
        inc     r9
        cmp     r9, r11
        jb      .copy
        mov     byte [r8], 0
        mov     rax, r8
        ret

%endif

%ifdef PART_DATA

; Une ligne de glyphe : « # » = pixel allumé, « . » = éteint ; 5 colonnes, bit 4 à gauche.
%macro FROW 1
  %assign %%v 0
  %assign %%i 1
  %rep 5
    %substr %%c %1 %%i
    %assign %%v %%v * 2
    %if %%c == '#'
      %assign %%v %%v + 1
    %endif
    %assign %%i %%i + 1
  %endrep
        db      %%v
%endmacro
%macro GLYPH 7
        FROW %1
        FROW %2
        FROW %3
        FROW %4
        FROW %5
        FROW %6
        FROW %7
%endmacro

font_5x7:
        GLYPH '.....', '.....', '.....', '.....', '.....', '.....', '.....'   ; espace
        GLYPH '..#..', '..#..', '..#..', '..#..', '..#..', '.....', '..#..'   ; !
        GLYPH '.#.#.', '.#.#.', '.....', '.....', '.....', '.....', '.....'   ; "
        GLYPH '.#.#.', '#####', '.#.#.', '.#.#.', '.#.#.', '#####', '.#.#.'   ; #
        GLYPH '..#..', '.####', '#.#..', '.###.', '..#.#', '####.', '..#..'   ; $
        GLYPH '##..#', '##..#', '...#.', '..#..', '.#...', '#..##', '#..##'   ; %
        GLYPH '.##..', '#..#.', '#.#..', '.#...', '#.#.#', '#..#.', '.##.#'   ; &
        GLYPH '..#..', '..#..', '.....', '.....', '.....', '.....', '.....'   ; '
        GLYPH '...#.', '..#..', '.#...', '.#...', '.#...', '..#..', '...#.'   ; (
        GLYPH '.#...', '..#..', '...#.', '...#.', '...#.', '..#..', '.#...'   ; )
        GLYPH '.....', '..#..', '#.#.#', '.###.', '#.#.#', '..#..', '.....'   ; *
        GLYPH '.....', '..#..', '..#..', '#####', '..#..', '..#..', '.....'   ; +
        GLYPH '.....', '.....', '.....', '.....', '..##.', '..#..', '.#...'   ; ,
        GLYPH '.....', '.....', '.....', '#####', '.....', '.....', '.....'   ; -
        GLYPH '.....', '.....', '.....', '.....', '.....', '.##..', '.##..'   ; .
        GLYPH '....#', '....#', '...#.', '..#..', '.#...', '#....', '#....'   ; /
        GLYPH '.###.', '#...#', '#..##', '#.#.#', '##..#', '#...#', '.###.'   ; 0
        GLYPH '..#..', '.##..', '..#..', '..#..', '..#..', '..#..', '.###.'   ; 1
        GLYPH '.###.', '#...#', '....#', '...#.', '..#..', '.#...', '#####'   ; 2
        GLYPH '####.', '....#', '....#', '.###.', '....#', '....#', '####.'   ; 3
        GLYPH '...#.', '..##.', '.#.#.', '#..#.', '#####', '...#.', '...#.'   ; 4
        GLYPH '#####', '#....', '####.', '....#', '....#', '#...#', '.###.'   ; 5
        GLYPH '..##.', '.#...', '#....', '####.', '#...#', '#...#', '.###.'   ; 6
        GLYPH '#####', '....#', '...#.', '..#..', '.#...', '.#...', '.#...'   ; 7
        GLYPH '.###.', '#...#', '#...#', '.###.', '#...#', '#...#', '.###.'   ; 8
        GLYPH '.###.', '#...#', '#...#', '.####', '....#', '...#.', '.##..'   ; 9
        GLYPH '.....', '.##..', '.##..', '.....', '.##..', '.##..', '.....'   ; :
        GLYPH '.....', '.##..', '.##..', '.....', '.##..', '..#..', '.#...'   ; ;
        GLYPH '...#.', '..#..', '.#...', '#....', '.#...', '..#..', '...#.'   ; <
        GLYPH '.....', '.....', '#####', '.....', '#####', '.....', '.....'   ; =
        GLYPH '.#...', '..#..', '...#.', '....#', '...#.', '..#..', '.#...'   ; >
        GLYPH '.###.', '#...#', '....#', '...#.', '..#..', '.....', '..#..'   ; ?
        GLYPH '.###.', '#...#', '#.###', '#.#.#', '#.###', '#....', '.###.'   ; @
        GLYPH '.###.', '#...#', '#...#', '#####', '#...#', '#...#', '#...#'   ; A
        GLYPH '####.', '#...#', '#...#', '####.', '#...#', '#...#', '####.'   ; B
        GLYPH '.###.', '#...#', '#....', '#....', '#....', '#...#', '.###.'   ; C
        GLYPH '####.', '#...#', '#...#', '#...#', '#...#', '#...#', '####.'   ; D
        GLYPH '#####', '#....', '#....', '####.', '#....', '#....', '#####'   ; E
        GLYPH '#####', '#....', '#....', '####.', '#....', '#....', '#....'   ; F
        GLYPH '.###.', '#...#', '#....', '#.###', '#...#', '#...#', '.####'   ; G
        GLYPH '#...#', '#...#', '#...#', '#####', '#...#', '#...#', '#...#'   ; H
        GLYPH '.###.', '..#..', '..#..', '..#..', '..#..', '..#..', '.###.'   ; I
        GLYPH '..###', '...#.', '...#.', '...#.', '...#.', '#..#.', '.##..'   ; J
        GLYPH '#...#', '#..#.', '#.#..', '##...', '#.#..', '#..#.', '#...#'   ; K
        GLYPH '#....', '#....', '#....', '#....', '#....', '#....', '#####'   ; L
        GLYPH '#...#', '##.##', '#.#.#', '#.#.#', '#...#', '#...#', '#...#'   ; M
        GLYPH '#...#', '#...#', '##..#', '#.#.#', '#..##', '#...#', '#...#'   ; N
        GLYPH '.###.', '#...#', '#...#', '#...#', '#...#', '#...#', '.###.'   ; O
        GLYPH '####.', '#...#', '#...#', '####.', '#....', '#....', '#....'   ; P
        GLYPH '.###.', '#...#', '#...#', '#...#', '#.#.#', '#..#.', '.##.#'   ; Q
        GLYPH '####.', '#...#', '#...#', '####.', '#.#..', '#..#.', '#...#'   ; R
        GLYPH '.####', '#....', '#....', '.###.', '....#', '....#', '####.'   ; S
        GLYPH '#####', '..#..', '..#..', '..#..', '..#..', '..#..', '..#..'   ; T
        GLYPH '#...#', '#...#', '#...#', '#...#', '#...#', '#...#', '.###.'   ; U
        GLYPH '#...#', '#...#', '#...#', '#...#', '#...#', '.#.#.', '..#..'   ; V
        GLYPH '#...#', '#...#', '#...#', '#.#.#', '#.#.#', '#.#.#', '.#.#.'   ; W
        GLYPH '#...#', '#...#', '.#.#.', '..#..', '.#.#.', '#...#', '#...#'   ; X
        GLYPH '#...#', '#...#', '.#.#.', '..#..', '..#..', '..#..', '..#..'   ; Y
        GLYPH '#####', '....#', '...#.', '..#..', '.#...', '#....', '#####'   ; Z
font_end:
%if font_end - font_5x7 != ('Z' - ' ' + 1) * 7
  %error "police : nombre de glyphes incorrect"
%endif

%endif
