//! Le magasin du monde : le stockage du système, sur une partition à nous.
//!
//! Des clés (octets) et leurs valeurs, changées par **transactions** : une transaction est écrite tout entière ou
//! pas du tout, et une fois [`Magasin::ecrire`] rendu, elle survit à une coupure de courant. Des **instantanés**
//! gardent l'état du magasin à un moment donné : on peut le relire, ou y revenir.
//!
//! # Sur le disque
//!
//! La partition est vue en blocs de 4096 octets. Les blocs 0 et 1 sont deux entêtes, écrits à tour de rôle
//! (le valide le plus récent compte : une coupure pendant l'écriture de l'un laisse l'autre). Le reste est un
//! **journal circulaire** de transactions, repéré par des positions « virtuelles » qui ne font que croître (le bloc
//! réel est `2 + position % taille du journal`).
//!
//! Une transaction occupe des blocs qui se suivent : un en-tête de 64 octets (identifiant du magasin, position,
//! numéro, taille, somme de contrôle CRC-32C de tout le reste) puis ses opérations (poser ou supprimer une clé).
//! Au montage, le journal est relu depuis le début noté dans l'entête : chaque transaction doit avoir la bonne
//! position, le numéro qui suit et une somme juste ; la première qui ne va pas marque la fin (une transaction
//! coupée en cours d'écriture ne compte donc pas, ni ce qui reste d'un tour précédent ou d'un ancien magasin).
//!
//! En mémoire : pour chaque clé, ses versions (numéro de la transaction qui l'a posée, place sur le disque) ;
//! les valeurs sont relues sur le disque à la demande.
//!
//! # Nettoyage
//!
//! Quand le journal grossit (deux fois ce qui est vivant, avec un minimum ; au plus les trois quarts de sa place : sur
//! un grand disque, l'ouverture ne relit pas des centaines de Go), les plus anciennes transactions sont relues : ce qui y est encore vivant (dernière
//! version d'une clé, ou version gardée par un instantané) est recopié au bout du journal, avec son numéro de
//! version d'origine ; puis l'entête avance le début du journal. L'ordre (recopies écrites et vidées, puis
//! l'entête) rend le nettoyage sûr à toute coupure. Il se fait par petits pas, à chaque écriture, sans charger en
//! mémoire plus qu'un pas.
//!
//! # Copie
//!
//! [`Magasin::copier`] recopie le journal dans un autre support, de n'importe quelle taille où il tient : c'est
//! ainsi qu'un monde installé prend toute la place de son disque.

#![no_std]

extern crate alloc;
#[cfg(test)]
extern crate std;

#[cfg(test)]
mod tests;

use alloc::collections::{BTreeMap, VecDeque};
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

/// Taille d'un bloc.
pub const BLOC: usize = 4096;
/// Plus petit magasin : 64 blocs (256 Kio).
pub const MIN_BLOCS: u64 = 64;
/// Plus longue clé.
pub const CLE_MAX: usize = 1024;

const ENTETES: u64 = 2;
const MAGIE_ENTETE: &[u8; 8] = b"VOXMAGAS";
const MAGIE_TR: &[u8; 4] = b"VXTR";
const VERSION: u32 = 1;
const TETE: usize = 64;
const TETE_OP: usize = 15;
/// Clé réservée : la liste des instantanés (les clés qui commencent par 0 sont au magasin).
const CLE_INSTANTANES: &[u8] = b"\0instantanes";

/// Journal toujours permis avant de nettoyer (192 Mio : les trois quarts du magasin d'une clé).
const PLANCHER: u64 = 49_152;
/// Un pas de nettoyage, au moins (4 Mio).
const PAS: u64 = 1024;
/// Plus grande transaction faite de recopies réunies (1 Mio).
const RECOPIE_MAX: u64 = 256;
/// Au-delà du journal, ce qu'une écriture coupée a pu laisser (256 Mio) : effacé avec le passé.
const TRAINE: u64 = 65_536;

const TR_ECRITURE: u32 = 1;
const TR_RECOPIE: u32 = 2;
const OP_POSER: u8 = 1;
const OP_SUPPRIMER: u8 = 2;

/// Ce sur quoi vit le magasin : des blocs de [`BLOC`] octets.
pub trait Support {
    /// Nombre de blocs.
    fn blocs(&self) -> u64;
    /// Lit `tampon.len() / BLOC` blocs à partir de `bloc`.
    fn lire(&mut self, bloc: u64, tampon: &mut [u8]) -> bool;
    fn ecrire(&mut self, bloc: u64, donnees: &[u8]) -> bool;
    /// Ce qui a été écrit est sur le support (survit à une coupure).
    fn vider(&mut self) -> bool;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Erreur {
    /// Le support a refusé une lecture ou une écriture.
    Support,
    /// Pas de magasin ici (aucun entête valide, mais des données).
    PasUnMagasin,
    /// Les deux entêtes sont abîmés.
    Corrompu,
    TropPetit,
    /// Plus de place, même après nettoyage.
    Plein,
    /// Transaction plus grande qu'un huitième du journal.
    TropGros,
    /// Clé vide, trop longue ou réservée (commence par 0).
    CleInvalide,
    /// Instantané inconnu.
    Inconnu,
}

pub type Resultat<T> = Result<T, Erreur>;

/// Une opération d'une transaction.
#[derive(Debug, Clone, Copy)]
pub enum Op<'a> {
    Poser(&'a [u8], &'a [u8]),
    Supprimer(&'a [u8]),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instantane {
    /// État du magasin après la transaction de ce numéro.
    pub numero: u64,
    pub date: u64,
    pub nom: String,
}

/// Où et combien.
#[derive(Debug, Clone, Copy, Default)]
pub struct Etat {
    pub blocs: u64,
    /// Blocs du journal occupés.
    pub utilises: u64,
    pub cles: usize,
    /// Numéro de la dernière transaction.
    pub numero: u64,
    pub nettoyages: u64,
    pub recopies: u64,
}

// --- CRC-32C (Castagnoli) ---------------------------------------------------------------------------------------

const fn table_crc() -> [u32; 256] {
    let mut t = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 { (c >> 1) ^ 0x82F6_3B78 } else { c >> 1 };
            k += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
}

static CRC: [u32; 256] = table_crc();

/// Somme CRC-32C, à poursuivre : `crc(crc(0, a), b) == crc(0, a ++ b)`.
pub fn crc32c(depart: u32, donnees: &[u8]) -> u32 {
    let mut c = !depart;
    for &o in donnees {
        c = CRC[((c ^ u32::from(o)) & 0xFF) as usize] ^ (c >> 8);
    }
    !c
}

// --- Lecture et écriture d'entiers -----------------------------------------------------------------------------

fn lu16(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}
fn lu32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}
fn lu64(b: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(b[o..o + 8].try_into().unwrap())
}
fn e32(b: &mut [u8], o: usize, v: u32) {
    b[o..o + 4].copy_from_slice(&v.to_le_bytes());
}
fn e64(b: &mut [u8], o: usize, v: u64) {
    b[o..o + 8].copy_from_slice(&v.to_le_bytes());
}

