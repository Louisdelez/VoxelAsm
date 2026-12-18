//! Le réseau du caisson : les modules de la carte virtio-net (pris au disque d'installation de Debian, même
//! noyau) chargés au démarrage, la carte `eth0` allumée, une adresse demandée par DHCP, puis les commandes
//! `reseau`, `web`, `telecharger` (HTTP et HTTPS : TLS 1.3 par la caisse `chiffre` du système) et `confiance`.
//!
//! La carte est branchée par VoxelAsm sur le réseau de la machine (un pont) : le caisson y est une machine de
//! plus, avec sa propre adresse MAC et sa propre adresse IP.

use std::fs;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpStream, ToSocketAddrs, UdpSocket};
use std::os::fd::AsRawFd;
use std::time::{Duration, Instant};

use crate::appel;

const CARTE: &str = "eth0";
/// Les modules, dans l'ordre où ils dépendent l'un de l'autre.
const MODULES: [&str; 3] = ["failover", "net_failover", "virtio_net"];

/// L'adresse obtenue.
pub struct Adresses {
    pub ip: Ipv4Addr,
    pub masque: Ipv4Addr,
    pub passerelle: Ipv4Addr,
    pub dns: Ipv4Addr,
}

/// Charge les modules de la carte (s'ils sont dans `/modules`) ; vrai si `eth0` est là.
pub fn charger_modules() -> bool {
    for m in MODULES {
        let chemin = format!("/modules/{m}.ko");
        let Ok(f) = fs::File::open(&chemin) else { return false };
        // finit_module(fd, "", 0) ; déjà là (-17) : bien.
        let r = appel(313, [f.as_raw_fd() as u64, b"\0".as_ptr() as u64, 0, 0, 0]);
        if r < 0 && r != -17 {
            println!("caisson : module {m} non charge ({r})");
            return false;
        }
    }
    fs::metadata(format!("/sys/class/net/{CARTE}")).is_ok()
}

fn ifreq(nom: &str) -> [u8; 40] {
    let mut r = [0u8; 40];
    r[..nom.len()].copy_from_slice(nom.as_bytes());
    r
}

fn sockaddr(ip: Ipv4Addr) -> [u8; 16] {
    let mut s = [0u8; 16];
    s[0] = 2; // AF_INET
    s[4..8].copy_from_slice(&ip.octets());
    s
}

fn ioctl(fd: i32, demande: u64, arg: *mut u8) -> i64 {
    appel(16, [fd as u64, demande, arg as u64, 0, 0])
}

/// Allume la carte.
fn allumer(fd: i32) -> Result<(), String> {
    let mut r = ifreq(CARTE);
    if ioctl(fd, 0x8913, r.as_mut_ptr()) < 0 {
        return Err(String::from("SIOCGIFFLAGS"));
    }
    let drapeaux = u16::from_ne_bytes([r[16], r[17]]) | 1; // IFF_UP
    r[16..18].copy_from_slice(&drapeaux.to_ne_bytes());
    if ioctl(fd, 0x8914, r.as_mut_ptr()) < 0 {
        return Err(String::from("SIOCSIFFLAGS"));
    }
    Ok(())
}

/// Donne l'adresse à la carte, la route par défaut et le serveur de noms.
fn configurer(fd: i32, a: &Adresses) -> Result<(), String> {
    for (demande, ip) in [(0x8916u64, a.ip), (0x891C, a.masque)] {
        let mut r = ifreq(CARTE);
        r[16..32].copy_from_slice(&sockaddr(ip));
        if ioctl(fd, demande, r.as_mut_ptr()) < 0 {
            return Err(format!("ioctl {demande:#x}"));
        }
    }
    if !a.passerelle.is_unspecified() {
        // struct rtentry : destination 8, passerelle 24, masque 40, drapeaux 56 (RTF_UP | RTF_GATEWAY).
        let mut rt = [0u8; 120];
        rt[8..24].copy_from_slice(&sockaddr(Ipv4Addr::UNSPECIFIED));
        rt[24..40].copy_from_slice(&sockaddr(a.passerelle));
        rt[40..56].copy_from_slice(&sockaddr(Ipv4Addr::UNSPECIFIED));
        rt[56..58].copy_from_slice(&3u16.to_ne_bytes());
        let r = ioctl(fd, 0x890B, rt.as_mut_ptr());
        if r < 0 && r != -17 {
            return Err(String::from("SIOCADDRT"));
        }
    }
    let _ = fs::create_dir_all("/etc");
    let _ = fs::write("/etc/resolv.conf", format!("nameserver {}\n", a.dns));
    Ok(())
}

