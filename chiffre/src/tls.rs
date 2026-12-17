//! Client TLS 1.3 (RFC 8446), sans entrées-sorties : l'appelant donne les octets reçus (`recevoir`) et envoie ce
//! que le client a préparé (`a_envoyer`).
//!
//! Suites : AES-128-GCM-SHA256, AES-256-GCM-SHA384, ChaCha20-Poly1305-SHA256 ; échange X25519 ou P-256 (après
//! une demande du serveur) ; signatures ECDSA P-256 et P-384, RSA-PSS, RSA PKCS #1 (certificats), Ed25519.
//! Pas de reprise de session ni de données précoces ; un certificat client demandé reçoit une liste vide.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

use crate::aead::{Aead, AesGcm, ChaCha20Poly1305, chacha20_bloc};
use crate::c25519::{x25519, x25519_publique};
use crate::courbes::Courbe;
use crate::rsa::Hache;
use crate::sha2::{Hmac, Sha256, Sha384, egaux, hkdf_etendre, hkdf_extraire};
use crate::x509::{self, AlgoSignature, Certificat, ErreurCertificat, Racines};

pub const AES_128_GCM_SHA256: u16 = 0x1301;
pub const AES_256_GCM_SHA384: u16 = 0x1302;
pub const CHACHA20_POLY1305_SHA256: u16 = 0x1303;
pub const X25519: u16 = 0x001d;
pub const P256: u16 = 0x0017;

const MAX_ENREG: usize = 16384;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Erreur {
    /// Le serveur ne suit pas le protocole.
    Protocole(&'static str),
    /// Le serveur a envoyé une alerte (son code).
    Alerte(u8),
    Certificat(ErreurCertificat),
    /// La signature du serveur (CertificateVerify) est fausse.
    Signature,
    /// Le message Finished du serveur est faux.
    Fini,
    /// Un enregistrement ne se déchiffre pas.
    Dechiffrement,
    /// Pas encore établi, ou déjà fermé.
    PasPret,
}

/// Réglages (pour les essais : suites et groupes proposés).
#[derive(Clone)]
pub struct Options {
    pub suites: Vec<u16>,
    /// Groupe de la première clé proposée ; les autres de `groupes` sont acceptés après une demande du serveur.
    pub groupes: Vec<u16>,
    pub alpn: Option<&'static str>,
    /// Ne pas vérifier le certificat (jamais en dehors des essais).
    pub sans_verification: bool,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            suites: alloc::vec![AES_128_GCM_SHA256, CHACHA20_POLY1305_SHA256, AES_256_GCM_SHA384],
            groupes: alloc::vec![X25519, P256],
            alpn: None,
            sans_verification: false,
        }
    }
}

fn hmac(h: Hache, cle: &[u8], d: &[u8]) -> Vec<u8> {
    match h {
        Hache::Sha384 => Hmac::<Sha384>::calculer(cle, d)[..48].to_vec(),
        _ => Hmac::<Sha256>::calculer(cle, d)[..32].to_vec(),
    }
}

fn extraire(h: Hache, sel: &[u8], ikm: &[u8]) -> Vec<u8> {
    match h {
        Hache::Sha384 => hkdf_extraire::<Sha384>(sel, ikm)[..48].to_vec(),
        _ => hkdf_extraire::<Sha256>(sel, ikm)[..32].to_vec(),
    }
}

fn etendre_etiquette(h: Hache, secret: &[u8], etiquette: &str, contexte: &[u8], n: usize) -> Vec<u8> {
    let mut info = Vec::new();
    info.extend_from_slice(&(n as u16).to_be_bytes());
    info.push(6 + etiquette.len() as u8);
    info.extend_from_slice(b"tls13 ");
    info.extend_from_slice(etiquette.as_bytes());
    info.push(contexte.len() as u8);
    info.extend_from_slice(contexte);
    let mut r = alloc::vec![0u8; n];
    match h {
        Hache::Sha384 => hkdf_etendre::<Sha384>(secret, &info, &mut r),
        _ => hkdf_etendre::<Sha256>(secret, &info, &mut r),
    }
    r
}

