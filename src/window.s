# window.s — fenêtre AppKit pilotée depuis l'assembleur via le runtime Objective-C.
#
#   void *window_create(void)  crée l'application et la fenêtre, renvoie le CAMetalLayer
#   int   window_poll(void)    traite les événements en attente, renvoie 1 s'il faut quitter
#
# Un message Objective-C [objet selecteur:arg] devient objc_msgSend(objet, selecteur, arg...)
# avec la convention System V habituelle (rdi, rsi, rdx, rcx, r8, r9, xmm0…, structures > 16 octets sur la pile).

        .intel_syntax noprefix

        .set WINDOW_STYLE,          7           # titled | closable | miniaturizable
        .set BACKING_BUFFERED,      2
        .set ACTIVATION_REGULAR,    0
        .set EVENT_TYPE_KEY_DOWN,   10
        .set KEY_ESCAPE,            53

# --- Noms des classes et sélecteurs ---------------------------------------------------------
        .section __TEXT,__cstring
cn_NSApplication:       .asciz "NSApplication"
cn_NSWindow:            .asciz "NSWindow"
cn_NSString:            .asciz "NSString"
cn_NSDate:              .asciz "NSDate"
cn_CAMetalLayer:        .asciz "CAMetalLayer"

sn_sharedApplication:   .asciz "sharedApplication"
sn_setActivationPolicy: .asciz "setActivationPolicy:"
sn_alloc:               .asciz "alloc"
sn_initWindow:          .asciz "initWithContentRect:styleMask:backing:defer:"
sn_setReleasedWhenClosed: .asciz "setReleasedWhenClosed:"
sn_stringWithUTF8String: .asciz "stringWithUTF8String:"
sn_setTitle:            .asciz "setTitle:"
sn_center:              .asciz "center"
sn_layer:               .asciz "layer"
sn_retain:              .asciz "retain"
sn_backingScaleFactor:  .asciz "backingScaleFactor"
sn_setContentsScale:    .asciz "setContentsScale:"
sn_contentView:         .asciz "contentView"
sn_setLayer:            .asciz "setLayer:"
sn_setWantsLayer:       .asciz "setWantsLayer:"
sn_makeKeyAndOrderFront: .asciz "makeKeyAndOrderFront:"
sn_finishLaunching:     .asciz "finishLaunching"
sn_activate:            .asciz "activateIgnoringOtherApps:"
sn_distantPast:         .asciz "distantPast"
sn_nextEvent:           .asciz "nextEventMatchingMask:untilDate:inMode:dequeue:"
sn_type:                .asciz "type"
sn_keyCode:             .asciz "keyCode"
sn_sendEvent:           .asciz "sendEvent:"
sn_updateWindows:       .asciz "updateWindows"
sn_isVisible:           .asciz "isVisible"

window_title:           .asciz "VoxelAsm"

        .section __DATA,__const
        .p2align 3
window_rect:                                # NSRect { origin {x, y}, size {w, h} } en doubles
        .double 0.0, 0.0, 1280.0, 720.0

# Tables (nom, adresse où ranger le résultat), terminées par 0.
        .section __DATA,__data
        .p2align 3
class_table:
        .quad cn_NSApplication, cls_NSApplication
        .quad cn_NSWindow,      cls_NSWindow
        .quad cn_NSString,      cls_NSString
        .quad cn_NSDate,        cls_NSDate
        .quad cn_CAMetalLayer,  cls_CAMetalLayer
        .quad 0