fn mac() -> [u8; 6] {
    let t = fs::read_to_string(format!("/sys/class/net/{CARTE}/address")).unwrap_or_default();
    let mut m = [0u8; 6];
    for (i, o) in t.trim().split(':').take(6).enumerate() {
        m[i] = u8::from_str_radix(o, 16).unwrap_or(0);
    }
    m
}

/// Un message DHCP (`genre` : 1 découverte, 3 demande).
fn message(xid: u32, mac: &[u8; 6], genre: u8, offre: Option<(Ipv4Addr, Ipv4Addr)>) -> Vec<u8> {
    let mut m = vec![0u8; 240];
    m[0] = 1; // demande
    m[1] = 1; // Ethernet
    m[2] = 6;
    m[4..8].copy_from_slice(&xid.to_be_bytes());
    m[10] = 0x80; // réponse en diffusion : nous n'avons pas encore d'adresse
    m[28..34].copy_from_slice(mac);
    m[236..240].copy_from_slice(&[99, 130, 83, 99]);
    m.extend_from_slice(&[53, 1, genre]);
    if let Some((ip, serveur)) = offre {
        m.extend_from_slice(&[50, 4]);
        m.extend_from_slice(&ip.octets());
        m.extend_from_slice(&[54, 4]);
        m.extend_from_slice(&serveur.octets());
    }
    m.extend_from_slice(&[55, 3, 1, 3, 6, 255]);
    m
}

/// Les options d'une réponse DHCP : (genre, serveur, masque, passerelle, dns).
fn options(r: &[u8]) -> (u8, Option<Ipv4Addr>, Option<Ipv4Addr>, Option<Ipv4Addr>, Option<Ipv4Addr>) {
    let ip = |d: &[u8]| (d.len() >= 4).then(|| Ipv4Addr::new(d[0], d[1], d[2], d[3]));
    let (mut genre, mut serveur, mut masque, mut passerelle, mut dns) = (0, None, None, None, None);
    let mut i = 240;
    while i + 1 < r.len() && r[i] != 255 {
        if r[i] == 0 {
            i += 1;
            continue;
        }
        let (code, n) = (r[i], usize::from(r[i + 1]));
        let Some(d) = r.get(i + 2..i + 2 + n) else { break };
        match code {
            53 if n == 1 => genre = d[0],
            54 => serveur = ip(d),
            1 => masque = ip(d),
            3 => passerelle = ip(d),
            6 => dns = ip(d),
            _ => {}
        }
        i += 2 + n;
    }
    (genre, serveur, masque, passerelle, dns)
}

/// Attend la réponse DHCP `genre` à notre `xid` ; rend (adresse proposée, réponse).
fn attendre(s: &UdpSocket, xid: u32, genre: u8, jusqu: Instant) -> Option<(Ipv4Addr, Vec<u8>)> {
    let mut b = [0u8; 1500];
    while Instant::now() < jusqu {
        let Ok(n) = s.recv(&mut b) else { continue };
        let r = &b[..n];
        if n < 240 || r[0] != 2 || r[4..8] != xid.to_be_bytes() || r[236..240] != [99, 130, 83, 99] {
            continue;
        }
        if options(r).0 == genre {
            return Some((Ipv4Addr::new(r[16], r[17], r[18], r[19]), r.to_vec()));
        }
    }
    None
}

