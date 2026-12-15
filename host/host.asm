; host.asm — banc d'essai macOS : imite un firmware UEFI pour lancer BOOTX64.EFI dans une fenêtre.
;
; 1. Charge l'image PE32+ en mémoire exécutable et applique ses relocations.
; 2. Prépare de fausses tables UEFI : console (texte vers le terminal), clavier (touches de la fenêtre),
;    souris (mouvements dans la fenêtre), écran GOP (framebuffer affiché dans la fenêtre), mémoire,
;    Stall, ResetSystem, et fichiers : le volume de démarrage imité est le dossier build/esp/.
;    Plusieurs cœurs : services MP imités par des fils d'exécution (pthreads), un par cœur secondaire.
; 3. Appelle efi_main(ImageHandle, SystemTable) avec la convention Microsoft x64.
;
; Le code macOS suit la convention System V ; chaque service appelé par le jeu (convention Microsoft)
; passe par MSABI_ENTER / MSABI_LEAVE, qui sauvegardent ce que Microsoft exige de préserver
; (rsi, rdi, xmm6–xmm15) et que System V ne préserve pas.
;
; L'écran est mis à jour quand le jeu appelle ReadKeyStroke (au plus ~60 fois par seconde).

        bits 64
        default rel
        build_version macos, 11, 0      ; version minimale de macOS (évite un avertissement de ld)

%include "inc/efi.inc"

%define FB_WIDTH        1280
%define FB_HEIGHT       720
%define KEY_RING        64                      ; puissance de 2
%define EFI_INVALID_PARAMETER   (EFI_ERROR_BIT | 2)
%define EFI_LOAD_ERROR          (EFI_ERROR_BIT | 1)
%define ESP_ROOT                "build/esp"     ; dossier qui tient lieu de partition EFI
%define FILE_OBJ_FD             FILE_PROTOCOL_SIZE          ; descripteur Unix
%define FILE_OBJ_PATH           (FILE_PROTOCOL_SIZE + 8)    ; chemin Unix (pour Delete)
%define FILE_OBJ_SIZE           (FILE_OBJ_PATH + 512)
%define O_RDONLY                0
%define O_RDWR                  2
%define O_CREAT                 0x200
%define SC_NPROCESSORS_ONLN     58              ; sysconf (macOS)
%define HOST_MAX_CORES          8               ; cœurs annoncés au plus (le banc partage la machine)

extern _objc_msgSend, _objc_getClass, _sel_registerName
extern _objc_autoreleasePoolPush, _objc_autoreleasePoolPop
extern _NSDefaultRunLoopMode, _kCAFilterNearest
extern _CGColorSpaceCreateDeviceRGB, _CGBitmapContextCreate, _CGBitmapContextCreateImage, _CGImageRelease
extern _fopen, _fseek, _ftell, _fread, _fclose, _malloc, _calloc, _free, _memcpy
extern _mmap, _munmap, _usleep, _write, _printf, _fflush, _exit, _clock_gettime_nsec_np
extern _open, _close, _read, _mkdir, _unlink
extern _pthread_create, _sysconf, _getenv, _atoi

global _main

; --- Macros ---------------------------------------------------------------------------------

; MSG objet, sélecteur : [objet sélecteur] (autres arguments déjà dans rdx, rcx, r8, r9)
%macro MSG 2
        mov     rdi, %1
        mov     rsi, [%2]
        call    _objc_msgSend
%endmacro

; Entrée d'un service appelé par le jeu (Microsoft x64). Arguments : rcx, rdx, r8, r9, [rbp+48].
; Après l'entrée, la pile est alignée pour appeler du code System V. rbx et r12 sont libres.
%macro MSABI_ENTER 0
        push    rbp
        mov     rbp, rsp
        push    rsi
        push    rdi
        push    rbx
        push    r12
        sub     rsp, 160
        movdqu  [rsp + 0*16], xmm6
        movdqu  [rsp + 1*16], xmm7
        movdqu  [rsp + 2*16], xmm8
        movdqu  [rsp + 3*16], xmm9
        movdqu  [rsp + 4*16], xmm10
        movdqu  [rsp + 5*16], xmm11
        movdqu  [rsp + 6*16], xmm12
        movdqu  [rsp + 7*16], xmm13
        movdqu  [rsp + 8*16], xmm14
        movdqu  [rsp + 9*16], xmm15
%endmacro

%macro MSABI_LEAVE 0
        movdqu  xmm6,  [rsp + 0*16]
        movdqu  xmm7,  [rsp + 1*16]
        movdqu  xmm8,  [rsp + 2*16]
        movdqu  xmm9,  [rsp + 3*16]
        movdqu  xmm10, [rsp + 4*16]
        movdqu  xmm11, [rsp + 5*16]
        movdqu  xmm12, [rsp + 6*16]
        movdqu  xmm13, [rsp + 7*16]
        movdqu  xmm14, [rsp + 8*16]
        movdqu  xmm15, [rsp + 9*16]
        add     rsp, 160
        pop     r12
        pop     rbx
        pop     rdi
        pop     rsi
        pop     rbp
        ret
%endmacro

; PRINTF "format", arg1, arg2 (registres System V déjà placés pour les arguments)
%macro FATAL 1
        lea     rdi, [%1]
        call    host_fatal
%endmacro

; ============================================================================================
section .text

; --- int main(int argc, char **argv) ---------------------------------------------------------
_main:
        push    rbp
        mov     rbp, rsp
        push    rbx
        push    r12
        sub     rsp, 32                         ; espace fantôme pour l'appel Microsoft

        lea     r12, [default_path]
        cmp     edi, 2
        jl      .have_path
        mov     r12, [rsi + 8]
.have_path:
        mov     rdi, r12
        call    load_image
        call    setup_framebuffer
        call    window_create

        lea     rdi, [fmt_start]
        mov     rsi, r12
        xor     eax, eax
        call    _printf

        ; efi_main(ImageHandle, SystemTable) — convention Microsoft
        lea     rcx, [fake_image_handle]
        lea     rdx, [system_table]
        call    [g_entry]
        mov     rbx, rax

        call    host_present
        lea     rdi, [fmt_status]
        mov     rsi, rbx
        xor     eax, eax
        call    _printf

        xor     eax, eax
        test    rbx, rbx
        setnz   al
        add     rsp, 32
        pop     r12
        pop     rbx
        pop     rbp
        ret

; --- void host_fatal(const char *message) ---------------------------------------------------
host_fatal:
        push    rbp
        mov     rbp, rsp
        mov     rsi, rdi
        lea     rdi, [fmt_fatal]
        xor     eax, eax
        call    _printf
        mov     edi, 1
        call    _exit

