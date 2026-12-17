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

/// La partition vue en blocs de 4096 octets.
pub struct SupportDisque {
    disque: Arc<Disque>,
    par_bloc: u64,
}

impl Support for SupportDisque {
    fn blocs(&self) -> u64 {
        self.disque.secteurs / self.par_bloc
    }
    fn lire(&mut self, bloc: u64, tampon: &mut [u8]) -> bool {
        self.disque.lire(bloc * self.par_bloc, tampon).is_ok()
    }
    fn ecrire(&mut self, bloc: u64, donnees: &[u8]) -> bool {
        self.disque.ecrire(bloc * self.par_bloc, donnees).is_ok()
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

/// Copie le magasin ouvert, bloc à bloc, au secteur `lba` du disque `cible` (rien ne l'écrit pendant ce temps).
/// Rend le nombre de secteurs copiés.
pub fn copier(cible: &Disque, lba: u64, secteurs: u64) -> Result<u64, &'static str> {
    let g = MAGASIN.prendre();
    let o = g.as_ref().ok_or("pas de magasin")?;
    let source = &o.m.support().disque;
    if source.taille_secteur != cible.taille_secteur {
        return Err("tailles de secteur differentes");
    }
    let total = source.secteurs;
    if total > secteurs || lba + total > cible.secteurs {
        return Err("place insuffisante");
    }
    let morceau = 256 * 4096 / u64::from(source.taille_secteur);
    let mut t = alloc::vec![0u8; (morceau * u64::from(source.taille_secteur)) as usize];
    let mut fait = 0;
    while fait < total {
        let k = (total - fait).min(morceau);
        let octets = (k * u64::from(source.taille_secteur)) as usize;
        source.lire(fait, &mut t[..octets]).map_err(|_| "lecture impossible")?;
        cible.ecrire(lba + fait, &t[..octets]).map_err(|_| "ecriture impossible")?;
        fait += k;
    }
    cible.vider().map_err(|_| "ecriture impossible")?;
    Ok(total)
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
    let ts = u64::from(d.taille_secteur);
    if ts == 0 || BLOC as u64 % ts != 0 {
        journal!("Magasin : secteurs de {} octets, non pris en charge\n", ts);
        return;
    }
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
    let support = SupportDisque { disque: d.clone(), par_bloc: BLOC as u64 / ts };
    let debut = horloge::ns();
    let m = match Magasin::ouvrir(support) {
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
            let support = SupportDisque { disque: d.clone(), par_bloc: BLOC as u64 / ts };
            match Magasin::formater(support, identifiant(), date()) {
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