/// Demande une adresse (DHCP : découverte, offre, demande, accord).
fn dhcp() -> Result<Adresses, String> {
    let s = UdpSocket::bind("0.0.0.0:68").map_err(|e| format!("port 68 : {e}"))?;
    s.set_broadcast(true).map_err(|e| e.to_string())?;
    let nom = b"eth0\0";
    // SO_BINDTODEVICE : par cette carte (elle n'a pas encore d'adresse).
    appel(54, [s.as_raw_fd() as u64, 1, 25, nom.as_ptr() as u64, nom.len() as u64]);
    s.set_read_timeout(Some(Duration::from_millis(500))).map_err(|e| e.to_string())?;
    let mac = mac();
    let mut x = [0u8; 4];
    appel(318, [x.as_mut_ptr() as u64, 4, 0, 0, 0]); // getrandom
    let xid = u32::from_ne_bytes(x) ^ u32::from_be_bytes([mac[2], mac[3], mac[4], mac[5]]);
    let diffusion = "255.255.255.255:67";
    for _ in 0..4 {
        let _ = s.send_to(&message(xid, &mac, 1, None), diffusion);
        let Some((ip, offre)) = attendre(&s, xid, 2, Instant::now() + Duration::from_secs(3)) else { continue };
        let serveur = options(&offre).1.unwrap_or(Ipv4Addr::UNSPECIFIED);
        let _ = s.send_to(&message(xid, &mac, 3, Some((ip, serveur))), diffusion);
        if let Some((ip, accord)) = attendre(&s, xid, 5, Instant::now() + Duration::from_secs(3)) {
            let (_, _, masque, passerelle, dns) = options(&accord);
            let passerelle = passerelle.unwrap_or(Ipv4Addr::UNSPECIFIED);
            return Ok(Adresses {
                ip,
                masque: masque.unwrap_or(Ipv4Addr::new(255, 255, 255, 0)),
                passerelle,
                dns: dns.unwrap_or(passerelle),
            });
        }
    }
    Err(String::from("pas de reponse DHCP"))
}

/// Au démarrage : modules, carte, adresse. Rend l'adresse, ou pourquoi il n'y en a pas.
pub fn demarrer() -> Result<Adresses, String> {
    if !charger_modules() {
        return Err(String::from("pas de carte reseau (le caisson n'a pas le droit au reseau)"));
    }
    let s = UdpSocket::bind("0.0.0.0:0").map_err(|e| e.to_string())?;
    let fd = s.as_raw_fd();
    allumer(fd)?;
    let a = dhcp()?;
    configurer(fd, &a)?;
    Ok(a)
}

/// La commande `reseau` : l'adresse de la carte et ses compteurs.
pub fn etat() {
    let lire = |f: &str| fs::read_to_string(format!("/sys/class/net/{CARTE}/{f}")).unwrap_or_default().trim().to_string();
    if fs::metadata(format!("/sys/class/net/{CARTE}")).is_err() {
        println!("reseau : pas de carte");
        return;
    }
    let route = fs::read_to_string("/proc/net/route").unwrap_or_default();
    let passerelle = route.lines().skip(1).find_map(|l| {
        let c: Vec<&str> = l.split_whitespace().collect();
        (c.len() > 2 && c[1] == "00000000").then(|| u32::from_str_radix(c[2], 16).ok()).flatten()
    });
    let dns = fs::read_to_string("/etc/resolv.conf").unwrap_or_default();
    println!(
        "{CARTE} : {} ({}), recu {} octets, envoye {} octets",
        lire("address"),
        lire("operstate"),
        lire("statistics/rx_bytes"),
        lire("statistics/tx_bytes")
    );
    // SIOCGIFADDR : l'adresse de la carte.
    let ip = UdpSocket::bind("0.0.0.0:0").ok().and_then(|s| {
        let mut r = ifreq(CARTE);
        (ioctl(s.as_raw_fd(), 0x8915, r.as_mut_ptr()) >= 0).then(|| Ipv4Addr::new(r[20], r[21], r[22], r[23]))
    });
    println!(
        "adresse {}, passerelle {}, {}",
        ip.map_or(String::from("aucune"), |i| i.to_string()),
        passerelle.map_or(String::from("aucune"), |p| Ipv4Addr::from(p.swap_bytes()).to_string()),
        dns.trim()
    );
}

