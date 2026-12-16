//! Un programme qui plante exprès (argument : la manière) ; le système doit continuer.

#![no_std]
#![no_main]

use voxel::println;

voxel::principal!(principal);

#[allow(unconditional_recursion)]
fn descendre(n: u64) -> u64 {
    let tampon = [n; 64];
    core::hint::black_box(&tampon);
    descendre(n + 1) + tampon[3]
}

fn principal() -> i32 {
    let maniere = voxel::arguments();
    println!("je vais planter : {}", maniere);
    match maniere {
        "memoire" => unsafe { core::ptr::write_volatile(0x10 as *mut u64, 1) },
        "noyau" => {
            let v = unsafe { core::ptr::read_volatile(0xFFFF_FFFF_8000_0000 as *const u64) };
            println!("lu dans le noyau : {:#x}", v);
        }
        "privilege" => unsafe { core::arch::asm!("cli") },
        "pile" => println!("{}", descendre(0)),
        "division" => {
            let zero = core::hint::black_box(0u64);
            println!("{}", 1 / zero);
        }
        _ => panic!("manière inconnue"),
    }
    println!("toujours là ?");
    0
}