; --- void load_image(const char *chemin) ----------------------------------------------------
; Lit le fichier, vérifie l'en-tête PE32+, copie les sections dans une zone exécutable,
; applique les relocations DIR64 et calcule le point d'entrée.
load_image:
        push    rbp
        mov     rbp, rsp
        push    rbx
        push    r12
        push    r13
        push    r14
        push    r15
        sub     rsp, 8

        lea     rsi, [mode_rb]
        call    _fopen
        test    rax, rax
        jz      .err_open
        mov     rbx, rax
        mov     rdi, rbx
        xor     esi, esi
        mov     edx, 2                          ; SEEK_END
        call    _fseek
        mov     rdi, rbx
        call    _ftell
        mov     r12, rax                        ; taille du fichier
        mov     rdi, rbx
        xor     esi, esi
        xor     edx, edx                        ; SEEK_SET
        call    _fseek
        mov     rdi, r12
        call    _malloc
        mov     r13, rax                        ; contenu du fichier
        mov     rdi, r13
        mov     esi, 1
        mov     rdx, r12
        mov     rcx, rbx
        call    _fread
        cmp     rax, r12
        jne     .err_format
        mov     rdi, rbx
        call    _fclose

        ; En-têtes
        cmp     r12, 0x200
        jb      .err_format
        cmp     word [r13], 'MZ'
        jne     .err_format
        mov     eax, [r13 + 0x3C]
        lea     rcx, [rax + 24 + 240]
        cmp     rcx, r12
        ja      .err_format
        lea     r14, [r13 + rax]                ; signature PE
        cmp     dword [r14], 'PE'
        jne     .err_format
        cmp     word [r14 + 4], 0x8664
        jne     .err_format
        cmp     word [r14 + 24], 0x20B
        jne     .err_format
        lea     r15, [r14 + 24]                 ; en-tête optionnel

        ; Zone mémoire lisible, inscriptible et exécutable de SizeOfImage octets.
        xor     edi, edi
        mov     esi, [r15 + 56]
        mov     edx, 7                          ; PROT_READ | PROT_WRITE | PROT_EXEC
        mov     ecx, 0x1002                     ; MAP_PRIVATE | MAP_ANON
        mov     r8d, -1
        xor     r9d, r9d
        call    _mmap
        cmp     rax, -1
        je      .err_memory
        mov     [g_image_base], rax
        mov     rbx, rax

        mov     rdi, rbx                        ; en-têtes
        mov     rsi, r13
        mov     edx, [r15 + 60]
        call    _memcpy

        ; Sections
        movzx   eax, word [r14 + 20]            ; SizeOfOptionalHeader
        lea     rcx, [r15 + rax]
        mov     [g_section], rcx
        movzx   eax, word [r14 + 6]
        mov     [g_section_count], eax
.section:
        cmp     dword [g_section_count], 0
        je      .sections_done
        mov     rcx, [g_section]
        mov     edx, [rcx + 16]                 ; SizeOfRawData
        mov     eax, [rcx + 8]                  ; VirtualSize
        cmp     edx, eax
        cmova   edx, eax                        ; min(brut, virtuel)
        mov     esi, [rcx + 20]                 ; PointerToRawData
        lea     rax, [rsi + rdx]
        cmp     rax, r12
        ja      .err_format
        mov     edi, [rcx + 12]                 ; VirtualAddress
        add     rdi, rbx
        add     rsi, r13
        call    _memcpy
        add     qword [g_section], 40
        dec     dword [g_section_count]
        jmp     .section
.sections_done:

        ; Relocations (répertoire 5) : delta = adresse réelle - ImageBase
        mov     r8, rbx
        sub     r8, [r15 + 24]
        mov     eax, [r15 + 112 + 5*8]
        mov     ecx, [r15 + 112 + 5*8 + 4]
        lea     r9, [rbx + rax]                 ; bloc courant
        lea     r10, [r9 + rcx]                 ; fin
.reloc_block:
        cmp     r9, r10
        jae     .relocs_done
        mov     eax, [r9]                       ; PageRVA
        mov     ecx, [r9 + 4]                   ; SizeOfBlock
        cmp     ecx, 8
        jb      .relocs_done
        lea     r11, [r9 + 8]
        lea     rdx, [r9 + rcx]
.reloc_entry:
        cmp     r11, rdx
        jae     .reloc_next
        movzx   esi, word [r11]
        add     r11, 2
        mov     edi, esi
        shr     edi, 12                         ; type
        and     esi, 0xFFF                      ; décalage dans la page
        test    edi, edi
        jz      .reloc_entry                    ; ABSOLUTE : bourrage
        cmp     edi, 10                         ; DIR64
        jne     .err_reloc
        add     rsi, rax
        add     [rbx + rsi], r8
        jmp     .reloc_entry
.reloc_next:
        mov     r9, rdx
        jmp     .reloc_block
.relocs_done:

        mov     eax, [r15 + 16]                 ; AddressOfEntryPoint
        add     rax, rbx
        mov     [g_entry], rax

        lea     rdi, [fmt_loaded]
        mov     esi, [r15 + 56]
        mov     edx, [r15 + 16]
        mov     rcx, rbx                        ; adresse de chargement (pour lire un profil)
        xor     eax, eax
        call    _printf

        mov     rdi, r13
        call    _free
        add     rsp, 8
        pop     r15
        pop     r14
        pop     r13
        pop     r12
        pop     rbx
        pop     rbp
        ret

.err_open:      FATAL   msg_err_open
.err_format:    FATAL   msg_err_format
.err_memory:    FATAL   msg_err_memory
.err_reloc:     FATAL   msg_err_reloc

; --- Framebuffer : mémoire BGRX + contexte CoreGraphics pour l'afficher ---------------------
setup_framebuffer:
        push    rbp
        mov     rbp, rsp
        push    rbx
        sub     rsp, 24

        mov     edi, FB_WIDTH * FB_HEIGHT
        mov     esi, 4
        call    _calloc
        test    rax, rax
        jz      .err
        mov     [g_fb], rax
        mov     [gop_mode + GOPMODE_FB_BASE], rax
        mov     qword [gop_mode + GOPMODE_FB_SIZE], FB_WIDTH * FB_HEIGHT * 4

        call    _CGColorSpaceCreateDeviceRGB
        mov     r9, rax                         ; espace de couleurs
        mov     rdi, [g_fb]
        mov     esi, FB_WIDTH
        mov     edx, FB_HEIGHT
        mov     ecx, 8                          ; bits par composante
        mov     r8d, FB_WIDTH * 4               ; octets par ligne
        mov     qword [rsp], 0x2006             ; 32 bits petit-boutiste, alpha ignoré en tête → BGRX
        call    _CGBitmapContextCreate
        test    rax, rax
        jz      .err
        mov     [g_bitmap_ctx], rax

        add     rsp, 24
        pop     rbx
        pop     rbp
        ret
.err:   FATAL   msg_err_memory

; --- Fenêtre AppKit avec un CALayer qui montre le framebuffer -------------------------------
resolve_table:                                  ; rdi = table (nom, destination), rsi = fonction
        push    rbp
        mov     rbp, rsp
        push    rbx
        push    r12
        mov     rbx, rdi
        mov     r12, rsi
.next:
        mov     rdi, [rbx]
        test    rdi, rdi
        jz      .done
        call    r12
        mov     rcx, [rbx + 8]
        mov     [rcx], rax
        add     rbx, 16
        jmp     .next
.done:
        pop     r12
        pop     rbx
        pop     rbp
        ret