/// Les racines de confiance de TLS : celles du système (`/etc/racines.bin`, de Mozilla), plus celles ajoutées
/// par `confiance` (`/etc/confiance/*.der`), certificats DER bout à bout.
fn racines() -> Vec<u8> {
    let mut r = fs::read("/etc/racines.bin").unwrap_or_default();
    if let Ok(d) = fs::read_dir("/etc/confiance") {
        for e in d.flatten() {
            r.extend(fs::read(e.path()).unwrap_or_default());
        }
    }
    r
}

/// `confiance FICHIER` : ajoute une racine de confiance (certificat DER ou PEM), jusqu'à l'extinction.
pub fn confiance(chemin: &str) {
    let d = match fs::read(chemin) {
        Ok(d) => d,
        Err(e) => return println!("confiance : {chemin} : {e}"),
    };
    let der = if d.starts_with(b"-----BEGIN") { pem(&d) } else { Some(d) };
    let Some(der) = der.filter(|d| d.len() > 4 && d[0] == 0x30) else {
        return println!("confiance : {chemin} : pas un certificat");
    };
    let _ = fs::create_dir_all("/etc/confiance");
    let n = fs::read_dir("/etc/confiance").map(|d| d.count()).unwrap_or(0);
    match fs::write(format!("/etc/confiance/{n}.der"), &der) {
        Ok(()) => println!("{chemin} : racine de confiance ajoutee ({} octets)", der.len()),
        Err(e) => println!("confiance : {e}"),
    }
}

/// Le premier certificat d'un fichier PEM, en DER.
fn pem(d: &[u8]) -> Option<Vec<u8>> {
    let t = std::str::from_utf8(d).ok()?;
    let debut = t.find("-----BEGIN CERTIFICATE-----")? + 27;
    let fin = debut + t[debut..].find("-----END")?;
    let mut sortie = Vec::new();
    let (mut acc, mut bits) = (0u32, 0);
    for c in t[debut..fin].bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            sortie.push((acc >> bits) as u8);
        }
    }
    Some(sortie)
}

fn erreur_tls(e: chiffre::tls::Erreur) -> String {
    match e {
        chiffre::tls::Erreur::Certificat(c) => format!("TLS : certificat refuse ({c:?})"),
        e => format!("TLS : {e:?}"),
    }
}

/// Une connexion TLS 1.3 (le client de la caisse `chiffre` de VoxelAsm, sur une connexion TCP) : envoie
/// `requete`, rend tout ce qui revient et ce qui garantit le serveur.
fn tls(c: &mut TcpStream, hote: &str, requete: &[u8]) -> Result<(Vec<u8>, String), String> {
    use chiffre::tls::{Client, Options};
    let racines = racines();
    if racines.is_empty() {
        return Err(String::from("pas de racines de confiance"));
    }
    let mut hasard = [0u8; 32];
    appel(318, [hasard.as_mut_ptr() as u64, 32, 0, 0, 0]); // getrandom
    let date = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let mut client = Client::new(hote, &racines, if date > 1_600_000_000 { date } else { 0 }, &hasard, Options::default());
    let mut tampon = vec![0u8; 16384];
    let envoyer = |client: &mut Client, c: &mut TcpStream| {
        let s = client.a_envoyer();
        if s.is_empty() { Ok(()) } else { c.write_all(&s).map_err(|e| format!("envoi : {e}")) }
    };
    while !client.etabli() {
        envoyer(&mut client, c)?;
        let n = c.read(&mut tampon).map_err(|e| format!("poignee de main : {e}"))?;
        if n == 0 {
            return Err(String::from("le serveur a ferme pendant la poignee de main"));
        }
        let r = client.recevoir(&tampon[..n]);
        envoyer(&mut client, c)?;
        r.map_err(erreur_tls)?;
    }
    client.ecrire(requete).map_err(erreur_tls)?;
    envoyer(&mut client, c)?;
    let mut tout = Vec::new();
    loop {
        tout.extend(client.lire());
        if client.ferme() {
            break;
        }
        let n = c.read(&mut tampon).map_err(|e| format!("lecture : {e}"))?;
        if n == 0 {
            break;
        }
        let r = client.recevoir(&tampon[..n]);
        envoyer(&mut client, c)?;
        r.map_err(erreur_tls)?;
    }
    tout.extend(client.lire());
    let info = format!("TLS 1.3 : suite {:04x}, garanti par « {} »", client.suite(), client.racine());
    client.fermer();
    let _ = envoyer(&mut client, c);
    Ok((tout, info))
}

