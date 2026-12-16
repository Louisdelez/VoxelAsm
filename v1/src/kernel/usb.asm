; usb.asm — USB en mode système : contrôleurs xHCI, appareils, concentrateurs, claviers et souris (HID) ;
; les clés de stockage sont confiées à msc.asm.
;
;   usb_prepare()     (avant ExitBootServices) cherche les contrôleurs xHCI (PCI) et réserve leur mémoire
;   usb_init()        (après) reprend chaque contrôleur au firmware, le réinitialise, énumère les appareils branchés
;   usb_poll()        (à chaque image) lit les événements : rapports des claviers et souris, branchements
;   xhci_count (u32)  contrôleurs trouvés ; usb_mice (u8) souris USB en marche
;
; Sans interruptions : le jeu lit l'anneau d'événements de chaque contrôleur à chaque image (une lecture en
; mémoire quand il ne s'est rien passé). Chaque clavier ou souris a HID_QUEUE demandes de rapport en attente :
; le contrôleur range les rapports même quand une image tarde, et un appui bref n'est pas perdu. Les claviers et souris sont lus en protocole « boot » (rapports fixes
; de 8 et 3 octets, que tous gèrent). Les concentrateurs USB 2 sont pris en charge (ports alimentés, appareils
; derrière, traducteurs de transactions pour les appareils lents) ; un concentrateur USB 3 est laissé de côté :
; sa moitié USB 2, qui porte les claviers et souris, apparaît sur un port USB 2 et est prise normalement.
; Branchements et débranchements sur les ports du contrôleur sont suivis ; derrière un concentrateur, seuls
; les appareils déjà branchés au démarrage sont vus.
;
; Dans ce fichier, r15 désigne le contrôleur en cours (structure XC_…) et rbx l'appareil (UD_…).
; Registres du contrôleur : toujours lus et écrits par 4 octets (ou 2 × 4 pour ceux de 64 bits), comme l'exige
; la norme xHCI.
; Mémoire vue par les contrôleurs : DMA_PAGES pages sous 4 Gio, réservées avant de quitter le firmware.

