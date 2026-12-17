//! Un client HTTP minimal (HTTP/1.0, GET) : suit les redirections, rend le corps.

use alloc::string::String;
use alloc::vec::Vec;

use crate::reseau::{self, Tcp};

/// Une adresse découpée : hôte, port, chemin.
pub struct Url<'a> {
    pub securise: bool,
    pub hote: &'a str,
    pub port: u16,
    pub chemin: &'a str,
}

pub fn decouper(url: &str) -> Result<Url<'_>, String> {
    let (securise, reste) = if let Some(r) = url.strip_prefix("http://") {
        (false, r)
    } else if let Some(r) = url.strip_prefix("https://") {
        (true, r)
    } else {
        (false, url)
    };
    let (hote_port, chemin) = reste.find('/').map_or((reste, "/"), |i| (&reste[..i], &reste[i..]));
    let (hote, port) = match hote_port.rsplit_once(':') {
        Some((h, p)) => (h, p.parse().map_err(|_| String::from("port invalide"))?),
        None => (hote_port, if securise { 443 } else { 80 }),
    };
    if hote.is_empty() {
        return Err("adresse sans hôte".into());
    }
    Ok(Url { securise, hote, port, chemin })
}

/// Une réponse : code, en-têtes, corps.
pub struct Reponse {
    pub code: u16,
    pub entetes: Vec<(String, String)>,
    pub corps: Vec<u8>,
}

impl Reponse {
    pub fn entete(&self, nom: &str) -> Option<&str> {
        self.entetes.iter().find(|(n, _)| n.eq_ignore_ascii_case(nom)).map(|(_, v)| v.as_str())
    }
}

/// Lit une réponse HTTP complète (jusqu'à la fermeture) et la découpe.
pub fn lire_reponse(brut: &[u8]) -> Result<Reponse, String> {
    let fin = brut.windows(4).position(|w| w == b"\r\n\r\n").ok_or("réponse sans en-têtes")?;
    let tete = core::str::from_utf8(&brut[..fin]).map_err(|_| "en-têtes illisibles")?;
    let mut lignes = tete.split("\r\n");
    let code = lignes.next().and_then(|l| l.split(' ').nth(1)).and_then(|c| c.parse().ok()).ok_or("ligne d'état invalide")?;
    let entetes: Vec<(String, String)> =
        lignes.filter_map(|l| l.split_once(':')).map(|(n, v)| (String::from(n.trim()), String::from(v.trim()))).collect();
    let mut corps = brut[fin + 4..].to_vec();
    if let Some(n) = entetes.iter().find(|(n, _)| n.eq_ignore_ascii_case("content-length")).and_then(|(_, v)| v.parse::<usize>().ok()) {
        if corps.len() < n {
            return Err(alloc::format!("réponse coupée : {} octets sur {}", corps.len(), n));
        }
        corps.truncate(n);
    }
    Ok(Reponse { code, entetes, corps })
}

/// La requête GET d'un chemin.
pub fn requete(hote: &str, chemin: &str) -> String {
    alloc::format!("GET {} HTTP/1.0\r\nHost: {}\r\nUser-Agent: VoxelAsm\r\nConnection: close\r\n\r\n", chemin, hote)
}

/// GET en clair (http://) ; les redirections sont suivies (5 au plus).
pub fn obtenir(url: &str) -> Result<Reponse, String> {
    let mut url = String::from(url);
    for _ in 0..5 {
        let u = decouper(&url)?;
        let brut = if u.securise {
            let mut t = crate::tls::Tls::connecter(u.hote, u.port, 10_000)?;
            t.ecrire_tout(requete(u.hote, u.chemin).as_bytes())?;
            t.lire_tout(10_000)?
        } else {
            let ip = reseau::resoudre(u.hote, 5000).map_err(|e| alloc::format!("{} : {}", u.hote, e))?;
            let c = Tcp::connecter(ip, u.port, 10_000).map_err(|e| alloc::format!("{} : {}", u.hote, e))?;
            c.ecrire_tout(requete(u.hote, u.chemin).as_bytes()).map_err(|e| alloc::format!("envoi : {}", e))?;
            c.lire_tout().map_err(|e| alloc::format!("lecture : {}", e))?
        };
        let r = lire_reponse(&brut)?;
        if matches!(r.code, 301 | 302 | 303 | 307 | 308)
            && let Some(l) = r.entete("location")
        {
            let schema = if u.securise { "https" } else { "http" };
            url = if l.starts_with('/') { alloc::format!("{}://{}:{}{}", schema, u.hote, u.port, l) } else { String::from(l) };
            continue;
        }
        return Ok(r);
    }
    Err("trop de redirections".into())
}