window_create:
        push    rbp
        mov     rbp, rsp
        push    rbx
        push    r12
        sub     rsp, 32

        call    _objc_autoreleasePoolPush
        mov     [g_pool], rax

        lea     rdi, [class_table]
        mov     rsi, [rel _objc_getClass wrt ..gotpcrel]
        call    resolve_table
        lea     rdi, [sel_table]
        mov     rsi, [rel _sel_registerName wrt ..gotpcrel]
        call    resolve_table

        MSG     [cls_NSApplication], sel_sharedApplication
        mov     [g_app], rax
        xor     edx, edx                        ; NSApplicationActivationPolicyRegular
        MSG     rax, sel_setActivationPolicy

        MSG     [cls_NSWindow], sel_alloc
        mov     rbx, rax
        movupd  xmm0, [window_rect]
        movupd  [rsp], xmm0
        movupd  xmm0, [window_rect + 16]
        movupd  [rsp + 16], xmm0                ; NSRect (32 octets) passé sur la pile
        mov     edx, 7                          ; titre | fermeture | réduction
        mov     ecx, 2                          ; NSBackingStoreBuffered
        xor     r8d, r8d
        MSG     rbx, sel_initWindow
        test    rax, rax
        jz      .err
        mov     rbx, rax
        mov     [g_window], rax

        xor     edx, edx
        MSG     rbx, sel_setReleasedWhenClosed
        lea     rdx, [window_title]
        MSG     [cls_NSString], sel_stringWithUTF8String
        mov     rdx, rax
        MSG     rbx, sel_setTitle
        MSG     rbx, sel_center
        mov     edx, 1
        MSG     rbx, sel_setAcceptsMouseMovedEvents

        MSG     [cls_CALayer], sel_layer
        MSG     rax, sel_retain
        mov     r12, rax
        mov     [g_layer], rax
        mov     rax, [rel _kCAFilterNearest wrt ..gotpcrel]
        mov     rdx, [rax]
        MSG     r12, sel_setMagnificationFilter ; pixels nets quand on agrandit

        MSG     rbx, sel_contentView
        mov     rbx, rax
        mov     rdx, r12
        MSG     rbx, sel_setLayer
        mov     edx, 1
        MSG     rbx, sel_setWantsLayer

        xor     edx, edx
        MSG     [g_window], sel_makeKeyAndOrderFront
        MSG     [g_app], sel_finishLaunching
        mov     edx, 1
        MSG     [g_app], sel_activate

        mov     rdi, [g_pool]
        call    _objc_autoreleasePoolPop
        add     rsp, 32
        pop     r12
        pop     rbx
        pop     rbp
        ret
.err:   FATAL   msg_err_window

; --- host_pump : traite les événements de la fenêtre, affiche l'image si ≥ 16 ms ------------
host_pump:
        push    rbp
        mov     rbp, rsp
        push    rbx
        push    r12
        push    r13
        sub     rsp, 8

        call    _objc_autoreleasePoolPush
        mov     r13, rax
.next_event:
        MSG     [cls_NSDate], sel_distantPast
        mov     rcx, rax
        mov     rdx, -1                         ; NSEventMaskAny
        mov     rax, [rel _NSDefaultRunLoopMode wrt ..gotpcrel]
        mov     r8, [rax]
        mov     r9d, 1
        MSG     [g_app], sel_nextEvent
        test    rax, rax
        jz      .events_done
        mov     rbx, rax
        MSG     rbx, sel_type
        cmp     rax, 10                         ; NSEventTypeKeyDown
        jne     .mouse
        mov     rdi, rbx
        call    key_from_event
        jmp     .next_event
.mouse:
        cmp     rax, 7                          ; 1..7 : boutons et déplacements de la souris
        ja      .forward
        mov     rdi, rbx
        mov     rsi, rax
        call    mouse_from_event
.forward:
        mov     rdx, rbx
        MSG     [g_app], sel_sendEvent
        jmp     .next_event
.events_done:
        MSG     [g_app], sel_updateWindows
        MSG     [g_window], sel_isVisible
        test    al, al
        jnz     .visible
        lea     rdi, [msg_closed]               ; fermer la fenêtre = couper le courant
        xor     eax, eax
        call    _printf
        xor     edi, edi
        call    _exit
.visible:
        mov     edi, 8                          ; CLOCK_UPTIME_RAW
        call    _clock_gettime_nsec_np
        mov     rbx, rax
        sub     rax, [g_last_present]
        cmp     rax, 16000000
        jb      .no_present
        mov     [g_last_present], rbx
        call    host_present
.no_present:
        mov     rdi, r13
        call    _objc_autoreleasePoolPop
        add     rsp, 8
        pop     r13
        pop     r12
        pop     rbx
        pop     rbp
        ret

; --- host_present : copie le framebuffer dans le calque de la fenêtre ----------------------
host_present:
        push    rbp
        mov     rbp, rsp
        push    rbx
        sub     rsp, 8
        mov     rdi, [g_bitmap_ctx]
        call    _CGBitmapContextCreateImage     ; instantané du framebuffer
        mov     rbx, rax
        MSG     [cls_CATransaction], sel_begin
        mov     edx, 1
        MSG     [cls_CATransaction], sel_setDisableActions
        mov     rdx, rbx
        MSG     [g_layer], sel_setContents
        MSG     [cls_CATransaction], sel_commit
        mov     rdi, rbx
        call    _CGImageRelease
        add     rsp, 8
        pop     rbx
        pop     rbp
        ret

; --- mouse_from_event(rdi = NSEvent, rsi = type) : boutons et déplacement de la souris -----------
; Types : 1/2 bouton gauche enfoncé/relâché, 3/4 bouton droit, 5 déplacement, 6/7 glissement.
mouse_from_event:
        push    rbp
        mov     rbp, rsp
        push    rbx
        push    r12
        mov     rbx, rdi
        mov     r12, rsi
        cmp     r12, 1
        jne     .left_up
        or      byte [mouse_buttons], 1
.left_up:
        cmp     r12, 2
        jne     .right_down
        and     byte [mouse_buttons], ~1
.right_down:
        cmp     r12, 3
        jne     .right_up
        or      byte [mouse_buttons], 2
.right_up:
        cmp     r12, 4
        jne     .moved
        and     byte [mouse_buttons], ~2
.moved:
        cmp     r12, 5
        jb      .done
        MSG     rbx, sel_deltaX                 ; CGFloat dans xmm0
        addsd   xmm0, [mouse_dx]
        movsd   [mouse_dx], xmm0
        MSG     rbx, sel_deltaY                 ; positif vers le bas, comme en UEFI
        addsd   xmm0, [mouse_dy]
        movsd   [mouse_dy], xmm0
.done:
        pop     r12
        pop     rbx
        pop     rbp
        ret