%define XHCI_MAX        4
%define USB_DEVICES     24
%define USB_HIDS        16
%define DMA_PAGES       768             ; (disques compris : disk.asm)
%define HID_QUEUE       8               ; rapports demandés d'avance par fonction (un tampon de 512 octets chacun)
%define HID_SLOT        512
%define HID_KEYBOARD    1               ; (= protocole « boot » de l'interface)
%define HID_MOUSE       2

; Contrôleur
%define XC_PCI          0               ; u32 adresse PCI
%define XC_ID           4               ; u32 fabricant | modèle << 16
%define XC_BASE         8               ; registres de capacités
%define XC_OP           16              ; registres d'exploitation
%define XC_RT           24              ; registres d'exécution
%define XC_DB           32              ; sonnettes
%define XC_DCBAA        40              ; table des contextes d'appareils
%define XC_CMD          48              ; anneau de commandes (R_…)
%define XC_EVT          64              ; anneau d'événements (R_…)
%define XC_CMD_EVENT    80              ; dernier événement de fin de commande
%define XC_XFER_EVENT   96              ; dernier événement de transfert sur un point 0
%define XC_CHANGES      112             ; u64 ports à revoir (bit n : port n + 1)
%define XC_FAILED       120             ; u64 ports dont l'appareil n'a pas pu être pris
%define XC_PORTS        128             ; u32
%define XC_SLOTS        132             ; u32
%define XC_CSZ          136             ; u32 taille d'un contexte (32 ou 64 octets)
%define XC_CMD_DONE     140             ; u8
%define XC_XFER_DONE    141             ; u8
%define XC_OK           142             ; u8
%define XC_SIZE         144

; Anneau de TRB (une page : 255 TRB et un lien vers le début)
%define R_BASE          0
%define R_INDEX         8
%define R_CYCLE         12

; Appareil
%define UD_CTRL         0
%define UD_IN           8               ; contexte d'entrée (page)
%define UD_OUT          16              ; contexte de l'appareil (page)
%define UD_BUF          24              ; données des transferts de contrôle (page)
%define UD_EP0          32              ; anneau du point 0
%define UD_ROUTE        48              ; u32 chemin à travers les concentrateurs
%define UD_SLOT         52
%define UD_SPEED        53              ; 1 full, 2 low, 3 high, 4 super
%define UD_PORT         54              ; port du contrôleur
%define UD_DEPTH        55              ; concentrateurs traversés
%define UD_TT_SLOT      56              ; traducteur de transactions (concentrateur rapide) : son emplacement…
%define UD_TT_PORT      57              ; … et son port
%define UD_ACTIVE       58
%define UD_CLASS        59
%define UD_MPS0         60              ; u16
%define UD_SIZE         64

; Fonction HID (clavier ou souris)
%define H_DEV           0
%define H_RING          8
%define H_BUF           24
%define H_PREV          32              ; rapport précédent (clavier)
%define H_KIND          40
%define H_DCI           41              ; numéro du point dans le contexte
%define H_MPS           42              ; u16
%define H_ACTIVE        44              ; 0 libre, 1 en marche, 2 réservée
%define H_IFACE         45
%define H_EP            46
%define H_INTERVAL      47
%define H_SIZE          64

%define TRB_NORMAL      1
%define TRB_SETUP       2
%define TRB_DATA        3
%define TRB_STATUS      4
%define TRB_LINK        6
%define TRB_ENABLE_SLOT 9
%define TRB_DISABLE_SLOT 10
%define TRB_ADDRESS     11
%define TRB_CONFIGURE   12
%define TRB_EVALUATE    13
%define TRB_RESET_EP    14
%define TRB_SET_DEQUEUE 16
%define TRB_TRANSFER    32
%define TRB_COMMAND     33
%define TRB_PORT        34
%define CC_SUCCESS      1
%define CC_SHORT        13

%define PORTSC_KEEP     0x0E00C3E0      ; bits d'un PORTSC à réécrire tels quels (sans effacer ni désactiver)
%define PORTSC_CHANGES  0x00FE0000

; Paquet de requête d'un transfert de contrôle
%define SETUP(t, r, v, i, l) ((t) | ((r) << 8) | ((v) << 16) | ((i) << 32) | ((l) << 48))

%ifdef PART_CODE

usb_prepare:
        sub     rsp, 40
        call    pci_scan
        mov     eax, [xhci_count]
        or      eax, [disk_ctrl_count]
        jz      .return
        mov     ecx, DMA_PAGES
        mov     edx, 0xFFFFFFFF
        call    alloc_below
        test    rax, rax
        jnz     .pool
        mov     dword [xhci_count], 0
        mov     dword [disk_ctrl_count], 0
        jmp     .return
.pool:
        mov     [dma_next], rax
        add     rax, DMA_PAGES * 4096
        mov     [dma_end], rax
.return:
        add     rsp, 40
        ret

usb_init:
        push    r15
        push    rbx
        push    rsi
        sub     rsp, 32
        xor     ebx, ebx
.controller:
        cmp     ebx, [xhci_count]
        jae     .done
        imul    eax, ebx, XC_SIZE
        lea     r15, [xhci_ctrls]
        add     r15, rax
        mov     rcx, [r15 + XC_BASE]
        mov     edx, 0x10000
        mov     byte [xhci_step], 1
        call    map_uncached                    ; registres : sans cache
        test    eax, eax
        jz      .failed
        mov     ecx, [r15 + XC_PCI]             ; mémoire, maître du bus, sans interruptions INTx
        call    pci_enable
        call    xhci_route_intel
        call    xhci_start
        test    eax, eax
        jz      .failed
        mov     byte [r15 + XC_OK], 1
        lea     rcx, [msg_usb_controller]
        call    console_print
        mov     ecx, [r15 + XC_PORTS]
        call    console_print_u32
        lea     rcx, [msg_usb_ports]
        call    console_print
        mov     ecx, 100000                     ; (le temps que les appareils se signalent)
        call    platform_wait_us
        mov     esi, 1
.port:
        cmp     esi, [r15 + XC_PORTS]
        ja      .next
        mov     ecx, esi
        call    usb_root_port
        inc     esi
        jmp     .port
.failed:
        lea     rcx, [msg_usb_failed]
        call    console_print
        movzx   ecx, byte [xhci_step]
        call    console_print_u32
        lea     rcx, [msg_usb_end_paren]
        call    console_print
.next:
        inc     ebx
        jmp     .controller
.done:
        add     rsp, 32
        pop     rsi
        pop     rbx
        pop     r15
        ret

usb_poll:
        push    r15
        push    rbx
        sub     rsp, 40
        xor     ebx, ebx
.controller:
        cmp     ebx, [xhci_count]
        jae     .done
        imul    eax, ebx, XC_SIZE
        lea     r15, [xhci_ctrls]
        add     r15, rax
        cmp     byte [r15 + XC_OK], 0
        je      .next
        call    xhci_events
.change:                                        ; un port a changé : branchement, débranchement
        mov     rax, [r15 + XC_CHANGES]
        test    rax, rax
        jz      .next
        bsf     rcx, rax
        btr     qword [r15 + XC_CHANGES], rcx
        inc     ecx
        call    usb_root_port
        jmp     .change
.next:
        inc     ebx
        jmp     .controller
.done:
        add     rsp, 40
        pop     rbx
        pop     r15
        ret

; --- Mémoire et registres ---

; rax = dma_page() : page de la réserve (0 : épuisée) (feuille)
dma_page:
        mov     rax, [dma_next]
        cmp     rax, [dma_end]
        jae     .none
        add     qword [dma_next], 4096
        ret
.none:
        xor     eax, eax
        ret

; zero_page(rcx = page) (feuille : rax, rcx)
zero_page:
        push    rdi
        mov     rdi, rcx
        xor     eax, eax
        mov     ecx, 512
        rep     stosq
        pop     rdi
        ret

; eax = wait_reg(rcx = registre 32 bits, edx = masque, r8d = valeur attendue, r9d = délai en µs) : 1 si atteint
wait_reg:
        push    rbx
        push    rsi
        push    rdi
        push    r12
        push    r13
        sub     rsp, 32
        mov     rbx, rcx
        mov     esi, edx
        mov     edi, r8d
        mov     r12d, r9d
        call    time_now_us
        mov     r13, rax
.check:
        mov     eax, [rbx]
        and     eax, esi
        cmp     eax, edi
        je      .ok
        pause
        call    time_now_us
        sub     rax, r13
        cmp     rax, r12
        jb      .check
        mov     eax, [rbx]
        and     eax, esi
        cmp     eax, edi
        je      .ok
        xor     eax, eax
        jmp     .return
.ok:
        mov     eax, 1
.return:
        add     rsp, 32
        pop     r13
        pop     r12
        pop     rdi
        pop     rsi
        pop     rbx
        ret

; --- Anneaux ---

; ring_init(rcx = anneau, rdx = page) (feuille : rax)
ring_init:
        mov     [rcx + R_BASE], rdx
        mov     dword [rcx + R_INDEX], 0
        mov     dword [rcx + R_CYCLE], 1
        mov     [rdx + 255 * 16], rdx           ; lien vers le début, qui inverse le cycle
        mov     dword [rdx + 255 * 16 + 8], 0
        mov     dword [rdx + 255 * 16 + 12], (TRB_LINK << 10) | 2
        ret

; rax = ring_push(rcx = anneau, rdx = paramètre, r8d = état, r9d = contrôle sans le bit de cycle)
; (feuille : rax, r9, r10, r11)
ring_push:
        mov     r10, [rcx + R_BASE]
        mov     eax, [rcx + R_INDEX]
        shl     eax, 4
        add     rax, r10
        mov     [rax], rdx
        mov     [rax + 8], r8d
        mov     r11d, [rcx + R_CYCLE]
        or      r9d, r11d
        mov     [rax + 12], r9d                 ; (en dernier : le bit de cycle rend le TRB valide)
        inc     dword [rcx + R_INDEX]
        cmp     dword [rcx + R_INDEX], 255
        jb      .return
        mov     r9d, (TRB_LINK << 10) | 2       ; au lien : retour au début, cycle inversé
        or      r9d, r11d
        mov     [r10 + 255 * 16 + 12], r9d
        xor     dword [rcx + R_CYCLE], 1
        mov     dword [rcx + R_INDEX], 0
.return:
        ret

; doorbell(ecx = emplacement (0 : commandes), edx = cible) (feuille)
doorbell:
        sfence
        mov     rax, [r15 + XC_DB]
        mov     [rax + rcx*4], edx
        ret

; --- Contrôleur ---

; Contrôleurs Intel 7 et 8 (Panther Point, Lynx Point…) : les ports sont confiés à l'EHCI au démarrage ;
; on les passe tous au xHCI (comme le ferait un système qui ne connaît que lui).
xhci_route_intel:
        mov     eax, [r15 + XC_ID]
        cmp     ax, 0x8086
        jne     .return
        shr     eax, 16
        lea     rcx, [intel_switch_ids]
.id:
        movzx   edx, word [rcx]
        test    edx, edx
        jz      .return
        cmp     eax, edx
        je      .switch
        add     rcx, 2
        jmp     .id
.switch:
        mov     ecx, [r15 + XC_PCI]
        mov     edx, 0xDC                       ; ports USB 3 permis…
        call    pci_read
        mov     r8d, eax
        mov     ecx, [r15 + XC_PCI]
        mov     edx, 0xD8                       ; … tous activés
        call    pci_write
        mov     ecx, [r15 + XC_PCI]
        mov     edx, 0xD4                       ; ports USB 2 permis…
        call    pci_read
        mov     r8d, eax
        mov     ecx, [r15 + XC_PCI]
        mov     edx, 0xD0                       ; … tous au xHCI
        call    pci_write
.return:
        ret

; Le firmware (« USB legacy ») rend le contrôleur et cesse ses interruptions SMI.
xhci_handoff:
        push    rbx
        sub     rsp, 32
        mov     rcx, [r15 + XC_BASE]
        mov     eax, [rcx + 0x10]
        shr     eax, 16                         ; capacités étendues (en mots de 4 octets)
        jz      .return
        lea     rbx, [rcx + rax*4]
.capability:
        mov     eax, [rbx]
        cmp     al, 1                           ; USB Legacy Support
        jne     .next
        or      eax, 1 << 24                    ; le système le demande…
        mov     [rbx], eax
        mov     rcx, rbx
        mov     edx, 1 << 16                    ; … le firmware le rend
        xor     r8d, r8d
        mov     r9d, 1000000
        call    wait_reg
        test    eax, eax
        jnz     .smi
        and     dword [rbx], ~(1 << 16)         ; (firmware muet : on le prend)
.smi:
        mov     eax, [rbx + 4]
        and     eax, 0x000E1FEE                 ; SMI désactivées…
        or      eax, 0xE0000000                 ; … et leurs signalements effacés
        mov     [rbx + 4], eax
        jmp     .return
.next:
        movzx   ecx, ah
        test    ecx, ecx
        jz      .return
        lea     rbx, [rbx + rcx*4]
        jmp     .capability
.return:
        add     rsp, 32
        pop     rbx
        ret

; eax = xhci_start() : reprise, réinitialisation, structures, démarrage ; 1 = en marche
xhci_start:
        push    rbx
        push    rsi
        push    rdi
        push    r12
        sub     rsp, 40
        mov     rsi, [r15 + XC_BASE]
        mov     eax, [rsi]                      ; CAPLENGTH (registres : accès de 4 octets seulement)
        movzx   eax, al
        add     rax, rsi
        mov     [r15 + XC_OP], rax
        mov     rdi, rax
        mov     eax, [rsi + 0x18]
        and     eax, ~0x1F
        add     rax, rsi
        mov     [r15 + XC_RT], rax
        mov     eax, [rsi + 0x14]
        and     eax, ~3
        add     rax, rsi
        mov     [r15 + XC_DB], rax
        mov     eax, [rsi + 4]                  ; HCSPARAMS1
        mov     ecx, eax
        shr     ecx, 24
        cmp     ecx, 64
        jbe     .ports
        mov     ecx, 64
.ports:
        mov     [r15 + XC_PORTS], ecx
        and     eax, 0xFF
        cmp     eax, 32
        jbe     .slots
        mov     eax, 32
.slots:
        mov     [r15 + XC_SLOTS], eax
        mov     ecx, 32
        test    dword [rsi + 0x10], 4           ; contextes de 64 octets
        jz      .context
        mov     ecx, 64
.context:
        mov     [r15 + XC_CSZ], ecx
        call    xhci_handoff
        lea     rcx, [rdi + 4]                  ; prêt (CNR à 0)
        mov     edx, 0x800
        xor     r8d, r8d
        mov     r9d, 1000000
        call    wait_reg
        test    eax, eax
        mov     byte [xhci_step], 2
        jz      .fail
        and     dword [rdi], ~1                 ; arrêt…
        lea     rcx, [rdi + 4]
        mov     edx, 1
        mov     r8d, 1
        mov     r9d, 1000000
        call    wait_reg
        test    eax, eax
        mov     byte [xhci_step], 3
        jz      .fail
        mov     dword [rdi], 2                  ; … réinitialisation
        mov     ecx, 1000
        call    platform_wait_us
        mov     rcx, rdi
        mov     edx, 2
        xor     r8d, r8d
        mov     r9d, 1000000
        call    wait_reg
        test    eax, eax
        mov     byte [xhci_step], 4
        jz      .fail
        lea     rcx, [rdi + 4]
        mov     edx, 0x800
        xor     r8d, r8d
        mov     r9d, 1000000
        call    wait_reg
        test    eax, eax
        mov     byte [xhci_step], 5
        jz      .fail
        test    dword [rdi + 8], 1              ; pages de 4 Kio
        mov     byte [xhci_step], 6
        jz      .fail
        mov     eax, [r15 + XC_SLOTS]
        mov     [rdi + 0x38], eax               ; CONFIG : emplacements utilisés
        call    dma_page
        test    rax, rax
        mov     byte [xhci_step], 7
        jz      .fail
        mov     [r15 + XC_DCBAA], rax
        mov     rbx, rax
        mov     eax, [rsi + 8]                  ; HCSPARAMS2 : pages de travail du contrôleur
        mov     r12d, eax
        shr     r12d, 27
        shr     eax, 21
        and     eax, 31
        shl     eax, 5
        or      r12d, eax
        jz      .scratch_done
        cmp     r12d, 256
        mov     byte [xhci_step], 8
        ja      .fail
        call    dma_page
        test    rax, rax
        mov     byte [xhci_step], 9
        jz      .fail
        mov     [rbx], rax                      ; (DCBAA[0] : leur liste)
        mov     rsi, rax
.scratch:
        call    dma_page
        test    rax, rax
        mov     byte [xhci_step], 10
        jz      .fail
        mov     [rsi], rax
        add     rsi, 8
        dec     r12d
        jnz     .scratch
.scratch_done:
        mov     [rdi + 0x30], ebx               ; DCBAAP
        mov     rax, rbx
        shr     rax, 32
        mov     [rdi + 0x34], eax
        call    dma_page                        ; anneau de commandes
        test    rax, rax
        mov     byte [xhci_step], 11
        jz      .fail
        mov     rbx, rax
        lea     rcx, [r15 + XC_CMD]
        mov     rdx, rax
        call    ring_init
        lea     eax, [rbx + 1]                  ; CRCR, cycle 1
        mov     [rdi + 0x18], eax
        mov     rax, rbx
        shr     rax, 32
        mov     [rdi + 0x1C], eax
        call    dma_page                        ; anneau d'événements…
        test    rax, rax
        mov     byte [xhci_step], 12
        jz      .fail
        mov     rbx, rax
        mov     [r15 + XC_EVT + R_BASE], rax
        mov     dword [r15 + XC_EVT + R_INDEX], 0
        mov     dword [r15 + XC_EVT + R_CYCLE], 1
        call    dma_page                        ; … et sa table de segments (un segment de 256)
        test    rax, rax
        mov     byte [xhci_step], 13
        jz      .fail
        mov     r12, rax
        mov     [r12], rbx
        mov     dword [r12 + 8], 256
        mov     rdx, [r15 + XC_RT]              ; interrupteur 0
        mov     dword [rdx + 0x28], 1           ; ERSTSZ
        mov     [rdx + 0x38], ebx               ; ERDP
        mov     rax, rbx
        shr     rax, 32
        mov     [rdx + 0x3C], eax
        mov     [rdx + 0x30], r12d              ; ERSTBA (en dernier)
        mov     rax, r12
        shr     rax, 32
        mov     [rdx + 0x34], eax
        mov     dword [rdx + 0x20], 1           ; IMAN : sans interruptions
        mov     dword [rdi], 1                  ; marche
        lea     rcx, [rdi + 4]
        mov     edx, 1
        xor     r8d, r8d
        mov     r9d, 1000000
        call    wait_reg
        test    eax, eax
        mov     byte [xhci_step], 14
        jz      .fail
        mov     eax, 1
        jmp     .return
.fail:
        xor     eax, eax
.return:
        add     rsp, 40
        pop     r12
        pop     rdi
        pop     rsi
        pop     rbx
        ret

; eax, edx = xhci_command(rcx = paramètre, edx = état, r8d = contrôle) : code de fin (0 : sans réponse) et
; emplacement de l'appareil
xhci_command:
        push    rbx
        sub     rsp, 32
        mov     byte [r15 + XC_CMD_DONE], 0
        mov     r9d, r8d
        mov     r8d, edx
        mov     rdx, rcx
        lea     rcx, [r15 + XC_CMD]
        call    ring_push
        xor     ecx, ecx
        xor     edx, edx
        call    doorbell
        call    time_now_us
        mov     rbx, rax
.wait:
        call    xhci_events
        cmp     byte [r15 + XC_CMD_DONE], 0
        jne     .done
        call    time_now_us
        sub     rax, rbx
        cmp     rax, 1000000
        jb      .wait
        xor     eax, eax
        xor     edx, edx
        jmp     .return
.done:
        mov     eax, [r15 + XC_CMD_EVENT + 8]
        shr     eax, 24
        mov     edx, [r15 + XC_CMD_EVENT + 12]
        shr     edx, 24
.return:
        add     rsp, 32
        pop     rbx
        ret

; xhci_events() : traite les événements en attente du contrôleur r15.
xhci_events:
        push    rbx
        push    rsi
        push    rdi
        sub     rsp, 32
        xor     edi, edi                        ; 1 : au moins un événement lu
.next:
        mov     eax, [r15 + XC_EVT + R_INDEX]
        shl     eax, 4
        mov     rsi, [r15 + XC_EVT + R_BASE]
        add     rsi, rax
        mov     eax, [rsi + 12]
        mov     ecx, eax
        and     ecx, 1
        cmp     ecx, [r15 + XC_EVT + R_CYCLE]
        jne     .end
        mov     edi, 1
        shr     eax, 10
        and     eax, 63
        cmp     eax, TRB_COMMAND
        je      .command
        cmp     eax, TRB_TRANSFER
        je      .transfer
        cmp     eax, TRB_PORT
        je      .port
        jmp     .advance
.command:
        movdqu  xmm0, [rsi]
        movdqu  [r15 + XC_CMD_EVENT], xmm0
        mov     byte [r15 + XC_CMD_DONE], 1
        jmp     .advance
.port:
        mov     ecx, [rsi]
        shr     ecx, 24
        dec     ecx
        cmp     ecx, 64
        jae     .advance
        bts     qword [r15 + XC_CHANGES], rcx
        jmp     .advance
.transfer:
        mov     eax, [rsi + 12]
        shr     eax, 16
        and     eax, 31
        cmp     eax, 1                          ; point 0 : transfert de contrôle attendu
        jne     .hid
        movdqu  xmm0, [rsi]
        movdqu  [r15 + XC_XFER_EVENT], xmm0
        mov     byte [r15 + XC_XFER_DONE], 1
        jmp     .advance
.hid:
        mov     rcx, rsi
        call    msc_event                       ; clé USB (msc.asm) ?
        test    eax, eax
        jnz     .advance
        mov     rcx, rsi
        call    hid_transfer
.advance:
        mov     eax, [r15 + XC_EVT + R_INDEX]
        inc     eax
        cmp     eax, 256
        jb      .store
        xor     eax, eax
        xor     dword [r15 + XC_EVT + R_CYCLE], 1
.store:
        mov     [r15 + XC_EVT + R_INDEX], eax
        jmp     .next
.end:
        test    edi, edi
        jz      .return
        mov     rdx, [r15 + XC_RT]              ; ERDP : lus jusque-là (et EHB effacé)
        mov     rax, rsi
        or      rax, 8
        mov     [rdx + 0x38], eax
        shr     rax, 32
        mov     [rdx + 0x3C], eax
.return:
        add     rsp, 32
        pop     rdi
        pop     rsi
        pop     rbx
        ret

; --- Transferts de contrôle (point 0) ---

; eax = usb_control(rcx = paquet de requête) : code de fin (CC_SUCCESS : réussi) ; données dans UD_BUF
usb_control:
        push    rsi
        push    rdi
        push    r12
        sub     rsp, 32
        mov     r12, rcx
        mov     rax, rcx
        shr     rax, 48
        mov     esi, eax                        ; longueur des données
        mov     byte [r15 + XC_XFER_DONE], 0
        mov     r9d, (TRB_SETUP << 10) | (1 << 6)
        test    esi, esi
        jz      .setup
        or      r9d, 2 << 16                    ; données sortantes…
        test    r12b, 0x80
        jz      .setup
        or      r9d, 3 << 16                    ; … ou entrantes
.setup:
        lea     rcx, [rbx + UD_EP0]
        mov     rdx, r12
        mov     r8d, 8
        call    ring_push
        test    esi, esi
        jz      .status
        lea     rcx, [rbx + UD_EP0]
        mov     rdx, [rbx + UD_BUF]
        mov     r8d, esi
        mov     r9d, TRB_DATA << 10
        test    r12b, 0x80
        jz      .data
        or      r9d, 1 << 16
.data:
        call    ring_push
.status:
        mov     r9d, (TRB_STATUS << 10) | (1 << 5) | (1 << 16)
        test    esi, esi
        jz      .push
        test    r12b, 0x80
        jz      .push
        and     r9d, ~(1 << 16)                 ; (sens inverse des données)
.push:
        lea     rcx, [rbx + UD_EP0]
        xor     edx, edx
        xor     r8d, r8d
        call    ring_push
        movzx   ecx, byte [rbx + UD_SLOT]
        mov     edx, 1
        call    doorbell
        call    time_now_us
        mov     rdi, rax
.wait:
        call    xhci_events
        cmp     byte [r15 + XC_XFER_DONE], 0
        jne     .done
        call    time_now_us
        sub     rax, rdi
        cmp     rax, 1000000
        jb      .wait
        xor     eax, eax
        jmp     .return
.done:
        mov     eax, [r15 + XC_XFER_EVENT + 8]
        shr     eax, 24
        cmp     eax, CC_SHORT
        jne     .code
        mov     eax, CC_SUCCESS
.code:
        cmp     eax, CC_SUCCESS
        je      .return
        mov     esi, eax                        ; refusée (STALL…) : le point 0 est relancé
        mov     ecx, 1
        lea     rdx, [rbx + UD_EP0]
        call    ep_restart
        mov     eax, esi
.return:
        add     rsp, 32
        pop     r12
        pop     rdi
        pop     rsi
        ret

; ep_restart(ecx = point, rdx = son anneau) : point arrêté sur erreur remis en marche, à la suite de l'anneau.
ep_restart:
        push    rsi
        push    rdi
        sub     rsp, 40
        mov     esi, ecx
        mov     rdi, rdx
        xor     ecx, ecx
        xor     edx, edx
        movzx   r8d, byte [rbx + UD_SLOT]
        shl     r8d, 24
        mov     eax, esi
        shl     eax, 16
        or      r8d, eax
        or      r8d, TRB_RESET_EP << 10
        call    xhci_command
        mov     ecx, [rdi + R_INDEX]
        shl     ecx, 4
        add     rcx, [rdi + R_BASE]
        mov     eax, [rdi + R_CYCLE]
        or      rcx, rax
        xor     edx, edx
        movzx   r8d, byte [rbx + UD_SLOT]
        shl     r8d, 24
        mov     eax, esi
        shl     eax, 16
        or      r8d, eax
        or      r8d, TRB_SET_DEQUEUE << 10
        call    xhci_command
        add     rsp, 40
        pop     rdi
        pop     rsi
        ret

; --- Ports du contrôleur ---

; usb_root_port(ecx = port) : appareil branché et pas encore pris → réinitialisation du port, énumération ;
; débranché → ses appareils sont libérés.
usb_root_port:
        push    rbx
        push    rsi
        push    rdi
        sub     rsp, 32
        mov     esi, ecx
        lea     eax, [rcx - 1]
        shl     eax, 4
        mov     rdi, [r15 + XC_OP]
        lea     rdi, [rdi + rax + 0x400]        ; PORTSC
        mov     eax, [rdi]
        mov     ecx, eax
        and     ecx, PORTSC_KEEP
        and     eax, PORTSC_CHANGES
        or      ecx, eax
        mov     [rdi], ecx                      ; changements vus
        call    find_root_device
        test    dword [rdi], 1
        jz      .disconnected
        test    rbx, rbx
        jnz     .return                         ; déjà pris
        lea     eax, [rsi - 1]
        bt      qword [r15 + XC_FAILED], rax
        jc      .return
        mov     eax, [rdi]                      ; réinitialisation du port
        and     eax, PORTSC_KEEP
        or      eax, 0x10
        mov     [rdi], eax
        mov     rcx, rdi
        mov     edx, 1 << 21
        mov     r8d, 1 << 21
        mov     r9d, 500000
        call    wait_reg
        mov     eax, [rdi]
        mov     ebx, eax
        and     eax, PORTSC_KEEP
        or      eax, PORTSC_CHANGES
        mov     [rdi], eax
        test    ebx, 1
        jz      .return
        test    ebx, 2                          ; port activé
        jz      .failed
        mov     ecx, 10000
        call    platform_wait_us
        shr     ebx, 10
        and     ebx, 15                         ; vitesse
        mov     ecx, esi
        xor     edx, edx
        mov     r8d, ebx
        xor     r9d, r9d
        call    usb_attach
        test    rax, rax
        jnz     .return
.failed:
        lea     eax, [rsi - 1]
        bts     qword [r15 + XC_FAILED], rax
        jmp     .return
.disconnected:
        lea     eax, [rsi - 1]
        btr     qword [r15 + XC_FAILED], rax
        test    rbx, rbx
        jz      .return
        mov     ecx, esi
        call    usb_detach_port
.return:
        add     rsp, 32
        pop     rdi
        pop     rsi
        pop     rbx
        ret

; rbx = find_root_device(esi = port) : appareil branché directement sur ce port de r15 (0 : aucun) (feuille)
find_root_device:
        lea     rbx, [usb_devices]
        lea     rax, [usb_devices + USB_DEVICES * UD_SIZE]
.device:
        cmp     byte [rbx + UD_ACTIVE], 0
        je      .next
        cmp     [rbx + UD_CTRL], r15
        jne     .next
        cmp     [rbx + UD_PORT], sil
        jne     .next
        cmp     byte [rbx + UD_DEPTH], 0
        je      .return
.next:
        add     rbx, UD_SIZE
        cmp     rbx, rax
        jb      .device
        xor     ebx, ebx
.return:
        ret

; usb_detach_port(ecx = port) : libère les appareils de ce port (et ceux derrière ses concentrateurs).
usb_detach_port:
        push    rbx
        push    rsi
        push    rdi
        sub     rsp, 32
        mov     esi, ecx
        lea     rbx, [usb_devices]
.device:
        cmp     byte [rbx + UD_ACTIVE], 0
        je      .next
        cmp     [rbx + UD_CTRL], r15
        jne     .next
        cmp     [rbx + UD_PORT], sil
        jne     .next
        lea     rdi, [usb_hids]
.hid:
        cmp     byte [rdi + H_ACTIVE], 0
        je      .hid_next
        cmp     [rdi + H_DEV], rbx
        jne     .hid_next
        call    hid_stop
.hid_next:
        add     rdi, H_SIZE
        lea     rax, [usb_hids + USB_HIDS * H_SIZE]
        cmp     rdi, rax
        jb      .hid
        call    msc_detach
        call    dev_disable
        mov     byte [rbx + UD_ACTIVE], 0
.next:
        add     rbx, UD_SIZE
        lea     rax, [usb_devices + USB_DEVICES * UD_SIZE]
        cmp     rbx, rax
        jb      .device
        lea     rcx, [msg_usb_unplugged]
        mov     edx, esi
        call    usb_message
        add     rsp, 32
        pop     rdi
        pop     rsi
        pop     rbx
        ret

; --- Appareils ---

; rax = usb_attach(ecx = port du contrôleur, edx = chemin, r8d = vitesse,
;                  r9d = emplacement du traducteur | son port << 8 | profondeur << 16) : appareil (0 : échec)
usb_attach:
        push    rbx
        push    rsi
        push    rdi
        sub     rsp, 48
        mov     esi, ecx
        mov     edi, edx
        mov     [rsp + 32], r8d
        mov     [rsp + 36], r9d
        call    dev_alloc
        test    rbx, rbx
        jz      .none
        mov     [rbx + UD_PORT], sil
        mov     [rbx + UD_ROUTE], edi
        mov     eax, [rsp + 32]
        mov     [rbx + UD_SPEED], al
        mov     eax, [rsp + 36]
        mov     [rbx + UD_TT_SLOT], ax          ; (et UD_TT_PORT)
        shr     eax, 16
        mov     [rbx + UD_DEPTH], al
        mov     byte [rbx + UD_SLOT], 0
        call    dev_address
        test    eax, eax
        jz      .none
        mov     byte [rbx + UD_ACTIVE], 1       ; (même sans pilote : le port est occupé)
        call    dev_configure
        mov     rax, rbx
        jmp     .return
.none:
        xor     eax, eax
.return:
        add     rsp, 48
        pop     rdi
        pop     rsi
        pop     rbx
        ret

; rbx = dev_alloc() : entrée libre de la table des appareils, avec ses pages (0 : plus de place)
dev_alloc:
        sub     rsp, 40
        lea     rbx, [usb_devices]
.find:
        cmp     byte [rbx + UD_ACTIVE], 0
        je      .found
        add     rbx, UD_SIZE
        lea     rax, [usb_devices + USB_DEVICES * UD_SIZE]
        cmp     rbx, rax
        jb      .find
        jmp     .none
.found:
        cmp     qword [rbx + UD_EP0 + R_BASE], 0
        jne     .clear
        call    dma_page
        test    rax, rax
        jz      .none
        mov     [rbx + UD_IN], rax
        call    dma_page
        test    rax, rax
        jz      .none
        mov     [rbx + UD_OUT], rax
        call    dma_page
        test    rax, rax
        jz      .none
        mov     [rbx + UD_BUF], rax
        call    dma_page
        test    rax, rax
        jz      .none
        mov     [rbx + UD_EP0 + R_BASE], rax    ; (en dernier : marque l'entrée complète)
        jmp     .ready
.clear:                                         ; entrée déjà servie : pages remises à zéro
        mov     rcx, [rbx + UD_IN]
        call    zero_page
        mov     rcx, [rbx + UD_OUT]
        call    zero_page
        mov     rcx, [rbx + UD_EP0 + R_BASE]
        call    zero_page
.ready:
        mov     [rbx + UD_CTRL], r15
        jmp     .return
.none:
        xor     ebx, ebx
.return:
        add     rsp, 40
        ret

; dev_disable() : rend l'emplacement de l'appareil rbx au contrôleur.
dev_disable:
        sub     rsp, 40
        movzx   eax, byte [rbx + UD_SLOT]
        test    eax, eax
        jz      .return
        xor     ecx, ecx
        xor     edx, edx
        mov     r8d, eax
        shl     r8d, 24
        or      r8d, TRB_DISABLE_SLOT << 10
        call    xhci_command
        movzx   ecx, byte [rbx + UD_SLOT]
        mov     rax, [r15 + XC_DCBAA]
        mov     qword [rax + rcx*8], 0
        mov     byte [rbx + UD_SLOT], 0
.return:
        add     rsp, 40
        ret

; eax = dev_address() : emplacement, contextes, adresse, taille des paquets du point 0 ; 1 = réussi
dev_address:
        push    rsi
        push    rdi
        sub     rsp, 40
        xor     ecx, ecx
        xor     edx, edx
        mov     r8d, TRB_ENABLE_SLOT << 10
        call    xhci_command
        cmp     eax, CC_SUCCESS
        jne     .fail
        mov     [rbx + UD_SLOT], dl
        movzx   ecx, dl
        mov     rax, [r15 + XC_DCBAA]
        mov     rdx, [rbx + UD_OUT]
        mov     [rax + rcx*8], rdx
        lea     rcx, [rbx + UD_EP0]
        mov     rdx, [rbx + UD_EP0 + R_BASE]
        call    ring_init
        movzx   eax, byte [rbx + UD_SPEED]
        cmp     eax, 5
        jbe     .speed
        mov     eax, 4
.speed:
        lea     rcx, [speed_packet]
        movzx   esi, word [rcx + rax*2]         ; taille des paquets du point 0 selon la vitesse
        mov     [rbx + UD_MPS0], si
        mov     rdi, [rbx + UD_IN]
        mov     ecx, [r15 + XC_CSZ]
        mov     dword [rdi + 4], 3              ; contextes ajoutés : appareil, point 0
        movzx   eax, byte [rbx + UD_SPEED]      ; contexte de l'appareil
        shl     eax, 20
        or      eax, [rbx + UD_ROUTE]
        or      eax, 1 << 27
        mov     [rdi + rcx], eax
        movzx   eax, byte [rbx + UD_PORT]
        shl     eax, 16
        mov     [rdi + rcx + 4], eax
        movzx   eax, word [rbx + UD_TT_SLOT]
        mov     [rdi + rcx + 8], eax
        lea     rdx, [rdi + rcx*2]              ; contexte du point 0
        mov     eax, esi
        shl     eax, 16
        or      eax, (3 << 1) | (4 << 3)        ; 3 essais, contrôle
        mov     [rdx + 4], eax
        mov     rax, [rbx + UD_EP0 + R_BASE]
        or      rax, 1
        mov     [rdx + 8], rax
        mov     dword [rdx + 16], 8
        mov     rcx, rdi
        xor     edx, edx
        movzx   r8d, byte [rbx + UD_SLOT]
        shl     r8d, 24
        or      r8d, TRB_ADDRESS << 10
        call    xhci_command
        cmp     eax, CC_SUCCESS
        jne     .disable
        mov     ecx, 10000
        call    platform_wait_us
        mov     rcx, SETUP(0x80, 6, 0x0100, 0, 8) ; début du descripteur de l'appareil
        call    usb_control
        cmp     eax, CC_SUCCESS
        jne     .disable
        cmp     byte [rbx + UD_SPEED], 1        ; full speed : la taille annoncée peut différer
        jne     .ok
        mov     rax, [rbx + UD_BUF]
        movzx   eax, byte [rax + 7]
        cmp     eax, esi
        je      .ok
        cmp     eax, 8
        jb      .ok
        cmp     eax, 64
        ja      .ok
        mov     [rbx + UD_MPS0], ax
        mov     rdi, [rbx + UD_IN]
        mov     dword [rdi], 0
        mov     dword [rdi + 4], 2              ; contexte du point 0 réévalué
        mov     ecx, [r15 + XC_CSZ]
        lea     rdx, [rdi + rcx*2]
        mov     ecx, eax
        shl     ecx, 16
        mov     eax, [rdx + 4]
        and     eax, 0xFFFF
        or      eax, ecx
        mov     [rdx + 4], eax
        mov     rcx, rdi
        xor     edx, edx
        movzx   r8d, byte [rbx + UD_SLOT]
        shl     r8d, 24
        or      r8d, TRB_EVALUATE << 10
        call    xhci_command
.ok:
        mov     eax, 1
        jmp     .return
.disable:
        call    dev_disable
.fail:
        xor     eax, eax
.return:
        add     rsp, 40
        pop     rdi
        pop     rsi
        ret

; dev_configure() : descripteurs, configuration ; claviers et souris mis en marche, concentrateur parcouru.
dev_configure:
        push    rsi
        push    rdi
        push    r12
        push    r13
        push    r14
        sub     rsp, 32
        mov     dword [new_hid_count], 0
        mov     rcx, SETUP(0x80, 6, 0x0100, 0, 18)
        call    usb_control
        cmp     eax, CC_SUCCESS
        jne     .return
        mov     rax, [rbx + UD_BUF]
        mov     cl, [rax + 4]
        mov     [rbx + UD_CLASS], cl
        mov     rcx, SETUP(0x80, 6, 0x0200, 0, 9)
        call    usb_control
        cmp     eax, CC_SUCCESS
        jne     .return
        mov     rax, [rbx + UD_BUF]
        movzx   r12d, word [rax + 2]            ; longueur totale de la configuration
        cmp     r12d, 9
        jb      .return
        cmp     r12d, 2048
        jbe     .length
        mov     r12d, 2048
.length:
        mov     rcx, r12
        shl     rcx, 48
        mov     rax, SETUP(0x80, 6, 0x0200, 0, 0)
        or      rcx, rax
        call    usb_control
        cmp     eax, CC_SUCCESS
        jne     .return
        mov     rsi, [rbx + UD_BUF]
        movzx   r13d, byte [rsi + 5]            ; numéro de la configuration
        add     r12, rsi                        ; fin
        xor     r14d, r14d                      ; interface : classe | sous-classe << 8 | protocole << 16 | n° << 24
.walk:
        lea     rax, [rsi + 2]
        cmp     rax, r12
        ja      .walked
        movzx   ecx, byte [rsi]
        cmp     ecx, 2
        jb      .walked
        mov     al, [rsi + 1]
        cmp     al, 4
        je      .interface
        cmp     al, 5
        je      .endpoint
        jmp     .advance
.interface:
        xor     r14d, r14d
        cmp     byte [rsi + 3], 0               ; (réglages de remplacement : ignorés)
        jne     .advance
        movzx   eax, byte [rsi + 5]
        movzx   edx, byte [rsi + 6]
        shl     edx, 8
        or      eax, edx
        movzx   edx, byte [rsi + 7]
        shl     edx, 16
        or      eax, edx
        movzx   edx, byte [rsi + 2]
        shl     edx, 24
        or      eax, edx
        mov     r14d, eax
        jmp     .advance
.endpoint:
        mov     eax, r14d
        and     eax, 0xFFFFFF
        cmp     eax, 0x500608                   ; stockage de masse, SCSI, Bulk-Only
        je      .storage
        cmp     eax, 0x010103                   ; HID, boot, clavier
        je      .hid
        cmp     eax, 0x020103                   ; HID, boot, souris
        jne     .advance
.hid:
        test    byte [rsi + 2], 0x80            ; entrant…
        jz      .advance
        movzx   eax, byte [rsi + 3]
        and     eax, 3
        cmp     eax, 3                          ; … par interruption
        jne     .advance
        cmp     dword [new_hid_count], 2
        jae     .advance
        call    hid_alloc
        test    rdi, rdi
        jz      .advance
        mov     [rdi + H_DEV], rbx
        mov     al, [rsi + 2]
        mov     [rdi + H_EP], al
        movzx   eax, word [rsi + 4]
        and     eax, 0x7FF
        mov     [rdi + H_MPS], ax
        mov     al, [rsi + 6]
        mov     [rdi + H_INTERVAL], al
        mov     eax, r14d
        shr     eax, 16
        mov     [rdi + H_KIND], al
        shr     eax, 8
        mov     [rdi + H_IFACE], al
        movzx   eax, byte [rsi + 2]
        and     eax, 15
        lea     eax, [rax*2 + 1]
        mov     [rdi + H_DCI], al
        mov     ecx, [new_hid_count]
        lea     rax, [new_hids]
        mov     [rax + rcx*8], rdi
        inc     dword [new_hid_count]
        and     r14d, 0xFF000000                ; (un point par interface)
.advance:
        movzx   ecx, byte [rsi]
        add     rsi, rcx
        jmp     .walk
.storage:
        movzx   eax, byte [rsi + 3]
        and     eax, 3
        cmp     eax, 2                          ; point bulk
        jne     .advance
        mov     rax, [new_msc]
        test    rax, rax
        jnz     .storage_iface
        call    msc_alloc
        test    rax, rax
        jz      .advance
        mov     [new_msc], rax
        mov     [rax + MS_DEV], rbx
        mov     ecx, r14d
        shr     ecx, 24
        mov     [rax + MS_IFACE], cl
.storage_iface:
        mov     ecx, r14d                       ; (une seule interface de stockage par appareil)
        shr     ecx, 24
        cmp     [rax + MS_IFACE], cl
        jne     .advance
        movzx   ecx, byte [rsi + 2]
        movzx   edx, word [rsi + 4]
        and     edx, 0x7FF
        mov     r8d, ecx
        and     r8d, 15
        add     r8d, r8d                        ; DCI : 2 × numéro (+ 1 si entrant)
        test    cl, 0x80
        jnz     .storage_in
        cmp     byte [rax + MS_DCI_OUT], 0
        jne     .advance
        mov     [rax + MS_EP_OUT], cl
        mov     [rax + MS_MPS_OUT], dx
        mov     [rax + MS_DCI_OUT], r8b
        jmp     .advance
.storage_in:
        cmp     byte [rax + MS_DCI_IN], 0
        jne     .advance
        inc     r8d
        mov     [rax + MS_EP_IN], cl
        mov     [rax + MS_MPS_IN], dx
        mov     [rax + MS_DCI_IN], r8b
        jmp     .advance
.walked:
        mov     rcx, r13                        ; SET_CONFIGURATION
        shl     rcx, 16
        or      rcx, SETUP(0x00, 9, 0, 0, 0)
        call    usb_control
        cmp     eax, CC_SUCCESS
        jne     .return
        cmp     byte [rbx + UD_CLASS], 9
        jne     .functions
        call    hub_setup
        jmp     .return
.functions:
        mov     rcx, [new_msc]
        test    rcx, rcx
        jz      .hids
        cmp     byte [rcx + MS_DCI_IN], 0
        je      .hids
        cmp     byte [rcx + MS_DCI_OUT], 0
        je      .hids
        call    msc_start
        cmp     dword [new_hid_count], 0
        je      .return
.hids:
        cmp     dword [new_hid_count], 0
        je      .unsupported
        call    hid_start
        jmp     .return
.unsupported:
        lea     rcx, [msg_usb_other]
        movzx   edx, byte [rbx + UD_PORT]
        call    usb_message
.return:
        xor     ecx, ecx                        ; fonctions réservées mais pas mises en marche : rendues
.release:
        cmp     ecx, [new_hid_count]
        jae     .released
        lea     rax, [new_hids]
        mov     rax, [rax + rcx*8]
        cmp     byte [rax + H_ACTIVE], 2
        jne     .release_next
        mov     byte [rax + H_ACTIVE], 0
.release_next:
        inc     ecx
        jmp     .release
.released:
        mov     dword [new_hid_count], 0
        mov     rax, [new_msc]                  ; clé réservée mais pas mise en marche : rendue
        test    rax, rax
        jz      .msc_released
        cmp     byte [rax + MS_ACTIVE], 2
        jne     .msc_released
        mov     byte [rax + MS_ACTIVE], 0
.msc_released:
        mov     qword [new_msc], 0
        add     rsp, 32
        pop     r14
        pop     r13
        pop     r12
        pop     rdi
        pop     rsi
        ret

; usb_message(rcx = message, edx = port) : « message », numéro du port, fin de ligne
usb_message:
        push    rbx
        sub     rsp, 32
        mov     ebx, edx
        call    console_print
        mov     ecx, ebx
        call    console_print_u32
        lea     rcx, [msg_usb_end]
        call    console_print
        add     rsp, 32
        pop     rbx
        ret

; --- Concentrateurs (USB 2) ---

hub_setup:
        push    rsi
        push    rdi
        push    r12
        push    r13
        sub     rsp, 40
        cmp     byte [rbx + UD_SPEED], 4
        jae     .return                         ; USB 3 : sa moitié USB 2 suffit
        mov     rcx, SETUP(0xA0, 6, 0x2900, 0, 9)
        call    usb_control
        cmp     eax, CC_SUCCESS
        jne     .return
        mov     rax, [rbx + UD_BUF]
        movzx   r12d, byte [rax + 2]            ; ports
        test    r12d, r12d
        jz      .return
        cmp     r12d, 15
        jbe     .count
        mov     r12d, 15
.count:
        movzx   r13d, byte [rax + 5]            ; délai d'alimentation (2 ms)
        add     r13d, r13d
        mov     rdi, [rbx + UD_IN]              ; le contrôleur doit savoir que c'est un concentrateur
        mov     rcx, rdi
        call    zero_page
        mov     rsi, [rbx + UD_OUT]
        mov     ecx, [r15 + XC_CSZ]
        lea     r8, [rdi + rcx]
        xor     eax, eax
.copy:
        mov     edx, [rsi + rax]
        mov     [r8 + rax], edx
        add     eax, 4
        cmp     eax, ecx
        jb      .copy
        mov     dword [rdi + 4], 1
        or      dword [rdi + rcx], 1 << 26
        mov     eax, [rdi + rcx + 4]
        and     eax, 0x00FFFFFF
        mov     edx, r12d
        shl     edx, 24
        or      eax, edx
        mov     [rdi + rcx + 4], eax
        mov     rcx, rdi
        xor     edx, edx
        movzx   r8d, byte [rbx + UD_SLOT]
        shl     r8d, 24
        or      r8d, TRB_CONFIGURE << 10
        call    xhci_command
        lea     rcx, [msg_usb_hub]
        movzx   edx, byte [rbx + UD_PORT]
        call    usb_message
        mov     esi, 1
.power:                                         ; SET_FEATURE(PORT_POWER)
        mov     ecx, esi
        shl     rcx, 32
        or      rcx, SETUP(0x23, 3, 8, 0, 0)
        call    usb_control
        inc     esi
        cmp     esi, r12d
        jbe     .power
        lea     ecx, [r13 + 100]
        imul    ecx, ecx, 1000
        call    platform_wait_us
        mov     esi, 1
.port:
        mov     ecx, esi
        call    hub_port
        inc     esi
        cmp     esi, r12d
        jbe     .port
.return:
        add     rsp, 40
        pop     r13
        pop     r12
        pop     rdi
        pop     rsi
        ret

; eax = hub_status(esi = port) : état du port (mot bas) et changements (mot haut) ; 0 si refusé
hub_status:
        sub     rsp, 40
        mov     ecx, esi
        shl     rcx, 32
        mov     rax, SETUP(0xA3, 0, 0, 0, 4)
        or      rcx, rax
        call    usb_control
        cmp     eax, CC_SUCCESS
        jne     .none
        mov     rax, [rbx + UD_BUF]
        mov     eax, [rax]
        jmp     .return
.none:
        xor     eax, eax
.return:
        add     rsp, 40
        ret

; hub_feature(ecx = requête (1 : effacer, 3 : poser), edx = fonction, esi = port)
hub_feature:
        sub     rsp, 40
        mov     eax, esi
        shl     rax, 32
        shl     edx, 16
        or      rax, rdx
        shl     ecx, 8
        or      rax, rcx
        or      rax, 0x23
        mov     rcx, rax
        call    usb_control
        add     rsp, 40
        ret

; hub_port(ecx = port) : appareil branché sur ce port du concentrateur rbx → réinitialisé, énuméré.
hub_port:
        push    rsi
        push    rdi
        push    r12
        sub     rsp, 32
        mov     esi, ecx
        call    hub_status
        test    eax, 1
        jz      .return
        mov     ecx, 3
        mov     edx, 4                          ; PORT_RESET
        call    hub_feature
        mov     edi, 50
.wait:
        mov     ecx, 10000
        call    platform_wait_us
        call    hub_status
        test    eax, 1 << 20                    ; C_PORT_RESET
        jnz     .reset
        dec     edi
        jnz     .wait
        jmp     .return
.reset:
        mov     r12d, eax
        mov     ecx, 1
        mov     edx, 20                         ; C_PORT_RESET
        call    hub_feature
        mov     ecx, 1
        mov     edx, 16                         ; C_PORT_CONNECTION
        call    hub_feature
        test    r12d, 2                         ; activé
        jz      .return
        mov     ecx, 10000
        call    platform_wait_us
        mov     r8d, 1                          ; full speed…
        test    r12d, 0x200
        jz      .high
        mov     r8d, 2                          ; … low…
.high:
        test    r12d, 0x400
        jz      .route
        mov     r8d, 3                          ; … high
.route:
        movzx   ecx, byte [rbx + UD_DEPTH]
        cmp     ecx, 5
        jae     .return
        shl     ecx, 2
        mov     edx, esi
        shl     edx, cl
        or      edx, [rbx + UD_ROUTE]
        movzx   r9d, word [rbx + UD_TT_SLOT]    ; traducteur : celui du concentrateur…
        cmp     byte [rbx + UD_SPEED], 3
        jne     .depth
        cmp     r8d, 3
        jae     .depth
        movzx   r9d, byte [rbx + UD_SLOT]       ; … ou lui-même (rapide, appareil lent)
        mov     eax, esi
        shl     eax, 8
        or      r9d, eax
.depth:
        movzx   eax, byte [rbx + UD_DEPTH]
        inc     eax
        shl     eax, 16
        or      r9d, eax
        movzx   ecx, byte [rbx + UD_PORT]
        call    usb_attach
.return:
        add     rsp, 32
        pop     r12
        pop     rdi
        pop     rsi
        ret

; --- Claviers et souris (HID) ---

; rdi = hid_alloc() : fonction libre, réservée, son anneau à zéro (0 : plus de place)
hid_alloc:
        lea     rdi, [usb_hids]
.find:
        cmp     byte [rdi + H_ACTIVE], 0
        je      .found
        add     rdi, H_SIZE
        lea     rax, [usb_hids + USB_HIDS * H_SIZE]
        cmp     rdi, rax
        jb      .find
        jmp     .none
.found:
        cmp     qword [rdi + H_BUF], 0
        jne     .clear
        call    dma_page
        test    rax, rax
        jz      .none
        mov     [rdi + H_RING + R_BASE], rax
        call    dma_page
        test    rax, rax
        jz      .none
        mov     [rdi + H_BUF], rax
        jmp     .ready
.clear:
        mov     rcx, [rdi + H_RING + R_BASE]
        call    zero_page
.ready:
        mov     byte [rdi + H_ACTIVE], 2
        mov     qword [rdi + H_PREV], 0
        ret
.none:
        xor     edi, edi
        ret

; hid_start() : protocole « boot », points d'interruption, premiers transferts, pour new_hids de rbx.
hid_start:
        push    rsi
        push    rdi
        push    r12
        sub     rsp, 32
        xor     r12d, r12d
.requests:
        cmp     r12d, [new_hid_count]
        jae     .configure
        lea     rax, [new_hids]
        mov     rdi, [rax + r12*8]
        movzx   ecx, byte [rdi + H_IFACE]       ; SET_PROTOCOL(boot)
        shl     rcx, 32
        or      rcx, SETUP(0x21, 0x0B, 0, 0, 0)
        call    usb_control
        movzx   ecx, byte [rdi + H_IFACE]       ; SET_IDLE(0) : un rapport à chaque changement
        shl     rcx, 32
        or      rcx, SETUP(0x21, 0x0A, 0, 0, 0)
        call    usb_control
        inc     r12d
        jmp     .requests
.configure:
        mov     rdi, [rbx + UD_IN]
        mov     rcx, rdi
        call    zero_page
        mov     rsi, [rbx + UD_OUT]             ; contexte de l'appareil recopié
        mov     ecx, [r15 + XC_CSZ]
        lea     r8, [rdi + rcx]
        xor     eax, eax
.copy:
        mov     edx, [rsi + rax]
        mov     [r8 + rax], edx
        add     eax, 4
        cmp     eax, ecx
        jb      .copy
        mov     esi, 1                          ; contextes ajoutés
        mov     r12d, 1                         ; dernier point
        xor     r11d, r11d
.endpoint:
        cmp     r11d, [new_hid_count]
        jae     .command
        lea     rax, [new_hids]
        mov     r10, [rax + r11*8]
        movzx   edx, byte [r10 + H_DCI]
        bts     esi, edx
        cmp     edx, r12d
        jbe     .last
        mov     r12d, edx
.last:
        lea     rcx, [r10 + H_RING]
        mov     rdx, [r10 + H_RING + R_BASE]
        call    ring_init
        movzx   eax, byte [r10 + H_DCI]
        inc     eax
        imul    eax, [r15 + XC_CSZ]
        lea     r8, [rdi + rax]                 ; contexte du point
        call    hid_interval
        shl     eax, 16
        mov     [r8], eax
        movzx   eax, word [r10 + H_MPS]
        mov     ecx, eax
        shl     ecx, 16
        or      ecx, (3 << 1) | (7 << 3)        ; 3 essais, interruption entrante
        mov     [r8 + 4], ecx
        mov     rcx, [r10 + H_RING + R_BASE]
        or      rcx, 1
        mov     [r8 + 8], rcx
        mov     ecx, eax
        shl     ecx, 16
        or      ecx, eax
        mov     [r8 + 16], ecx
        inc     r11d
        jmp     .endpoint
.command:
        mov     [rdi + 4], esi
        mov     ecx, [r15 + XC_CSZ]
        mov     eax, [rdi + rcx]
        and     eax, 0x07FFFFFF
        mov     edx, r12d
        shl     edx, 27
        or      eax, edx
        mov     [rdi + rcx], eax
        mov     rcx, rdi
        xor     edx, edx
        movzx   r8d, byte [rbx + UD_SLOT]
        shl     r8d, 24
        or      r8d, TRB_CONFIGURE << 10
        call    xhci_command
        cmp     eax, CC_SUCCESS
        jne     .return
        xor     r12d, r12d
.start:
        cmp     r12d, [new_hid_count]
        jae     .return
        lea     rax, [new_hids]
        mov     rdi, [rax + r12*8]
        mov     byte [rdi + H_ACTIVE], 1
        xor     esi, esi
.queue:
        mov     rdx, rsi
        imul    rdx, rdx, HID_SLOT
        add     rdx, [rdi + H_BUF]
        call    hid_queue
        inc     esi
        cmp     esi, HID_QUEUE
        jb      .queue
        lea     rcx, [msg_usb_keyboard]
        cmp     byte [rdi + H_KIND], HID_MOUSE
        jne     .message
        inc     byte [usb_mice]
        lea     rcx, [msg_usb_mouse]
.message:
        movzx   edx, byte [rbx + UD_PORT]
        call    usb_message
        inc     r12d
        jmp     .start
.return:
        add     rsp, 32
        pop     r12
        pop     rdi
        pop     rsi
        ret

; eax = hid_interval() : intervalle du point de r10 (appareil rbx), en 2^n × 125 µs (feuille)
hid_interval:
        movzx   eax, byte [r10 + H_INTERVAL]
        test    eax, eax
        jnz     .speed
        mov     eax, 1
.speed:
        cmp     byte [rbx + UD_SPEED], 3
        jb      .frames
        dec     eax                             ; high/super speed : déjà en puissance de 2
        cmp     eax, 15
        jbe     .return
        mov     eax, 15
        ret
.frames:                                        ; full/low speed : en millisecondes
        shl     eax, 3
        bsr     eax, eax
        cmp     eax, 3
        jae     .max
        mov     eax, 3
.max:
        cmp     eax, 10
        jbe     .return
        mov     eax, 10
.return:
        ret

; hid_queue(rdi = fonction, rdx = tampon) : demande un rapport de plus
hid_queue:
        lea     rcx, [rdi + H_RING]
        movzx   r8d, word [rdi + H_MPS]
        cmp     r8d, HID_SLOT
        jbe     .length
        mov     r8d, HID_SLOT
.length:
        mov     r9d, (TRB_NORMAL << 10) | (1 << 5) | (1 << 2)
        call    ring_push
        mov     rax, [rdi + H_DEV]
        movzx   ecx, byte [rax + UD_SLOT]
        movzx   edx, byte [rdi + H_DCI]
        jmp     doorbell

; hid_transfer(rcx = événement) : rapport reçu d'un clavier ou d'une souris
hid_transfer:
        push    rdi
        push    rsi
        sub     rsp, 40
        mov     eax, [rcx + 12]
        mov     edx, eax
        shr     edx, 24                         ; emplacement
        shr     eax, 16
        and     eax, 31                         ; point
        mov     esi, [rcx + 8]
        mov     r8, [rcx]                       ; TRB terminé…
        mov     r8, [r8]                        ; … et son tampon
        mov     [rsp + 32], r8
        lea     rdi, [usb_hids]
.find:
        cmp     byte [rdi + H_ACTIVE], 1
        jne     .next
        mov     r9, [rdi + H_DEV]
        cmp     [r9 + UD_CTRL], r15
        jne     .next
        cmp     [r9 + UD_SLOT], dl
        jne     .next
        cmp     [rdi + H_DCI], al
        je      .found
.next:
        add     rdi, H_SIZE
        lea     r8, [usb_hids + USB_HIDS * H_SIZE]
        cmp     rdi, r8
        jb      .find
        jmp     .return
.found:
        shr     esi, 24
        cmp     esi, CC_SUCCESS
        je      .report
        cmp     esi, CC_SHORT
        je      .report
        call    hid_stop                        ; erreur (appareil débranché…) : arrêté
        jmp     .return
.report:
        mov     rcx, [rsp + 32]
        cmp     byte [rdi + H_KIND], HID_MOUSE
        je      .mouse
        call    hid_keyboard
        jmp     .queue
.mouse:
        call    hid_mouse
.queue:
        mov     rdx, [rsp + 32]                 ; même tampon, nouvelle demande
        call    hid_queue
.return:
        add     rsp, 40
        pop     rsi
        pop     rdi
        ret

; hid_keyboard(rdi = fonction, rcx = rapport) : compare le rapport au précédent → touches enfoncées et relâchées
hid_keyboard:
        push    rbx
        push    rsi
        push    r12
        push    r13
        sub     rsp, 40
        mov     rsi, rcx
        lea     r12, [rdi + H_PREV]
        cmp     byte [rsi + 2], 1               ; trop de touches à la fois : rapport ignoré
        je      .return
        xor     ebx, ebx
.modifier:                                      ; Ctrl, Maj, Alt, Windows (usages 0xE0 à 0xE7)
        movzx   eax, byte [rsi]
        movzx   edx, byte [r12]
        xor     eax, edx
        bt      eax, ebx
        jnc     .modifier_next
        movzx   edx, byte [rsi]
        bt      edx, ebx
        setc    dl
        movzx   edx, dl
        lea     ecx, [rbx + 0xE0]
        mov     r8d, 1
        call    kb_event
.modifier_next:
        inc     ebx
        cmp     ebx, 8
        jb      .modifier
        mov     ebx, 2
.old:                                           ; relâchées : dans l'ancien rapport, plus dans le nouveau
        movzx   ecx, byte [r12 + rbx]
        cmp     ecx, 4
        jb      .old_next
        mov     r13d, 2
.old_scan:
        cmp     [rsi + r13], cl
        je      .old_next
        inc     r13d
        cmp     r13d, 8
        jb      .old_scan
        xor     edx, edx
        mov     r8d, 1
        call    kb_event
.old_next:
        inc     ebx
        cmp     ebx, 8
        jb      .old
        mov     ebx, 2
.new:                                           ; enfoncées : dans le nouveau, pas dans l'ancien
        movzx   ecx, byte [rsi + rbx]
        cmp     ecx, 4
        jb      .new_next
        mov     r13d, 2
.new_scan:
        cmp     [r12 + r13], cl
        je      .new_next
        inc     r13d
        cmp     r13d, 8
        jb      .new_scan
        mov     edx, 1
        mov     r8d, 1
        call    kb_event
.new_next:
        inc     ebx
        cmp     ebx, 8
        jb      .new
        mov     rax, [rsi]
        mov     [r12], rax
.return:
        add     rsp, 40
        pop     r13
        pop     r12
        pop     rsi
        pop     rbx
        ret

; hid_mouse(rdi = fonction, rcx = rapport) : boutons, dx, dy (protocole « boot »)
hid_mouse:
        mov     rax, rcx
        movsx   ecx, byte [rax + 1]
        movsx   edx, byte [rax + 2]
        movzx   r8d, byte [rax]
        and     r8d, 3
        mov     r9d, 1
        jmp     mouse_event

; hid_stop(rdi = fonction) : touches et boutons relâchés, fonction rendue
hid_stop:
        sub     rsp, 40
        cmp     byte [rdi + H_ACTIVE], 1
        jne     .free
        cmp     byte [rdi + H_KIND], HID_MOUSE
        je      .mouse
        lea     rcx, [zero_report]
        call    hid_keyboard
        jmp     .free
.mouse:
        xor     ecx, ecx
        xor     edx, edx
        xor     r8d, r8d
        mov     r9d, 1
        call    mouse_event
        dec     byte [usb_mice]
.free:
        mov     byte [rdi + H_ACTIVE], 0
        add     rsp, 40
        ret

%endif

%ifdef PART_DATA
        align   8
dma_next:               dq 0
dma_end:                dq 0
new_hids:               dq 0, 0
zero_report:            dq 0                    ; rapport « aucune touche » (clavier débranché)
new_hid_count:          dd 0
xhci_count:             dd 0
usb_mice:               db 0
xhci_step:              db 0                    ; dernière étape tentée (message d'échec)
        align   8
xhci_ctrls:             times XHCI_MAX * XC_SIZE db 0
usb_devices:            times USB_DEVICES * UD_SIZE db 0
usb_hids:               times USB_HIDS * H_SIZE db 0
speed_packet:           dw 8, 64, 8, 64, 512, 512        ; taille des paquets du point 0, par vitesse
intel_switch_ids:       dw 0x1E31, 0x8C31, 0x9C31, 0x8CB1, 0x9CB1, 0
        align   2
msg_usb_controller:     WSTR `USB : controleur xHCI, `
msg_usb_ports:          WSTR ` ports.\r\n`
msg_usb_failed:         WSTR `USB : controleur xHCI muet, laisse de cote (etape `
msg_usb_end_paren:      WSTR `).\r\n`
msg_usb_keyboard:       WSTR `USB : clavier, port `
msg_usb_mouse:          WSTR `USB : souris, port `
msg_usb_hub:            WSTR `USB : concentrateur, port `
msg_usb_other:          WSTR `USB : appareil sans pilote, port `
msg_usb_unplugged:      WSTR `USB : debranche, port `
msg_usb_end:            WSTR `.\r\n`
%endif