/// Un sens de la connexion : chiffre, vecteur, numéro d'enregistrement.
struct Sens {
    aead: Box<dyn Aead + Send>,
    iv: [u8; 12],
    seq: u64,
    secret: Vec<u8>,
}

impl Sens {
    fn new(suite: u16, h: Hache, secret: Vec<u8>) -> Sens {
        let taille = if suite == AES_128_GCM_SHA256 { 16 } else { 32 };
        let cle = etendre_etiquette(h, &secret, "key", &[], taille);
        let iv = etendre_etiquette(h, &secret, "iv", &[], 12).try_into().unwrap();
        let aead: Box<dyn Aead + Send> =
            if suite == CHACHA20_POLY1305_SHA256 { Box::new(ChaCha20Poly1305::new(&cle)) } else { Box::new(AesGcm::new(&cle)) };
        Sens { aead, iv, seq: 0, secret }
    }

    fn nonce(&mut self) -> [u8; 12] {
        let mut n = self.iv;
        for (i, b) in self.seq.to_be_bytes().iter().enumerate() {
            n[4 + i] ^= b;
        }
        self.seq += 1;
        n
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Etape {
    ServerHello,
    Extensions,
    Certificat,
    Verification,
    Fini,
    Etabli,
    Ferme,
}

/// Petit générateur (flot ChaCha20 depuis la graine de l'appelant).
struct Alea {
    cle: [u8; 32],
    n: u32,
}

impl Alea {
    fn octets(&mut self, d: &mut [u8]) {
        for m in d.chunks_mut(64) {
            let b = chacha20_bloc(&self.cle, self.n, &[0; 12]);
            self.n += 1;
            m.copy_from_slice(&b[..m.len()]);
        }
    }
}

pub struct Client<'a> {
    hote: String,
    racines: Racines<'a>,
    maintenant: i64,
    options: Options,
    etape: Etape,
    x25519: [u8; 32],
    p256: [u8; 32],
    retente: bool,
    transcript: Vec<u8>,
    suite: u16,
    hache: Hache,
    secret_hs: Vec<u8>,
    s_hs: Vec<u8>,
    c_hs: Vec<u8>,
    lecture: Option<Sens>,
    ecriture: Option<Sens>,
    entree: Vec<u8>,
    sortie: Vec<u8>,
    messages: Vec<u8>,
    donnees: Vec<u8>,
    chaine: Vec<Vec<u8>>,
    certificat_demande: Option<Vec<u8>>,
    racine: String,
    session: [u8; 32],
    aleatoire: [u8; 32],
}

impl<'a> Client<'a> {
    /// Un client pour `hote` (nom ou adresse IPv4), qui fait confiance à `racines` (certificats DER bout à bout),
    /// à la date `maintenant` (secondes depuis 1970 ; 0 : inconnue), avec 32 octets de vrai hasard.
    pub fn new(hote: &str, racines: &'a [u8], maintenant: i64, hasard: &[u8; 32], options: Options) -> Client<'a> {
        let mut alea = Alea { cle: *hasard, n: 0 };
        let mut x = [0u8; 32];
        alea.octets(&mut x);
        let mut p = [0u8; 32];
        alea.octets(&mut p);
        p[0] &= 0x7F; // < n
        p[31] |= 1; // non nul
        let mut session = [0u8; 32];
        alea.octets(&mut session);
        let mut aleatoire = [0u8; 32];
        alea.octets(&mut aleatoire);
        let mut c = Client {
            hote: String::from(hote),
            racines: Racines { der: racines },
            maintenant,
            options,
            etape: Etape::ServerHello,
            x25519: x,
            p256: p,
            retente: false,
            transcript: Vec::new(),
            suite: 0,
            hache: Hache::Sha256,
            secret_hs: Vec::new(),
            s_hs: Vec::new(),
            c_hs: Vec::new(),
            lecture: None,
            ecriture: None,
            entree: Vec::new(),
            sortie: Vec::new(),
            messages: Vec::new(),
            donnees: Vec::new(),
            chaine: Vec::new(),
            certificat_demande: None,
            racine: String::new(),
            session,
            aleatoire,
        };
        let groupe = c.options.groupes[0];
        let hello = c.client_hello(groupe, None);
        c.envoyer_poignee(&hello, 0x0301);
        c
    }

    fn partage(&self, groupe: u16) -> Vec<u8> {
        match groupe {
            P256 => Courbe::p256().publique(&self.p256).unwrap_or_default(),
            _ => x25519_publique(&self.x25519).to_vec(),
        }
    }

    fn client_hello(&mut self, groupe: u16, biscuit: Option<&[u8]>) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(&[0x03, 0x03]);
        b.extend_from_slice(&self.aleatoire);
        b.push(32);
        b.extend_from_slice(&self.session);
        b.extend_from_slice(&(2 * self.options.suites.len() as u16).to_be_bytes());
        for s in &self.options.suites {
            b.extend_from_slice(&s.to_be_bytes());
        }
        b.extend_from_slice(&[1, 0]);
        let mut ext = Vec::new();
        let mut ajouter = |t: u16, d: &[u8]| {
            ext.extend_from_slice(&t.to_be_bytes());
            ext.extend_from_slice(&(d.len() as u16).to_be_bytes());
            ext.extend_from_slice(d);
        };
        if x509_ipv4(&self.hote).is_none() {
            let h = self.hote.as_bytes();
            let mut sni = Vec::new();
            sni.extend_from_slice(&(h.len() as u16 + 3).to_be_bytes());
            sni.push(0);
            sni.extend_from_slice(&(h.len() as u16).to_be_bytes());
            sni.extend_from_slice(h);
            ajouter(0, &sni);
        }
        let mut g = (2 * self.options.groupes.len() as u16).to_be_bytes().to_vec();
        for x in &self.options.groupes {
            g.extend_from_slice(&x.to_be_bytes());
        }
        ajouter(10, &g);
        let algos: [u16; 9] = [0x0403, 0x0503, 0x0804, 0x0805, 0x0806, 0x0807, 0x0401, 0x0501, 0x0601];
        let mut s = (2 * algos.len() as u16).to_be_bytes().to_vec();
        for a in algos {
            s.extend_from_slice(&a.to_be_bytes());
        }
        ajouter(13, &s);
        if let Some(p) = self.options.alpn {
            let mut a = (p.len() as u16 + 1).to_be_bytes().to_vec();
            a.push(p.len() as u8);
            a.extend_from_slice(p.as_bytes());
            ajouter(16, &a);
        }
        ajouter(43, &[2, 0x03, 0x04]);
        if let Some(b) = biscuit {
            ajouter(44, b);
        }
        let cle = self.partage(groupe);
        let mut ks = (cle.len() as u16 + 4).to_be_bytes().to_vec();
        ks.extend_from_slice(&groupe.to_be_bytes());
        ks.extend_from_slice(&(cle.len() as u16).to_be_bytes());
        ks.extend_from_slice(&cle);
        ajouter(51, &ks);
        b.extend_from_slice(&(ext.len() as u16).to_be_bytes());
        b.extend_from_slice(&ext);
        message(1, &b)
    }

