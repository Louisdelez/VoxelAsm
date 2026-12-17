//! Certificats X.509 (RFC 5280) : lecture DER, clés publiques, signatures, noms, dates, chaînes jusqu'à une
//! racine de confiance.

use alloc::string::String;
use alloc::vec::Vec;

use crate::courbes::Courbe;
use crate::rsa::{self, Hache};

// --- DER ----------------------------------------------------------------------------------------------------

/// Un lecteur DER : une suite d'éléments (étiquette, contenu).
#[derive(Clone, Copy)]
pub struct Der<'a>(pub &'a [u8]);

impl<'a> Der<'a> {
    /// L'élément suivant : étiquette, contenu, élément entier.
    pub fn lire(&mut self) -> Option<(u8, &'a [u8], &'a [u8])> {
        let d = self.0;
        let etiquette = *d.first()?;
        let l0 = *d.get(1)? as usize;
        let (longueur, entete) = if l0 < 0x80 {
            (l0, 2)
        } else {
            let k = l0 & 0x7F;
            if k == 0 || k > 4 || d.len() < 2 + k {
                return None;
            }
            (d[2..2 + k].iter().fold(0usize, |a, &b| (a << 8) | b as usize), 2 + k)
        };
        let fin = entete.checked_add(longueur)?;
        if fin > d.len() {
            return None;
        }
        self.0 = &d[fin..];
        Some((etiquette, &d[entete..fin], &d[..fin]))
    }

    /// Le contenu de l'élément suivant, qui doit avoir l'étiquette `e`.
    pub fn attendre(&mut self, e: u8) -> Option<&'a [u8]> {
        let (t, c, _) = self.lire()?;
        (t == e).then_some(c)
    }

    /// Lit l'élément suivant s'il a l'étiquette `e`.
    pub fn optionnel(&mut self, e: u8) -> Option<&'a [u8]> {
        if self.0.first() == Some(&e) { self.attendre(e) } else { None }
    }

    pub fn vide(&self) -> bool {
        self.0.is_empty()
    }
}

const SEQ: u8 = 0x30;
const OID: u8 = 0x06;

const OID_RSA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01];
const OID_RSA_PSS: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0a];
const OID_EC: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01];
const OID_P256: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07];
const OID_P384: &[u8] = &[0x2b, 0x81, 0x04, 0x00, 0x22];
const OID_ED25519: &[u8] = &[0x2b, 0x65, 0x70];
const OID_SAN: &[u8] = &[0x55, 0x1d, 0x11];
const OID_CONTRAINTES: &[u8] = &[0x55, 0x1d, 0x13];
const OID_CN: &[u8] = &[0x55, 0x04, 0x03];

fn hache_oid(o: &[u8]) -> Option<Hache> {
    match o {
        [0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 1] => Some(Hache::Sha256),
        [0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 2] => Some(Hache::Sha384),
        [0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 3] => Some(Hache::Sha512),
        _ => None,
    }
}

// --- Clés et signatures ---------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NomCourbe {
    P256,
    P384,
}

#[derive(Clone, Debug)]
pub enum Cle {
    Rsa { n: Vec<u8>, e: Vec<u8> },
    Ec { courbe: NomCourbe, point: Vec<u8> },
    Ed25519([u8; 32]),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AlgoSignature {
    RsaPkcs1(Hache),
    RsaPss(Hache),
    Ecdsa(Hache),
    Ed25519,
}

impl AlgoSignature {
    /// Les algorithmes de TLS 1.3 (SignatureScheme).
    pub fn depuis_tls(code: u16) -> Option<AlgoSignature> {
        Some(match code {
            0x0401 => AlgoSignature::RsaPkcs1(Hache::Sha256),
            0x0501 => AlgoSignature::RsaPkcs1(Hache::Sha384),
            0x0601 => AlgoSignature::RsaPkcs1(Hache::Sha512),
            0x0403 => AlgoSignature::Ecdsa(Hache::Sha256),
            0x0503 => AlgoSignature::Ecdsa(Hache::Sha384),
            0x0804 | 0x0809 => AlgoSignature::RsaPss(Hache::Sha256),
            0x0805 | 0x080a => AlgoSignature::RsaPss(Hache::Sha384),
            0x0806 | 0x080b => AlgoSignature::RsaPss(Hache::Sha512),
            0x0807 => AlgoSignature::Ed25519,
            _ => return None,
        })
    }

