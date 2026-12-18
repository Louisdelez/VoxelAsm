//! Le disque de l'invité : virtio-blk « à l'ancienne » ([`super::virtio`], une file). Le noyau ne garde rien :
//! chaque demande de Linux (lire, écrire) passe au programme du caisson ([`Disque`], appels
//! `appels::caisson::DISQUE_DEMANDE` et `DISQUE_FINIR`), qui la fait faire au monde (le disque est rangé dans
//! son magasin, chiffré comme le reste) ; la réponse revenue, la demande est rendue à Linux. Linux s'en sert
//! avec son pilote `virtio_blk` (module chargé par l'init du caisson).

use alloc::collections::{BTreeMap, VecDeque};
use alloc::sync::Arc;
use alloc::vec::Vec;

use super::Vue;
use super::pc::Console;
use super::virtio::{CONFIG, Evenement, Morceau, Virtio, octets_config};
use crate::verrou::Verrou;
use appels::caisson::{DISQUE_ECRIRE, DISQUE_LIRE};

const F_SIZE_MAX: u32 = 1 << 1;
const F_SEG_MAX: u32 = 1 << 2;
/// Au plus 64 morceaux de 16 Kio par demande : 1 Mio, ce qu'une demande au monde peut rendre.
const MORCEAU_MAX: u32 = 16 * 1024;
const MORCEAUX_MAX: u32 = 64;
const SECTEUR: u64 = 512;
const T_IN: u32 = 0;
const T_OUT: u32 = 1;
const T_GET_ID: u32 = 8;
const S_OK: u8 = 0;
const S_IOERR: u8 = 1;
const S_UNSUPP: u8 = 2;

/// La taille de la zone de ports de la carte (BAR 0).
pub const PORTS: u16 = 0x40;

/// Les demandes du disque, entre la carte (tâche du processeur virtuel) et le programme du caisson.
pub struct Disque {
    /// Taille du disque, en octets.
    pub octets: u64,
    demandes: Verrou<VecDeque<Vec<u8>>>,
    finies: Verrou<VecDeque<(u32, bool, Vec<u8>)>>,
    console: Arc<Console>,
}

impl Disque {
    pub fn nouveau(octets: u64, console: Arc<Console>) -> Arc<Disque> {
        Arc::new(Disque { octets, demandes: Verrou::new(VecDeque::new()), finies: Verrou::new(VecDeque::new()), console })
    }

    /// La plus ancienne demande, si elle tient dans `capacite` octets (`Err(0)` : aucune ; `Err(n)` : il faut
    /// `n` octets).
    pub fn prendre(&self, capacite: usize) -> Result<Vec<u8>, usize> {
        let mut d = self.demandes.prendre();
        match d.front() {
            None => Err(0),
            Some(x) if x.len() > capacite => Err(x.len()),
            Some(_) => Ok(d.pop_front().unwrap()),
        }
    }

    /// Des demandes attendent le programme.
    pub fn en_attente(&self) -> bool {
        !self.demandes.prendre().is_empty()
    }

    /// La demande `id` est faite (`donnees` : ce qui a été lu).
    pub fn finir(&self, id: u32, ok: bool, donnees: Vec<u8>) {
        self.finies.prendre().push_back((id, ok, donnees));
    }

    fn deposer(&self, d: Vec<u8>) {
        self.demandes.prendre().push_back(d);
        self.console.signal.signaler();
    }
}

/// Une demande partie au programme : où rendre sa réponse.
struct EnCours {
    tete: u16,
    donnees: Vec<Morceau>,
    statut: u64,
    lecture: bool,
}

pub struct CarteDisque {
    pub partage: Arc<Disque>,
    v: Virtio,
    en_cours: BTreeMap<u32, EnCours>,
    suivant: u32,
}

impl CarteDisque {
    pub fn nouvelle(partage: Arc<Disque>, vue: Vue) -> CarteDisque {
        CarteDisque { partage, v: Virtio::nouveau(vue, F_SIZE_MAX | F_SEG_MAX, 1), en_cours: BTreeMap::new(), suivant: 1 }
    }

    pub fn lever(&mut self) -> bool {
        core::mem::take(&mut self.v.lever)
    }

    pub fn lire(&mut self, reg: u16, taille: u8) -> u32 {
        self.v.lire(reg).unwrap_or_else(|| {
            // Configuration : capacité (en secteurs de 512 octets), taille d'un morceau, morceaux par demande.
            let mut c = [0u8; 16];
            c[..8].copy_from_slice(&(self.partage.octets / SECTEUR).to_le_bytes());
            c[8..12].copy_from_slice(&MORCEAU_MAX.to_le_bytes());
            c[12..16].copy_from_slice(&MORCEAUX_MAX.to_le_bytes());
            octets_config(&c, usize::from(reg - CONFIG), taille)
        })
    }