// --- Index en mémoire ------------------------------------------------------------------------------------------

/// Place d'une opération : transaction (position virtuelle de son premier bloc) et octets dans la transaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Lieu {
    v: u64,
    octet: u32,
    longueur: u32,
}

#[derive(Debug, Clone, Copy)]
struct Version {
    numero: u64,
    lieu: Lieu,
    supprime: bool,
}

#[derive(Debug, Default)]
struct Entree {
    /// Par numéro croissant.
    versions: Vec<Version>,
    /// Opérations de cette clé encore dans le journal (même mortes).
    enregistrements: u32,
}

#[derive(Debug, Clone, Copy)]
struct Tr {
    v: u64,
    numero: u64,
}

/// Une opération lue dans une transaction.
struct OpLue {
    genre: u8,
    version: u64,
    cle: (usize, usize),
    valeur: (usize, usize),
    debut: usize,
}

/// Une opération à recopier.
struct Recopie {
    cle: Vec<u8>,
    version: u64,
    supprime: bool,
    valeur: Vec<u8>,
}

pub struct Magasin<S: Support> {
    s: S,
    /// Blocs du journal.
    l: u64,
    id: [u8; 16],
    generation: u64,
    date_creation: u64,
    /// Début du journal tel que l'entête le dit (sur le disque).
    debut: u64,
    /// Fin du journal (prochaine écriture).
    fin: u64,
    /// Numéro de la prochaine transaction.
    numero: u64,
    index: BTreeMap<Vec<u8>, Entree>,
    journal: VecDeque<Tr>,
    instantanes: Vec<Instantane>,
    nettoyages: u64,
    recopies: u64,
    /// Taille du journal au-delà de laquelle on regarde s'il faut nettoyer (0 : pas encore calculée).
    haut: u64,
    /// Nettoyage en cours, un pas à chaque écriture : taille visée, position où s'arrêter.
    menage: Option<(u64, u64)>,
    plancher: u64,
    pas: u64,
    /// Lecture anticipée pendant la relecture du journal (à l'ouverture) : position virtuelle, blocs lus.
    avance: Option<(u64, Vec<u8>)>,
}

/// Un entête : `l` blocs de journal, qui commence à la position `debut` par la transaction `numero`.
fn coder_entete(l: u64, id: &[u8; 16], generation: u64, debut: u64, numero: u64, date_creation: u64) -> [u8; BLOC] {
    let mut b = [0u8; BLOC];
    b[0..8].copy_from_slice(MAGIE_ENTETE);
    e32(&mut b, 8, VERSION);
    e32(&mut b, 12, BLOC as u32);
    e64(&mut b, 16, l + ENTETES);
    b[24..40].copy_from_slice(id);
    e64(&mut b, 40, generation);
    e64(&mut b, 48, debut);
    e64(&mut b, 56, numero);
    e64(&mut b, 64, date_creation);
    let somme = crc32c(0, &b[..BLOC - 4]);
    e32(&mut b, BLOC - 4, somme);
    b
}

/// Pose la somme de contrôle d'une transaction codée.
fn sceller(t: &mut [u8]) {
    let charge = lu32(t, 44) as usize;
    let somme = crc32c(crc32c(0, &t[..56]), &t[TETE..TETE + charge]);
    e32(t, 56, somme);
}

/// Deux valeurs séparées d'au plus tant de blocs sont lues ensemble ([`Magasin::lire_liste`]).
const TROU: u64 = 16;
/// Blocs lus d'un coup pendant la relecture du journal.
const AVANCE: u64 = 256;

impl<S: Support> Magasin<S> {
    /// Crée un magasin vide sur le support (tout ce qui y était est perdu). `id` : identifiant au hasard.
    pub fn formater(s: S, id: [u8; 16], date: u64) -> Resultat<Magasin<S>> {
        let blocs = s.blocs();
        if blocs < MIN_BLOCS {
            return Err(Erreur::TropPetit);
        }
        let mut m = Magasin {
            l: blocs - ENTETES,
            s,
            id,
            generation: 0,
            date_creation: date,
            debut: 0,
            fin: 0,
            numero: 1,
            index: BTreeMap::new(),
            journal: VecDeque::new(),
            instantanes: Vec::new(),
            nettoyages: 0,
            recopies: 0,
            haut: 0,
            menage: None,
            plancher: PLANCHER,
            pas: PAS,
            avance: None,
        };
        // Le premier bloc du journal ne doit pas ressembler à une transaction de ce magasin : effacé.
        if !m.s.ecrire(ENTETES, &[0u8; BLOC]) {
            return Err(Erreur::Support);
        }
        m.ecrire_entete()?;
        m.ecrire_entete()?;
        Ok(m)
    }

