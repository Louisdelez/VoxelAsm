//! Le temps : depuis le démarrage, date, sommeil.

use appels::{CEDER, DATE, DORMIR, TEMPS};

use crate::appel::{appel0, appel1};

/// Nanosecondes depuis le démarrage de la machine.
pub fn ns() -> u64 {
    appel0(TEMPS) as u64
}

/// Secondes depuis le 1er janvier 1970.
pub fn date() -> i64 {
    appel0(DATE)
}

pub fn dormir_ms(ms: u64) {
    appel1(DORMIR, ms);
}

pub fn ceder() {
    appel0(CEDER);
}
