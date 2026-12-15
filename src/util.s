# util.s — erreurs fatales.

        .intel_syntax noprefix

        .section __TEXT,__cstring
fmt_fatal:
        .asciz "VoxelAsm : erreur : %s\n"
fmt_vk:
        .asciz "VoxelAsm : erreur Vulkan : %s a renvoye %d\n"

        .section __TEXT,__text

# void fatal(const char *message) — n'en revient pas.
        .globl _fatal
        .p2align 4
_fatal:
        push    rbp
        mov     rbp, rsp
        mov     rdx, rdi
        mov     edi, 2                  # stderr
        lea     rsi, [rip + fmt_fatal]
        xor     eax, eax
        call    _dprintf
        mov     edi, 1
        call    _exit

# void vk_fail(const char *fonction, int32 VkResult) — n'en revient pas.
        .globl _vk_fail
        .p2align 4
_vk_fail:
        push    rbp
        mov     rbp, rsp
        mov     ecx, esi
        mov     rdx, rdi
        mov     edi, 2
        lea     rsi, [rip + fmt_vk]
        xor     eax, eax
        call    _dprintf
        mov     edi, 1
        call    _exit