    // --- Enregistrements --------------------------------------------------------------------------------------

    fn envoyer_poignee(&mut self, m: &[u8], version: u16) {
        self.transcript.extend_from_slice(m);
        self.envoyer_enregistrement(22, m, version);
    }

    fn envoyer_enregistrement(&mut self, genre: u8, d: &[u8], version: u16) {
        for morceau in d.chunks(MAX_ENREG) {
            match self.ecriture.as_mut() {
                None => {
                    self.sortie.push(genre);
                    self.sortie.extend_from_slice(&version.to_be_bytes());
                    self.sortie.extend_from_slice(&(morceau.len() as u16).to_be_bytes());
                    self.sortie.extend_from_slice(morceau);
                }
                Some(s) => {
                    let mut clair = morceau.to_vec();
                    clair.push(genre);
                    let n = (clair.len() + 16) as u16;
                    let entete = [23, 3, 3, (n >> 8) as u8, n as u8];
                    let nonce = s.nonce();
                    s.aead.sceller(&nonce, &entete, &mut clair);
                    self.sortie.extend_from_slice(&entete);
                    self.sortie.extend_from_slice(&clair);
                }
            }
        }
    }

    /// Les octets à envoyer au serveur.
    pub fn a_envoyer(&mut self) -> Vec<u8> {
        core::mem::take(&mut self.sortie)
    }

