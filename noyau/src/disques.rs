//! Disques : la liste des disques (SATA, NVMe, USB) et la lecture ou l'écriture de secteurs, quel que soit le
//! pilote. Les partitions sont vues comme des disques à part entière (une fenêtre sur leur disque).

extern crate alloc;

use alloc::boxed::Box;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use crate::verrou::Verrou;

/// Ce qu'un pilote sait faire. `n` secteurs à partir de `lba` ; le tampon fait `n` × la taille d'un secteur et
/// au plus [`Peripherique::max_secteurs`] secteurs.
pub trait Peripherique: Send + Sync {
    fn lire(&self, lba: u64, n: u32, tampon: &mut [u8]) -> bool;
    fn ecrire(&self, lba: u64, n: u32, donnees: &[u8]) -> bool;
    fn vider(&self) -> bool;
    fn max_secteurs(&self) -> u32;
    /// Ces secteurs ne servent plus (un disque en mémoire rend leur place).
    fn oublier(&self, _lba: u64, _n: u64) {}
    /// Un disque en mémoire : combien de secteurs il peut encore garder.
    fn place(&self) -> Option<u64> {
        None
    }
}

pub struct Disque {
    pub numero: u32,
    /// « SATA, port 0 », « NVMe 1 », « USB »…
    pub genre: String,
    pub modele: String,
    pub taille_secteur: u32,
    pub secteurs: u64,
    /// Partition : (disque parent, premier secteur, numéro de partition).
    pub partition: Option<(u32, u64, u32)>,
    retire: AtomicBool,
    pilote: Box<dyn Peripherique>,
}

static DISQUES: Verrou<Vec<Arc<Disque>>> = Verrou::new(Vec::new());
static NUMERO: AtomicU32 = AtomicU32::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Erreur {
    HorsDuDisque,
    TamponTropPetit,
    Retire,
    Materiel,
}

impl Disque {
    pub fn octets(&self) -> u64 {
        self.secteurs * u64::from(self.taille_secteur)
    }

    pub fn retire(&self) -> bool {
        self.retire.load(Ordering::Relaxed)
    }

    fn verifier(&self, lba: u64, n: u64, tampon: usize) -> Result<(), Erreur> {
        if self.retire() {
            return Err(Erreur::Retire);
        }
        if lba.checked_add(n).is_none_or(|fin| fin > self.secteurs) {
            return Err(Erreur::HorsDuDisque);
        }
        if (tampon as u64) < n * u64::from(self.taille_secteur) {
            return Err(Erreur::TamponTropPetit);
        }
        Ok(())
    }

    /// Lit `tampon.len() / taille_secteur` secteurs à partir de `lba`.
    pub fn lire(&self, lba: u64, tampon: &mut [u8]) -> Result<(), Erreur> {
        let ts = self.taille_secteur as usize;
        let n = (tampon.len() / ts) as u64;
        self.verifier(lba, n, tampon.len())?;
        let max = u64::from(self.pilote.max_secteurs().max(1));
        let mut fait = 0;
        while fait < n {
            let k = (n - fait).min(max);
            let morceau = &mut tampon[(fait as usize) * ts..((fait + k) as usize) * ts];
            if !self.pilote.lire(lba + fait, k as u32, morceau) {
                return Err(if self.retire() { Erreur::Retire } else { Erreur::Materiel });
            }
            fait += k;
        }
        Ok(())
    }

    pub fn ecrire(&self, lba: u64, donnees: &[u8]) -> Result<(), Erreur> {
        let ts = self.taille_secteur as usize;
        let n = (donnees.len() / ts) as u64;
        self.verifier(lba, n, donnees.len())?;
        let max = u64::from(self.pilote.max_secteurs().max(1));
        let mut fait = 0;
        while fait < n {
            let k = (n - fait).min(max);
            let morceau = &donnees[(fait as usize) * ts..((fait + k) as usize) * ts];
            if !self.pilote.ecrire(lba + fait, k as u32, morceau) {
                return Err(if self.retire() { Erreur::Retire } else { Erreur::Materiel });
            }
            fait += k;
        }
        Ok(())
    }

    /// Ces secteurs ne servent plus.
    pub fn oublier(&self, lba: u64, n: u64) {
        self.pilote.oublier(lba, n);
    }

