//! Stockage : quand un disque arrive (au démarrage ou à chaud, clé USB), ses partitions sont cherchées et ses
//! volumes FAT32 montés ; quand il part, ses volumes sont oubliés. Retrouve aussi le volume de démarrage.

extern crate alloc;

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, Ordering};

use demarrage::VolumeDemarrage;

use crate::disques::{self, Disque};
use crate::fat::{self, Volume};
use crate::partitions::{self, Partition};
use crate::taches::Signal;
use crate::verrou::{UneFois, Verrou};

struct Monte {
    partition: Partition,
    volume: Arc<Volume>,
}

static MONTES: Verrou<Vec<Monte>> = Verrou::new(Vec::new());
static DEMARRAGE: UneFois<Arc<Volume>> = UneFois::new();
/// Le chemin UEFI du volume de démarrage, connu avant que les disques arrivent.
static CHEMIN_DEMARRAGE: UneFois<VolumeDemarrage> = UneFois::new();
/// Les disques déjà explorés (ou en train de l'être) : une clé USB arrive toute seule, par sa propre tâche.
static EXPLORES: Verrou<Vec<u32>> = Verrou::new(Vec::new());
/// Le disque de démarrage est exploré jusqu'au bout : volume monté, et magasin ouvert s'il en a un.
static DEMARRAGE_PRET: AtomicBool = AtomicBool::new(false);
static ARRIVEE: Signal = Signal::new();

pub fn regler_demarrage(vd: &VolumeDemarrage) {
    CHEMIN_DEMARRAGE.poser(*vd);
}

fn est_demarrage(p: &Partition, vd: &VolumeDemarrage) -> bool {
    vd.genre_signature != 0
        && p.genre_signature == vd.genre_signature
        && p.signature == vd.signature
        && (vd.genre_signature == 2 || p.debut == vd.debut)
}

/// Un disque entier vient d'arriver : partitions, volumes. Rend les volumes montés (aucun s'il est déjà exploré).
pub fn brancher(d: &Arc<Disque>) -> Vec<Arc<Volume>> {
    let mut v = Vec::new();
    {
        let mut e = EXPLORES.prendre();
        if e.contains(&d.numero) {
            return v;
        }
        e.push(d.numero);
    }
    let liste = partitions::explorer(d);
    // Le disque d'où le système a démarré : son magasin passe avant celui d'une clé restée branchée.
    let demarrage = CHEMIN_DEMARRAGE.lire().is_some_and(|vd| liste.iter().any(|p| est_demarrage(p, vd)));
    for p in liste {
        if p.magasin() {
            crate::magasin::brancher(&p, demarrage);
            continue;
        }
        let Some(vol) = fat::monter(&p.disque) else { continue };
        let libre = vol.libre().map_or(String::from("?"), disques::taille_lisible);
        crate::journal!(
            "Volume {} : FAT32, disque {} partition {}, {} libres sur {}\n",
            vol.nom,
            d.numero,
            p.numero,
            libre,
            disques::taille_lisible(vol.taille())
        );
        if let Ok(liste) = vol.lister("/") {
            let noms: Vec<_> = liste.iter().filter(|e| !e.cache()).map(|e| if e.dossier { alloc::format!("{}/", e.nom) } else { e.nom.clone() }).collect();
            crate::journal!("Volume {} contient : {}\n", vol.nom, noms.join(", "));
        }
        MONTES.prendre().push(Monte { partition: p, volume: vol.clone() });
        v.push(vol);
    }
    if demarrage {
        DEMARRAGE_PRET.store(true, Ordering::Release);
        ARRIVEE.signaler();
    }
    v
}

/// Attend le disque de démarrage, au plus `delai_ms` : une clé USB n'est reconnue qu'un moment après le démarrage
/// (concentrateurs, clés lentes). Rend faux s'il n'est pas venu, ou si le chargeur n'a pas su dire lequel c'est.
pub fn attendre_demarrage(delai_ms: u64) -> bool {
    CHEMIN_DEMARRAGE.lire().is_some_and(|vd| vd.genre_signature != 0)
        && ARRIVEE.attendre_que(delai_ms, || DEMARRAGE_PRET.load(Ordering::Acquire))
}

