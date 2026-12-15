; timer.asm — horloge en microsecondes à partir du compteur du processeur (rdtsc).
;
;   timer_init()          étalonne le compteur avec Stall(100 ms)
;   rax = time_now_us()   microsecondes écoulées depuis timer_init
;
; L'UEFI n'offre pas d'horloge précise ; le compteur rdtsc des processeurs x86-64 récents avance
; à fréquence constante (« invariant TSC »), il suffit de mesurer combien il avance par microseconde.

%define CALIBRATION_US  100000

%ifdef PART_CODE

timer_init:
        push    rbx
        sub     rsp, 32
        mov     ecx, 1                          ; premier appel à part : il peut être lent (banc d'essai)
        mov     rax, [boot_services]
        call    [rax + BS_STALL]
        rdtsc
        shl     rdx, 32
        or      rax, rdx
        mov     rbx, rax
        mov     ecx, CALIBRATION_US
        mov     rax, [boot_services]
        call    [rax + BS_STALL]
        rdtsc
        shl     rdx, 32
        or      rax, rdx
        mov     [tsc_start], rax
        sub     rax, rbx
        xor     edx, edx
        mov     ecx, CALIBRATION_US
        div     rcx
        test    rax, rax
        jnz     .store
        mov     eax, 1
.store:
        mov     [tsc_per_us], rax
        add     rsp, 32
        pop     rbx
        ret

time_now_us:
        rdtsc
        shl     rdx, 32
        or      rax, rdx
        sub     rax, [tsc_start]
        xor     edx, edx
        div     qword [tsc_per_us]
        ret

%endif

%ifdef PART_DATA
        align   8
tsc_start:              dq 0
tsc_per_us:             dq 1
%endif
