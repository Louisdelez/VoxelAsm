//! Le moteur du monde : tout ce qui ne dépend pas du noyau (génération, lumière, maillage, tramage, joueur),
//! vérifiable sur le Mac par `cargo test`. Le binaire (`main.rs`) y ajoute le lien avec le noyau, les tâches
//! sur tous les cœurs et la boucle du jeu.

#![no_std]

extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod blocs;
pub mod bruit;
pub mod carte;
pub mod circuits;
pub mod comptes;
pub mod ciel;
pub mod creatures;
pub mod disque;
pub mod documents;
pub mod dessin;
pub mod generation;
pub mod inventaire;
pub mod joueur;
pub mod lumiere;
pub mod maillage;
pub mod maison;
pub mod math;
pub mod objets;
#[path = "../../noyau/src/police.rs"]
pub mod police;
pub mod rendu;
pub mod survie;
pub mod sauvegarde;
pub mod sons;
pub mod textures;
pub mod visite;
