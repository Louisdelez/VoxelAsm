//! La bibliothèque des programmes écrits en Rust pour le système : démarrage, appels système, allocation de
//! mémoire (`alloc` : `Vec`, `String`, `Box`…), sortie (`println!`), fils et verrous, canaux, mémoire partagée,
//! signaux, fichiers, lancement d'autres programmes, écran dans le monde (image, clavier et souris), son,
//! documents du coffre de sa machine.
//!
//! Un programme :
//! ```ignore
//! #![no_std]
//! #![no_main]
//! use voxel::println;
//! voxel::principal!(principal);
//! fn principal() -> i32 {
//!     println!("Bonjour");
//!     0
//! }
//! ```

#![no_std]

extern crate alloc;

pub mod antenne;
pub mod appel;
pub mod caisson;
pub mod calcul;
pub mod circuit;
pub mod canal;
pub mod documents;
pub mod ecran;
pub mod fichier;
pub mod fil;
pub mod http;
pub mod lecteur;
mod memoire;
pub mod png;
pub mod reseau;
pub mod tls;
pub mod processus;
pub mod signal;
pub mod son;
pub mod terminal;
pub mod sortie;
pub mod systeme;
pub mod temps;

pub use alloc::{boxed::Box, format, string::String, string::ToString, vec, vec::Vec};
pub use appels as contrat;
pub use processus::{arguments, numero, quitter};

/// Une erreur rendue par le noyau (valeur négative de `appels::E…`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Erreur(pub i64);

impl core::fmt::Display for Erreur {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(appels::nom_erreur(self.0))
    }
}

pub type Resultat<T> = Result<T, Erreur>;

/// Déclare la fonction principale du programme (`fn() -> i32`, le code de fin).
#[macro_export]
macro_rules! principal {
    ($f:path) => {
        #[unsafe(no_mangle)]
        fn __voxel_principal() -> i32 {
            $f()
        }
    };
}

unsafe extern "Rust" {
    fn __voxel_principal() -> i32;
}

/// Point d'entrée : `rdi` = arguments, `rsi` = leur longueur, `rdx` = objets transmis.
#[unsafe(naked)]
#[unsafe(no_mangle)]
#[unsafe(link_section = ".text.demarrage")]
pub unsafe extern "sysv64" fn _start() -> ! {
    core::arch::naked_asm!("xor ebp, ebp", "and rsp, -16", "call {}", "ud2", sym demarrer);
}

extern "sysv64" fn demarrer(arguments: *const u8, longueur: usize, objets: u64) -> ! {
    processus::poser_depart(arguments, longueur, objets);
    let code = unsafe { __voxel_principal() };
    quitter(code)
}

#[panic_handler]
fn panique(info: &core::panic::PanicInfo) -> ! {
    sortie::ecrire_erreur(format_args!("panique : {}\n", info));
    quitter(101)
}
