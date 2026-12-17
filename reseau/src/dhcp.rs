//! Client DHCP : découverte, demande, bail renouvelé à mi-parcours. Si personne ne répond (deux machines
//! reliées directement), la pile prend une adresse de lien local (169.254.x.y, tirée de son adresse Ethernet)
//! et continue de chercher un serveur, plus lentement.

#[cfg(test)]
use alloc::vec::Vec;

use crate::{Adresses, DIFFUSION, Ip, Origine, Pile, ip_, u32_};

pub const PORT_CLIENT: u16 = 68;
pub const PORT_SERVEUR: u16 = 67;
const MAGIE: [u8; 4] = [99, 130, 83, 99];

const DECOUVERTE: u8 = 1;
const OFFRE: u8 = 2;
const DEMANDE: u8 = 3;
const ACCORD: u8 = 5;
const REFUS: u8 = 6;

/// Sans réponse après tant, l'adresse de lien local.
const LIEN_LOCAL_APRES: u64 = 6000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
enum Etape {
    #[default]
    Arrete,
    Decouverte,
    Demande,
    Lie,
}

#[derive(Default)]
pub struct Client {
    etape: Etape,
    xid: u32,
    /// Début de la recherche, prochain envoi, essais.
    debut: u64,
    prochain: u64,
    essais: u32,
    offre: Option<(Ip, Ip)>,
    adresses: Adresses,
    /// Renouvellement et fin du bail.
    renouveler: u64,
    fin: u64,
    serveur: Ip,
}

impl Client {
    pub(crate) fn arreter(&mut self) {
        self.etape = Etape::Arrete;
    }
}

impl Pile {
    /// Cherche une adresse par DHCP.
    pub fn dhcp_commencer(&mut self) {
        let t = self.maintenant;
        let xid = self.hasard() as u32;
        self.dhcp = Client { etape: Etape::Decouverte, xid, debut: t, prochain: t, ..Client::default() };
        minuter(self);
    }

    /// Le serveur qui a donné l'adresse.
    pub fn dhcp_serveur(&self) -> Option<Ip> {
        (self.dhcp.etape == Etape::Lie).then_some(self.dhcp.serveur)
    }
}

fn envoyer(p: &mut Pile, genre: u8) {
    let c = &p.dhcp;
    let mut d = alloc::vec![0u8; 240];
    d[0] = 1;
    d[1] = 1;
    d[2] = 6;
    d[4..8].copy_from_slice(&c.xid.to_be_bytes());
    let renouvellement = c.etape == Etape::Lie;
    if renouvellement {
        d[12..16].copy_from_slice(&c.adresses.ip);
    } else {
        // Réponses en diffusion : nous n'avons pas encore d'adresse.
        d[10] = 0x80;
    }
    d[28..34].copy_from_slice(&p.mac);
    d[236..240].copy_from_slice(&MAGIE);
    d.extend_from_slice(&[53, 1, genre]);
    if genre == DEMANDE
        && !renouvellement
        && let Some((ip, serveur)) = c.offre
    {
        d.extend_from_slice(&[50, 4]);
        d.extend_from_slice(&ip);
        d.extend_from_slice(&[54, 4]);
        d.extend_from_slice(&serveur);
    }
    d.extend_from_slice(&[55, 4, 1, 3, 6, 51]);
    d.extend_from_slice(&[12, 8]);
    d.extend_from_slice(b"voxelasm");
    d.push(255);
    // Sans adresse, le paquet part de 0.0.0.0, en diffusion.
    let dst = if renouvellement { c.serveur } else { DIFFUSION };
    let _ = p.envoyer_udp(PORT_CLIENT, dst, PORT_SERVEUR, &d);
}

