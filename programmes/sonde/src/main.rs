//! Programme d'essai du réseau : adresse, noms, TCP dans les deux sens, UDP, écho, refus.
//! Arguments : « ip:port » du serveur d'essai (DNS, NTP et HTTP sur des ports qui se suivent, voir
//! tools/reseau-essai.py), puis le port TCP à écouter.

#![no_std]
#![no_main]

use voxel::reseau::{self, Ecouteur, Tcp, Udp, texte_ip};
use voxel::{Vec, println, temps};

voxel::principal!(principal);

fn principal() -> i32 {
    if let Some(nom) = voxel::arguments().split_whitespace().next().and_then(|a| a.strip_prefix("internet:")) {
        // Essai à la main : option test-reseau=internet:NOM (racines de Mozilla, noms du DHCP).
        let t0 = temps::ns();
        return match voxel::http::obtenir(&voxel::format!("https://{}/", nom)) {
            Ok(r) => {
                println!("https://{}/ : code {}, {} octets en {} ms", nom, r.code, r.corps.len(), (temps::ns() - t0) / 1_000_000);
                0
            }
            Err(e) => {
                println!("https://{}/ : {}", nom, e);
                1
            }
        };
    }
    match essai() {
        Ok(()) => {
            println!("essai du réseau réussi");
            0
        }
        Err(e) => {
            println!("échec : {}", e);
            1
        }
    }
}

type R = Result<(), voxel::String>;