/// Une page : son statut, son corps, et pour HTTPS ce qui garantit le serveur.
pub struct Page {
    pub statut: String,
    pub corps: Vec<u8>,
    pub tls: Option<String>,
}

/// Une requête HTTP ou HTTPS GET.
pub fn obtenir(url: &str) -> Result<Page, String> {
    let (chiffre, reste) = if let Some(r) = url.strip_prefix("https://") {
        (true, r)
    } else {
        (false, url.strip_prefix("http://").unwrap_or(url))
    };
    let (hote, chemin) = reste.split_once('/').map_or((reste, String::from("/")), |(h, c)| (h, format!("/{c}")));
    let (nom, port) = match hote.rsplit_once(':') {
        Some((n, p)) => (n, p.parse::<u16>().map_err(|_| String::from("port invalide"))?),
        None => (hote, if chiffre { 443 } else { 80 }),
    };
    let adresse = (nom, port).to_socket_addrs().map_err(|e| format!("{nom} : {e}"))?.next().ok_or(format!("{nom} : introuvable"))?;
    let mut c = TcpStream::connect_timeout(&adresse, Duration::from_secs(10)).map_err(|e| format!("{adresse} : {e}"))?;
    c.set_read_timeout(Some(Duration::from_secs(30))).map_err(|e| e.to_string())?;
    let requete = format!("GET {chemin} HTTP/1.0\r\nHost: {hote}\r\nUser-Agent: caisson-voxelasm\r\nConnection: close\r\n\r\n");
    let (tout, tls) = if chiffre {
        let (t, info) = tls(&mut c, nom, requete.as_bytes())?;
        (t, Some(info))
    } else {
        c.write_all(requete.as_bytes()).map_err(|e| e.to_string())?;
        let mut t = Vec::new();
        c.read_to_end(&mut t).map_err(|e| e.to_string())?;
        (t, None)
    };
    let fin = tout.windows(4).position(|w| w == b"\r\n\r\n").ok_or("reponse sans en-tetes")?;
    let entetes = String::from_utf8_lossy(&tout[..fin]).into_owned();
    let statut = entetes.lines().next().unwrap_or("").to_string();
    Ok(Page { statut, corps: tout[fin + 4..].to_vec(), tls })
}

/// La commande `web URL [fichier]` : le statut, la taille et le début de la page ; avec un fichier, la page y
/// est écrite.
pub fn web(reste: &str) {
    let (url, fichier) = reste.split_once(' ').map_or((reste, ""), |(u, f)| (u, f.trim()));
    match obtenir(url) {
        Ok(p) => {
            if let Some(t) = &p.tls {
                println!("{t}");
            }
            println!("{} ({} octets)", p.statut, p.corps.len());
            if !fichier.is_empty() {
                match fs::write(fichier, &p.corps) {
                    Ok(()) => println!("-> {fichier}"),
                    Err(e) => println!("web : {fichier} : {e}"),
                }
                return;
            }
            let texte = String::from_utf8_lossy(&p.corps[..p.corps.len().min(2000)]).into_owned();
            for l in texte.lines().take(20) {
                println!("{l}");
            }
        }
        Err(e) => println!("web : {e}"),
    }
}
