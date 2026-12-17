//! Résolution des noms (DNS, enregistrements A) : demandes répétées, réponses gardées le temps qu'elles disent.

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;

use crate::{Erreur, Id, Ip, Pile, ip_, lire_ip, u16_, u32_};

const ESSAIS: u32 = 3;
const ATTENTE: u64 = 2000;

struct Demande {
    nom: String,
    ident: u16,
    essais: u32,
    prochain: u64,
    resultat: Option<Result<Ip, Erreur>>,
}

#[derive(Default)]
pub struct Resolveur {
    port: u16,
    demandes: BTreeMap<Id, Demande>,
    cache: BTreeMap<String, (Ip, u64)>,
}

impl Resolveur {
    pub(crate) fn prise(&self, port: u16) -> bool {
        self.port != 0 && port == self.port
    }
}

/// Un nom valable : lettres, chiffres, tirets et points, 253 caractères au plus.
fn nom_valable(n: &str) -> bool {
    !n.is_empty() && n.len() <= 253 && n.split('.').all(|l| !l.is_empty() && l.len() <= 63 && l.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_'))
}

impl Pile {
    /// Cherche l'adresse d'un nom ; [`Pile::resolution`] donne la réponse.
    pub fn resoudre(&mut self, nom: &str) -> Result<Id, Erreur> {
        let nom = nom.trim_end_matches('.').to_ascii_lowercase();
        let id = self.nouvel_id();
        let mut d = Demande { nom: nom.clone(), ident: self.hasard() as u16, essais: 0, prochain: self.maintenant, resultat: None };
        if let Some(ip) = lire_ip(&nom) {
            d.resultat = Some(Ok(ip));
        } else if !nom_valable(&nom) {
            d.resultat = Some(Err(Erreur::Introuvable));
        } else if let Some(&(ip, fin)) = self.dns.cache.get(&nom)
            && fin > self.maintenant
        {
            d.resultat = Some(Ok(ip));
        }
        let attente = d.resultat.is_none();
        self.dns.demandes.insert(id, d);
        if attente {
            minuter(self);
        }
        Ok(id)
    }

    /// La réponse, une fois arrivée (la demande est alors oubliée).
    pub fn resolution(&mut self, id: Id) -> Option<Result<Ip, Erreur>> {
        let r = self.dns.demandes.get(&id)?.resultat?;
        self.dns.demandes.remove(&id);
        Some(r)
    }

    pub fn resolution_oublier(&mut self, id: Id) {
        self.dns.demandes.remove(&id);
    }
}

fn serveur(p: &Pile) -> Option<(Ip, u16)> {
    p.serveur_dns.or_else(|| p.adresses.filter(|a| a.dns != [0; 4]).map(|a| (a.dns, 53)))
}

fn question(nom: &str, ident: u16) -> Vec<u8> {
    let mut q = Vec::with_capacity(18 + nom.len());
    q.extend_from_slice(&ident.to_be_bytes());
    q.extend_from_slice(&[1, 0, 0, 1, 0, 0, 0, 0, 0, 0]);
    for l in nom.split('.') {
        q.push(l.len() as u8);
        q.extend_from_slice(l.as_bytes());
    }
    q.extend_from_slice(&[0, 0, 1, 0, 1]);
    q
}

pub(crate) fn minuter(p: &mut Pile) {
    let t = p.maintenant;
    let a_envoyer: Vec<Id> = p.dns.demandes.iter().filter(|(_, d)| d.resultat.is_none() && t >= d.prochain).map(|x| *x.0).collect();
    if a_envoyer.is_empty() {
        return;
    }
    let Some((ip, port)) = serveur(p) else {
        // Pas encore d'adresse : on attend (au plus le temps des essais).
        for id in a_envoyer {
            let d = p.dns.demandes.get_mut(&id).unwrap();
            d.essais += 1;
            d.prochain = t + ATTENTE;
            if d.essais > ESSAIS + 2 {
                d.resultat = Some(Err(Erreur::PasDAdresse));
            }
        }
        return;
    };
    if p.dns.port == 0 {
        p.dns.port = p.port_ephemere();
    }
    for id in a_envoyer {
        let d = p.dns.demandes.get_mut(&id).unwrap();
        if d.essais >= ESSAIS {
            d.resultat = Some(Err(Erreur::Delai));
            continue;
        }
        d.essais += 1;
        d.prochain = t + ATTENTE;
        let q = question(&d.nom, d.ident);
        let sport = p.dns.port;
        let _ = p.envoyer_udp(sport, ip, port, &q);
    }
}

/// Saute un nom (étiquettes ou pointeur de compression).
fn sauter_nom(d: &[u8], mut i: usize) -> Option<usize> {
    loop {
        let l = *d.get(i)?;
        if l == 0 {
            return Some(i + 1);
        }
        if l & 0xC0 == 0xC0 {
            return Some(i + 2);
        }
        i += 1 + usize::from(l);
    }
}

pub(crate) fn recevoir(p: &mut Pile, src: Ip, sport: u16, d: &[u8]) {
    if serveur(p).is_none_or(|s| s.0 != src || s.1 != sport) || d.len() < 12 || d[2] & 0x80 == 0 {
        return;
    }
    let ident = u16_(d, 0);
    let Some((&id, _)) = p.dns.demandes.iter().find(|(_, x)| x.ident == ident && x.resultat.is_none()) else {
        return;
    };
    let rcode = d[3] & 15;
    let (qd, an) = (u16_(d, 4), u16_(d, 6));
    let r = (|| {
        if rcode == 3 {
            return Some(Err(Erreur::Introuvable));
        }
        if rcode != 0 {
            return Some(Err(Erreur::Delai));
        }
        let mut i = 12;
        for _ in 0..qd {
            i = sauter_nom(d, i)? + 4;
        }
        for _ in 0..an {
            i = sauter_nom(d, i)?;
            if i + 10 > d.len() {
                return None;
            }
            let (genre, classe, ttl, l) = (u16_(d, i), u16_(d, i + 2), u32_(d, i + 4), usize::from(u16_(d, i + 8)));
            i += 10;
            if genre == 1 && classe == 1 && l == 4 && i + 4 <= d.len() {
                return Some(Ok((ip_(d, i), ttl)));
            }
            i += l;
        }
        Some(Err(Erreur::Introuvable))
    })();
    let Some(r) = r else { return };
    let t = p.maintenant;
    let dem = p.dns.demandes.get_mut(&id).unwrap();
    dem.resultat = Some(r.map(|x| x.0));
    if let Ok((ip, ttl)) = r {
        let nom = dem.nom.clone();
        if p.dns.cache.len() > 256 {
            p.dns.cache.clear();
        }
        p.dns.cache.insert(nom, (ip, t + u64::from(ttl.clamp(5, 86400)) * 1000));
    }
}

/// Un serveur DNS minimal (pour les essais) : connaît les noms de `table`.
#[cfg(test)]
pub(crate) fn repondre(q: &[u8], table: &[(&str, Ip)]) -> Option<Vec<u8>> {
    if q.len() < 17 {
        return None;
    }
    let mut nom = String::new();
    let mut i = 12;
    while q[i] != 0 {
        let l = usize::from(q[i]);
        if !nom.is_empty() {
            nom.push('.');
        }
        nom.push_str(core::str::from_utf8(q.get(i + 1..i + 1 + l)?).ok()?);
        i += 1 + l;
    }
    let fin_question = i + 5;
    let mut r = q[..fin_question].to_vec();
    r[2] = 0x81;
    r[3] = 0x80;
    match table.iter().find(|x| x.0 == nom) {
        Some(&(_, ip)) => {
            r[7] = 1;
            r.extend_from_slice(&[0xC0, 12, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4]);
            r.extend_from_slice(&ip);
        }
        None => r[3] = 0x83,
    }
    Some(r)
}