    pub fn ecrire(&mut self, reg: u16, valeur: u32) {
        match self.v.ecrire(reg, valeur) {
            Some(Evenement::Notifier(0)) => self.demandes(),
            // Les demandes en cours sont oubliées : leurs réponses n'iront nulle part.
            Some(Evenement::Remis) => self.en_cours.clear(),
            _ => {}
        }
    }

    /// Rend une demande à Linux, avec son statut.
    fn rendre(&mut self, tete: u16, statut: u64, s: u8, ecrits: u32) {
        self.v.vue.ecrire(statut, &[s]);
        self.v.rendre(0, tete, ecrits + 1);
        self.v.signaler(0);
    }

    /// Les demandes de Linux : celles qui se font tout de suite, les autres au programme.
    fn demandes(&mut self) {
        while let Some((tete, chaine)) = self.v.prendre(0) {
            // En-tête (lisible, 16 octets), données, puis l'octet de statut (écrivable, le dernier).
            let (Some(entete), Some(dernier)) = (chaine.first().copied(), chaine.last().copied()) else { continue };
            if chaine.len() < 2 || entete.longueur < 16 || entete.ecriture || !dernier.ecriture || dernier.longueur == 0 {
                self.v.rendre(0, tete, 0);
                continue;
            }
            let statut = dernier.adresse + u64::from(dernier.longueur) - 1;
            let mut e = [0u8; 16];
            self.v.vue.lire(entete.adresse, &mut e);
            let genre = u32::from_le_bytes(e[0..4].try_into().unwrap());
            let secteur = u64::from_le_bytes(e[8..16].try_into().unwrap());
            let mut donnees: Vec<Morceau> = chaine[1..chaine.len() - 1].to_vec();
            // Le statut peut partager le dernier descripteur avec les données.
            if dernier.longueur > 1 {
                donnees.push(Morceau { longueur: dernier.longueur - 1, ..dernier });
            }
            let n: u64 = donnees.iter().map(|m| u64::from(m.longueur)).sum();
            match genre {
                T_IN | T_OUT => {
                    let lecture = genre == T_IN;
                    let debut = secteur.saturating_mul(SECTEUR);
                    if debut.saturating_add(n) > self.partage.octets
                        || n > u64::from(MORCEAU_MAX * MORCEAUX_MAX)
                        || donnees.iter().any(|m| m.ecriture != lecture)
                    {
                        self.rendre(tete, statut, S_IOERR, 0);
                        continue;
                    }
                    let id = self.suivant;
                    self.suivant = self.suivant.wrapping_add(1).max(1);
                    let mut d = Vec::with_capacity(17 + if lecture { 0 } else { n as usize });
                    d.push(if lecture { DISQUE_LIRE } else { DISQUE_ECRIRE });
                    d.extend_from_slice(&id.to_le_bytes());
                    d.extend_from_slice(&debut.to_le_bytes());
                    d.extend_from_slice(&(n as u32).to_le_bytes());
                    if !lecture {
                        for m in &donnees {
                            let k = d.len();
                            d.resize(k + m.longueur as usize, 0);
                            self.v.vue.lire(m.adresse, &mut d[k..]);
                        }
                    }
                    self.en_cours.insert(id, EnCours { tete, donnees, statut, lecture });
                    self.partage.deposer(d);
                }
                T_GET_ID => {
                    let nom = b"voxelasm-caisson\0\0\0\0";
                    let mut ecrit = 0u32;
                    for m in &donnees {
                        let k = (m.longueur as usize).min(nom.len() - ecrit as usize);
                        self.v.vue.ecrire(m.adresse, &nom[ecrit as usize..ecrit as usize + k]);
                        ecrit += k as u32;
                    }
                    self.rendre(tete, statut, S_OK, ecrit);
                }
                _ => self.rendre(tete, statut, S_UNSUPP, 0),
            }
        }
    }

    /// Les réponses du programme retournent à Linux.
    pub fn pomper(&mut self) {
        loop {
            let Some((id, ok, lu)) = self.partage.finies.prendre().pop_front() else { break };
            let Some(c) = self.en_cours.remove(&id) else { continue };
            let attendus: usize = c.donnees.iter().map(|m| m.longueur as usize).sum();
            // Une lecture doit rendre tout ce qui est demandé.
            let ok = ok && (!c.lecture || lu.len() == attendus);
            let mut ecrits = 0u32;
            if ok && c.lecture {
                let mut fait = 0usize;
                for m in &c.donnees {
                    let k = (m.longueur as usize).min(lu.len().saturating_sub(fait));
                    self.v.vue.ecrire(m.adresse, &lu[fait..fait + k]);
                    fait += k;
                }
                ecrits = fait as u32;
            }
            self.rendre(c.tete, c.statut, if ok { S_OK } else { S_IOERR }, ecrits);
        }
    }

    /// Des réponses attendent Linux.
    pub fn en_attente(&self) -> bool {
        !self.partage.finies.prendre().is_empty()
    }
}
