//! Stockage : quand un disque arrive (au démarrage ou à chaud, clé USB), ses partitions sont cherchées et ses
//! volumes FAT32 montés ; quand il part, ses volumes sont oubliés. Retrouve aussi le volume de démarrage.

extern crate alloc;

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;

use demarrage::VolumeDemarrage;

use crate::disques::{self, Disque};
use crate::fat::{self, Volume};
use crate::partitions::{self, Partition};
use crate::verrou::{UneFois, Verrou};

struct Monte {
    partition: Partition,
    volume: Arc<Volume>,
}

static MONTES: Verrou<Vec<Monte>> = Verrou::new(Vec::new());
static DEMARRAGE: UneFois<Arc<Volume>> = UneFois::new();

/// Un disque entier vient d'arriver : partitions, volumes. Rend les volumes montés.
pub fn brancher(d: &Arc<Disque>) -> Vec<Arc<Volume>> {
    let mut v = Vec::new();
    for p in partitions::explorer(d) {
        if p.magasin() {
            crate::magasin::brancher(&p);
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
    v
}

/// Un disque est parti : ses volumes sont oubliés.
pub fn retirer(numero: u32) {
    crate::magasin::retirer(numero);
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
    let x = m.iter().find(|x| {
        let p = &x.partition;
        p.genre_signature == vd.genre_signature && p.signature == vd.signature && (vd.genre_signature == 2 || p.debut == vd.debut)
    })?;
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

/// Volumes montés : (volume, disque entier).
pub fn volumes() -> Vec<(Arc<Volume>, u32)> {
    MONTES.prendre().iter().map(|x| (x.volume.clone(), x.partition.disque.partition.map_or(x.partition.disque.numero, |p| p.0))).collect()
}