sel_table:
        .quad sn_sharedApplication,     sel_sharedApplication
        .quad sn_setActivationPolicy,   sel_setActivationPolicy
        .quad sn_alloc,                 sel_alloc
        .quad sn_initWindow,            sel_initWindow
        .quad sn_setReleasedWhenClosed, sel_setReleasedWhenClosed
        .quad sn_stringWithUTF8String,  sel_stringWithUTF8String
        .quad sn_setTitle,              sel_setTitle
        .quad sn_center,                sel_center
        .quad sn_layer,                 sel_layer
        .quad sn_retain,                sel_retain
        .quad sn_backingScaleFactor,    sel_backingScaleFactor
        .quad sn_setContentsScale,      sel_setContentsScale
        .quad sn_contentView,           sel_contentView
        .quad sn_setLayer,              sel_setLayer
        .quad sn_setWantsLayer,         sel_setWantsLayer
        .quad sn_makeKeyAndOrderFront,  sel_makeKeyAndOrderFront
        .quad sn_finishLaunching,       sel_finishLaunching
        .quad sn_activate,              sel_activate
        .quad sn_distantPast,           sel_distantPast
        .quad sn_nextEvent,             sel_nextEvent
        .quad sn_type,                  sel_type
        .quad sn_keyCode,               sel_keyCode
        .quad sn_sendEvent,             sel_sendEvent
        .quad sn_updateWindows,         sel_updateWindows
        .quad sn_isVisible,             sel_isVisible
        .quad 0

cls_NSApplication:      .quad 0
cls_NSWindow:           .quad 0
cls_NSString:           .quad 0
cls_NSDate:             .quad 0
cls_CAMetalLayer:       .quad 0

sel_sharedApplication:  .quad 0
sel_setActivationPolicy: .quad 0
sel_alloc:              .quad 0
sel_initWindow:         .quad 0
sel_setReleasedWhenClosed: .quad 0
sel_stringWithUTF8String: .quad 0
sel_setTitle:           .quad 0
sel_center:             .quad 0
sel_layer:              .quad 0
sel_retain:             .quad 0
sel_backingScaleFactor: .quad 0
sel_setContentsScale:   .quad 0
sel_contentView:        .quad 0
sel_setLayer:           .quad 0
sel_setWantsLayer:      .quad 0
sel_makeKeyAndOrderFront: .quad 0
sel_finishLaunching:    .quad 0
sel_activate:           .quad 0
sel_distantPast:        .quad 0
sel_nextEvent:          .quad 0
sel_type:               .quad 0
sel_keyCode:            .quad 0
sel_sendEvent:          .quad 0
sel_updateWindows:      .quad 0
sel_isVisible:          .quad 0

g_app:                  .quad 0
g_window:               .quad 0
g_layer:                .quad 0

# Envoie un message : MSG objet, sélecteur (les autres arguments sont déjà dans rdx, rcx, r8…).
        .macro MSG obj, sel
        mov     rdi, \obj
        mov     rsi, [rip + \sel]
        call    _objc_msgSend
        .endm

        .section __TEXT,__text

# Remplit une table (nom, destination) avec la fonction rdx (objc_getClass ou sel_registerName).
# rdi = table, rsi = fonction
        .p2align 4
resolve_table:
        push    rbp
        mov     rbp, rsp
        push    rbx
        push    r12
        mov     rbx, rdi
        mov     r12, rsi
1:      mov     rdi, [rbx]
        test    rdi, rdi
        jz      2f
        call    r12
        mov     rcx, [rbx + 8]
        mov     [rcx], rax
        add     rbx, 16
        jmp     1b
2:      pop     r12
        pop     rbx
        pop     rbp
        ret

# void *window_create(void)
        .globl _window_create
        .p2align 4