    /// Ouvre le magasin du support : relit le journal. Un magasin copié octet pour octet sur un support plus grand
    /// garde sa taille : le reste du support n'est pas utilisé (voir [`Magasin::copier`] pour l'agrandir).
    pub fn ouvrir(mut s: S) -> Resultat<Magasin<S>> {
        let blocs = s.blocs();
        if blocs < MIN_BLOCS {
            return Err(Erreur::TropPetit);
        }
        let mut meilleur: Option<[u8; BLOC]> = None;
        let mut magie = false;
        for k in 0..ENTETES {
            let mut b = [0u8; BLOC];
            if !s.lire(k, &mut b) {
                return Err(Erreur::Support);
            }
            if &b[0..8] != MAGIE_ENTETE {
                continue;
            }
            magie = true;
            if lu32(&b, BLOC - 4) != crc32c(0, &b[..BLOC - 4])
                || lu32(&b, 8) != VERSION
                || lu64(&b, 16) > blocs
                || lu64(&b, 16) < MIN_BLOCS
            {
                continue;
            }
            if meilleur.is_none_or(|m| lu64(&b, 40) > lu64(&m, 40)) {
                meilleur = Some(b);
            }
        }
        let Some(e) = meilleur else {
            return Err(if magie { Erreur::Corrompu } else { Erreur::PasUnMagasin });
        };
        let mut m = Magasin {
            l: lu64(&e, 16) - ENTETES,
            s,
            id: e[24..40].try_into().unwrap(),
            generation: lu64(&e, 40),
            date_creation: lu64(&e, 64),
            debut: lu64(&e, 48),
            fin: lu64(&e, 48),
            numero: lu64(&e, 56),
            index: BTreeMap::new(),
            journal: VecDeque::new(),
            instantanes: Vec::new(),
            nettoyages: 0,
            recopies: 0,
            haut: 0,
            menage: None,
            plancher: PLANCHER,
            pas: PAS,
            avance: None,
        };
        // Relecture du journal, en lisant d'avance.
        m.avance = Some((0, Vec::new()));
        loop {
            let Some((genre, donnees)) = m.lire_tr(m.fin, m.numero)? else { break };
            let n = (donnees.len() / BLOC) as u64;
            let (v, numero) = (m.fin, m.numero);
            m.appliquer(genre, v, numero, &donnees, false);
            m.journal.push_back(Tr { v, numero });
            m.fin += n;
            m.numero += 1;
            if m.fin - m.debut >= m.l {
                break;
            }
        }
        m.avance = None;
        m.instantanes = m.lire_liste_instantanes()?;
        m.elaguer_tout();
        Ok(m)
    }

    /// Rend le support.
    pub fn fermer(self) -> S {
        self.s
    }

    pub fn identifiant(&self) -> [u8; 16] {
        self.id
    }

    pub fn date_creation(&self) -> u64 {
        self.date_creation
    }

    /// Copie le magasin (clés, versions, instantanés) sur un autre support, plus grand ou plus petit pourvu que le
    /// journal y tienne : il en prend toute la place. `id` : l'identifiant de la copie, au hasard ; il doit être
    /// neuf, pour que rien de ce qui traîne sur ce support (une copie d'avant du même monde) ne puisse passer
    /// pour la suite du journal. Les entêtes viennent en dernier : une copie coupée n'est pas un magasin. Rend le
    /// nombre de blocs écrits.
    pub fn copier<T: Support>(&mut self, cible: &mut T, id: [u8; 16]) -> Resultat<u64> {
        let blocs = cible.blocs();
        if blocs < MIN_BLOCS {
            return Err(Erreur::TropPetit);
        }
        let l = blocs - ENTETES;
        if l < self.l && self.fin - self.debut > l * 3 / 4 {
            return Err(Erreur::TropPetit);
        }
        if !cible.ecrire(0, &vec![0u8; ENTETES as usize * BLOC]) || !cible.vider() {
            return Err(Erreur::Support);
        }
        self.avance = Some((0, Vec::new()));
        let r = self.copier_journal(cible, l, id);
        self.avance = None;
        let ecrits = r?;
        if !cible.vider() {
            return Err(Erreur::Support);
        }
        let numero = self.journal.front().map_or(self.numero, |t| t.numero);
        for g in 1..=ENTETES {
            if !cible.ecrire(g % ENTETES, &coder_entete(l, &id, g, 0, numero, self.date_creation)) || !cible.vider() {
                return Err(Erreur::Support);
            }
        }
        Ok(ecrits + ENTETES)
    }

    fn copier_journal<T: Support>(&mut self, cible: &mut T, l: u64, id: [u8; 16]) -> Resultat<u64> {
        let mut v = 0;
        // Les petites transactions sont écrites ensemble.
        let mut tampon: Vec<u8> = Vec::new();
        for k in 0..self.journal.len() {
            let tr = self.journal[k];
            let Some((_, mut t)) = self.lire_tr(tr.v, tr.numero)? else { return Err(Erreur::Corrompu) };
            let n = (t.len() / BLOC) as u64;
            if n > (l / 8).max(1) {
                return Err(Erreur::TropPetit);
            }
            t[8..24].copy_from_slice(&id);
            e64(&mut t, 24, v + (tampon.len() / BLOC) as u64);
            sceller(&mut t);
            tampon.extend_from_slice(&t);
            if tampon.len() >= AVANCE as usize * BLOC || k + 1 == self.journal.len() {
                if !cible.ecrire(ENTETES + v, &tampon) {
                    return Err(Erreur::Support);
                }
                v += (tampon.len() / BLOC) as u64;
                tampon.clear();
            }
        }
        Ok(v)
    }

    pub fn etat(&self) -> Etat {
        Etat {
            blocs: self.l + ENTETES,
            utilises: self.fin - self.debut,
            cles: self.index.iter().filter(|(c, e)| c.first() != Some(&0) && !e.versions.last().unwrap().supprime).count(),
            numero: self.numero - 1,
            nettoyages: self.nettoyages,
            recopies: self.recopies,
        }
    }

