//! Sortie du programme (le journal du système) : `print!`, `println!`, `eprintln!`.

use alloc::string::String;
use core::fmt::Write;

use appels::ECRIRE;

use crate::appel::appel3;

fn ecrire_vers(objet: u64, a: core::fmt::Arguments) {
    let mut s = String::new();
    let _ = s.write_fmt(a);
    appel3(ECRIRE, objet, s.as_ptr() as u64, s.len() as u64);
}

#[doc(hidden)]
pub fn ecrire(a: core::fmt::Arguments) {
    ecrire_vers(1, a);
}

#[doc(hidden)]
pub fn ecrire_erreur(a: core::fmt::Arguments) {
    ecrire_vers(2, a);
}

#[macro_export]
macro_rules! print {
    ($($a:tt)*) => { $crate::sortie::ecrire(format_args!($($a)*)) };
}

#[macro_export]
macro_rules! println {
    () => { $crate::print!("\n") };
    ($($a:tt)*) => { $crate::sortie::ecrire(format_args!("{}\n", format_args!($($a)*))) };
}

#[macro_export]
macro_rules! eprintln {
    ($($a:tt)*) => { $crate::sortie::ecrire_erreur(format_args!("{}\n", format_args!($($a)*))) };
}
