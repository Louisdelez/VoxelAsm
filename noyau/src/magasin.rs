//! Le magasin du monde sur sa partition (type MBR 0x7F ou GPT `partitions::MAGASIN_GPT`) : ouvert quand le disque
//! arrive, préparé s'il est neuf (ses deux premiers blocs entièrement à zéro), oublié quand le disque part. Un seul
//! magasin à la fois : celui du disque de démarrage s'il en a un (même trouvé après un autre, tant que personne ne
//! s'est servi du premier), sinon le premier trouvé.

extern crate alloc;

use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, Ordering};

use magasin::{BLOC, Erreur, Magasin, Op, Support};

use crate::disques::{self, Disque};
use crate::partitions::Partition;
use crate::taches::Exclusif;
use crate::{horloge, rtc};

/// Une partition (ou une partie d'un disque entier) vue en blocs de 4096 octets.
pub struct SupportDisque {
    disque: Arc<Disque>,
    /// Son premier secteur sur `disque`.
    debut: u64,
    blocs: u64,
    par_bloc: u64,
}

impl SupportDisque {
    /// `None` : des secteurs dont la taille ne convient pas.
    fn new(disque: &Arc<Disque>, debut: u64, secteurs: u64) -> Option<SupportDisque> {
        let ts = u64::from(disque.taille_secteur);
        if ts == 0 || BLOC as u64 % ts != 0 {
            return None;
        }
        let par_bloc = BLOC as u64 / ts;
        Some(SupportDisque { disque: disque.clone(), debut, blocs: secteurs / par_bloc, par_bloc })
    }
}

impl Support for SupportDisque {
    fn blocs(&self) -> u64 {
        self.blocs
    }
    fn lire(&mut self, bloc: u64, tampon: &mut [u8]) -> bool {
        self.disque.lire(self.debut + bloc * self.par_bloc, tampon).is_ok()
    }
    fn ecrire(&mut self, bloc: u64, donnees: &[u8]) -> bool {
        self.disque.ecrire(self.debut + bloc * self.par_bloc, donnees).is_ok()
    }
    fn vider(&mut self) -> bool {
        self.disque.vider().is_ok()
    }
}

struct Ouvert {
    m: Magasin<SupportDisque>,
    /// Disque entier qui le porte.
    disque: u32,
    /// Sur le disque de démarrage.
    demarrage: bool,
}

static MAGASIN: Exclusif<Option<Ouvert>> = Exclusif::new(None);
/// Quelqu'un s'est servi du magasin ouvert : il ne sera plus remplacé.
static UTILISE: AtomicBool = AtomicBool::new(false);

/// Le magasin, s'il y en a un : `f` est appelé avec lui (les autres attendent).
pub fn avec<R>(f: impl FnOnce(&mut Magasin<SupportDisque>) -> R) -> Option<R> {
    let mut g = MAGASIN.prendre();
    UTILISE.store(true, Ordering::Relaxed);
    g.as_mut().map(|o| f(&mut o.m))
}

/// Le disque entier qui porte le magasin ouvert.
pub fn disque() -> Option<u32> {
    MAGASIN.prendre().as_ref().map(|o| o.disque)
}

/// Copie le magasin ouvert dans la place donnée du disque `cible` (rien ne l'écrit pendant ce temps) : il en prend
/// toute la taille. La copie est rouverte et comparée. Rend (secteurs de la copie, octets écrits).
pub fn copier(cible: &Arc<Disque>, lba: u64, secteurs: u64) -> Result<(u64, u64), &'static str> {
    let mut g = MAGASIN.prendre();
    let o = g.as_mut().ok_or("pas de magasin")?;
    if lba.checked_add(secteurs).is_none_or(|fin| fin > cible.secteurs) {
        return Err("place insuffisante");
    }
    let mut support = SupportDisque::new(cible, lba, secteurs).ok_or("secteurs non pris en charge")?;
    let ecrits = o.m.copier(&mut support, identifiant()).map_err(|e| match e {
        Erreur::TropPetit => "place insuffisante",
        Erreur::Corrompu => "magasin abime",
        _ => "lecture ou ecriture impossible",
    })?;
    let (blocs, par_bloc) = (support.blocs, support.par_bloc);
    let copie = Magasin::ouvrir(support).map_err(|_| "copie illisible")?.etat();
    let source = o.m.etat();
    if (copie.cles, copie.numero, copie.utilises) != (source.cles, source.numero, source.utilises) {
        return Err("copie differente");
    }
    Ok((blocs * par_bloc, ecrits * BLOC as u64))
}

pub fn present() -> bool {
    MAGASIN.prendre().is_some()
}

/// Date des transactions : secondes depuis 1970 (0 si l'horloge n'est pas lisible).
pub fn date() -> u64 {
    rtc::maintenant_secondes()
}

fn identifiant() -> [u8; 16] {
    let mut id = [0u8; 16];
    for (i, morceau) in id.chunks_mut(8).enumerate() {
        let x = crate::monde::aleatoire() ^ (horloge::ns().rotate_left(17 * i as u32));
        morceau.copy_from_slice(&x.to_le_bytes());
    }
    id
}