    /// Des octets reçus du serveur.
    pub fn recevoir(&mut self, d: &[u8]) -> Result<(), Erreur> {
        if self.etape == Etape::Ferme && self.ecriture.is_none() {
            return Err(Erreur::PasPret);
        }
        self.entree.extend_from_slice(d);
        loop {
            if self.entree.len() < 5 {
                return Ok(());
            }
            let n = usize::from(u16::from_be_bytes([self.entree[3], self.entree[4]]));
            if n > MAX_ENREG + 256 {
                return self.echec(Erreur::Protocole("enregistrement trop long"));
            }
            if self.entree.len() < 5 + n {
                return Ok(());
            }
            let enreg: Vec<u8> = self.entree.drain(..5 + n).collect();
            if let Err(e) = self.enregistrement(&enreg) {
                return self.echec(e);
            }
        }
    }

    fn echec(&mut self, e: Erreur) -> Result<(), Erreur> {
        // Une alerte fatale au serveur (sauf s'il en a envoyé une).
        if !matches!(e, Erreur::Alerte(_)) && self.etape != Etape::Ferme {
            let code = match e {
                Erreur::Certificat(ErreurCertificat::Expire) => 45,
                Erreur::Certificat(ErreurCertificat::Inconnu) => 48,
                Erreur::Certificat(_) => 42,
                Erreur::Signature | Erreur::Fini => 51,
                Erreur::Dechiffrement => 20,
                _ => 10,
            };
            self.envoyer_enregistrement(21, &[2, code], 0x0303);
        }
        self.etape = Etape::Ferme;
        self.ecriture = None;
        Err(e)
    }

    fn enregistrement(&mut self, e: &[u8]) -> Result<(), Erreur> {
        let genre = e[0];
        let (genre, clair) = match (genre, self.lecture.as_mut()) {
            (20, _) if self.etape != Etape::Etabli => return Ok(()),
            (23, Some(s)) => {
                let mut d = e[5..].to_vec();
                let nonce = s.nonce();
                if !s.aead.ouvrir(&nonce, &e[..5], &mut d) {
                    return Err(Erreur::Dechiffrement);
                }
                let fin = d.iter().rposition(|&x| x != 0).ok_or(Erreur::Protocole("enregistrement sans genre"))?;
                let g = d[fin];
                d.truncate(fin);
                (g, d)
            }
            (21 | 22, None) => (genre, e[5..].to_vec()),
            _ => return Err(Erreur::Protocole("enregistrement inattendu")),
        };
        match genre {
            21 => {
                if clair.len() != 2 {
                    return Err(Erreur::Protocole("alerte"));
                }
                if clair[1] == 0 {
                    self.etape = Etape::Ferme;
                    return Ok(());
                }
                self.etape = Etape::Ferme;
                Err(Erreur::Alerte(clair[1]))
            }
            22 => {
                self.messages.extend_from_slice(&clair);
                while self.messages.len() >= 4 {
                    let n = (usize::from(self.messages[1]) << 16) | (usize::from(self.messages[2]) << 8) | usize::from(self.messages[3]);
                    if n > 1 << 17 {
                        return Err(Erreur::Protocole("message trop long"));
                    }
                    if self.messages.len() < 4 + n {
                        break;
                    }
                    let m: Vec<u8> = self.messages.drain(..4 + n).collect();
                    self.poignee(&m)?;
                }
                Ok(())
            }
            23 if self.etape == Etape::Etabli => {
                self.donnees.extend_from_slice(&clair);
                Ok(())
            }
            _ => Err(Erreur::Protocole("genre d'enregistrement")),
        }
    }

    // --- Poignée de main --------------------------------------------------------------------------------------

    fn empreinte_transcript(&self) -> Vec<u8> {
        self.hache.empreinte(&self.transcript)
    }