_window_create:
        push    rbp
        mov     rbp, rsp
        push    rbx
        push    r12
        sub     rsp, 32                         # place pour le NSRect passé sur la pile

        lea     rdi, [rip + class_table]
        mov     rsi, [rip + _objc_getClass@GOTPCREL]
        call    resolve_table
        lea     rdi, [rip + sel_table]
        mov     rsi, [rip + _sel_registerName@GOTPCREL]
        call    resolve_table

        # app = [NSApplication sharedApplication]; [app setActivationPolicy:Regular]
        MSG     [rip + cls_NSApplication], sel_sharedApplication
        mov     [rip + g_app], rax
        mov     edx, ACTIVATION_REGULAR
        MSG     rax, sel_setActivationPolicy

        # window = [[NSWindow alloc] initWithContentRect:rect styleMask:… backing:… defer:NO]
        MSG     [rip + cls_NSWindow], sel_alloc
        mov     rbx, rax
        movupd  xmm0, [rip + window_rect]
        movupd  [rsp], xmm0
        movupd  xmm0, [rip + window_rect + 16]
        movupd  [rsp + 16], xmm0
        mov     edx, WINDOW_STYLE
        mov     ecx, BACKING_BUFFERED
        xor     r8d, r8d
        MSG     rbx, sel_initWindow
        test    rax, rax
        jz      .Lfail
        mov     rbx, rax
        mov     [rip + g_window], rax

        xor     edx, edx                        # NO : on garde l'objet après fermeture
        MSG     rbx, sel_setReleasedWhenClosed

        lea     rdx, [rip + window_title]
        MSG     [rip + cls_NSString], sel_stringWithUTF8String
        mov     rdx, rax
        MSG     rbx, sel_setTitle
        MSG     rbx, sel_center

        # layer = [[CAMetalLayer layer] retain], à l'échelle de l'écran (Retina)
        MSG     [rip + cls_CAMetalLayer], sel_layer
        test    rax, rax
        jz      .Lfail
        MSG     rax, sel_retain
        mov     r12, rax
        mov     [rip + g_layer], rax
        MSG     rbx, sel_backingScaleFactor     # résultat double dans xmm0
        MSG     r12, sel_setContentsScale       # xmm0 = échelle

        # vue hébergeant le calque : [view setLayer:layer]; [view setWantsLayer:YES]
        MSG     rbx, sel_contentView
        mov     rbx, rax
        mov     rdx, r12
        MSG     rbx, sel_setLayer
        mov     edx, 1
        MSG     rbx, sel_setWantsLayer

        # affichage
        xor     edx, edx
        MSG     [rip + g_window], sel_makeKeyAndOrderFront
        MSG     [rip + g_app], sel_finishLaunching
        mov     edx, 1
        MSG     [rip + g_app], sel_activate

        mov     rax, r12
        add     rsp, 32
        pop     r12
        pop     rbx
        pop     rbp
        ret

.Lfail:
        lea     rdi, [rip + msg_window]
        call    _fatal

        .section __TEXT,__cstring
msg_window:
        .asciz "impossible de creer la fenetre"
        .section __TEXT,__text

# int window_poll(void) — 1 si Échap ou fenêtre fermée.
        .globl _window_poll
        .p2align 4
_window_poll:
        push    rbp
        mov     rbp, rsp
        push    rbx
        push    r12
        push    r13
        sub     rsp, 8

        call    _objc_autoreleasePoolPush
        mov     r13, rax
        xor     r12d, r12d                      # drapeau « quitter »

.Lnext_event:
        MSG     [rip + cls_NSDate], sel_distantPast
        mov     rcx, rax                        # untilDate: passé → ne bloque pas
        mov     rdx, -1                         # NSEventMaskAny
        mov     rax, [rip + _NSDefaultRunLoopMode@GOTPCREL]
        mov     r8, [rax]
        mov     r9d, 1                          # dequeue:YES
        MSG     [rip + g_app], sel_nextEvent
        test    rax, rax
        jz      .Lno_more_events
        mov     rbx, rax

        MSG     rbx, sel_type
        cmp     rax, EVENT_TYPE_KEY_DOWN
        jne     .Lforward
        MSG     rbx, sel_keyCode
        movzx   eax, ax
        cmp     eax, KEY_ESCAPE
        jne     .Lnext_event                    # touches gérées par le jeu (phase 4), pas de bip système
        mov     r12d, 1
        jmp     .Lnext_event

.Lforward:
        mov     rdx, rbx
        MSG     [rip + g_app], sel_sendEvent
        jmp     .Lnext_event

.Lno_more_events:
        MSG     [rip + g_app], sel_updateWindows
        MSG     [rip + g_window], sel_isVisible
        test    al, al
        jnz     1f
        mov     r12d, 1
1:
        mov     rdi, r13
        call    _objc_autoreleasePoolPop
        mov     eax, r12d
        add     rsp, 8
        pop     r13
        pop     r12
        pop     rbx
        pop     rbp
        ret
