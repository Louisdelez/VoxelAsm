; efi.inc — constantes, décalages de structures UEFI (x64) et macros communes.
; Valeurs recopiées de la spécification UEFI 2.x.

%ifndef EFI_INC
%define EFI_INC

; --- Codes de retour (EFI_STATUS) -----------------------------------------------------------
%define EFI_SUCCESS             0
%define EFI_ERROR_BIT           0x8000000000000000
%define EFI_UNSUPPORTED         (EFI_ERROR_BIT | 3)
%define EFI_NOT_READY           (EFI_ERROR_BIT | 6)
%define EFI_OUT_OF_RESOURCES    (EFI_ERROR_BIT | 9)
%define EFI_NOT_FOUND           (EFI_ERROR_BIT | 14)

; --- EFI_SYSTEM_TABLE -----------------------------------------------------------------------
%define ST_CON_IN               48
%define ST_CON_OUT              64
%define ST_RUNTIME_SERVICES     88
%define ST_BOOT_SERVICES        96
%define ST_SIZE                 120

; --- EFI_SIMPLE_TEXT_OUTPUT_PROTOCOL --------------------------------------------------------
%define CONOUT_RESET            0
%define CONOUT_OUTPUT_STRING    8
%define CONOUT_CLEAR_SCREEN     48
%define CONOUT_ENABLE_CURSOR    64
%define CONOUT_SIZE             80

; --- EFI_SIMPLE_TEXT_INPUT_PROTOCOL ---------------------------------------------------------
%define CONIN_RESET             0
%define CONIN_READ_KEY_STROKE   8
%define CONIN_WAIT_FOR_KEY      16
%define CONIN_SIZE              24
; EFI_INPUT_KEY : ScanCode (u16) à +0, UnicodeChar (u16) à +2
%define SCAN_UP                 0x01
%define SCAN_DOWN               0x02
%define SCAN_RIGHT              0x03
%define SCAN_LEFT               0x04
%define SCAN_F3                 0x0D
%define SCAN_ESC                0x17

; --- EFI_BOOT_SERVICES ----------------------------------------------------------------------
%define BS_ALLOCATE_PAGES       40
%define BS_FREE_PAGES           48
%define BS_ALLOCATE_POOL        64
%define BS_FREE_POOL            72
%define BS_HANDLE_PROTOCOL      152
%define BS_EXIT                 216
%define BS_STALL                248
%define BS_SET_WATCHDOG_TIMER   256
%define BS_LOCATE_PROTOCOL      320
%define BS_SIZE                 376
; AllocatePages : type d'allocation et type de mémoire
%define ALLOCATE_ANY_PAGES      0
%define EFI_LOADER_DATA         2

; --- EFI_RUNTIME_SERVICES -------------------------------------------------------------------
%define RS_GET_TIME             24
%define RS_RESET_SYSTEM         104
%define RS_SIZE                 112
%define RESET_COLD              0
%define RESET_SHUTDOWN          2

; --- EFI_GRAPHICS_OUTPUT_PROTOCOL -----------------------------------------------------------
%define GOP_QUERY_MODE          0
%define GOP_SET_MODE            8
%define GOP_BLT                 16
%define GOP_MODE                24
%define GOP_SIZE                32
; EFI_GRAPHICS_OUTPUT_PROTOCOL_MODE
%define GOPMODE_MAX_MODE        0       ; u32
%define GOPMODE_MODE            4       ; u32
%define GOPMODE_INFO            8       ; ptr
%define GOPMODE_SIZE_OF_INFO    16      ; u64
%define GOPMODE_FB_BASE         24      ; u64
%define GOPMODE_FB_SIZE         32      ; u64
%define GOPMODE_STRUCT_SIZE     40
; EFI_GRAPHICS_OUTPUT_MODE_INFORMATION
%define GOPINFO_HRES            4       ; u32
%define GOPINFO_VRES            8       ; u32
%define GOPINFO_PIXEL_FORMAT    12      ; u32
%define GOPINFO_PIXELS_PER_LINE 32      ; u32
%define GOPINFO_STRUCT_SIZE     36
%define PIXEL_RGBX              0
%define PIXEL_BGRX              1
%define PIXEL_BITMASK           2
%define PIXEL_BLT_ONLY          3

; --- GUID -----------------------------------------------------------------------------------
%macro GUID 11
        dd %1
        dw %2, %3
        db %4, %5, %6, %7, %8, %9, %10, %11
%endmacro
%define GOP_GUID_VALUE  0x9042a9de, 0x23dc, 0x4a38, 0x96, 0xfb, 0x7a, 0xde, 0xd0, 0x80, 0x51, 0x6a

; --- Chaînes UTF-16 (CHAR16) ----------------------------------------------------------------
%macro WSTR 1
        dw __utf16__(%1), 0
%endmacro

; --- Appels UEFI (convention Microsoft x64) -------------------------------------------------
; Les arguments sont déjà dans rcx, rdx, r8, r9 (et sur la pile au-delà) ;
; la pile est alignée sur 16 octets avec 32 octets d'espace fantôme réservés.
; EFICALL table, décalage  → appelle [table + décalage] ; table = registre contenant le pointeur.
%macro EFICALL 2
        call    [%1 + %2]
%endmacro

%endif