    fn poignee(&mut self, m: &[u8]) -> Result<(), Erreur> {
        let genre = m[0];
        let corps = &m[4..];
        match (self.etape, genre) {
            (Etape::ServerHello, 2) => self.server_hello(m),
            (Etape::Extensions, 8) => {
                self.transcript.extend_from_slice(m);
                self.etape = Etape::Certificat;
                Ok(())
            }
            (Etape::Certificat, 13) => {
                let mut l = Lecteur(corps);
                self.certificat_demande = Some(l.vecteur8()?.to_vec());
                self.transcript.extend_from_slice(m);
                Ok(())
            }
            (Etape::Certificat, 11) => {
                let mut l = Lecteur(corps);
                l.vecteur8()?;
                let mut liste = Lecteur(l.vecteur24()?);
                while !liste.0.is_empty() {
                    self.chaine.push(liste.vecteur24()?.to_vec());
                    liste.vecteur16()?;
                }
                if self.chaine.is_empty() {
                    return Err(Erreur::Certificat(ErreurCertificat::Vide));
                }
                if !self.options.sans_verification {
                    let chaine: Vec<&[u8]> = self.chaine.iter().map(|c| c.as_slice()).collect();
                    self.racine = x509::verifier_chaine(&chaine, &self.racines, &self.hote, self.maintenant).map_err(Erreur::Certificat)?;
                }
                self.transcript.extend_from_slice(m);
                self.etape = Etape::Verification;
                Ok(())
            }
            (Etape::Verification, 15) => {
                let mut l = Lecteur(corps);
                let algo = l.u16()?;
                let sig = l.vecteur16()?;
                let algo = AlgoSignature::depuis_tls(algo).ok_or(Erreur::Protocole("algorithme de signature"))?;
                if matches!(algo, AlgoSignature::RsaPkcs1(_)) {
                    return Err(Erreur::Protocole("RSA PKCS #1 interdit en TLS 1.3"));
                }
                let mut contenu = alloc::vec![0x20u8; 64];
                contenu.extend_from_slice(b"TLS 1.3, server CertificateVerify\0");
                contenu.extend_from_slice(&self.empreinte_transcript());
                let feuille = Certificat::lire(&self.chaine[0]).map_err(Erreur::Certificat)?;
                let cle = feuille.cle.ok_or(Erreur::Certificat(ErreurCertificat::Illisible))?;
                if !x509::verifier_signature(&cle, algo, &contenu, sig) {
                    return Err(Erreur::Signature);
                }
                self.transcript.extend_from_slice(m);
                self.etape = Etape::Fini;
                Ok(())
            }
            (Etape::Fini, 20) => self.fini(m),
            (Etape::Etabli | Etape::Ferme, 4) => Ok(()), // NewSessionTicket : pas de reprise
            (Etape::Etabli, 24) => {
                // KeyUpdate
                let demande = *corps.first().ok_or(Erreur::Protocole("KeyUpdate"))?;
                let h = self.hache;
                if let Some(l) = self.lecture.as_mut() {
                    let s = etendre_etiquette(h, &l.secret, "traffic upd", &[], h.taille());
                    *l = Sens::new(self.suite, h, s);
                }
                if demande == 1 {
                    self.envoyer_poignee_chiffree(&message(24, &[0]));
                    if let Some(e) = self.ecriture.as_mut() {
                        let s = etendre_etiquette(h, &e.secret, "traffic upd", &[], h.taille());
                        *e = Sens::new(self.suite, h, s);
                    }
                }
                Ok(())
            }
            _ => Err(Erreur::Protocole("message inattendu")),
        }
    }

    fn envoyer_poignee_chiffree(&mut self, m: &[u8]) {
        self.envoyer_enregistrement(22, m, 0x0303);
    }