    /// AlgorithmIdentifier d'une signature de certificat.
    fn depuis_der(contenu: &[u8]) -> Option<AlgoSignature> {
        let mut d = Der(contenu);
        let oid = d.attendre(OID)?;
        Some(match oid {
            [0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0b] => AlgoSignature::RsaPkcs1(Hache::Sha256),
            [0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0c] => AlgoSignature::RsaPkcs1(Hache::Sha384),
            [0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0d] => AlgoSignature::RsaPkcs1(Hache::Sha512),
            [0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x02] => AlgoSignature::Ecdsa(Hache::Sha256),
            [0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x03] => AlgoSignature::Ecdsa(Hache::Sha384),
            [0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x04] => AlgoSignature::Ecdsa(Hache::Sha512),
            OID_ED25519 => AlgoSignature::Ed25519,
            OID_RSA_PSS => {
                // RSASSA-PSS-params : [0] hashAlgorithm (SHA-1 par défaut : refusé).
                let mut p = Der(d.attendre(SEQ)?);
                let mut h = Der(p.attendre(0xA0)?);
                let mut algo = Der(h.attendre(SEQ)?);
                AlgoSignature::RsaPss(hache_oid(algo.attendre(OID)?)?)
            }
            _ => return None,
        })
    }
}

/// Lit SubjectPublicKeyInfo.
pub fn lire_cle(spki: &[u8]) -> Option<Cle> {
    let mut d = Der(spki);
    let mut algo = Der(d.attendre(SEQ)?);
    let bits = d.attendre(0x03)?;
    let (&0, cle) = bits.split_first()? else { return None };
    match algo.attendre(OID)? {
        OID_RSA => {
            let mut r = Der(Der(cle).attendre(SEQ)?);
            Some(Cle::Rsa { n: r.attendre(0x02)?.to_vec(), e: r.attendre(0x02)?.to_vec() })
        }
        OID_EC => {
            let courbe = match algo.attendre(OID)? {
                OID_P256 => NomCourbe::P256,
                OID_P384 => NomCourbe::P384,
                _ => return None,
            };
            Some(Cle::Ec { courbe, point: cle.to_vec() })
        }
        OID_ED25519 => Some(Cle::Ed25519(cle.try_into().ok()?)),
        _ => None,
    }
}

/// Un entier DER positif, sans ses zéros de tête.
fn entier(d: &[u8]) -> &[u8] {
    &d[d.iter().position(|&x| x != 0).unwrap_or(d.len())..]
}

/// Vérifie `signature` de `message` par `cle`. Les signatures ECDSA sont en DER (SEQUENCE { r, s }).
pub fn verifier_signature(cle: &Cle, algo: AlgoSignature, message: &[u8], signature: &[u8]) -> bool {
    match (cle, algo) {
        (Cle::Rsa { n, e }, AlgoSignature::RsaPkcs1(h)) => rsa::verifier_pkcs1(n, e, h, message, signature),
        (Cle::Rsa { n, e }, AlgoSignature::RsaPss(h)) => rsa::verifier_pss(n, e, h, message, signature),
        (Cle::Ec { courbe, point }, AlgoSignature::Ecdsa(h)) => {
            let Some(mut rs) = Der(signature).attendre(SEQ).map(Der) else { return false };
            let (Some(r), Some(s)) = (rs.attendre(0x02), rs.attendre(0x02)) else { return false };
            let c = match courbe {
                NomCourbe::P256 => Courbe::p256(),
                NomCourbe::P384 => Courbe::p384(),
            };
            let (r, s) = (entier(r), entier(s));
            r.len() <= c.octets && s.len() <= c.octets && c.verifier(point, &h.empreinte(message), r, s)
        }
        (Cle::Ed25519(p), AlgoSignature::Ed25519) => {
            signature.len() == 64 && crate::c25519::ed25519_verifier(p, message, signature.try_into().unwrap())
        }
        _ => false,
    }
}

// --- Certificats ----------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErreurCertificat {
    Illisible,
    Expire,
    PasEncoreValide,
    MauvaisNom,
    Inconnu,
    SignatureFausse,
    PasAutorite,
    Vide,
}

pub struct Certificat<'a> {
    pub tbs: &'a [u8],
    pub algo: Option<AlgoSignature>,
    pub signature: &'a [u8],
    pub emetteur: &'a [u8],
    pub sujet: &'a [u8],
    pub debut: i64,
    pub fin: i64,
    pub cle: Option<Cle>,
    pub autorite: bool,
    noms: Vec<&'a [u8]>,
    ips: Vec<&'a [u8]>,
    nom_commun: Option<&'a [u8]>,
}