    /// Combien de secteurs il peut encore garder, si c'est moins que sa taille (un disque en mémoire).
    pub fn place(&self) -> Option<u64> {
        self.pilote.place()
    }

    /// Le cache du disque est écrit sur le support.
    pub fn vider(&self) -> Result<(), Erreur> {
        if self.retire() {
            return Err(Erreur::Retire);
        }
        if self.pilote.vider() { Ok(()) } else { Err(Erreur::Materiel) }
    }
}

/// Un disque connu de celui qui le crée seulement (pas dans la liste).
pub fn seul(genre: String, modele: String, taille_secteur: u32, secteurs: u64, pilote: Box<dyn Peripherique>) -> Arc<Disque> {
    Arc::new(Disque {
        numero: NUMERO.fetch_add(1, Ordering::Relaxed),
        genre,
        modele,
        taille_secteur,
        secteurs,
        partition: None,
        retire: AtomicBool::new(false),
        pilote,
    })
}

/// Ajoute un disque à la liste.
pub fn ajouter(genre: String, modele: String, taille_secteur: u32, secteurs: u64, pilote: Box<dyn Peripherique>) -> Arc<Disque> {
    let d = seul(genre, modele, taille_secteur, secteurs, pilote);
    DISQUES.prendre().push(d.clone());
    d
}

/// Retire un disque (clé débranchée) et ses partitions.
pub fn retirer(numero: u32) {
    let mut t = DISQUES.prendre();
    for d in t.iter() {
        if d.numero == numero || d.partition.is_some_and(|p| p.0 == numero) {
            d.retire.store(true, Ordering::Relaxed);
        }
    }
    t.retain(|d| !d.retire());
}

/// Retire les partitions d'un disque entier (sa table va être relue), pas le disque.
pub fn retirer_partitions(numero: u32) {
    let mut t = DISQUES.prendre();
    for d in t.iter().filter(|d| d.partition.is_some_and(|p| p.0 == numero)) {
        d.retire.store(true, Ordering::Relaxed);
    }
    t.retain(|d| !d.retire());
}

pub fn liste() -> Vec<Arc<Disque>> {
    DISQUES.prendre().clone()
}

/// Une partition : une fenêtre sur un disque.
struct Fenetre {
    disque: Arc<Disque>,
    debut: u64,
}

impl Peripherique for Fenetre {
    fn lire(&self, lba: u64, _n: u32, tampon: &mut [u8]) -> bool {
        self.disque.lire(self.debut + lba, tampon).is_ok()
    }
    fn ecrire(&self, lba: u64, _n: u32, donnees: &[u8]) -> bool {
        self.disque.ecrire(self.debut + lba, donnees).is_ok()
    }
    fn vider(&self) -> bool {
        self.disque.vider().is_ok()
    }
    fn max_secteurs(&self) -> u32 {
        u32::MAX
    }
}

pub fn ajouter_partition(parent: &Arc<Disque>, numero_partition: u32, debut: u64, secteurs: u64) -> Arc<Disque> {
    let d = Arc::new(Disque {
        numero: NUMERO.fetch_add(1, Ordering::Relaxed),
        genre: parent.genre.clone(),
        modele: parent.modele.clone(),
        taille_secteur: parent.taille_secteur,
        secteurs,
        partition: Some((parent.numero, debut, numero_partition)),
        retire: AtomicBool::new(false),
        pilote: Box::new(Fenetre { disque: parent.clone(), debut }),
    });
    DISQUES.prendre().push(d.clone());
    d
}

/// Taille lisible : « 64 Mo », « 1,5 To »…
pub fn taille_lisible(octets: u64) -> String {
    let unites = ["octets", "Ko", "Mo", "Go", "To", "Po"];
    let mut v = octets as f64; // calcul flottant logiciel : affichage seulement
    let mut u = 0;
    while v >= 1000.0 && u < unites.len() - 1 {
        v /= 1000.0;
        u += 1;
    }
    if u == 0 || v >= 100.0 {
        alloc::format!("{} {}", v as u64, unites[u])
    } else {
        let dixiemes = (v * 10.0 + 0.5) as u64;
        alloc::format!("{},{} {}", dixiemes / 10, dixiemes % 10, unites[u])
    }
}