fn essai() -> R {
    let mut args = voxel::arguments().split_whitespace();
    let serveur = args.next().unwrap_or("10.0.2.2:47100");
    let (ip, base) = serveur.split_once(':').ok_or("serveur ip:port attendu")?;
    let base: u16 = base.parse().map_err(|_| "port")?;
    let ip = lire_ip(ip).ok_or("adresse du serveur")?;
    let ecoute: u16 = args.next().and_then(|p| p.parse().ok()).unwrap_or(7000);

    // 1. Une adresse (DHCP).
    let debut = temps::ns();
    let e = loop {
        let e = reseau::etat().map_err(|e| voxel::format!("état : {}", e))?;
        if e.origine != 0 {
            break e;
        }
        if temps::ns() - debut > 15_000_000_000 {
            return Err("pas d'adresse après 15 s".into());
        }
        temps::dormir_ms(100);
    };
    println!(
        "adresse {} ({}), masque {}, passerelle {}, mac {:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}",
        texte_ip(e.ip),
        ["aucune", "DHCP", "lien local", "fixe"][usize::from(e.origine.min(3))],
        texte_ip(e.masque),
        texte_ip(e.passerelle),
        e.mac[0], e.mac[1], e.mac[2], e.mac[3], e.mac[4], e.mac[5]
    );

    // 2. Noms (le serveur DNS d'essai est donné par l'option dns=).
    let monde = reseau::resoudre("monde.essai", 5000).map_err(|e| voxel::format!("résoudre monde.essai : {}", e))?;
    let inconnu = reseau::resoudre("inconnu.essai", 5000);
    println!("monde.essai -> {}, inconnu.essai -> {}", texte_ip(monde), match inconnu {
        Ok(i) => texte_ip(i),
        Err(e) => voxel::format!("{}", e),
    });
    if monde != ip || inconnu.is_ok() {
        return Err("noms mal résolus".into());
    }

    // 3. TCP : une page d'un mégaoctet, vérifiée.
    let t0 = temps::ns();
    let c = Tcp::connecter(ip, base + 80, 5000).map_err(|e| voxel::format!("connexion HTTP : {}", e))?;
    c.ecrire_tout(b"GET /essai/1000000 HTTP/1.0\r\nHost: monde.essai\r\n\r\n").map_err(|e| voxel::format!("envoi : {}", e))?;
    let r = c.lire_tout().map_err(|e| voxel::format!("lecture : {}", e))?;
    drop(c);
    let ms = (temps::ns() - t0) / 1_000_000;
    let corps = r.windows(4).position(|w| w == b"\r\n\r\n").map(|i| &r[i + 4..]).ok_or("réponse HTTP sans corps")?;
    let juste = corps.len() == 1_000_000 && corps.iter().enumerate().all(|(i, &b)| b == ((i * 7 + 3) % 251) as u8);
    println!("HTTP : {} octets reçus en {} ms, {}", corps.len(), ms, if juste { "contenu juste" } else { "contenu faux" });
    if !juste {
        return Err("page abîmée".into());
    }

    // 4. UDP : écho par le serveur.
    let u = Udp::ouvrir(0).map_err(|e| voxel::format!("udp : {}", e))?;
    let mut recus = 0;
    for k in 0..3u8 {
        let m = [b'u', b'd', b'p', b'0' + k];
        u.envoyer(ip, base + 7, &m).map_err(|e| voxel::format!("udp envoyer : {}", e))?;
        let mut t = [0u8; 64];
        if let Ok((n, de, _)) = u.recevoir(&mut t, 2000)
            && de == ip
            && t[..n] == m
        {
            recus += 1;
        }
    }
    println!("UDP : {} échos sur 3", recus);
    if recus == 0 {
        return Err("aucun écho UDP".into());
    }

    // 5. Écho ICMP vers la passerelle.
    match reseau::echo(e.passerelle, 2000) {
        Ok(ms) => println!("écho ICMP de {} en {} ms", texte_ip(e.passerelle), ms),
        Err(x) => println!("écho ICMP de {} : {}", texte_ip(e.passerelle), x),
    }

    // 6. Refus : un port fermé.
    match Tcp::connecter(ip, base + 99, 5000) {
        Err(x) => println!("port fermé : {}", x),
        Ok(_) => return Err("port fermé accepté".into()),
    }

    // 7. Écoute : le serveur d'essai vient nous voir (redirection de QEMU).
    let l = Ecouteur::ouvrir(ecoute).map_err(|e| voxel::format!("écouter : {}", e))?;
    println!("écoute sur le port {}", ecoute);
    let c = l.accepter(30_000).map_err(|e| voxel::format!("accepter : {}", e))?;
    let mut t = [0u8; 256];
    let mut lu = Vec::new();
    while !lu.contains(&b'\n') {
        let n = c.recevoir(&mut t, 5000).map_err(|e| voxel::format!("lire : {}", e))?;
        if n == 0 {
            break;
        }
        lu.extend_from_slice(&t[..n]);
    }
    let texte = core::str::from_utf8(&lu).unwrap_or("?").trim();
    println!("reçu de l'hôte : « {} »", texte);
    c.ecrire_tout(voxel::format!("bonjour l'hote, tu as dit {} octets\n", lu.len()).as_bytes()).map_err(|e| voxel::format!("répondre : {}", e))?;
    drop(c);

    // 8. TLS 1.3 : la racine d'essai par HTTP, puis un fichier par TLS (openssl s_server sur le Mac).
    let r = voxel::http::obtenir(&voxel::format!("http://monde.essai:{}/fichier/racine.der", base + 80))?;
    if r.code != 200 {
        return Err(voxel::format!("racine d'essai : code {}", r.code));
    }
    let racine: &'static [u8] = voxel::Box::leak(r.corps.into_boxed_slice());
    let t0 = temps::ns();
    let mut t = voxel::tls::Tls::connecter_racines("monde.essai", base + 443, 5000, Default::default(), racine)?;
    let poignee = (temps::ns() - t0) / 1_000_000;
    t.ecrire_tout(b"GET /gros.bin HTTP/1.0\r\n\r\n")?;
    let brut = t.lire_tout(10_000)?;
    let ms = (temps::ns() - t0) / 1_000_000;
    let corps = brut.windows(4).position(|w| w == b"\r\n\r\n").map(|i| &brut[i + 4..]).ok_or("réponse TLS sans corps")?;
    let juste = corps.len() == 1_500_000 && corps.iter().enumerate().all(|(i, &b)| b == (i as u32 * 13 + 5) as u8);
    println!(
        "TLS 1.3 : suite {:04x}, garanti par « {} », poignée de main {} ms, {} octets en {} ms, {}",
        t.suite(),
        t.racine(),
        poignee,
        corps.len(),
        ms,
        if juste { "contenu juste" } else { "contenu faux" }
    );
    if !juste {
        return Err("fichier TLS abîmé".into());
    }
    drop(t);
    // Un mauvais nom est refusé.
    match voxel::tls::Tls::connecter_racines("10.0.2.2", base + 443, 5000, Default::default(), racine) {
        Ok(_) => println!("TLS par adresse : accepté (certificat avec l'adresse)"),
        Err(e) => println!("TLS par adresse : {}", e),
    }

    let e2 = reseau::etat().map_err(|e| voxel::format!("état : {}", e))?;
    println!("trames : {} reçues, {} émises", e2.recues, e2.emises);
    Ok(())
}

fn lire_ip(s: &str) -> Option<reseau::Ip> {
    let mut ip = [0u8; 4];
    let mut p = s.split('.');
    for o in &mut ip {
        *o = p.next()?.parse().ok()?;
    }
    p.next().is_none().then_some(ip)
}
