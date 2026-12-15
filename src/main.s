# VoxelAsm — point d'entrée.
# Étape 0 : vérifier la chaîne d'outils (assemblage, liaison, appel à libSystem).

        .intel_syntax noprefix

        .section __TEXT,__cstring
banner:
        .asciz "VoxelAsm : la chaine d'outils x86-64 fonctionne.\n"
        .set banner_len, . - banner - 1

        .section __TEXT,__text
        .globl _main
        .p2align 4
_main:
        push    rbp                     # aligne la pile sur 16 octets
        mov     rbp, rsp

        mov     edi, 1                  # fd = stdout
        lea     rsi, [rip + banner]     # tampon
        mov     edx, OFFSET banner_len  # longueur (OFFSET = valeur immédiate, pas un accès mémoire)
        call    _write

        xor     eax, eax                # code de retour 0
        pop     rbp
        ret