    // --- Lecture ---------------------------------------------------------------------------------------------

    /// La valeur d'une clé (dernière version).
    pub fn lire(&mut self, cle: &[u8]) -> Resultat<Option<Vec<u8>>> {
        let version = self.index.get(cle).and_then(|e| e.versions.last().copied());
        self.lire_version(version)
    }

    /// Donne à `f` la valeur de chacune de ces clés (celles qui existent), dans l'ordre du disque et non de la liste :
    /// les valeurs voisines sont lues d'un coup, ce qui évite un accès au disque par clé. Une valeur illisible est
    /// passée. Rend le nombre de valeurs données.
    pub fn lire_liste<'a>(&mut self, cles: impl Iterator<Item = &'a [u8]>, f: &mut dyn FnMut(&[u8], &[u8])) -> usize {
        let mut lieux: Vec<(Lieu, &[u8])> = cles
            .filter_map(|c| self.index.get(c).and_then(|e| e.versions.last()).filter(|v| !v.supprime).map(|v| (v.lieu, c)))
            .collect();
        lieux.sort_unstable_by_key(|(l, _)| (l.v, l.octet));
        // Les blocs d'une valeur : [premier, fin[.
        let place = |l: &Lieu| {
            let premier = l.v + u64::from(l.octet) / BLOC as u64;
            (premier, (l.v + (u64::from(l.octet) + u64::from(l.longueur)).div_ceil(BLOC as u64)).max(premier + 1))
        };
        let mut donnees = 0;
        let mut t: Vec<u8> = Vec::new();
        let mut i = 0;
        while i < lieux.len() {
            let (debut, mut fin) = place(&lieux[i].0);
            let mut j = i + 1;
            while j < lieux.len() {
                let (a, b) = place(&lieux[j].0);
                if a > fin + TROU || b.max(fin) - debut > AVANCE {
                    break;
                }
                fin = fin.max(b);
                j += 1;
            }
            t.resize((fin - debut) as usize * BLOC, 0);
            let lu = self.lire_v(debut, &mut t).is_ok();
            for (l, cle) in &lieux[i..j] {
                if lu {
                    let o = (l.v * BLOC as u64 + u64::from(l.octet) - debut * BLOC as u64) as usize;
                    f(cle, &t[o..o + l.longueur as usize]);
                } else if let Ok(v) = self.lire_lieu(*l) {
                    // Un secteur abîmé ne fait pas perdre les valeurs voisines.
                    f(cle, &v);
                } else {
                    continue;
                }
                donnees += 1;
            }
            i = j;
        }
        donnees
    }

    /// La valeur d'une clé dans un instantané.
    pub fn lire_instantane(&mut self, cle: &[u8], instantane: u64) -> Resultat<Option<Vec<u8>>> {
        if !self.instantanes.iter().any(|i| i.numero == instantane) {
            return Err(Erreur::Inconnu);
        }
        let version = self.version_a(cle, instantane);
        self.lire_version(version)
    }

    fn version_a(&self, cle: &[u8], numero: u64) -> Option<Version> {
        self.index.get(cle).and_then(|e| e.versions.iter().rev().find(|v| v.numero <= numero).copied())
    }

    fn lire_version(&mut self, version: Option<Version>) -> Resultat<Option<Vec<u8>>> {
        match version {
            Some(v) if !v.supprime => self.lire_lieu(v.lieu).map(Some),
            _ => Ok(None),
        }
    }

    /// Les clés qui commencent par `prefixe` (et existent), dans l'ordre.
    pub fn cles(&self, prefixe: &[u8]) -> Vec<Vec<u8>> {
        self.index
            .range(prefixe.to_vec()..)
            .take_while(|(c, _)| c.starts_with(prefixe))
            .filter(|(c, e)| c.first() != Some(&0) && !e.versions.last().unwrap().supprime)
            .map(|(c, _)| c.clone())
            .collect()
    }

    pub fn instantanes(&self) -> &[Instantane] {
        &self.instantanes
    }

    // --- Écriture --------------------------------------------------------------------------------------------

    /// Écrit une transaction ; quand elle rend, la transaction est sur le support. Rend son numéro.
    pub fn ecrire(&mut self, ops: &[Op], date: u64) -> Resultat<u64> {
        for op in ops {
            let (Op::Poser(c, _) | Op::Supprimer(c)) = op;
            if c.is_empty() || c.len() > CLE_MAX || c[0] == 0 {
                return Err(Erreur::CleInvalide);
            }
        }
        self.ecrire_ops(ops, date, false)
    }

    /// `reserve` : la transaction peut prendre la place gardée pour retirer un instantané (et ainsi libérer de la
    /// place quand le magasin est plein).
    fn ecrire_ops(&mut self, ops: &[Op], date: u64, reserve: bool) -> Resultat<u64> {
        let numero = self.numero;
        let liste: Vec<(u8, u64, &[u8], &[u8])> = ops
            .iter()
            .map(|op| match *op {
                Op::Poser(c, v) => (OP_POSER, numero, c, v),
                Op::Supprimer(c) => (OP_SUPPRIMER, numero, c, &[][..]),
            })
            .collect();
        let numero = self.ecrire_tr(TR_ECRITURE, &liste, date, reserve)?;
        if ops.iter().any(|op| matches!(op, Op::Poser(c, _) | Op::Supprimer(c) if *c == CLE_INSTANTANES)) {
            self.elaguer_tout();
        }
        Ok(numero)
    }

    /// Prend un instantané de l'état actuel ; rend son numéro.
    pub fn instantane(&mut self, nom: &str, date: u64) -> Resultat<u64> {
        let mut liste = self.instantanes.clone();
        let numero = self.numero - 1;
        if !liste.iter().any(|i| i.numero == numero) {
            liste.push(Instantane { numero, date, nom: String::from(nom) });
        }
        self.ecrire_liste_instantanes(liste, date, false)?;
        Ok(numero)
    }

    pub fn supprimer_instantane(&mut self, numero: u64, date: u64) -> Resultat<()> {
        if !self.instantanes.iter().any(|i| i.numero == numero) {
            return Err(Erreur::Inconnu);
        }
        let liste = self.instantanes.iter().filter(|i| i.numero != numero).cloned().collect();
        self.ecrire_liste_instantanes(liste, date, true)
    }

    /// Ramène toutes les clés à leur état de l'instantané (en une transaction, qui peut être annulée à son tour :
    /// rien n'est perdu). Rend le numéro de la transaction.
    pub fn revenir(&mut self, instantane: u64, date: u64) -> Resultat<u64> {
        if !self.instantanes.iter().any(|i| i.numero == instantane) {
            return Err(Erreur::Inconnu);
        }
        let mut changements: Vec<(Vec<u8>, Option<Vec<u8>>)> = Vec::new();
        let cles: Vec<Vec<u8>> = self.index.keys().filter(|c| c.first() != Some(&0)).cloned().collect();
        for c in cles {
            let maintenant = self.index[&c].versions.last().copied().unwrap();
            let alors = self.version_a(&c, instantane);
            let pareil = match alors {
                Some(a) => a.numero == maintenant.numero,
                None => maintenant.supprime,
            };
            if pareil {
                continue;
            }
            let valeur = self.lire_version(alors)?;
            if valeur.is_some() || !maintenant.supprime {
                changements.push((c, valeur));
            }
        }
        let ops: Vec<Op> = changements
            .iter()
            .map(|(c, v)| match v {
                Some(v) => Op::Poser(c, v),
                None => Op::Supprimer(c),
            })
            .collect();
        self.ecrire_ops(&ops, date, false)
    }

    fn lire_liste_instantanes(&mut self) -> Resultat<Vec<Instantane>> {
        let Some(d) = self.lire(CLE_INSTANTANES)? else { return Ok(Vec::new()) };
        let mut liste = Vec::new();
        let mut o = 0;
        while o + 18 <= d.len() {
            let (numero, date, n) = (lu64(&d, o), lu64(&d, o + 8), lu16(&d, o + 16) as usize);
            o += 18;
            if o + n > d.len() {
                break;
            }
            let nom = String::from_utf8_lossy(&d[o..o + n]).into_owned();
            o += n;
            liste.push(Instantane { numero, date, nom });
        }
        Ok(liste)
    }

    fn ecrire_liste_instantanes(&mut self, mut liste: Vec<Instantane>, date: u64, reserve: bool) -> Resultat<()> {
        liste.sort_by_key(|i| i.numero);
        let mut d = Vec::new();
        for i in &liste {
            let nom = &i.nom.as_bytes()[..i.nom.len().min(200)];
            d.extend_from_slice(&i.numero.to_le_bytes());
            d.extend_from_slice(&i.date.to_le_bytes());
            d.extend_from_slice(&(nom.len() as u16).to_le_bytes());
            d.extend_from_slice(nom);
        }
        self.ecrire_ops(&[Op::Poser(CLE_INSTANTANES, &d)], date, reserve)?;
        self.instantanes = liste;
        self.elaguer_tout();
        Ok(())
    }

    // --- Versions gardées --------------------------------------------------------------------------------------

    /// Ne garde que la dernière version et, pour chaque instantané, celle qu'il voit.
    fn elaguer(versions: &mut Vec<Version>, instantanes: &[Instantane]) {
        let n = versions.len();
        if n <= 1 {
            return;
        }
        let mut garder = vec![false; n];
        garder[n - 1] = true;
        for i in instantanes {
            if let Some(k) = versions.iter().rposition(|v| v.numero <= i.numero) {
                garder[k] = true;
            }
        }
        let mut k = 0;
        versions.retain(|_| {
            k += 1;
            garder[k - 1]
        });
    }

    fn elaguer_tout(&mut self) {
        for e in self.index.values_mut() {
            Self::elaguer(&mut e.versions, &self.instantanes);
        }
    }

    // --- Transactions sur le disque ----------------------------------------------------------------------------

    /// Bloc réel d'une position virtuelle.
    fn reel(&self, v: u64) -> u64 {
        ENTETES + v % self.l
    }

    /// Lit `tampon.len() / BLOC` blocs à partir de la position virtuelle `v` (le journal fait le tour).
    fn lire_v(&mut self, v: u64, tampon: &mut [u8]) -> Resultat<()> {
        let n = (tampon.len() / BLOC) as u64;
        if let Some((debut, mut d)) = self.avance.take() {
            let dans = |debut: u64, d: &Vec<u8>| v >= debut && v + n <= debut + (d.len() / BLOC) as u64;
            if !dans(debut, &d) {
                // La fin de ce qui est déjà lu resservira.
                let lus = (d.len() / BLOC) as u64;
                let garde = if v >= debut && v < debut + lus { debut + lus - v } else { 0 };
                d.drain(..(lus - garde) as usize * BLOC);
                d.resize(n.max(AVANCE).min(self.l).max(garde) as usize * BLOC, 0);
                if let Err(e) = self.lire_disque(v + garde, &mut d[garde as usize * BLOC..]) {
                    self.avance = Some((0, Vec::new()));
                    return Err(e);
                }
                self.avance = Some((v, d));
            } else {
                self.avance = Some((debut, d));
            }
            let (debut, d) = self.avance.as_ref().unwrap();
            let o = (v - debut) as usize * BLOC;
            tampon.copy_from_slice(&d[o..o + tampon.len()]);
            return Ok(());
        }
        self.lire_disque(v, tampon)
    }

    fn lire_disque(&mut self, v: u64, tampon: &mut [u8]) -> Resultat<()> {
        let n = (tampon.len() / BLOC) as u64;
        let avant_tour = (self.l - v % self.l).min(n) as usize;
        let (a, b) = tampon.split_at_mut(avant_tour * BLOC);
        if !self.s.lire(self.reel(v), a) || (!b.is_empty() && !self.s.lire(ENTETES, b)) {
            return Err(Erreur::Support);
        }
        Ok(())
    }

    fn ecrire_v(&mut self, v: u64, donnees: &[u8]) -> Resultat<()> {
        let n = (donnees.len() / BLOC) as u64;
        let avant_tour = (self.l - v % self.l).min(n) as usize;
        let (a, b) = donnees.split_at(avant_tour * BLOC);
        if !self.s.ecrire(self.reel(v), a) || (!b.is_empty() && !self.s.ecrire(ENTETES, b)) {
            return Err(Erreur::Support);
        }
        Ok(())
    }

    fn lire_lieu(&mut self, lieu: Lieu) -> Resultat<Vec<u8>> {
        let premier = lieu.octet as usize / BLOC;
        let fin = (lieu.octet + lieu.longueur) as usize;
        let blocs = fin.div_ceil(BLOC).max(premier + 1) - premier;
        let mut t = vec![0u8; blocs * BLOC];
        self.lire_v(lieu.v + premier as u64, &mut t)?;
        let debut = lieu.octet as usize - premier * BLOC;
        t.truncate(debut + lieu.longueur as usize);
        t.drain(..debut);
        Ok(t)
    }

    /// La transaction attendue à la position `v` avec ce numéro, si elle est là et intacte : (genre, blocs).
    fn lire_tr(&mut self, v: u64, numero: u64) -> Resultat<Option<(u32, Vec<u8>)>> {
        let mut t = vec![0u8; BLOC];
        self.lire_v(v, &mut t)?;
        if &t[0..4] != MAGIE_TR || t[8..24] != self.id || lu64(&t, 24) != v || lu64(&t, 32) != numero {
            return Ok(None);
        }
        let genre = lu32(&t, 4);
        let (n, charge) = (u64::from(lu32(&t, 40)), lu32(&t, 44) as usize);
        if n == 0 || n > self.max_blocs() || TETE + charge > n as usize * BLOC || !matches!(genre, TR_ECRITURE | TR_RECOPIE) {
            return Ok(None);
        }
        if n > 1 {
            t.resize(n as usize * BLOC, 0);
            self.lire_v(v + 1, &mut t[BLOC..])?;
        }
        let somme = crc32c(crc32c(0, &t[..56]), &t[TETE..TETE + charge]);
        if somme != lu32(&t, 56) || Self::lire_ops(&t[TETE..TETE + charge]).is_none() {
            return Ok(None);
        }
        Ok(Some((genre, t)))
    }

    /// Les opérations d'une charge (positions relatives à la transaction).
    fn lire_ops(charge: &[u8]) -> Option<Vec<OpLue>> {
        let mut ops = Vec::new();
        let mut o = 0;
        while o < charge.len() {
            if o + TETE_OP > charge.len() {
                return None;
            }
            let genre = charge[o];
            let version = lu64(charge, o + 1);
            let lc = lu16(charge, o + 9) as usize;
            let lv = lu32(charge, o + 11) as usize;
            let fin = o.checked_add(TETE_OP + lc)?.checked_add(lv)?;
            if fin > charge.len() || !matches!(genre, OP_POSER | OP_SUPPRIMER) || lc == 0 {
                return None;
            }
            let c = TETE + o + TETE_OP;
            ops.push(OpLue { genre, version, cle: (c, c + lc), valeur: (c + lc, c + lc + lv), debut: TETE + o });
            o = fin;
        }
        Some(ops)
    }

    /// Le plus grand nombre de blocs d'une transaction.
    fn max_blocs(&self) -> u64 {
        (self.l / 8).max(1)
    }

    /// Tient compte d'une transaction (écrite ou relue) dans l'index. Pendant la relecture, rien n'est élagué :
    /// la liste des instantanés n'est connue qu'à la fin.
    fn appliquer(&mut self, genre: u32, v: u64, numero: u64, t: &[u8], elaguer: bool) {
        let charge = lu32(t, 44) as usize;
        for op in Self::lire_ops(&t[TETE..TETE + charge]).unwrap_or_default() {
            let version = if genre == TR_ECRITURE { numero } else { op.version };
            let supprime = op.genre == OP_SUPPRIMER;
            let lieu = if supprime {
                Lieu { v, octet: op.debut as u32, longueur: 0 }
            } else {
                Lieu { v, octet: op.valeur.0 as u32, longueur: (op.valeur.1 - op.valeur.0) as u32 }
            };
            let e = self.index.entry(t[op.cle.0..op.cle.1].to_vec()).or_default();
            e.enregistrements += 1;
            match e.versions.binary_search_by_key(&version, |x| x.numero) {
                // Même clé deux fois dans une transaction : la dernière opération compte.
                Ok(k) => e.versions[k] = Version { numero: version, lieu, supprime },
                Err(k) => e.versions.insert(k, Version { numero: version, lieu, supprime }),
            }
            if elaguer && genre == TR_ECRITURE {
                Self::elaguer(&mut e.versions, &self.instantanes);
            }
        }
    }

    /// Prépare les blocs d'une transaction.
    fn coder(&self, genre: u32, v: u64, numero: u64, ops: &[(u8, u64, &[u8], &[u8])], date: u64) -> Vec<u8> {
        let charge: usize = ops.iter().map(|o| TETE_OP + o.2.len() + o.3.len()).sum();
        let n = (TETE + charge).div_ceil(BLOC);
        let mut t = vec![0u8; n * BLOC];
        t[0..4].copy_from_slice(MAGIE_TR);
        e32(&mut t, 4, genre);
        t[8..24].copy_from_slice(&self.id);
        e64(&mut t, 24, v);
        e64(&mut t, 32, numero);
        e32(&mut t, 40, n as u32);
        e32(&mut t, 44, charge as u32);
        e64(&mut t, 48, date);
        let mut o = TETE;
        for &(g, version, c, val) in ops {
            t[o] = g;
            e64(&mut t, o + 1, version);
            t[o + 9..o + 11].copy_from_slice(&(c.len() as u16).to_le_bytes());
            e32(&mut t, o + 11, val.len() as u32);
            o += TETE_OP;
            t[o..o + c.len()].copy_from_slice(c);
            o += c.len();
            t[o..o + val.len()].copy_from_slice(val);
            o += val.len();
        }
        sceller(&mut t);
        t
    }

    fn blocs_pour(ops: &[(u8, u64, &[u8], &[u8])]) -> u64 {
        let charge: usize = ops.iter().map(|o| TETE_OP + o.2.len() + o.3.len()).sum();
        (TETE + charge).div_ceil(BLOC) as u64
    }

    /// Écrit une transaction au bout du journal (en nettoyant d'abord s'il le faut), la vide sur le support et
    /// en tient compte. Rend son numéro.
    fn ecrire_tr(&mut self, genre: u32, ops: &[(u8, u64, &[u8], &[u8])], date: u64, reserve: bool) -> Resultat<u64> {
        let n = Self::blocs_pour(ops);
        if n > self.max_blocs() {
            return Err(Erreur::TropGros);
        }
        // Un huitième du journal reste libre pour les nettoyages : de quoi déplacer n'importe quelle transaction.
        // Les écritures ordinaires laissent en plus une marge pour retirer des instantanés ; ces retraits
        // nettoient pour rendre le huitième, et n'y touchent que s'il le faut vraiment.
        let libre = self.l - self.max_blocs();
        let ordinaire = libre - (self.l / 64).max(2);
        let limite = if genre == TR_ECRITURE && !reserve { ordinaire } else { self.l };
        if genre == TR_ECRITURE {
            self.entretenir(n, date, if reserve { libre } else { ordinaire }, reserve)?;
        }
        if self.fin + n - self.debut > limite {
            return Err(Erreur::Plein);
        }
        let (v, numero) = (self.fin, self.numero);
        let t = self.coder(genre, v, numero, ops, date);
        self.ecrire_v(v, &t)?;
        if !self.s.vider() {
            return Err(Erreur::Support);
        }
        self.appliquer(genre, v, numero, &t, true);
        self.journal.push_back(Tr { v, numero });
        self.fin += n;
        self.numero += 1;
        Ok(numero)
    }

    /// Blocs qu'occuperait ce qui est vivant, bien rangé.
    fn vivant(&self) -> u64 {
        let octets: u64 =
            self.index.iter().map(|(c, e)| e.versions.iter().map(|v| (TETE_OP + c.len()) as u64 + u64::from(v.lieu.longueur)).sum::<u64>()).sum();
        octets.div_ceil(BLOC as u64)
    }

    /// Taille de journal permise avant de nettoyer.
    fn seuil(&self) -> u64 {
        (2 * self.vivant()).max(self.plancher).min(self.l * 3 / 4)
    }

    /// Avant une écriture de `n` blocs : un pas de nettoyage si le journal est devenu trop long, et ce qu'il faut
    /// pour qu'elle tienne dans `limite` (sans rien tenter si ce qui est vivant n'y tiendrait pas, sauf `insister` :
    /// un magasin plein ne relit pas tout son journal à chaque refus).
    fn entretenir(&mut self, n: u64, date: u64, limite: u64, insister: bool) -> Resultat<()> {
        if self.menage.is_none() && self.fin + n - self.debut > self.haut {
            self.haut = self.seuil();
            if self.fin + n - self.debut > self.haut {
                self.menage = Some((self.haut * 2 / 3, self.fin));
            }
        }
        if let Some((vise, jusqua)) = self.menage {
            // Quatre fois ce qui s'écrit : le nettoyage finit toujours par rattraper les écritures.
            let avant = self.debut;
            self.nettoyer(n, date, Some(vise), jusqua, self.pas.max(4 * n))?;
            let taille = self.fin + n - self.debut;
            if taille <= vise || self.debut == avant || self.journal.front().is_none_or(|t| t.v >= jusqua) {
                self.menage = None;
                // Mal rangé (beaucoup de petites valeurs) : on attend qu'il grossisse un peu avant de recommencer.
                self.haut = self.seuil().max(taille + taille / 8).min(self.l * 3 / 4);
            }
        }
        // Pas assez de place : un tour complet du journal, au plus.
        if self.fin + n - self.debut > limite && (insister || self.vivant() + n <= limite) {
            let jusqua = self.fin;
            while self.fin + n - self.debut > limite && self.journal.front().is_some_and(|t| t.v < jusqua) {
                let avant = self.debut;
                self.nettoyer(n, date, Some(limite), jusqua, self.pas)?;
                if self.debut == avant {
                    break;
                }
            }
        }
        Ok(())
    }

    /// Libère le début du journal : les transactions placées avant `jusqua`, jusqu'à ce que le journal et une
    /// transaction de `n` blocs tiennent dans `vise` blocs (s'il est donné) ou que `pas` blocs aient été relus.
    ///
    /// Ce qui est vivant est recopié, jamais en plus de place que dans l'original : un nettoyage n'occupe jamais
    /// plus de place qu'il n'en libère. Les restes de plusieurs transactions sont réunis.
    fn nettoyer(&mut self, n: u64, date: u64, vise: Option<u64>, jusqua: u64, pas: u64) -> Resultat<()> {
        // Les recopies vont au bout du journal, dans la place que l'entête donne déjà pour libre.
        let place = self.l - (self.fin - self.debut);
        let mut recopies: Vec<Vec<Recopie>> = Vec::new();
        // Octets de charge du dernier groupe.
        let mut charge_groupe = 0usize;
        let mut taille_recopies = 0u64;
        let mut lus = 0;
        while let Some(&tr) = self.journal.front() {
            if tr.v >= jusqua || lus >= pas || vise.is_some_and(|x| self.fin - tr.v + taille_recopies + n <= x) {
                break;
            }
            let Some((genre, t)) = self.lire_tr(tr.v, tr.numero)? else { return Err(Erreur::Corrompu) };
            let charge = lu32(&t, 44) as usize;
            let ops = Self::lire_ops(&t[TETE..TETE + charge]).unwrap_or_default();
            // Enregistrements de chaque clé dans cette transaction.
            let mut ici: BTreeMap<&[u8], u32> = BTreeMap::new();
            for op in &ops {
                *ici.entry(&t[op.cle.0..op.cle.1]).or_default() += 1;
            }
            let mut a_recopier: Vec<Recopie> = Vec::new();
            let mut a_oublier = Vec::new();
            for op in &ops {
                let cle = &t[op.cle.0..op.cle.1];
                let Some(e) = self.index.get(cle) else { continue };
                let version = if genre == TR_ECRITURE { tr.numero } else { op.version };
                let octet = if op.genre == OP_SUPPRIMER { op.debut } else { op.valeur.0 } as u32;
                let Some(x) = e.versions.iter().find(|x| x.numero == version && x.lieu.v == tr.v && x.lieu.octet == octet) else {
                    continue;
                };
                if x.supprime && e.versions.len() == 1 && e.enregistrements == ici[cle] {
                    // Suppression dont plus rien ne reste derrière : la clé est oubliée.
                    a_oublier.push(cle);
                    continue;
                }
                a_recopier.push(Recopie {
                    cle: cle.to_vec(),
                    version,
                    supprime: x.supprime,
                    valeur: t[op.valeur.0..op.valeur.1].to_vec(),
                });
            }
            let charge: usize = a_recopier.iter().map(|r| TETE_OP + r.cle.len() + r.valeur.len()).sum();
            let taille = if a_recopier.is_empty() { 0 } else { (TETE + charge).div_ceil(BLOC) as u64 };
            if taille_recopies + taille > place {
                break;
            }
            for (cle, k) in ici {
                if let Some(e) = self.index.get_mut(cle) {
                    e.enregistrements -= k;
                }
            }
            for cle in a_oublier {
                self.index.remove(cle);
            }
            taille_recopies += taille;
            lus += (t.len() / BLOC) as u64;
            if !a_recopier.is_empty() {
                let max = RECOPIE_MAX.min(self.pas).min(self.max_blocs()) as usize * BLOC;
                match recopies.last_mut() {
                    Some(g) if TETE + charge_groupe + charge <= max => {
                        g.append(&mut a_recopier);
                        charge_groupe += charge;
                    }
                    _ => {
                        recopies.push(a_recopier);
                        charge_groupe = charge;
                    }
                }
            }
            self.journal.pop_front();
        }
        let debut = self.journal.front().map_or(self.fin, |t| t.v);
        if debut == self.debut {
            return Ok(());
        }
        for groupe in &recopies {
            let ops: Vec<(u8, u64, &[u8], &[u8])> = groupe
                .iter()
                .map(|r| (if r.supprime { OP_SUPPRIMER } else { OP_POSER }, r.version, &r.cle[..], &r.valeur[..]))
                .collect();
            self.ecrire_tr(TR_RECOPIE, &ops, date, true)?;
            self.recopies += groupe.len() as u64;
        }
        // Puis l'entête : le journal commence à la plus ancienne transaction gardée.
        let (debut, numero) = self.journal.front().map_or((self.fin, self.numero), |t| (t.v, t.numero));
        let ancien = self.debut;
        self.debut = debut;
        if let Err(e) = self.ecrire_entete_numero(numero) {
            self.debut = ancien;
            return Err(e);
        }
        self.nettoyages += 1;
        Ok(())
    }

    /// Efface le passé : les instantanés sont retirés, ce qui est vivant est recopié au bout du journal et tout ce
    /// que le magasin a écrit d'autre est mis à zéro (pas la fin d'un grand disque où il n'est jamais allé). Ensuite, une valeur remplacée ou supprimée ne reste nulle part sur le
    /// support (le chiffrement d'un monde qui ne l'était pas ne laisse pas de copie en clair). Rend le nombre de
    /// blocs effacés. Sûr à toute coupure : ce n'est qu'une suite de nettoyages, puis l'effacement de la place
    /// libre (que l'entête ne désigne pas).
    pub fn effacer_passe(&mut self, date: u64) -> Resultat<u64> {
        if !self.instantanes.is_empty() {
            self.ecrire_liste_instantanes(Vec::new(), date, true)?;
        }
        let jusqua = self.fin;
        while self.journal.front().is_some_and(|t| t.v < jusqua) {
            let avant = self.debut;
            self.nettoyer(0, date, None, jusqua, self.pas)?;
            if self.debut == avant {
                return Err(Erreur::Plein);
            }
        }
        let zero = vec![0u8; BLOC * 64];
        let (mut v, fin) = (self.fin, self.debut + self.l);
        let mut effaces = 0;
        while v < fin {
            if v < self.l && v >= self.fin + TRAINE {
                // Premier tour : le journal n'est jamais venu ici.
                v = self.l;
                continue;
            }
            let n = (fin - v).min(64);
            self.ecrire_v(v, &zero[..n as usize * BLOC])?;
            v += n;
            effaces += n;
        }
        if !self.s.vider() {
            return Err(Erreur::Support);
        }
        Ok(effaces)
    }

    fn ecrire_entete(&mut self) -> Resultat<()> {
        let numero = self.journal.front().map_or(self.numero, |t| t.numero);
        self.ecrire_entete_numero(numero)
    }

    /// Écrit l'entête suivant (à la place du plus ancien des deux) et le vide sur le support.
    fn ecrire_entete_numero(&mut self, numero: u64) -> Resultat<()> {
        let g = self.generation + 1;
        let b = coder_entete(self.l, &self.id, g, self.debut, numero, self.date_creation);
        if !self.s.ecrire(g % ENTETES, &b) || !self.s.vider() {
            return Err(Erreur::Support);
        }
        self.generation = g;
        Ok(())
    }
}
