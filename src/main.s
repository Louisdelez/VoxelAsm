# main.s — point d'entrée et boucle principale.
#
# Phase 1 : ouvre la fenêtre, initialise Vulkan, efface l'écran avec une couleur qui varie
# doucement, jusqu'à Échap ou fermeture de la fenêtre.

        .intel_syntax noprefix

        .section __DATA,__const
        .p2align 3
color_speed:    .double 0.02                        # radians par image
color_base:     .double 0.30, 0.50, 0.75            # rouge, vert, bleu
color_amp:      .double 0.20, 0.20, 0.20
color_phase:    .double 0.0, 2.094, 4.189           # décalés d'un tiers de tour

        .section __TEXT,__cstring
mvk_log_var:    .asciz "MVK_CONFIG_LOG_LEVEL"
mvk_log_warn:   .asciz "2"                          # 2 = avertissements et erreurs seulement

        .section __DATA,__data
        .p2align 4
clear_rgba:     .float 0.0, 0.0, 0.0, 1.0

        .section __TEXT,__text
        .globl _main
        .p2align 4
_main:
        push    rbp
        mov     rbp, rsp
        push    rbx
        push    r12

        # MoltenVK : journal limité aux avertissements (sans écraser un réglage déjà présent).
        lea     rdi, [rip + mvk_log_var]
        lea     rsi, [rip + mvk_log_warn]
        xor     edx, edx
        call    _setenv

        # Initialisation dans un pool d'autorelease (objets Objective-C temporaires).
        call    _objc_autoreleasePoolPush
        mov     rbx, rax
        call    _window_create                  # rax = CAMetalLayer
        mov     rdi, rax
        call    _vk_init
        mov     rdi, rbx
        call    _objc_autoreleasePoolPop

        xor     r12d, r12d                      # numéro d'image
.Lframe:
        call    _window_poll
        test    eax, eax
        jnz     .Lquit

        # canal c = base[c] + amp[c] * sin(image * vitesse + phase[c])
        xor     ebx, ebx
.Lchannel:
        cvtsi2sd xmm0, r12
        mulsd   xmm0, [rip + color_speed]
        lea     rax, [rip + color_phase]
        addsd   xmm0, [rax + rbx*8]
        call    _sin
        lea     rax, [rip + color_amp]
        mulsd   xmm0, [rax + rbx*8]
        lea     rax, [rip + color_base]
        addsd   xmm0, [rax + rbx*8]
        cvtsd2ss xmm0, xmm0
        lea     rax, [rip + clear_rgba]
        movss   [rax + rbx*4], xmm0
        inc     ebx
        cmp     ebx, 3
        jb      .Lchannel

        lea     rdi, [rip + clear_rgba]
        call    _vk_draw_frame
        inc     r12
        jmp     .Lframe

.Lquit:
        call    _vk_shutdown
        xor     eax, eax
        pop     r12
        pop     rbx
        pop     rbp
        ret