    fn server_hello(&mut self, m: &[u8]) -> Result<(), Erreur> {
        let mut l = Lecteur(&m[4..]);
        l.u16()?;
        let aleatoire = l.prendre(32)?;
        let session = l.vecteur8()?;
        let suite = l.u16()?;
        l.u8()?;
        let mut ext = Lecteur(l.vecteur16()?);
        if session != self.session || !self.options.suites.contains(&suite) {
            return Err(Erreur::Protocole("ServerHello"));
        }
        let (mut version, mut partage, mut groupe_demande, mut biscuit) = (0u16, None, None, None);
        while !ext.0.is_empty() {
            let t = ext.u16()?;
            let mut d = Lecteur(ext.vecteur16()?);
            match t {
                43 => version = d.u16()?,
                51 => {
                    let g = d.u16()?;
                    if d.0.is_empty() {
                        groupe_demande = Some(g);
                    } else {
                        partage = Some((g, d.vecteur16()?.to_vec()));
                    }
                }
                44 => biscuit = Some(d.0.to_vec()),
                _ => {}
            }
        }
        if version != 0x0304 {
            return Err(Erreur::Protocole("le serveur ne parle pas TLS 1.3"));
        }
        self.suite = suite;
        self.hache = if suite == AES_256_GCM_SHA384 { Hache::Sha384 } else { Hache::Sha256 };
        let hrr = crate::sha2::Hachage::finir({
            let mut h = <Sha256 as crate::sha2::Hachage>::new();
            crate::sha2::Hachage::ajouter(&mut h, b"HelloRetryRequest");
            h
        });
        if aleatoire == &hrr[..32] {
            // HelloRetryRequest : on recommence avec le groupe demandé.
            let g = groupe_demande.ok_or(Erreur::Protocole("HelloRetryRequest sans groupe"))?;
            if self.retente || !self.options.groupes.contains(&g) || g == self.options.groupes[0] {
                return Err(Erreur::Protocole("HelloRetryRequest"));
            }
            self.retente = true;
            let h1 = self.hache.empreinte(&self.transcript);
            self.transcript.clear();
            self.transcript.extend_from_slice(&[254, 0, 0, h1.len() as u8]);
            self.transcript.extend_from_slice(&h1);
            self.transcript.extend_from_slice(m);
            let hello = self.client_hello(g, biscuit.as_deref());
            self.envoyer_poignee(&hello, 0x0303);
            return Ok(());
        }
        let (g, cle) = partage.ok_or(Erreur::Protocole("ServerHello sans clé"))?;
        let attendu = if self.retente { self.options.groupes.iter().copied().find(|x| *x == g) } else { Some(self.options.groupes[0]) };
        if attendu != Some(g) {
            return Err(Erreur::Protocole("groupe inattendu"));
        }
        let commun = match g {
            X25519 => {
                let c: [u8; 32] = cle.as_slice().try_into().map_err(|_| Erreur::Protocole("clé X25519"))?;
                let s = x25519(&self.x25519, &c);
                if s == [0; 32] {
                    return Err(Erreur::Protocole("clé X25519 faible"));
                }
                s.to_vec()
            }
            P256 => Courbe::p256().partager(&self.p256, &cle).ok_or(Erreur::Protocole("clé P-256"))?,
            _ => return Err(Erreur::Protocole("groupe inconnu")),
        };
        self.transcript.extend_from_slice(m);
        let h = self.hache;
        let zeros = alloc::vec![0u8; h.taille()];
        let precoce = extraire(h, &[], &zeros);
        let derive = etendre_etiquette(h, &precoce, "derived", &h.empreinte(&[]), h.taille());
        self.secret_hs = extraire(h, &derive, &commun);
        let t = self.empreinte_transcript();
        self.c_hs = etendre_etiquette(h, &self.secret_hs, "c hs traffic", &t, h.taille());
        self.s_hs = etendre_etiquette(h, &self.secret_hs, "s hs traffic", &t, h.taille());
        self.lecture = Some(Sens::new(suite, h, self.s_hs.clone()));
        self.etape = Etape::Extensions;
        Ok(())
    }

