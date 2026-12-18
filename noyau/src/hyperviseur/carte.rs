//! La carte réseau de l'invité : virtio-net « à l'ancienne » ([`super::virtio`]), branchée sur le pont du réseau
//! de l'hôte ([`crate::reseau::Port`]). Deux files : réception (0) et émission (1). Linux s'en sert avec son
//! pilote `virtio_net` (module chargé par l'init du caisson) et `virtio-pci` (dans le noyau).

use alloc::sync::Arc;
use alloc::vec::Vec;

use super::Vue;
use super::virtio::{CONFIG, Evenement, Virtio, octets_config};
use crate::reseau::Port;

/// L'en-tête de chaque trame (`struct virtio_net_hdr`, sans `VIRTIO_NET_F_MRG_RXBUF`).
const ENTETE: usize = 10;
const F_MAC: u32 = 1 << 5;
const F_STATUS: u32 = 1 << 16;

/// La taille de la zone de ports de la carte (BAR 0).
pub const PORTS: u16 = 0x20;

pub struct CarteReseau {
    pub port: Arc<Port>,
    v: Virtio,
    /// Une trame reçue qui attend un tampon de l'invité.
    attente: Option<Vec<u8>>,
}

impl Drop for CarteReseau {
    fn drop(&mut self) {
        crate::reseau::debrancher(&self.port);
    }
}

impl CarteReseau {
    pub fn nouvelle(port: Arc<Port>, vue: Vue) -> CarteReseau {
        CarteReseau { port, v: Virtio::nouveau(vue, F_MAC | F_STATUS, 2), attente: None }
    }

    /// Une interruption à lever (prise).
    pub fn lever(&mut self) -> bool {
        core::mem::take(&mut self.v.lever)
    }

    /// Lecture d'un registre (`reg` : décalage dans la zone de ports).
    pub fn lire(&mut self, reg: u16, taille: u8) -> u32 {
        self.v.lire(reg).unwrap_or_else(|| {
            // Configuration : l'adresse MAC, puis l'état du lien (branché).
            let mut c = [0u8; 8];
            c[..6].copy_from_slice(&self.port.mac);
            c[6] = 1;
            octets_config(&c, usize::from(reg - CONFIG), taille)
        })
    }

    pub fn ecrire(&mut self, reg: u16, valeur: u32) {
        match self.v.ecrire(reg, valeur) {
            Some(Evenement::Notifier(0)) => self.recevoir(),
            Some(Evenement::Notifier(1)) => self.emettre(),
            _ => {}
        }
    }

    /// Les trames de l'invité partent sur le réseau.
    fn emettre(&mut self) {
        let mut faites = false;
        while let Some((tete, chaine)) = self.v.prendre(1) {
            let mut trame = Vec::new();
            for m in &chaine {
                if m.ecriture || trame.len() + m.longueur as usize > ENTETE + 1514 {
                    break;
                }
                let debut = trame.len();
                trame.resize(debut + m.longueur as usize, 0);
                self.v.vue.lire(m.adresse, &mut trame[debut..]);
            }
            if trame.len() > ENTETE {
                self.port.emettre(&trame[ENTETE..]);
            }
            self.v.rendre(1, tete, 0);
            faites = true;
        }
        if faites {
            self.v.signaler(1);
        }
    }

    /// Les trames reçues pour l'invité entrent dans ses tampons (tant qu'il en a).
    pub fn recevoir(&mut self) {
        let mut faites = false;
        loop {
            let Some(trame) = self.attente.take().or_else(|| self.port.prendre()) else { break };
            let Some((tete, chaine)) = self.v.prendre(0) else {
                self.attente = Some(trame);
                break;
            };
            // En-tête (à zéro : ni somme à compléter, ni découpage) puis la trame, dans les tampons écrivables.
            let mut donnees = alloc::vec![0u8; ENTETE];
            donnees.extend_from_slice(&trame);
            let mut ecrit = 0usize;
            for m in &chaine {
                if !m.ecriture || ecrit == donnees.len() {
                    continue;
                }
                let n = (m.longueur as usize).min(donnees.len() - ecrit);
                self.v.vue.ecrire(m.adresse, &donnees[ecrit..ecrit + n]);
                ecrit += n;
            }
            // Trop grande pour ses tampons : perdue, le tampon est rendu vide.
            let longueur = if ecrit == donnees.len() { ecrit as u32 } else { 0 };
            self.v.rendre(0, tete, longueur);
            faites = true;
        }
        if faites {
            self.v.signaler(0);
        }
    }

    /// Des trames attendent l'invité.
    pub fn en_attente(&self) -> bool {
        self.attente.is_some() || self.port.en_attente()
    }
}
