//! Le contrôleur de clavier du PC (8042) et son clavier PS/2, pour l'écran graphique du caisson : Linux (ses
//! pilotes `i8042` et `atkbd`, intégrés au noyau) le trouve aux ports 0x60 et 0x64, interruption 1. Les touches
//! arrivent déjà traduites en codes du jeu 1 (ce que donne un 8042 qui traduit, réglage du PC) : le programme
//! du caisson les envoie (`caisson::CLAVIER`), le contrôleur les passe un octet à la fois.
//!
//! Commandes du contrôleur prises en charge : lire et écrire l'octet de commande (0x20, 0x60), essais (0xAA,
//! 0xAB), ports du clavier et de la souris (0xA7, 0xA8, 0xAD, 0xAE ; pas de souris), port de sortie (0xD0,
//! 0xD1), écrire comme le clavier (0xD2), redémarrer (0xFE). Commandes du clavier : remise à zéro, identité,
//! diodes, jeu de codes, cadence, balayage marche/arrêt, écho.

use alloc::collections::VecDeque;

/// Octet de commande : interruption du clavier, « système », souris coupée, traduction en jeu 1.
const COMMANDE_DEPART: u8 = 0x01 | 0x04 | 0x20 | 0x40;

pub struct I8042 {
    /// Ce que l'invité lira au port 0x60 (réponses du contrôleur et du clavier, puis touches).
    sortie: VecDeque<u8>,
    commande: u8,
    /// Commande du contrôleur qui attend son octet de données.
    attendu: Option<u8>,
    /// Commande du clavier qui attend son argument.
    argument: Option<u8>,
    /// Le clavier envoie les touches.
    balayage: bool,
    /// Le dernier octet écrit l'a été au port 0x64 (bit 3 de l'état).
    ecrit_commande: bool,
    /// L'octet en tête de `sortie` a déjà levé son interruption.
    annonce: bool,
    /// Le dernier octet lu (relu quand il n'y a rien).
    dernier: u8,
}

impl I8042 {
    pub fn nouveau() -> I8042 {
        I8042 {
            sortie: VecDeque::new(),
            commande: COMMANDE_DEPART,
            attendu: None,
            argument: None,
            balayage: true,
            ecrit_commande: false,
            annonce: false,
            dernier: 0,
        }
    }

    fn traduit(&self) -> bool {
        self.commande & 0x40 != 0
    }

    /// Port 0x64 : l'état.
    pub fn etat(&self) -> u8 {
        u8::from(!self.sortie.is_empty()) | (self.commande & 0x04) | (u8::from(self.ecrit_commande) << 3) | 0x10
    }

    /// Port 0x60 : l'octet suivant (le dernier reste lisible).
    pub fn lire(&mut self) -> u8 {
        self.annonce = false;
        self.dernier = self.sortie.pop_front().unwrap_or(self.dernier);
        self.dernier
    }

    /// Port 0x64 : une commande du contrôleur ; vrai si elle redémarre la machine.
    pub fn commande(&mut self, v: u8) -> bool {
        self.ecrit_commande = true;
        match v {
            0x20 => self.sortie.push_back(self.commande),
            0x60 | 0xD1 | 0xD2 | 0xD3 | 0xD4 => self.attendu = Some(v),
            0xA7 => self.commande |= 0x20,
            0xA8 => self.commande &= !0x20,
            0xA9 => self.sortie.push_back(0xFF),
            0xAA => {
                self.sortie.clear();
                self.sortie.push_back(0x55);
            }
            0xAB => self.sortie.push_back(0x00),
            0xAD => self.commande |= 0x10,
            0xAE => self.commande &= !0x10,
            0xC0 => self.sortie.push_back(0x00),
            0xD0 => self.sortie.push_back(0x03 | (u8::from(!self.sortie.is_empty()) << 4)),
            0xFE => return true,
            _ => {}
        }
        false
    }

    /// Port 0x60 : des données, pour une commande du contrôleur ou pour le clavier ; vrai si elles redémarrent
    /// la machine.
    pub fn donnee(&mut self, v: u8) -> bool {
        self.ecrit_commande = false;
        match self.attendu.take() {
            Some(0x60) => self.commande = v,
            Some(0xD1) => return v & 1 == 0,
            Some(0xD2) => self.sortie.push_back(v),
            Some(_) => {}
            None => self.clavier(v),
        }
        false
    }

    fn clavier(&mut self, v: u8) {
        if let Some(c) = self.argument.take() {
            self.sortie.push_back(0xFA);
            // Le jeu de codes demandé (0 : « lequel ? ») : 2, vu comme 0x41 à travers la traduction.
            if c == 0xF0 && v == 0 {
                self.sortie.push_back(if self.traduit() { 0x41 } else { 0x02 });
            }
            return;
        }
        match v {
            0xFF => {
                self.sortie.extend([0xFA, 0xAA]);
                self.balayage = true;
            }
            0xF2 => self.sortie.extend([0xFA, 0xAB, if self.traduit() { 0x41 } else { 0x83 }]),
            0xED | 0xF0 | 0xF3 => {
                self.sortie.push_back(0xFA);
                self.argument = Some(v);
            }
            0xF4 | 0xF6 => {
                self.sortie.push_back(0xFA);
                self.balayage = true;
            }
            0xF5 => {
                self.sortie.push_back(0xFA);
                self.balayage = false;
            }
            0xEE => self.sortie.push_back(0xEE),
            0xF7..=0xFD => self.sortie.push_back(0xFA),
            _ => self.sortie.push_back(0xFE),
        }
    }

    /// Le clavier peut envoyer une touche : rien à lire, balayage en marche, port du clavier ouvert.
    pub fn libre(&self) -> bool {
        self.sortie.is_empty() && self.balayage && self.commande & 0x10 == 0
    }

    /// Une touche (un octet de son code).
    pub fn touche(&mut self, v: u8) {
        self.sortie.push_back(v);
    }

    /// Un octet attend d'être lu et son interruption n'a pas été levée (alors on la lève : vrai).
    pub fn lever(&mut self) -> bool {
        if !self.sortie.is_empty() && !self.annonce && self.commande & 0x01 != 0 {
            self.annonce = true;
            return true;
        }
        false
    }
}