/// Un disque est parti : ses volumes sont oubliés.
pub fn retirer(numero: u32) {
    crate::magasin::retirer(numero);
    EXPLORES.prendre().retain(|&n| n != numero);
    let mut m = MONTES.prendre();
    for x in m.iter().filter(|x| x.partition.disque.partition.is_some_and(|p| p.0 == numero) || x.partition.disque.numero == numero) {
        crate::journal!("Volume {} retiré\n", x.volume.nom);
    }
    m.retain(|x| !(x.partition.disque.partition.is_some_and(|p| p.0 == numero) || x.partition.disque.numero == numero));
    fat::oublier(numero);
}

/// Cherche le volume de démarrage parmi ceux montés (d'après le chemin UEFI transmis par le chargeur).
pub fn chercher_demarrage(vd: &VolumeDemarrage) -> Option<Arc<Volume>> {
    if vd.genre_signature == 0 {
        return None;
    }
    let m = MONTES.prendre();
    let x = m.iter().find(|x| est_demarrage(&x.partition, vd))?;
    Some(DEMARRAGE.poser(x.volume.clone()).clone())
}

/// Le volume de démarrage, s'il a été retrouvé.
pub fn demarrage() -> Option<Arc<Volume>> {
    DEMARRAGE.lire().cloned()
}

/// Volume d'après son nom (sans tenir compte des majuscules).
pub fn volume(nom: &str) -> Option<Arc<Volume>> {
    MONTES.prendre().iter().find(|x| x.volume.nom.eq_ignore_ascii_case(nom)).map(|x| x.volume.clone())
}

/// Le disque entier qui porte le volume de démarrage.
pub fn disque_demarrage() -> Option<u32> {
    let d = demarrage()?;
    MONTES.prendre().iter().find(|x| Arc::ptr_eq(&x.volume, &d)).map(|x| x.partition.disque.partition.map_or(x.partition.disque.numero, |p| p.0))
}

/// Oublie les partitions et les volumes d'un disque entier et relit sa table (elle vient de changer). Rend les
/// volumes montés.
pub fn reexplorer(numero: u32) -> Vec<Arc<Volume>> {
    let Some(d) = disques::liste().into_iter().find(|d| d.numero == numero && d.partition.is_none()) else { return Vec::new() };
    {
        let mut m = MONTES.prendre();
        m.retain(|x| x.partition.disque.partition.map_or(true, |p| p.0 != numero));
    }
    fat::oublier(numero);
    disques::retirer_partitions(numero);
    EXPLORES.prendre().retain(|&n| n != numero);
    crate::journal!("Disque {} : table des partitions relue\n", numero);
    brancher(&d)
}

/// Le volume de la partition `numero` (numéro de disque de la partition elle-même).
pub fn volume_de(numero: u32) -> Option<Arc<Volume>> {
    MONTES.prendre().iter().find(|x| x.partition.disque.numero == numero).map(|x| x.volume.clone())
}

/// Volumes montés : (volume, disque entier, partition elle-même, premier secteur).
pub fn volumes_detail() -> Vec<(Arc<Volume>, u32, u32, u64)> {
    MONTES
        .prendre()
        .iter()
        .map(|x| (x.volume.clone(), x.partition.disque.partition.map_or(x.partition.disque.numero, |p| p.0), x.partition.disque.numero, x.partition.debut))
        .collect()
}

/// Volumes montés : (volume, disque entier).
pub fn volumes() -> Vec<(Arc<Volume>, u32)> {
    MONTES.prendre().iter().map(|x| (x.volume.clone(), x.partition.disque.partition.map_or(x.partition.disque.numero, |p| p.0))).collect()
}