/// Secondes depuis 1970 d'une date UTCTime (AAMMJJhhmmssZ) ou GeneralizedTime (AAAAMMJJhhmmssZ).
fn lire_date(etiquette: u8, d: &[u8]) -> Option<i64> {
    let s = core::str::from_utf8(d).ok()?.strip_suffix('Z')?;
    let n = |a: usize, b: usize| s.get(a..b)?.parse::<i64>().ok();
    let (annee, r) = match (etiquette, s.len()) {
        (0x17, 12) => {
            let a = n(0, 2)?;
            (if a >= 50 { 1900 + a } else { 2000 + a }, 2)
        }
        (0x18, 14) => (n(0, 4)?, 4),
        _ => return None,
    };
    let (mois, jour, h, m, sec) = (n(r, r + 2)?, n(r + 2, r + 4)?, n(r + 4, r + 6)?, n(r + 6, r + 8)?, n(r + 8, r + 10)?);
    let (a, mo) = if mois <= 2 { (annee - 1, mois + 9) } else { (annee, mois - 3) };
    let ere = a.div_euclid(400);
    let ade = a - ere * 400;
    let jde = ade * 365 + ade / 4 - ade / 100 + (153 * mo + 2) / 5 + jour - 1;
    Some((ere * 146_097 + jde - 719_468) * 86400 + h * 3600 + m * 60 + sec)
}

fn nom_commun(nom: &[u8]) -> Option<&[u8]> {
    let mut rdns = Der(Der(nom).attendre(SEQ)?);
    while let Some(set) = rdns.attendre(0x31) {
        let mut atts = Der(set);
        while let Some(att) = atts.attendre(SEQ) {
            let mut a = Der(att);
            if a.attendre(OID) == Some(OID_CN) {
                return a.lire().map(|(_, v, _)| v);
            }
        }
    }
    None
}

impl<'a> Certificat<'a> {
    pub fn lire(der: &'a [u8]) -> Result<Certificat<'a>, ErreurCertificat> {
        Self::lire_(der).ok_or(ErreurCertificat::Illisible)
    }

    fn lire_(der: &'a [u8]) -> Option<Certificat<'a>> {
        let mut c = Der(Der(der).attendre(SEQ)?);
        let (_, tbs_contenu, tbs) = c.lire()?;
        let algo = AlgoSignature::depuis_der(c.attendre(SEQ)?);
        let bits = c.attendre(0x03)?;
        let (&0, signature) = bits.split_first()? else { return None };
        let mut t = Der(tbs_contenu);
        t.optionnel(0xA0);
        t.attendre(0x02)?;
        t.attendre(SEQ)?;
        let (_, _, emetteur) = t.lire()?;
        let mut validite = Der(t.attendre(SEQ)?);
        let (e1, d1, _) = validite.lire()?;
        let (e2, d2, _) = validite.lire()?;
        let (_, _, sujet) = t.lire()?;
        let cle = lire_cle(t.attendre(SEQ)?);
        t.optionnel(0x81);
        t.optionnel(0x82);
        let mut cert = Certificat {
            tbs,
            algo,
            signature,
            emetteur,
            sujet,
            debut: lire_date(e1, d1)?,
            fin: lire_date(e2, d2)?,
            cle,
            autorite: false,
            noms: Vec::new(),
            ips: Vec::new(),
            nom_commun: nom_commun(sujet),
        };
        if let Some(ext) = t.optionnel(0xA3) {
            let mut l = Der(Der(ext).attendre(SEQ)?);
            while let Some(e) = l.attendre(SEQ) {
                let mut e = Der(e);
                let oid = e.attendre(OID)?;
                e.optionnel(0x01);
                let valeur = e.attendre(0x04)?;
                match oid {
                    OID_SAN => {
                        let mut noms = Der(Der(valeur).attendre(SEQ)?);
                        while let Some((et, v, _)) = noms.lire() {
                            match et {
                                0x82 => cert.noms.push(v),
                                0x87 => cert.ips.push(v),
                                _ => {}
                            }
                        }
                    }
                    OID_CONTRAINTES => {
                        let mut b = Der(Der(valeur).attendre(SEQ)?);
                        cert.autorite = b.optionnel(0x01).is_some_and(|v| v.first().is_some_and(|&x| x != 0));
                    }
                    _ => {}
                }
            }
        }
        Some(cert)
    }

    /// Le certificat vaut-il pour ce nom d'hôte (ou cette adresse IPv4) ?
    pub fn vaut_pour(&self, hote: &str) -> bool {
        if let Some(ip) = lire_ipv4(hote) {
            return self.ips.iter().any(|x| *x == ip);
        }
        let hote = hote.trim_end_matches('.');
        let correspond = |n: &[u8]| core::str::from_utf8(n).is_ok_and(|n| nom_correspond(n, hote));
        if self.noms.is_empty() { self.nom_commun.is_some_and(correspond) } else { self.noms.iter().any(|n| correspond(n)) }
    }

    /// La signature de ce certificat est-elle faite par la clé de `emetteur` ?
    pub fn signe_par(&self, emetteur: &Certificat) -> bool {
        match (&emetteur.cle, self.algo) {
            (Some(cle), Some(algo)) => verifier_signature(cle, algo, self.tbs, self.signature),
            _ => false,
        }
    }
}

fn lire_ipv4(s: &str) -> Option<[u8; 4]> {
    let mut ip = [0u8; 4];
    let mut p = s.split('.');
    for o in &mut ip {
        *o = p.next()?.parse().ok()?;
    }
    p.next().is_none().then_some(ip)
}

/// « *.exemple.org » vaut pour une seule étiquette de plus.
fn nom_correspond(motif: &str, hote: &str) -> bool {
    if let Some(suite) = motif.strip_prefix("*.") {
        match hote.split_once('.') {
            Some((premier, reste)) => !premier.is_empty() && reste.eq_ignore_ascii_case(suite),
            None => false,
        }
    } else {
        motif.eq_ignore_ascii_case(hote)
    }
}

/// Les racines de confiance : des certificats DER mis bout à bout.
pub struct Racines<'a> {
    pub der: &'a [u8],
}

impl<'a> Racines<'a> {
    pub fn iter(&self) -> impl Iterator<Item = Certificat<'a>> {
        let mut d = Der(self.der);
        core::iter::from_fn(move || loop {
            let (_, _, tout) = d.lire()?;
            if let Ok(c) = Certificat::lire(tout) {
                return Some(c);
            }
        })
    }