/// Une partition du magasin vient d'arriver (`demarrage` : sur le disque de démarrage).
pub fn brancher(p: &Partition, demarrage: bool) {
    let d = &p.disque;
    let parent = d.partition.map_or(d.numero, |x| x.0);
    let support = || SupportDisque::new(d, 0, d.secteurs);
    let Some(premier) = support() else {
        journal!("Magasin : secteurs de {} octets, non pris en charge\n", d.taille_secteur);
        return;
    };
    let mut g = MAGASIN.prendre();
    if let Some(o) = g.as_ref() {
        if demarrage && !o.demarrage && !UTILISE.load(Ordering::Relaxed) {
            journal!("Magasin : celui du disque de demarrage ({}) passe avant celui du disque {}\n", parent, o.disque);
            *g = None;
        } else {
            journal!("Magasin : un autre magasin est déjà ouvert, disque {} partition {} laissée\n", parent, p.numero);
            return;
        }
    }
    let debut = horloge::ns();
    let m = match Magasin::ouvrir(premier) {
        Ok(m) => {
            let e = m.etat();
            journal!(
                "Magasin : ouvert, disque {} partition {}, {} ({} transactions, {} cles, {} instantanes, journal plein a {}%, {} ms)\n",
                parent,
                p.numero,
                disques::taille_lisible(e.blocs * BLOC as u64),
                e.numero,
                e.cles,
                m.instantanes().len(),
                e.utilises * 100 / e.blocs.max(1),
                (horloge::ns() - debut) / 1_000_000
            );
            m
        }
        Err(Erreur::PasUnMagasin) => {
            // Neuf seulement si ses deux premiers blocs sont vides : on n'écrase jamais des données.
            let mut t = alloc::vec![0u8; 2 * BLOC];
            if d.lire(0, &mut t).is_err() || t.iter().any(|&o| o != 0) {
                journal!("Magasin : partition {} du disque {} pas vide, laissée telle quelle\n", p.numero, parent);
                return;
            }
            match Magasin::formater(support().unwrap(), identifiant(), date()) {
                Ok(m) => {
                    journal!(
                        "Magasin : prepare (neuf), disque {} partition {}, {}\n",
                        parent,
                        p.numero,
                        disques::taille_lisible(d.octets())
                    );
                    m
                }
                Err(e) => {
                    journal!("Magasin : impossible de le preparer ({:?})\n", e);
                    return;
                }
            }
        }
        Err(e) => {
            journal!("Magasin : disque {} partition {} illisible ({:?})\n", parent, p.numero, e);
            return;
        }
    };
    *g = Some(Ouvert { m, disque: parent, demarrage });
}

/// Un disque est parti : le magasin aussi s'il était dessus.
pub fn retirer(numero: u32) {
    let mut g = MAGASIN.prendre();
    if g.as_ref().is_some_and(|o| o.disque == numero) {
        *g = None;
        journal!("Magasin : retiré avec son disque\n");
    }
}

/// Écrit une transaction codée (format de `services`). Rend son numéro.
pub fn ecrire_code(mut ops: &[u8]) -> Result<u64, Erreur> {
    let mut liste = Vec::new();
    while !ops.is_empty() {
        let Some((genre, cle, valeur)) = services::lire_op(&mut ops) else { return Err(Erreur::CleInvalide) };
        liste.push(if genre == services::POSER { Op::Poser(cle, valeur) } else { Op::Supprimer(cle) });
    }
    avec(|m| m.ecrire(&liste, date())).unwrap_or(Err(Erreur::Support))
}

/// Prend un instantané nommé ; retire les plus anciens de ce nom au-delà de `garder`.
pub fn instantane(nom: &str, garder: usize) -> Result<u64, Erreur> {
    avec(|m| {
        let numero = m.instantane(nom, date())?;
        let memes: Vec<u64> = m.instantanes().iter().filter(|i| i.nom == nom).map(|i| i.numero).collect();
        for &ancien in memes.iter().take(memes.len().saturating_sub(garder.max(1))) {
            m.supprimer_instantane(ancien, date())?;
        }
        Ok(numero)
    })
    .unwrap_or(Err(Erreur::Support))
}

// --- Essai de coupure de courant (option `test-coupure`) ----------------------------------------------------------

fn valeur_essai(i: u64) -> Vec<u8> {
    let n = (i * 7919 % 9000) as usize;
    (0..n).map(|k| (i as usize * 31 + k * 7) as u8).collect()
}

/// Vérifie ce qu'ont laissé les essais précédents puis écrit sans fin des transactions numérotées ; le test
/// QEMU coupe la machine n'importe quand et vérifie au démarrage suivant que rien de validé n'est perdu.
pub fn essai_coupure() {
    let compteur = avec(|m| m.lire(b"essai/compteur")).and_then(|r| r.ok()).flatten();
    let c = compteur.map_or(0, |v| u64::from_le_bytes(v[..8].try_into().unwrap_or([0; 8])));
    let mut coherent = true;
    for j in 0..50u64 {
        let cle = alloc::format!("essai/{j}");
        let lu = avec(|m| m.lire(cle.as_bytes())).and_then(|r| r.ok()).flatten();
        // La dernière transaction i (1 <= i <= c) avec i % 50 == j, s'il y en a une.
        let attendu = if c >= j {
            let i = c - (c - j) % 50;
            (i >= 1).then(|| valeur_essai(i))
        } else {
            None
        };
        if lu != attendu {
            journal!("Magasin : essai INCOHERENT, cle {} (compteur {})\n", j, c);
            coherent = false;
        }
    }
    if coherent {
        journal!("Magasin : essai coherent, compteur {}\n", c);
    }
    let mut i = c + 1;
    loop {
        let cle = alloc::format!("essai/{}", i % 50);
        let v = valeur_essai(i);
        let ops = [Op::Poser(b"essai/compteur", &i.to_le_bytes()), Op::Poser(cle.as_bytes(), &v)];
        match avec(|m| m.ecrire(&ops, date())) {
            Some(Ok(_)) => journal!("Magasin : essai {} valide\n", i),
            r => {
                journal!("Magasin : essai {} refuse ({:?})\n", i, r);
                return;
            }
        }
        i += 1;
    }
}
