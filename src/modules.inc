; modules.inc — liste des modules du jeu, incluse deux fois par uefi/image.asm :
; une fois avec PART_CODE (le code de chaque module), une fois avec PART_DATA (ses données).

; Plateforme UEFI
%include "uefi/main.asm"
%include "uefi/console.asm"
%include "uefi/timer.asm"
%include "uefi/input.asm"
%include "uefi/video.asm"
%include "uefi/file.asm"
%include "uefi/mp.asm"

; Mode système : le jeu pilote la machine lui-même (phase 13 et suivantes)
%include "kernel/kernel.asm"
%include "kernel/cpu.asm"
%include "kernel/smp.asm"
%include "kernel/devices.asm"
%include "kernel/keyboard.asm"
%include "kernel/usb.asm"
%include "kernel/disk.asm"
%include "kernel/msc.asm"
%include "kernel/fat.asm"
%include "kernel/pci.asm"

; Cœur du jeu (indépendant de la plateforme)
%include "game/draw.asm"
%include "game/font.asm"
%include "game/math3d.asm"
%include "game/textures.asm"
%include "game/raster.asm"
%include "game/noise.asm"
%include "game/world.asm"
%include "game/mesh.asm"
%include "game/light.asm"
%include "game/edits.asm"
%include "game/game.asm"
%include "game/menu.asm"
%include "game/player.asm"
%include "game/interact.asm"
%include "game/ambiance.asm"
%include "game/context.asm"