; --- key_from_event(rdi = NSEvent) : traduit une touche macOS en EFI_INPUT_KEY ---------------
key_from_event:
        push    rbp
        mov     rbp, rsp
        push    rbx
        push    r12
        mov     rbx, rdi
        MSG     rbx, sel_keyCode
        movzx   eax, ax
        mov     r12d, SCAN_ESC
        cmp     eax, 53
        je      .push
        mov     r12d, SCAN_UP
        cmp     eax, 126
        je      .push
        mov     r12d, SCAN_DOWN
        cmp     eax, 125
        je      .push
        mov     r12d, SCAN_RIGHT
        cmp     eax, 124
        je      .push
        mov     r12d, SCAN_LEFT
        cmp     eax, 123
        je      .push
        mov     r12d, SCAN_F3
        cmp     eax, 99
        je      .push
        MSG     rbx, sel_characters
        test    rax, rax
        jz      .done
        mov     rbx, rax
        MSG     rbx, sel_length
        test    rax, rax
        jz      .done
        xor     edx, edx
        MSG     rbx, sel_characterAtIndex
        movzx   eax, ax
        cmp     eax, 0xF700                     ; touches de fonction macOS : ignorées
        jae     .done
        shl     eax, 16                         ; UnicodeChar dans la moitié haute
        mov     r12d, eax
.push:
        mov     eax, [key_tail]
        lea     ecx, [eax + 1]
        and     ecx, KEY_RING - 1
        cmp     ecx, [key_head]
        je      .done                           ; file pleine : touche perdue
        lea     rdx, [key_ring]
        mov     [rdx + rax*4], r12d
        mov     [key_tail], ecx
.done:
        pop     r12
        pop     rbx
        pop     rbp
        ret

; ============================================================================================
; Services UEFI imités (appelés par le jeu, convention Microsoft x64)
; ============================================================================================

svc_success:                                    ; ne fait rien, réussit
        xor     eax, eax
        ret

; EFI_STATUS OutputString(This, CHAR16 *chaîne) : convertit en UTF-8 vers le terminal.
conout_output_string:
        MSABI_ENTER
        mov     rsi, rdx                        ; chaîne UTF-16
        xor     ebx, ebx                        ; longueur du tampon
        lea     r12, [utf8_buffer]
.char:
        movzx   eax, word [rsi]
        test    eax, eax
        jz      .flush
        add     rsi, 2
        cmp     eax, 13                         ; '\r' inutile dans un terminal
        je      .char
        cmp     eax, 0x80
        jae     .multi
        mov     [r12 + rbx], al
        inc     ebx
        jmp     .check
.multi:
        cmp     eax, 0x800
        jae     .three
        mov     ecx, eax
        shr     ecx, 6
        or      ecx, 0xC0
        mov     [r12 + rbx], cl
        and     eax, 0x3F
        or      eax, 0x80
        mov     [r12 + rbx + 1], al
        add     ebx, 2
        jmp     .check
.three:
        mov     ecx, eax
        shr     ecx, 12
        or      ecx, 0xE0
        mov     [r12 + rbx], cl
        mov     ecx, eax
        shr     ecx, 6
        and     ecx, 0x3F
        or      ecx, 0x80
        mov     [r12 + rbx + 1], cl
        and     eax, 0x3F
        or      eax, 0x80
        mov     [r12 + rbx + 2], al
        add     ebx, 3
.check:
        cmp     ebx, 1000
        jb      .char
        call    .write
        jmp     .char
.flush:
        call    .write
        xor     eax, eax
        MSABI_LEAVE
.write:                                         ; vide le tampon (sous-routine locale)
        push    rsi                             ; adresse de retour + rsi : pile réalignée
        xor     edi, edi
        call    _fflush                         ; d'abord ce que printf a gardé en tampon
        mov     edi, 1
        mov     rdx, rbx
        mov     rsi, r12
        call    _write
        pop     rsi
        xor     ebx, ebx
        ret

; EFI_STATUS QueryMode(This, Mode, *Colonnes, *Lignes) : 80 × 25
conout_query_mode:
        mov     qword [r8], 80
        mov     qword [r9], 25
        xor     eax, eax
        ret

; EFI_STATUS ReadKeyStroke(This, EFI_INPUT_KEY *Key)
conin_read_key_stroke:
        MSABI_ENTER
        mov     rbx, rdx
        call    host_pump
        mov     eax, [key_head]
        cmp     eax, [key_tail]
        je      .empty
        lea     rcx, [key_ring]
        mov     edx, [rcx + rax*4]
        mov     [rbx], edx
        inc     eax
        and     eax, KEY_RING - 1
        mov     [key_head], eax
        xor     eax, eax
        MSABI_LEAVE
.empty:
        mov     rax, EFI_NOT_READY
        MSABI_LEAVE

