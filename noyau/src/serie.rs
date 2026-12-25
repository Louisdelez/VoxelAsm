//! Port série COM1 (0x3F8, 115 200 bauds) : le journal du noyau, lu par les tests dans QEMU.
//! Sur une machine sans port série, les écritures se perdent sans bloquer.

use core::fmt::{self, Write};

use crate::cpu::{entree8, sortie8};
use crate::verrou::Verrou;

const COM1: u16 = 0x3F8;

pub struct Serie;

static SERIE: Verrou<Serie> = Verrou::new(Serie);

pub fn init() {
    unsafe {
        sortie8(COM1 + 1, 0x00); // pas d'interruptions
        sortie8(COM1 + 3, 0x80); // accès au diviseur
        sortie8(COM1, 1); // 115 200 bauds
        sortie8(COM1 + 1, 0);
        sortie8(COM1 + 3, 0x03); // 8 bits, sans parité, 1 bit d'arrêt
        sortie8(COM1 + 2, 0xC7); // files d'attente actives et vidées
        sortie8(COM1 + 4, 0x0B);
    }
}

fn octet(o: u8) {
    unsafe {
        // Attend que l'émetteur soit libre (au plus ~1 ms : un port absent ne bloque pas).
        for _ in 0..100_000 {
            if entree8(COM1 + 5) & 0x20 != 0 {
                break;
            }
        }
        sortie8(COM1, o);
    }
}

impl Write for Serie {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for o in s.bytes() {
            if o == b'\n' {
                octet(b'\r');
            }
            octet(o);
        }
        Ok(())
    }
}

pub fn ecrire(args: fmt::Arguments) {
    let _ = SERIE.prendre().write_fmt(args);
}

/// Fait `f` avec le verrou du journal pris (essai de l'écran d'erreur : une panne peut figer un cœur qui écrit).
pub fn en_ecrivant(f: impl FnOnce()) {
    let _s = SERIE.prendre();
    f();
}

/// Pour l'écran d'erreur : écrit même si le verrou est pris (le noyau est arrêté, plus rien ne tourne).
pub fn ecrire_force(args: fmt::Arguments) {
    let _ = Serie.write_fmt(args);
}