pub(crate) fn minuter(p: &mut Pile) {
    let t = p.maintenant;
    let c = &mut p.dhcp;
    match c.etape {
        Etape::Arrete => {}
        Etape::Decouverte | Etape::Demande if t >= c.prochain => {
            // Personne : on recommence la découverte (le lien local au bout de quelques secondes).
            if c.etape == Etape::Demande && c.essais >= 3 {
                c.etape = Etape::Decouverte;
                c.essais = 0;
            }
            c.essais += 1;
            let attente = if p.origine == Origine::LienLocal { 10_000 } else { 1000u64 << c.essais.min(3) };
            c.prochain = t + attente;
            let genre = if c.etape == Etape::Decouverte { DECOUVERTE } else { DEMANDE };
            if c.etape == Etape::Decouverte && t - c.debut >= LIEN_LOCAL_APRES && p.adresses.is_none() {
                let m = p.mac;
                let a = Adresses { ip: [169, 254, m[4].clamp(1, 254), m[5]], masque: [255, 255, 0, 0], passerelle: [0; 4], dns: [0; 4] };
                p.adopter(a, Origine::LienLocal);
            }
            envoyer(p, genre);
        }
        Etape::Lie if t >= c.fin => {
            p.evenement(alloc::string::String::from("bail DHCP expiré"));
            p.adresses = None;
            p.origine = Origine::Aucune;
            p.dhcp_commencer();
        }
        Etape::Lie if t >= c.renouveler => {
            c.renouveler = t + (c.fin - t) / 2 + 1000;
            envoyer(p, DEMANDE);
        }
        _ => {}
    }
}

pub(crate) fn recevoir(p: &mut Pile, d: &[u8]) {
    let c = &p.dhcp;
    if d.len() < 240 || d[0] != 2 || u32_(d, 4) != c.xid || d[28..34] != p.mac || d[236..240] != MAGIE {
        return;
    }
    let yiaddr = ip_(d, 16);
    let (mut genre, mut masque, mut routeur, mut dns, mut bail, mut serveur) = (0, [255, 255, 255, 0], [0; 4], [0; 4], 3600u32, [0; 4]);
    let mut i = 240;
    while i < d.len() {
        let k = d[i];
        if k == 255 {
            break;
        }
        if k == 0 {
            i += 1;
            continue;
        }
        let Some(&l) = d.get(i + 1) else { break };
        let v = &d[(i + 2).min(d.len())..(i + 2 + usize::from(l)).min(d.len())];
        match (k, v.len()) {
            (53, 1) => genre = v[0],
            (1, 4) => masque = ip_(v, 0),
            (3, n) if n >= 4 => routeur = ip_(v, 0),
            (6, n) if n >= 4 => dns = ip_(v, 0),
            (51, 4) => bail = u32_(v, 0),
            (54, 4) => serveur = ip_(v, 0),
            _ => {}
        }
        i += 2 + usize::from(l);
    }
    let t = p.maintenant;
    match (p.dhcp.etape, genre) {
        (Etape::Decouverte, OFFRE) => {
            p.dhcp.offre = Some((yiaddr, serveur));
            p.dhcp.etape = Etape::Demande;
            p.dhcp.essais = 0;
            p.dhcp.prochain = t;
            minuter(p);
        }
        (Etape::Demande | Etape::Lie, ACCORD) => {
            let bail = u64::from(bail.max(60)) * 1000;
            let a = Adresses { ip: yiaddr, masque, passerelle: routeur, dns };
            let c = &mut p.dhcp;
            c.etape = Etape::Lie;
            c.adresses = a;
            c.serveur = serveur;
            c.fin = t + bail;
            c.renouveler = t + bail / 2;
            p.adopter(a, Origine::Dhcp);
        }
        (Etape::Demande | Etape::Lie, REFUS) => {
            p.evenement(alloc::string::String::from("DHCP : adresse refusée"));
            p.dhcp_commencer();
        }
        _ => {}
    }
}

/// Un serveur DHCP minimal (pour les essais) : rend la réponse à une découverte ou une demande.
#[cfg(test)]
pub(crate) fn repondre(d: &[u8], ip: Ip, serveur: Ip, dns: Ip) -> Option<Vec<u8>> {
    if d.len() < 243 || d[0] != 1 || d[236..240] != MAGIE {
        return None;
    }
    let genre = d[242];
    let reponse = match genre {
        DECOUVERTE => OFFRE,
        DEMANDE => ACCORD,
        _ => return None,
    };
    let mut r = alloc::vec![0u8; 240];
    r[0] = 2;
    r[1] = 1;
    r[2] = 6;
    r[4..8].copy_from_slice(&d[4..8]);
    r[16..20].copy_from_slice(&ip);
    r[28..34].copy_from_slice(&d[28..34]);
    r[236..240].copy_from_slice(&MAGIE);
    r.extend_from_slice(&[53, 1, reponse, 1, 4, 255, 255, 255, 0, 3, 4]);
    r.extend_from_slice(&serveur);
    r.extend_from_slice(&[6, 4]);
    r.extend_from_slice(&dns);
    r.extend_from_slice(&[51, 4, 0, 0, 0, 120, 54, 4]);
    r.extend_from_slice(&serveur);
    r.push(255);
    Some(r)
}