    fn fini(&mut self, m: &[u8]) -> Result<(), Erreur> {
        let h = self.hache;
        let cle = etendre_etiquette(h, &self.s_hs, "finished", &[], h.taille());
        if !egaux(&m[4..], &hmac(h, &cle, &self.empreinte_transcript())) {
            return Err(Erreur::Fini);
        }
        self.transcript.extend_from_slice(m);
        // Secrets de l'application (transcript jusqu'au Finished du serveur).
        let t = self.empreinte_transcript();
        let derive = etendre_etiquette(h, &self.secret_hs, "derived", &h.empreinte(&[]), h.taille());
        let maitre = extraire(h, &derive, &alloc::vec![0u8; h.taille()]);
        let c_ap = etendre_etiquette(h, &maitre, "c ap traffic", &t, h.taille());
        let s_ap = etendre_etiquette(h, &maitre, "s ap traffic", &t, h.taille());
        // Second envol du client : compatibilité, certificat (vide) si demandé, Finished.
        self.sortie.extend_from_slice(&[20, 3, 3, 0, 1, 1]);
        self.ecriture = Some(Sens::new(self.suite, h, self.c_hs.clone()));
        if let Some(ctx) = self.certificat_demande.take() {
            let mut c = alloc::vec![ctx.len() as u8];
            c.extend_from_slice(&ctx);
            c.extend_from_slice(&[0, 0, 0]);
            let mc = message(11, &c);
            self.transcript.extend_from_slice(&mc);
            self.envoyer_poignee_chiffree(&mc);
        }
        let cle_c = etendre_etiquette(h, &self.c_hs, "finished", &[], h.taille());
        let fin = message(20, &hmac(h, &cle_c, &self.empreinte_transcript()));
        self.transcript.extend_from_slice(&fin);
        self.envoyer_poignee_chiffree(&fin);
        self.lecture = Some(Sens::new(self.suite, h, s_ap));
        self.ecriture = Some(Sens::new(self.suite, h, c_ap));
        self.etape = Etape::Etabli;
        self.transcript = Vec::new();
        Ok(())
    }

    // --- Données ----------------------------------------------------------------------------------------------

    pub fn etabli(&self) -> bool {
        self.etape == Etape::Etabli
    }

    /// Le serveur a fermé (close_notify) ou la connexion a échoué.
    pub fn ferme(&self) -> bool {
        self.etape == Etape::Ferme
    }

    pub fn ecrire(&mut self, d: &[u8]) -> Result<(), Erreur> {
        if self.etape != Etape::Etabli {
            return Err(Erreur::PasPret);
        }
        self.envoyer_enregistrement(23, d, 0x0303);
        Ok(())
    }

    /// Les données reçues depuis le dernier appel.
    pub fn lire(&mut self) -> Vec<u8> {
        core::mem::take(&mut self.donnees)
    }

    /// Ferme proprement (close_notify).
    pub fn fermer(&mut self) {
        if self.ecriture.is_some() {
            self.envoyer_enregistrement(21, &[1, 0], 0x0303);
            self.ecriture = None;
        }
    }

    /// La suite choisie par le serveur.
    pub fn suite(&self) -> u16 {
        self.suite
    }

    /// Le nom de la racine qui a garanti le serveur.
    pub fn racine(&self) -> &str {
        &self.racine
    }

    pub fn retente(&self) -> bool {
        self.retente
    }
}

fn message(genre: u8, corps: &[u8]) -> Vec<u8> {
    let n = corps.len();
    let mut m = alloc::vec![genre, (n >> 16) as u8, (n >> 8) as u8, n as u8];
    m.extend_from_slice(corps);
    m
}

fn x509_ipv4(s: &str) -> Option<()> {
    let mut p = s.split('.');
    for _ in 0..4 {
        p.next()?.parse::<u8>().ok()?;
    }
    p.next().is_none().then_some(())
}

struct Lecteur<'a>(&'a [u8]);

impl<'a> Lecteur<'a> {
    fn prendre(&mut self, n: usize) -> Result<&'a [u8], Erreur> {
        if self.0.len() < n {
            return Err(Erreur::Protocole("message coupé"));
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }
    fn u8(&mut self) -> Result<u8, Erreur> {
        Ok(self.prendre(1)?[0])
    }
    fn u16(&mut self) -> Result<u16, Erreur> {
        let b = self.prendre(2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }
    fn vecteur8(&mut self) -> Result<&'a [u8], Erreur> {
        let n = usize::from(self.u8()?);
        self.prendre(n)
    }
    fn vecteur16(&mut self) -> Result<&'a [u8], Erreur> {
        let n = usize::from(self.u16()?);
        self.prendre(n)
    }
    fn vecteur24(&mut self) -> Result<&'a [u8], Erreur> {
        let b = self.prendre(3)?;
        let n = (usize::from(b[0]) << 16) | (usize::from(b[1]) << 8) | usize::from(b[2]);
        self.prendre(n)
    }
}
