//! Le moteur du monde, chargé par le noyau (voir le contrat dans `services/`) : lien avec le noyau (mémoire,
//! journal, panne), équipe de tâches sur tous les cœurs, et la boucle du jeu (`jeu.rs`).

#![no_std]
#![no_main]

extern crate alloc;

mod antenne;
mod habitants;
mod installer;
mod surete;
mod audio;
mod bureau;
mod courant;
mod enregistreur;
mod equipe;
mod interface;
mod jeu;
mod lecture;
mod machines;
mod maisons;
mod systeme;
mod travaux;

use services::Services;

#[unsafe(no_mangle)]
pub extern "sysv64" fn demarrer(s: &'static Services) -> ! {
    systeme::brancher(s);
    if s.magie != services::MAGIE {
        systeme::panne("services du noyau incompatibles");
    }
    equipe::lancer(s.coeurs as usize);
    jeu::jouer()
}
