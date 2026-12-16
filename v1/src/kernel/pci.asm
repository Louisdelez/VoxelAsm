; pci.asm — bus PCI : espace de configuration et recherche des contrôleurs USB xHCI, SATA (AHCI) et NVMe.
;
;   eax = pci_read(ecx = adresse, edx = registre)       adresse : bus << 16 | appareil << 11 | fonction << 8
;   pci_write(ecx = adresse, edx = registre, r8d = valeur)
;   pci_scan()            parcourt les 256 bus ; remplit xhci_ctrls (adresse PCI, identifiant, registres) et xhci_count,
;                         disk_ctrls (contrôleurs SATA AHCI et NVMe) et disk_ctrl_count
;   rax = pci_bar(ecx = adresse, edx = registre)        adresse des registres d'un BAR en mémoire (0 : aucun)
;   pci_enable(ecx = adresse)                           mémoire et maître du bus permis, sans INTx
;
; Accès par les ports 0xCF8/0xCFC (« mécanisme 1 ») : présent sur tous les PC x86, suffisant pour les registres
; standards (les 256 premiers octets). L'accès PCI Express par la mémoire (table ACPI MCFG) viendra s'il faut
; les registres étendus.

%define PCI_ADDRESS     0xCF8
%define PCI_DATA        0xCFC
%define PCI_XHCI_CLASS  0x0C0330        ; série (0C), USB (03), xHCI (30)
%define PCI_AHCI_CLASS  0x010601        ; stockage (01), SATA (06), AHCI (01)
%define PCI_NVME_CLASS  0x010802        ; stockage (01), mémoire non volatile (08), NVMe (02)

%ifdef PART_CODE

pci_read:
        mov     eax, ecx
        and     edx, 0xFC
        or      eax, edx
        or      eax, 0x80000000
        mov     dx, PCI_ADDRESS
        out     dx, eax
        mov     dx, PCI_DATA
        in      eax, dx
        ret

pci_write:
        mov     eax, ecx
        and     edx, 0xFC
        or      eax, edx
        or      eax, 0x80000000
        mov     dx, PCI_ADDRESS
        out     dx, eax
        mov     dx, PCI_DATA
        mov     eax, r8d
        out     dx, eax
        ret

pci_scan:
        push    rbx
        push    rsi
        push    rdi
        push    r12
        sub     rsp, 40
        mov     dword [xhci_count], 0
        mov     dword [disk_ctrl_count], 0
        xor     esi, esi                        ; bus × 32 + appareil
.device:
        mov     edi, esi
        shl     edi, 11
        xor     r12d, r12d                      ; fonction
.function:
        mov     ebx, r12d
        shl     ebx, 8
        or      ebx, edi
        mov     ecx, ebx
        xor     edx, edx
        call    pci_read
        cmp     ax, 0xFFFF
        je      .absent
        mov     [rsp + 32], eax                 ; fabricant, modèle
        mov     ecx, ebx
        mov     edx, 8
        call    pci_read
        shr     eax, 8
        cmp     eax, PCI_XHCI_CLASS
        je      .xhci
        cmp     eax, PCI_AHCI_CLASS
        je      .ahci
        cmp     eax, PCI_NVME_CLASS
        je      .nvme
        jmp     .next_function
.xhci:
        mov     eax, [xhci_count]
        cmp     eax, XHCI_MAX
        jae     .next_function
        mov     ecx, ebx
        mov     edx, 0x10                       ; BAR 0 : registres du contrôleur
        call    pci_bar
        test    rax, rax
        jz      .next_function
        mov     ecx, [xhci_count]
        imul    ecx, ecx, XC_SIZE
        lea     r9, [xhci_ctrls]
        add     r9, rcx
        mov     [r9 + XC_BASE], rax
        mov     [r9 + XC_PCI], ebx
        mov     eax, [rsp + 32]
        mov     [r9 + XC_ID], eax
        inc     dword [xhci_count]
        jmp     .next_function
.ahci:
        mov     edx, 0x24                       ; BAR 5 : registres AHCI (ABAR)
        mov     r8d, DISK_AHCI
        jmp     .disk
.nvme:
        mov     edx, 0x10                       ; BAR 0
        mov     r8d, DISK_NVME
.disk:
        cmp     dword [disk_ctrl_count], DISK_CTRL_MAX
        jae     .next_function
        mov     [rsp + 36], r8d
        mov     ecx, ebx
        call    pci_bar
        test    rax, rax
        jz      .next_function
        mov     ecx, [disk_ctrl_count]
        shl     ecx, 4
        lea     r9, [disk_ctrls]
        add     r9, rcx
        mov     [r9 + DC_BASE], rax
        mov     [r9 + DC_PCI], ebx
        mov     eax, [rsp + 36]
        mov     [r9 + DC_KIND], eax
        inc     dword [disk_ctrl_count]
.next_function:
        test    r12d, r12d
        jnz     .more
        mov     ecx, ebx                        ; fonction 0 : appareil à plusieurs fonctions ?
        mov     edx, 0x0C
        call    pci_read
        test    eax, 0x800000
        jz      .next_device
.more:
        inc     r12d
        cmp     r12d, 8
        jb      .function
.next_device:
        inc     esi
        cmp     esi, 256 * 32
        jb      .device
        add     rsp, 40
        pop     r12
        pop     rdi
        pop     rsi
        pop     rbx
        ret
.absent:
        test    r12d, r12d
        jz      .next_device
        jmp     .more

; rax = pci_bar(ecx = adresse PCI, edx = registre du BAR) : adresse des registres en mémoire (32 ou 64 bits),
; 0 si ce sont des ports d'entrée-sortie ou si le firmware n'a rien attribué
pci_bar:
        push    rbx
        push    rsi
        push    rdi
        sub     rsp, 32
        mov     ebx, ecx
        mov     esi, edx
        call    pci_read
        xor     edi, edi
        test    al, 1
        jnz     .none
        mov     edi, eax
        and     edi, -16
        and     al, 6
        cmp     al, 4
        jne     .done
        mov     ecx, ebx                        ; adresse sur 64 bits : moitié haute au registre suivant
        lea     edx, [rsi + 4]
        call    pci_read
        shl     rax, 32
        or      rdi, rax
.done:
.none:
        mov     rax, rdi
        add     rsp, 32
        pop     rdi
        pop     rsi
        pop     rbx
        ret

; pci_enable(ecx = adresse PCI) : mémoire et maître du bus permis, interruptions INTx coupées
pci_enable:
        push    rbx
        sub     rsp, 32
        mov     ebx, ecx
        mov     edx, 4
        call    pci_read
        or      eax, 0x406
        mov     r8d, eax
        mov     ecx, ebx
        mov     edx, 4
        call    pci_write
        add     rsp, 32
        pop     rbx
        ret

%endif
