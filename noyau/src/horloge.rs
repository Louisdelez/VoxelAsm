//! Le temps : le compteur du processeur (TSC), étalonné sur une horloge de référence de la machine (minuterie
//! ACPI à 3,579545 MHz, sinon HPET, sinon la mesure du chargeur).

use core::sync::atomic::{AtomicU64, Ordering};

use crate::{acpi, cpu, memoire};

static TSC_HZ: AtomicU64 = AtomicU64::new(1_000_000_000);
static TSC_0: AtomicU64 = AtomicU64::new(0);

const PM_HZ: u64 = 3_579_545;

/// Étalonne le TSC ; rend le nom de la référence utilisée.
pub fn init(estimation_chargeur: u64) -> &'static str {
    TSC_0.store(cpu::tsc(), Ordering::Relaxed);
    if estimation_chargeur != 0 {
        TSC_HZ.store(estimation_chargeur, Ordering::Relaxed);
    }
    let a = acpi::acpi();
    if let Some(f) = a.and_then(|a| a.fadt.as_ref()).filter(|f| f.pm_tmr != 0) {
        let masque: u64 = if f.tmr_32 { 0xFFFF_FFFF } else { 0xFF_FFFF };
        let lire = || u64::from(unsafe { cpu::entree32(f.pm_tmr as u16) }) & masque;
        let p0 = lire();
        let t0 = cpu::tsc();
        let mut ecoule = 0;
        // 50 ms ; au-delà de 200 ms de TSC (même à 10 GHz), la minuterie ne marche pas.
        while ecoule < PM_HZ / 20 {
            ecoule = (lire().wrapping_sub(p0)) & masque;
            if cpu::tsc() - t0 > 2_000_000_000 {
                ecoule = 0;
                break;
            }
        }
        if ecoule > 0 {
            let t1 = cpu::tsc();
            TSC_HZ.store(((t1 - t0) as u128 * PM_HZ as u128 / ecoule as u128) as u64, Ordering::Relaxed);
            return "minuterie ACPI";
        }
    }
    if let Some(h) = a.and_then(|a| a.hpet) {
        let base = memoire::projeter_es(h, 0x400, memoire::Cache::Aucun);
        let lire = |o: u64| unsafe { ((base + o) as *const u64).read_volatile() };
        let periode_fs = lire(0) >> 32;
        if periode_fs != 0 && periode_fs <= 100_000_000 {
            unsafe { ((base + 0x10) as *mut u64).write_volatile(lire(0x10) | 1) };
            let h0 = lire(0xF0);
            let t0 = cpu::tsc();
            let cible = 50_000_000_000_000 / periode_fs; // 50 ms en périodes
            while lire(0xF0).wrapping_sub(h0) < cible {
                if cpu::tsc() - t0 > 2_000_000_000 {
                    return "chargeur";
                }
            }
            let t1 = cpu::tsc();
            let ecoule_fs = (lire(0xF0).wrapping_sub(h0)) as u128 * periode_fs as u128;
            TSC_HZ.store(((t1 - t0) as u128 * 1_000_000_000_000_000 / ecoule_fs) as u64, Ordering::Relaxed);
            return "HPET";
        }
    }
    "chargeur"
}

pub fn tsc_hz() -> u64 {
    TSC_HZ.load(Ordering::Relaxed)
}

/// Nanosecondes depuis l'étalonnage.
pub fn ns() -> u64 {
    let d = cpu::tsc().wrapping_sub(TSC_0.load(Ordering::Relaxed));
    (d as u128 * 1_000_000_000 / tsc_hz() as u128) as u64
}

pub fn ms() -> u64 {
    ns() / 1_000_000
}

/// Attente active.
pub fn attendre_us(us: u64) {
    let fin = cpu::tsc() + us * tsc_hz() / 1_000_000;
    while cpu::tsc() < fin {
        core::hint::spin_loop();
    }
}
