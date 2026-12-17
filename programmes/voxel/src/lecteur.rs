//! Faire entendre un son décodé morceau par morceau sans bloquer le programme : on garde d'avance un peu de son
//! (à 48 kHz), donné au monde à mesure qu'il a de la place.

use alloc::vec::Vec;

use crate::son;

/// Le son en attente d'être donné au monde, et ce qui a été donné.
pub struct Sortie {
    attente: Vec<[i16; 2]>,
    /// Trames données au monde depuis le début.
    pub donnees: u64,
    /// Volume, de 0 à 256.
    pub volume: i32,
}

impl Default for Sortie {
    fn default() -> Self {
        Self::new()
    }
}

impl Sortie {
    pub const fn new() -> Sortie {
        Sortie { attente: Vec::new(), donnees: 0, volume: 256 }
    }

    /// Faut-il des trames de plus (moins d'un dixième de seconde d'avance) ?
    pub fn a_faim(&self) -> bool {
        self.attente.len() < son::FREQUENCE as usize / 10
    }

    /// Ajoute des trames à 48 kHz.
    pub fn ajouter(&mut self, t: &[[i16; 2]]) {
        let v = self.volume;
        self.attente.extend(t.iter().map(|&[g, d]| [((i32::from(g) * v) >> 8) as i16, ((i32::from(d) * v) >> 8) as i16]));
    }

    /// Donne au monde ce qu'il peut prendre, sans attendre.
    pub fn pousser(&mut self) {
        if let Ok(n) = son::donner(&self.attente, 0) {
            self.attente.drain(..n);
            self.donnees += n as u64;
        }
    }

    pub fn vider(&mut self) {
        self.attente.clear();
    }

    pub fn vide(&self) -> bool {
        self.attente.is_empty()
    }
}
