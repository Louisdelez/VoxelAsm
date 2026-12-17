//! Connexions chiffrées (TLS 1.3) : le client de la caisse `chiffre` au-dessus d'une connexion TCP, vérifié par
//! les racines de confiance de `/VOXELASM/RACINES.BIN` (droit de lire).

use alloc::string::String;
use alloc::vec::Vec;

use chiffre::tls::{Client, Options};

use crate::reseau::{self, Tcp};
use crate::{fichier, temps};

static mut RACINES: Option<&'static [u8]> = None;

fn racines() -> Result<&'static [u8], String> {
    // Lu une fois ; les fils d'un même programme qui se croiseraient ici liraient deux fois, sans mal.
    if let Some(r) = unsafe { *(&raw const RACINES) } {
        return Ok(r);
    }
    let d = fichier::lire("/VOXELASM/RACINES.BIN").map_err(|e| alloc::format!("racines de confiance : {}", e))?;
    let r: &'static [u8] = alloc::boxed::Box::leak(d.into_boxed_slice());
    unsafe { *(&raw mut RACINES) = Some(r) };
    Ok(r)
}

/// Du hasard (appel ALEATOIRE).
pub fn hasard(d: &mut [u8]) {
    for m in d.chunks_mut(4096) {
        crate::appel::appel2(appels::ALEATOIRE, m.as_mut_ptr() as u64, m.len() as u64);
    }
}

pub struct Tls {
    tcp: Tcp,
    client: Client<'static>,
}

fn texte(e: chiffre::tls::Erreur) -> String {
    alloc::format!("TLS : {:?}", e)
}

impl Tls {
    /// Se connecte à `hote:port` et fait la poignée de main (au plus `delai_ms` par attente).
    pub fn connecter(hote: &str, port: u16, delai_ms: u64) -> Result<Tls, String> {
        Self::connecter_avec(hote, port, delai_ms, Options::default())
    }

    pub fn connecter_avec(hote: &str, port: u16, delai_ms: u64, options: Options) -> Result<Tls, String> {
        Self::connecter_racines(hote, port, delai_ms, options, racines()?)
    }

    /// Avec d'autres racines de confiance que celles du système (essais, réseau privé).
    pub fn connecter_racines(hote: &str, port: u16, delai_ms: u64, options: Options, racines: &'static [u8]) -> Result<Tls, String> {
        let ip = reseau::resoudre(hote, 5000).map_err(|e| alloc::format!("{} : {}", hote, e))?;
        let tcp = Tcp::connecter(ip, port, delai_ms).map_err(|e| alloc::format!("{} : {}", hote, e))?;
        let mut h = [0u8; 32];
        hasard(&mut h);
        let date = temps::date();
        let client = Client::new(hote, racines, if date > 1_600_000_000 { date } else { 0 }, &h, options);
        let mut t = Tls { tcp, client };
        let mut tampon = alloc::vec![0u8; 16384];
        while !t.client.etabli() {
            t.vider()?;
            let n = t.tcp.recevoir(&mut tampon, delai_ms).map_err(|e| alloc::format!("poignée de main : {}", e))?;
            if n == 0 {
                return Err("le serveur a fermé pendant la poignée de main".into());
            }
            let r = t.client.recevoir(&tampon[..n]);
            t.vider()?;
            r.map_err(texte)?;
        }
        t.vider()?;
        Ok(t)
    }

    fn vider(&mut self) -> Result<(), String> {
        let s = self.client.a_envoyer();
        if !s.is_empty() {
            self.tcp.ecrire_tout(&s).map_err(|e| alloc::format!("envoi : {}", e))?;
        }
        Ok(())
    }

    pub fn ecrire_tout(&mut self, d: &[u8]) -> Result<(), String> {
        self.client.ecrire(d).map_err(texte)?;
        self.vider()
    }

    /// Lit ce qui arrive (au plus `delai_ms`) ; vide quand le serveur a fermé.
    pub fn lire(&mut self, delai_ms: u64) -> Result<Vec<u8>, String> {
        let mut tampon = alloc::vec![0u8; 16384];
        loop {
            let d = self.client.lire();
            if !d.is_empty() || self.client.ferme() {
                return Ok(d);
            }
            let n = self.tcp.recevoir(&mut tampon, delai_ms).map_err(|e| alloc::format!("lecture : {}", e))?;
            if n == 0 {
                return Ok(Vec::new());
            }
            let r = self.client.recevoir(&tampon[..n]);
            self.vider()?;
            r.map_err(texte)?;
        }
    }

    /// Tout, jusqu'à la fermeture.
    pub fn lire_tout(&mut self, delai_ms: u64) -> Result<Vec<u8>, String> {
        let mut v = Vec::new();
        loop {
            let d = self.lire(delai_ms)?;
            if d.is_empty() {
                return Ok(v);
            }
            v.extend_from_slice(&d);
        }
    }

    /// La racine de confiance qui garantit le serveur.
    pub fn racine(&self) -> &str {
        self.client.racine()
    }

    pub fn suite(&self) -> u16 {
        self.client.suite()
    }
}

impl Drop for Tls {
    fn drop(&mut self) {
        self.client.fermer();
        let _ = self.vider();
    }
}