; EFI_STATUS Stall(UINTN Microsecondes) : simple attente, d'une durée exacte comme sur une vraie machine
; (le jeu s'en sert pour étalonner son horloge). La fenêtre est traitée par ReadKeyStroke, que le jeu
; appelle à chaque image.
bs_stall:
        MSABI_ENTER
        mov     rdi, rcx
        call    _usleep
        xor     eax, eax
        MSABI_LEAVE

; --- Plusieurs cœurs (EFI_MP_SERVICES_PROTOCOL) ----------------------------------------------

; rax = host_cores() (System V) : cœurs annoncés : UEFI_HOST_CORES s'il est donné (pour comparer), sinon
; les processeurs logiques de la machine ; entre 1 et HOST_MAX_CORES.
host_cores:
        sub     rsp, 8
        lea     rdi, [env_cores]
        call    _getenv
        test    rax, rax
        jz      .machine
        mov     rdi, rax
        call    _atoi
        movsxd  rax, eax
        jmp     .bounds
.machine:
        mov     edi, SC_NPROCESSORS_ONLN
        call    _sysconf
.bounds:
        cmp     rax, 1
        jge     .some
        mov     eax, 1
.some:
        cmp     rax, HOST_MAX_CORES
        jle     .done
        mov     eax, HOST_MAX_CORES
.done:
        add     rsp, 8
        ret

; EFI_STATUS GetNumberOfProcessors(This, UINTN *Total, UINTN *Actifs) : voir host_cores (cœur principal compris).
mp_get_number:
        MSABI_ENTER
        mov     rbx, rdx
        mov     r12, r8
        call    host_cores
        mov     [rbx], rax
        mov     [r12], rax
        xor     eax, eax
        MSABI_LEAVE

; EFI_STATUS StartupAllAPs(This, Procédure, SingleThread, WaitEvent, Durée, Argument, Échecs) : un fil
; d'exécution par cœur secondaire, qui appelle Procédure(Argument) (convention Microsoft). Seul le mode
; non bloquant (WaitEvent fourni) est imité ; l'événement n'est pas suivi (CheckEvent répond toujours oui).
mp_startup_all_aps:
        MSABI_ENTER
        mov     [ap_proc], rdx
        mov     rax, [rbp + 56]
        mov     [ap_arg], rax
        call    host_cores
        lea     rbx, [rax - 1]                  ; cœurs secondaires
        test    rbx, rbx
        jle     .done
.thread:
        lea     rdi, [ap_thread_id]
        xor     esi, esi
        lea     rdx, [ap_thread]
        xor     ecx, ecx
        call    _pthread_create
        dec     rbx
        jnz     .thread
.done:
        xor     eax, eax
        MSABI_LEAVE

; void *ap_thread(void *) (System V) : appelle la procédure du jeu (Microsoft x64 : rcx, espace fantôme).
ap_thread:
        push    rbp
        mov     rbp, rsp
        sub     rsp, 32
        mov     rcx, [ap_arg]
        call    [ap_proc]
        xor     eax, eax
        leave
        ret

mp_unsupported:
        mov     rax, EFI_UNSUPPORTED
        ret

; EFI_STATUS CreateEvent(Type, Tpl, Notification, Contexte, EFI_EVENT *Événement) : un événement factice.
bs_create_event:
        mov     rax, [rsp + 40]
        lea     rcx, [fake_event]
        mov     [rax], rcx
        xor     eax, eax
        ret

; GUID_IS guid : ZF = 1 si le GUID pointé par rcx est celui-là (utilise rax).
%macro GUID_IS 1
        mov     rax, [rcx]
        cmp     rax, [%1]
        jne     %%done
        mov     rax, [rcx + 8]
        cmp     rax, [%1 + 8]
%%done:
%endmacro

; EFI_STATUS LocateProtocol(EFI_GUID *Protocole, VOID *Registration, VOID **Interface)
bs_locate_protocol:
        lea     rdx, [fake_gop]
        GUID_IS gop_guid
        je      .found
        lea     rdx, [fake_mp]
        GUID_IS mp_guid
        je      .found
        lea     rdx, [fake_pointer]
        GUID_IS pointer_guid
        je      .found
        mov     rax, EFI_NOT_FOUND
        ret
.found:
        mov     [r8], rdx
        xor     eax, eax
        ret

; EFI_STATUS HandleProtocol(Handle, EFI_GUID *Protocole, VOID **Interface) : image chargée et volume
bs_handle_protocol:
        mov     rcx, rdx
        lea     rdx, [fake_loaded_image]
        GUID_IS loaded_image_guid
        je      .found
        lea     rdx, [fake_sfs]
        GUID_IS simple_fs_guid
        je      .found
        lea     rdx, [fake_pointer]
        GUID_IS pointer_guid
        je      .found
        mov     rax, EFI_UNSUPPORTED
        ret
.found:
        mov     [r8], rdx
        xor     eax, eax
        ret

; EFI_STATUS LocateHandleBuffer(SearchType, EFI_GUID *Protocole, SearchKey, UINTN *Nombre, HANDLE **Tampon)
; Seule la souris est imitée : une poignée. Le tampon est libéré par FreePool (free).
bs_locate_handle_buffer:
        MSABI_ENTER
        mov     rcx, rdx
        GUID_IS pointer_guid
        jne     .not_found
        mov     rbx, r9                         ; *Nombre
        mov     r12, [rbp + 48]                 ; **Tampon
        mov     edi, 8
        call    _malloc
        test    rax, rax
        jz      .not_found
        lea     rcx, [fake_pointer_handle]
        mov     [rax], rcx
        mov     [r12], rax
        mov     qword [rbx], 1
        xor     eax, eax
        MSABI_LEAVE
.not_found:
        mov     rax, EFI_NOT_FOUND
        MSABI_LEAVE

; EFI_STATUS GetState(This, EFI_SIMPLE_POINTER_STATE *State) : déplacement accumulé (en points de la
; fenêtre, la résolution annoncée en tient compte) et boutons.
pointer_get_state:
        movsd   xmm0, [mouse_dx]
        cvttsd2si eax, xmm0                     ; partie entière ; le reste attend l'appel suivant
        mov     [rdx + PSTATE_DX], eax
        cvtsi2sd xmm1, eax
        subsd   xmm0, xmm1
        movsd   [mouse_dx], xmm0
        movsd   xmm0, [mouse_dy]
        cvttsd2si eax, xmm0
        mov     [rdx + PSTATE_DY], eax
        cvtsi2sd xmm1, eax
        subsd   xmm0, xmm1
        movsd   [mouse_dy], xmm0
        mov     dword [rdx + PSTATE_DZ], 0
        movzx   eax, byte [mouse_buttons]
        mov     ecx, eax
        and     eax, 1
        mov     [rdx + PSTATE_LEFT], al
        shr     ecx, 1
        mov     [rdx + PSTATE_RIGHT], cl
        xor     eax, eax
        ret

; EFI_STATUS OpenVolume(This, EFI_FILE_PROTOCOL **Root)
sfs_open_volume:
        lea     rax, [fake_root]
        mov     [rdx], rax
        xor     eax, eax
        ret

; EFI_STATUS Open(This, **NewHandle, CHAR16 *FileName, UINT64 OpenMode, UINT64 Attributes)
; Chemins pris depuis la racine du volume (build/esp), quel que soit le dossier This.
file_open:
        MSABI_ENTER
        mov     rbx, rdx                        ; **NewHandle
        mov     r12, r9                         ; mode
        mov     rax, [rbp + 48]
        mov     [open_attributes], rax
        ; chemin Unix : ESP_ROOT + nom, « \ » → « / »
        lea     rdi, [open_path]
        lea     rsi, [esp_root]
.prefix:
        mov     al, [rsi]
        test    al, al
        jz      .name
        mov     [rdi], al
        inc     rsi
        inc     rdi
        jmp     .prefix
.name:
        cmp     word [r8], '\'
        je      .copy
        mov     byte [rdi], '/'
        inc     rdi
.copy:
        movzx   eax, word [r8]
        add     r8, 2
        cmp     eax, '\'
        jne     .char
        mov     eax, '/'
.char:
        mov     [rdi], al
        inc     rdi
        test    eax, eax
        jnz     .copy

        test    qword [open_attributes], FILE_DIRECTORY
        jz      .file
        mov     rax, FILE_MODE_CREATE
        test    r12, rax
        jz      .open_dir
        lea     rdi, [open_path]
        mov     esi, 0o755
        call    _mkdir                          ; déjà là : sans importance
.open_dir:
        lea     rdi, [open_path]
        mov     esi, O_RDONLY
        jmp     .open
.file:
        mov     esi, O_RDONLY
        test    r12, FILE_MODE_WRITE
        jz      .create
        mov     esi, O_RDWR
.create:
        mov     rax, FILE_MODE_CREATE
        test    r12, rax
        jz      .flags
        or      esi, O_CREAT
.flags:
        lea     rdi, [open_path]
.open:
        mov     edx, 0o644
        xor     eax, eax
        call    _open
        test    eax, eax
        js      .not_found
        mov     r12d, eax                       ; descripteur
        mov     edi, FILE_OBJ_SIZE
        call    _malloc
        test    rax, rax
        jz      .no_memory
        mov     rdi, rax
        lea     rsi, [file_template]
        mov     ecx, FILE_PROTOCOL_SIZE / 8
        rep     movsq
        mov     [rax + FILE_OBJ_FD], r12
        lea     rdi, [rax + FILE_OBJ_PATH]
        lea     rsi, [open_path]
        mov     ecx, 512 / 8
        rep     movsq
        mov     [rbx], rax
        xor     eax, eax
        MSABI_LEAVE
.not_found:
        mov     rax, EFI_NOT_FOUND
        MSABI_LEAVE
.no_memory:
        mov     edi, r12d
        call    _close
        mov     rax, EFI_OUT_OF_RESOURCES
        MSABI_LEAVE

; EFI_STATUS Close(This)
file_close:
        MSABI_ENTER
        lea     rax, [fake_root]
        cmp     rcx, rax
        je      .done
        mov     rbx, rcx
        mov     rdi, [rbx + FILE_OBJ_FD]
        call    _close
        mov     rdi, rbx
        call    _free
.done:
        xor     eax, eax
        MSABI_LEAVE

; EFI_STATUS Delete(This) : supprime le fichier et ferme la poignée
file_delete:
        MSABI_ENTER
        mov     rbx, rcx
        lea     rdi, [rbx + FILE_OBJ_PATH]
        call    _unlink
        mov     rdi, [rbx + FILE_OBJ_FD]
        call    _close
        mov     rdi, rbx
        call    _free
        xor     eax, eax
        MSABI_LEAVE

; EFI_STATUS Read(This, UINTN *Size, VOID *Buffer) et Write(This, UINTN *Size, VOID *Buffer)
file_read:
        MSABI_ENTER
        mov     rbx, rdx
        mov     rdi, [rcx + FILE_OBJ_FD]
        mov     rsi, r8
        mov     rdx, [rbx]
        call    _read
        jmp     file_rw_result
file_write:
        MSABI_ENTER
        mov     rbx, rdx
        mov     rdi, [rcx + FILE_OBJ_FD]
        mov     rsi, r8
        mov     rdx, [rbx]
        call    _write
file_rw_result:                                 ; rax = octets lus/écrits ou −1, rbx = *Size
        test    rax, rax
        js      .error
        mov     [rbx], rax
        xor     eax, eax
        MSABI_LEAVE
.error:
        mov     rax, EFI_DEVICE_ERROR
        MSABI_LEAVE

; EFI_STATUS AllocatePages(Type, MemoryType, Pages, EFI_PHYSICAL_ADDRESS *Adresse)
bs_allocate_pages:
        MSABI_ENTER
        cmp     ecx, 2                          ; AllocateAddress : adresse imposée, non imité
        je      .unsupported
        mov     rbx, r9
        mov     rsi, r8
        shl     rsi, 12                         ; pages de 4 Kio
        xor     edi, edi
        mov     edx, 3                          ; lecture + écriture
        mov     ecx, 0x1002
        mov     r8d, -1
        xor     r9d, r9d
        call    _mmap
        cmp     rax, -1
        je      .no_memory
        mov     [rbx], rax
        xor     eax, eax
        MSABI_LEAVE
.no_memory:
        mov     rax, EFI_OUT_OF_RESOURCES
        MSABI_LEAVE
.unsupported:
        mov     rax, EFI_UNSUPPORTED
        MSABI_LEAVE

; EFI_STATUS FreePages(Adresse, Pages)
bs_free_pages:
        MSABI_ENTER
        mov     rdi, rcx
        mov     rsi, rdx
        shl     rsi, 12
        call    _munmap
        xor     eax, eax
        MSABI_LEAVE

; EFI_STATUS AllocatePool(PoolType, Taille, VOID **Tampon)
bs_allocate_pool:
        MSABI_ENTER
        mov     rbx, r8
        mov     rdi, rdx
        call    _malloc
        test    rax, rax
        jz      .no_memory
        mov     [rbx], rax
        xor     eax, eax
        MSABI_LEAVE
.no_memory:
        mov     rax, EFI_OUT_OF_RESOURCES
        MSABI_LEAVE

; EFI_STATUS FreePool(VOID *Tampon)
bs_free_pool:
        MSABI_ENTER
        mov     rdi, rcx
        call    _free
        xor     eax, eax
        MSABI_LEAVE

; VOID ResetSystem(Type, Statut, Taille, Données) : la machine s'éteint.
rs_reset_system:
        MSABI_ENTER
        mov     esi, ecx
        lea     rdi, [fmt_reset]
        xor     eax, eax
        call    _printf
        xor     edi, edi
        call    _exit

; EFI_STATUS QueryMode(This, ModeNumber, UINTN *SizeOfInfo, INFO **Info) — un seul mode
gop_query_mode:
        test    edx, edx
        jnz     .invalid
        mov     qword [r8], GOPINFO_STRUCT_SIZE
        lea     rax, [gop_info]
        mov     [r9], rax
        xor     eax, eax
        ret
.invalid:
        mov     rax, EFI_INVALID_PARAMETER
        ret

; EFI_STATUS SetMode(This, ModeNumber)
gop_set_mode:
        test    edx, edx
        jnz     .invalid
        xor     eax, eax
        ret
.invalid:
        mov     rax, EFI_INVALID_PARAMETER
        ret

; --- Services non imités : affichent lesquels et renvoient EFI_UNSUPPORTED -------------------
%macro UNSUPPORTED_STUBS 2                      ; préfixe, nombre
%assign i 0
%rep %2
%1_stub_ %+ i:
        mov     eax, 24 + i*8
        lea     r10, [name_%1]
        jmp     unsupported_common
%assign i i+1
%endrep
%endmacro

        UNSUPPORTED_STUBS bs, (BS_SIZE - 24) / 8
        UNSUPPORTED_STUBS rs, (RS_SIZE - 24) / 8
        UNSUPPORTED_STUBS gop, 4
        UNSUPPORTED_STUBS file, FILE_PROTOCOL_SIZE / 8

unsupported_common:                             ; eax = décalage dans la table, r10 = nom de la table
        MSABI_ENTER
        lea     rdi, [fmt_unsupported]
        mov     rsi, r10
        mov     edx, eax
        xor     eax, eax
        call    _printf
        mov     rax, EFI_UNSUPPORTED
        MSABI_LEAVE

; ============================================================================================
section .data align=16
        align   8

default_path:           db "build/BOOTX64.EFI", 0
mode_rb:                db "rb", 0
window_title:           db "VoxelAsm — banc d'essai UEFI", 0
fmt_start:              db "Banc d'essai UEFI : démarrage de %s", 10, 0
fmt_loaded:             db "Image PE32+ chargée : %u octets en mémoire, point d'entrée +0x%x, à l'adresse 0x%llx", 10, 0
fmt_status:             db "BOOTX64.EFI a rendu le statut 0x%llx", 10, 0
fmt_fatal:              db "Banc d'essai : erreur : %s", 10, 0
fmt_reset:              db "ResetSystem (type %u) : la machine s'éteint.", 10, 0
fmt_unsupported:        db "Banc d'essai : service %s non imité (décalage %u)", 10, 0
msg_closed:             db "Fenêtre fermée : la machine s'éteint.", 10, 0
msg_err_open:           db "impossible d'ouvrir l'image EFI", 0
msg_err_format:         db "image EFI invalide (en-tête PE32+ x86-64 attendu)", 0
msg_err_memory:         db "mémoire insuffisante", 0
msg_err_reloc:          db "type de relocation non géré", 0
msg_err_window:         db "impossible de créer la fenêtre", 0
name_bs:                db "BootServices", 0
name_rs:                db "RuntimeServices", 0
name_gop:               db "GOP", 0
name_file:              db "EFI_FILE_PROTOCOL", 0
esp_root:               db ESP_ROOT, 0

        align   8
window_rect:            dq 0.0, 0.0, 1280.0, 720.0

; --- Objective-C ----------------------------------------------------------------------------
cn_NSApplication:       db "NSApplication", 0
cn_NSWindow:            db "NSWindow", 0
cn_NSString:            db "NSString", 0
cn_NSDate:              db "NSDate", 0
cn_CALayer:             db "CALayer", 0
cn_CATransaction:       db "CATransaction", 0

sn_sharedApplication:   db "sharedApplication", 0
sn_setActivationPolicy: db "setActivationPolicy:", 0
sn_alloc:               db "alloc", 0
sn_initWindow:          db "initWithContentRect:styleMask:backing:defer:", 0
sn_setReleasedWhenClosed: db "setReleasedWhenClosed:", 0
sn_stringWithUTF8String: db "stringWithUTF8String:", 0
sn_setTitle:            db "setTitle:", 0
sn_center:              db "center", 0
sn_layer:               db "layer", 0
sn_retain:              db "retain", 0
sn_setMagnificationFilter: db "setMagnificationFilter:", 0
sn_contentView:         db "contentView", 0
sn_setLayer:            db "setLayer:", 0
sn_setWantsLayer:       db "setWantsLayer:", 0
sn_makeKeyAndOrderFront: db "makeKeyAndOrderFront:", 0
sn_finishLaunching:     db "finishLaunching", 0
sn_activate:            db "activateIgnoringOtherApps:", 0
sn_distantPast:         db "distantPast", 0
sn_nextEvent:           db "nextEventMatchingMask:untilDate:inMode:dequeue:", 0
sn_type:                db "type", 0
sn_keyCode:             db "keyCode", 0
sn_characters:          db "characters", 0
sn_length:              db "length", 0
sn_characterAtIndex:    db "characterAtIndex:", 0
sn_sendEvent:           db "sendEvent:", 0
sn_updateWindows:       db "updateWindows", 0
sn_isVisible:           db "isVisible", 0
sn_begin:               db "begin", 0
sn_commit:              db "commit", 0
sn_setDisableActions:   db "setDisableActions:", 0
sn_setContents:         db "setContents:", 0
sn_setAcceptsMouseMovedEvents: db "setAcceptsMouseMovedEvents:", 0
sn_deltaX:              db "deltaX", 0
sn_deltaY:              db "deltaY", 0

        align   8
        align   8
class_table:
        dq cn_NSApplication, cls_NSApplication
        dq cn_NSWindow, cls_NSWindow
        dq cn_NSString, cls_NSString
        dq cn_NSDate, cls_NSDate
        dq cn_CALayer, cls_CALayer
        dq cn_CATransaction, cls_CATransaction
        dq 0

sel_table:
        dq sn_sharedApplication, sel_sharedApplication
        dq sn_setActivationPolicy, sel_setActivationPolicy
        dq sn_alloc, sel_alloc
        dq sn_initWindow, sel_initWindow
        dq sn_setReleasedWhenClosed, sel_setReleasedWhenClosed
        dq sn_stringWithUTF8String, sel_stringWithUTF8String
        dq sn_setTitle, sel_setTitle
        dq sn_center, sel_center
        dq sn_layer, sel_layer
        dq sn_retain, sel_retain
        dq sn_setMagnificationFilter, sel_setMagnificationFilter
        dq sn_contentView, sel_contentView
        dq sn_setLayer, sel_setLayer
        dq sn_setWantsLayer, sel_setWantsLayer
        dq sn_makeKeyAndOrderFront, sel_makeKeyAndOrderFront
        dq sn_finishLaunching, sel_finishLaunching
        dq sn_activate, sel_activate
        dq sn_distantPast, sel_distantPast
        dq sn_nextEvent, sel_nextEvent
        dq sn_type, sel_type
        dq sn_keyCode, sel_keyCode
        dq sn_characters, sel_characters
        dq sn_length, sel_length
        dq sn_characterAtIndex, sel_characterAtIndex
        dq sn_sendEvent, sel_sendEvent
        dq sn_updateWindows, sel_updateWindows
        dq sn_isVisible, sel_isVisible
        dq sn_begin, sel_begin
        dq sn_commit, sel_commit
        dq sn_setDisableActions, sel_setDisableActions
        dq sn_setContents, sel_setContents
        dq sn_setAcceptsMouseMovedEvents, sel_setAcceptsMouseMovedEvents
        dq sn_deltaX, sel_deltaX
        dq sn_deltaY, sel_deltaY
        dq 0

; --- Fausses tables UEFI --------------------------------------------------------------------
fake_image_handle:      dq 0
gop_guid:               GUID GOP_GUID_VALUE
pointer_guid:           GUID POINTER_GUID_VALUE
loaded_image_guid:      GUID LOADED_IMAGE_GUID_VALUE
simple_fs_guid:         GUID SIMPLE_FS_GUID_VALUE
mp_guid:                GUID MP_SERVICES_GUID_VALUE
env_cores:              db "UEFI_HOST_CORES", 0

        align   8
system_table:
        dq 0x5453595320494249                   ; « IBI SYST »
        dd 0x00020046, ST_SIZE, 0, 0            ; révision 2.70, taille, CRC, réservé
        dq firmware_vendor                      ; 24 FirmwareVendor
        dd 1, 0                                 ; 32 FirmwareRevision
        dq 1                                    ; 40 ConsoleInHandle
        dq fake_conin                           ; 48 ConIn
        dq 2                                    ; 56 ConsoleOutHandle
        dq fake_conout                          ; 64 ConOut
        dq 2                                    ; 72 StandardErrorHandle
        dq fake_conout                          ; 80 StdErr
        dq fake_rs                              ; 88 RuntimeServices
        dq fake_bs                              ; 96 BootServices
        dq 0                                    ; 104 NumberOfTableEntries
        dq 0                                    ; 112 ConfigurationTable

firmware_vendor:        WSTR "VoxelAsm banc d'essai"

        align   8
fake_conout:
        dq svc_success                          ; Reset
        dq conout_output_string                 ; OutputString
        dq svc_success                          ; TestString
        dq conout_query_mode                    ; QueryMode
        dq svc_success                          ; SetMode
        dq svc_success                          ; SetAttribute
        dq svc_success                          ; ClearScreen
        dq svc_success                          ; SetCursorPosition
        dq svc_success                          ; EnableCursor
        dq conout_mode                          ; Mode
conout_mode:            dd 1, 0, 0, 0, 0, 0     ; MaxMode, Mode, Attribute, colonne, ligne, curseur

        align   8
fake_conin:
        dq svc_success                          ; Reset
        dq conin_read_key_stroke                ; ReadKeyStroke
        dq 0                                    ; WaitForKey (événement non imité)

        align   8
fake_bs:
        dq 0x56524553544f4f42                   ; « BOOTSERV »
        dd 0x00020046, BS_SIZE, 0, 0
%assign i 0
%rep (BS_SIZE - 24) / 8
  %assign off 24 + i*8
  %if off == BS_STALL
        dq bs_stall
  %elif off == BS_SET_WATCHDOG_TIMER
        dq svc_success
  %elif off == BS_LOCATE_PROTOCOL
        dq bs_locate_protocol
  %elif off == BS_CREATE_EVENT
        dq bs_create_event
  %elif off == BS_CHECK_EVENT
        dq svc_success
  %elif off == BS_CLOSE_EVENT
        dq svc_success
  %elif off == BS_HANDLE_PROTOCOL
        dq bs_handle_protocol
  %elif off == BS_LOCATE_HANDLE_BUFFER
        dq bs_locate_handle_buffer
  %elif off == BS_ALLOCATE_PAGES
        dq bs_allocate_pages
  %elif off == BS_FREE_PAGES
        dq bs_free_pages
  %elif off == BS_ALLOCATE_POOL
        dq bs_allocate_pool
  %elif off == BS_FREE_POOL
        dq bs_free_pool
  %else
        dq bs_stub_ %+ i
  %endif
  %assign i i+1
%endrep

        align   8
fake_rs:
        dq 0x56524553544e5552                   ; « RUNTSERV »
        dd 0x00020046, RS_SIZE, 0, 0
%assign i 0
%rep (RS_SIZE - 24) / 8
  %assign off 24 + i*8
  %if off == RS_RESET_SYSTEM
        dq rs_reset_system
  %else
        dq rs_stub_ %+ i
  %endif
  %assign i i+1
%endrep

        align   8
fake_gop:
        dq gop_query_mode
        dq gop_set_mode
        dq gop_stub_2                           ; Blt
        dq gop_mode
gop_mode:
        dd 1, 0                                 ; MaxMode, Mode
        dq gop_info                             ; Info
        dq GOPINFO_STRUCT_SIZE                  ; SizeOfInfo
        dq 0                                    ; FrameBufferBase   ← rempli
        dq 0                                    ; FrameBufferSize   ← rempli
gop_info:
        dd 0                                    ; Version
        dd FB_WIDTH, FB_HEIGHT
        dd PIXEL_BGRX
        dd 0, 0, 0, 0                           ; PixelInformation
        dd FB_WIDTH                             ; PixelsPerScanLine

        align   8
fake_mp:
        dq mp_get_number                        ; GetNumberOfProcessors
        dq mp_unsupported                       ; GetProcessorInfo
        dq mp_startup_all_aps                   ; StartupAllAPs
        dq mp_unsupported                       ; StartupThisAP
        dq mp_unsupported                       ; SwitchBSP
        dq mp_unsupported                       ; EnableDisableAP
        dq mp_unsupported                       ; WhoAmI
ap_proc:                dq 0
ap_arg:                 dq 0
ap_thread_id:           dq 0
fake_event:             dq 0

        align   8
fake_pointer:
        dq svc_success                          ; Reset
        dq pointer_get_state                    ; GetState
        dq 0                                    ; WaitForInput (événement non imité)
        dq pointer_mode
pointer_mode:
        dq 16, 16, 0                            ; 16 pas/mm : 1 point de fenêtre = ½ pixel de la vue
        db 1, 1                                 ; boutons gauche et droit

        align   8
fake_loaded_image:
        dd 0x1000, 0                            ; Revision
        dq 0                                    ; ParentHandle
        dq system_table                         ; SystemTable
        dq fake_device_handle                   ; DeviceHandle
        times 8 dq 0                            ; le reste n'est pas imité
fake_device_handle:     dq 0
fake_pointer_handle:    dq 0

        align   8
fake_sfs:
        dq 0x00010000                           ; Revision
        dq sfs_open_volume

; Objets fichier : table de fonctions EFI_FILE_PROTOCOL, puis descripteur et chemin Unix.
        align   8
file_template:
%assign i 0
%rep FILE_PROTOCOL_SIZE / 8
  %assign off i*8
  %if off == 0
        dq 0x00010000                           ; Revision
  %elif off == FILE_OPEN
        dq file_open
  %elif off == FILE_CLOSE
        dq file_close
  %elif off == FILE_DELETE
        dq file_delete
  %elif off == FILE_READ
        dq file_read
  %elif off == FILE_WRITE
        dq file_write
  %elif off == FILE_FLUSH
        dq svc_success
  %else
        dq file_stub_ %+ i
  %endif
  %assign i i+1
%endrep
fake_root:                                      ; racine du volume : même table, sans descripteur
%assign i 0
%rep FILE_PROTOCOL_SIZE / 8
  %assign off i*8
  %if off == 0
        dq 0x00010000
  %elif off == FILE_OPEN
        dq file_open
  %elif off == FILE_CLOSE
        dq file_close
  %else
        dq file_stub_ %+ i
  %endif
  %assign i i+1
%endrep
        dq -1                                   ; pas de descripteur

; --- État -----------------------------------------------------------------------------------
section .bss
        alignb  8
g_entry:                resq 1
g_image_base:           resq 1
g_section:              resq 1
g_section_count:        resd 1
                        resd 1
g_fb:                   resq 1
g_bitmap_ctx:           resq 1
g_app:                  resq 1
g_window:               resq 1
g_layer:                resq 1
g_pool:                 resq 1
g_last_present:         resq 1
key_head:               resd 1
key_tail:               resd 1
key_ring:               resd KEY_RING
        alignb  8
mouse_dx:               resq 1                  ; double : déplacement pas encore transmis
mouse_dy:               resq 1
mouse_buttons:          resb 1
        alignb  8
open_attributes:        resq 1
open_path:              resb 512

cls_NSApplication:      resq 1
cls_NSWindow:           resq 1
cls_NSString:           resq 1
cls_NSDate:             resq 1
cls_CALayer:            resq 1
cls_CATransaction:      resq 1

sel_sharedApplication:  resq 1
sel_setActivationPolicy: resq 1
sel_alloc:              resq 1
sel_initWindow:         resq 1
sel_setReleasedWhenClosed: resq 1
sel_stringWithUTF8String: resq 1
sel_setTitle:           resq 1
sel_center:             resq 1
sel_layer:              resq 1
sel_retain:             resq 1
sel_setMagnificationFilter: resq 1
sel_contentView:        resq 1
sel_setLayer:           resq 1
sel_setWantsLayer:      resq 1
sel_makeKeyAndOrderFront: resq 1
sel_finishLaunching:    resq 1
sel_activate:           resq 1
sel_distantPast:        resq 1
sel_nextEvent:          resq 1
sel_type:               resq 1
sel_keyCode:            resq 1
sel_characters:         resq 1
sel_length:             resq 1
sel_characterAtIndex:   resq 1
sel_sendEvent:          resq 1
sel_updateWindows:      resq 1
sel_isVisible:          resq 1
sel_begin:              resq 1
sel_commit:             resq 1
sel_setDisableActions:  resq 1
sel_setContents:        resq 1
sel_setAcceptsMouseMovedEvents: resq 1
sel_deltaX:             resq 1
sel_deltaY:             resq 1

utf8_buffer:            resb 1024