    pub fn nombre(&self) -> usize {
        self.iter().count()
    }
}

/// Vérifie une chaîne (feuille d'abord) pour `hote` à la date `maintenant` (secondes depuis 1970 ; 0 ou moins :
/// date inconnue, non vérifiée). Rend le nom commun de la racine.
pub fn verifier_chaine(chaine: &[&[u8]], racines: &Racines, hote: &str, maintenant: i64) -> Result<String, ErreurCertificat> {
    let certs: Vec<Certificat> = chaine.iter().map(|d| Certificat::lire(d)).collect::<Result<_, _>>()?;
    let feuille = certs.first().ok_or(ErreurCertificat::Vide)?;
    if !feuille.vaut_pour(hote) {
        return Err(ErreurCertificat::MauvaisNom);
    }
    let date = |c: &Certificat| -> Result<(), ErreurCertificat> {
        if maintenant > 0 && maintenant < c.debut {
            return Err(ErreurCertificat::PasEncoreValide);
        }
        if maintenant > 0 && maintenant > c.fin {
            return Err(ErreurCertificat::Expire);
        }
        Ok(())
    };
    let mut courant = 0;
    for _ in 0..8 {
        let c = &certs[courant];
        date(c)?;
        // Une racine de confiance a-t-elle signé ce certificat ?
        let mut nom_trouve = false;
        for r in racines.iter() {
            if r.sujet == c.emetteur {
                nom_trouve = true;
                if c.signe_par(&r) {
                    let cn = r.nom_commun.map(|n| String::from_utf8_lossy(n).into_owned()).unwrap_or_default();
                    return Ok(cn);
                }
            }
        }
        // Sinon, un intermédiaire envoyé par le serveur.
        let suivant = certs.iter().enumerate().skip(1).find(|(k, x)| *k != courant && x.sujet == c.emetteur && c.signe_par(x));
        match suivant {
            Some((k, x)) => {
                if !x.autorite {
                    return Err(ErreurCertificat::PasAutorite);
                }
                courant = k;
            }
            None if nom_trouve || certs.iter().any(|x| x.sujet == c.emetteur) => return Err(ErreurCertificat::SignatureFausse),
            None => return Err(ErreurCertificat::Inconnu),
        }
    }
    Err(ErreurCertificat::Inconnu)
}
