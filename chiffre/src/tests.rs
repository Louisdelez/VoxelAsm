use std::process::Command;
use std::vec::Vec;

use crate::sha2::*;

fn hex(d: &[u8]) -> std::string::String {
    d.iter().map(|b| std::format!("{:02x}", b)).collect()
}

pub fn de_hex(s: &str) -> Vec<u8> {
    let s: Vec<u8> = s.bytes().filter(|c| c.is_ascii_hexdigit()).collect();
    s.chunks(2).map(|c| u8::from_str_radix(std::str::from_utf8(c).unwrap(), 16).unwrap()).collect()
}

/// Le Python de macOS, pour les valeurs de référence.
fn python(code: &str) -> std::string::String {
    let s = Command::new("/usr/bin/python3").args(["-I", "-c", code]).output().unwrap();
    assert!(s.status.success(), "{}", std::string::String::from_utf8_lossy(&s.stderr));
    std::string::String::from_utf8(s.stdout).unwrap().trim().into()
}

#[test]
fn sha2_hmac_hkdf() {
    // Longueurs autour des bords de blocs, comparées à hashlib et hmac.
    let tailles = [0usize, 1, 3, 55, 56, 63, 64, 65, 111, 112, 127, 128, 129, 1000, 100_000];
    let mut attendu = std::string::String::new();
    let code = std::format!(
        "import hashlib,hmac\nfor n in {:?}:\n d=bytes((i*31+7)%256 for i in range(n)); k=bytes(range(n%200))\n print(hashlib.sha256(d).hexdigest(),hashlib.sha384(d).hexdigest(),hashlib.sha512(d).hexdigest(),hmac.new(k,d,'sha256').hexdigest(),hmac.new(k,d,'sha384').hexdigest())",
        tailles
    );
    attendu.push_str(&python(&code));
    for (n, ligne) in tailles.iter().zip(attendu.lines()) {
        let d: Vec<u8> = (0..*n).map(|i| ((i * 31 + 7) % 256) as u8).collect();
        let k: Vec<u8> = (0..n % 200).map(|i| i as u8).collect();
        let mut v = ligne.split(' ');
        assert_eq!(hex(&Sha256::empreinte(&d)[..32]), v.next().unwrap(), "sha256 {}", n);
        assert_eq!(hex(&Sha384::empreinte(&d)[..48]), v.next().unwrap(), "sha384 {}", n);
        assert_eq!(hex(&Sha512::empreinte(&d)[..64]), v.next().unwrap(), "sha512 {}", n);
        assert_eq!(hex(&Hmac::<Sha256>::calculer(&k, &d)[..32]), v.next().unwrap(), "hmac256 {}", n);
        assert_eq!(hex(&Hmac::<Sha384>::calculer(&k, &d)[..48]), v.next().unwrap(), "hmac384 {}", n);
        // Par morceaux.
        let mut h = Sha256::new();
        for m in d.chunks(17) {
            h.ajouter(m);
        }
        assert_eq!(h.finir(), Sha256::empreinte(&d));
    }
    // HKDF : RFC 5869, cas 1.
    let ikm = [0x0bu8; 22];
    let sel = de_hex("000102030405060708090a0b0c");
    let info = de_hex("f0f1f2f3f4f5f6f7f8f9");
    let prk = hkdf_extraire::<Sha256>(&sel, &ikm);
    assert_eq!(hex(&prk[..32]), "077709362c2e32df0ddc3f0dc47bba6390b6c73bb50f9c3122ec844ad7c2b3e5");
    let mut okm = [0u8; 42];
    hkdf_etendre::<Sha256>(&prk[..32], &info, &mut okm);
    assert_eq!(hex(&okm), "3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf34007208d5b887185865");
}

#[test]
fn aes_gcm_chacha_poly() {
    use crate::aead::*;
    // FIPS 197, annexe C.
    let mut b: [u8; 16] = de_hex("00112233445566778899aabbccddeeff").try_into().unwrap();
    Aes::new(&de_hex("000102030405060708090a0b0c0d0e0f")).chiffrer(&mut b);
    assert_eq!(hex(&b), "69c4e0d86a7b0430d8cdb78070b4c55a");
    let mut b: [u8; 16] = de_hex("00112233445566778899aabbccddeeff").try_into().unwrap();
    Aes::new(&de_hex("000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f")).chiffrer(&mut b);
    assert_eq!(hex(&b), "8ea2b7ca516745bfeafc49904b496089");
    // GCM, cas 1 et 2 de la spécification.
    let g = AesGcm::new(&[0; 16]);
    let mut d = Vec::new();
    g.sceller(&[0; 12], &[], &mut d);
    assert_eq!(hex(&d), "58e2fccefa7e3061367f1d57a4e7455a");
    let mut d = std::vec![0u8; 16];
    g.sceller(&[0; 12], &[], &mut d);
    assert_eq!(hex(&d), "0388dace60b6a392f328c2b971b2fe78ab6e47d42cec13bdf53a67b21257bddf");
    assert!(g.ouvrir(&[0; 12], &[], &mut d) && d == [0; 16]);
    // Poly1305 et ChaCha20 : RFC 8439, 2.5.2 et 2.3.2.
    let k: [u8; 32] = de_hex("85d6be7857556d337f4452fe42d506a80103808afb0db2fd4abff6af4149f51b").try_into().unwrap();
    let mut p = Poly1305::new(&k);
    p.ajouter(b"Cryptographic Forum Research Group");
    assert_eq!(hex(&p.finir()), "a8061dc1305136c6c22b8baf0c0127a9");
    let cle: [u8; 32] = core::array::from_fn(|i| i as u8);
    let nonce: [u8; 12] = de_hex("000000090000004a00000000").try_into().unwrap();
    assert_eq!(hex(&chacha20_bloc(&cle, 1, &nonce)[..16]), "10f1e7e4d13b5915500fdd1fa32071c4");
    // Aller-retour et message abîmé.
    for aead in [&AesGcm::new(&[7; 32]) as &dyn Aead, &ChaCha20Poly1305::new(&[9; 32])] {
        for n in [0usize, 1, 15, 16, 17, 63, 64, 65, 1000] {
            let clair: Vec<u8> = (0..n).map(|i| i as u8).collect();
            let mut d = clair.clone();
            aead.sceller(&[3; 12], b"entete", &mut d);
            let mut e = d.clone();
            assert!(aead.ouvrir(&[3; 12], b"entete", &mut e) && e == clair);
            let mut f = d.clone();
            f[n / 2] ^= 1;
            assert!(!aead.ouvrir(&[3; 12], b"entete", &mut f));
            assert!(!aead.ouvrir(&[4; 12], b"entete", &mut d.clone()));
        }
    }
}

#[test]
fn x25519_ed25519() {
    use crate::c25519::*;
    // RFC 7748, 5.2 et 6.1.
    let k: [u8; 32] = de_hex("a546e36bf0527c9d3b16154b82465edd62144c0ac1fc5a18506a2244ba449ac4").try_into().unwrap();
    let u: [u8; 32] = de_hex("e6db6867583030db3594c1a424b15f7c726624ec26b3353b10a903a6d0ab1c4c").try_into().unwrap();
    assert_eq!(hex(&x25519(&k, &u)), "c3da55379de9c6908e94ea4df28d084f32eccf03491c71f754b4075577a28552");
    let a: [u8; 32] = de_hex("77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a").try_into().unwrap();
    let b: [u8; 32] = de_hex("5dab087e624a8a4b79e17f8b83800ee66f3bb1292618b6fd1c2f8b27ff88e0eb").try_into().unwrap();
    assert_eq!(hex(&x25519_publique(&a)), "8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a");
    assert_eq!(hex(&x25519_publique(&b)), "de9edb7d7b7dc1b4d35b61c2ece435373f8343c85b78674dadfc7e146f882b4f");
    assert_eq!(hex(&x25519(&a, &x25519_publique(&b))), "4a5d9d5ba4ce2de1728e3bf480350f25e07e21c947d19e3376f09b3c1e161742");
    // RFC 8032, 7.1, essai 1.
    let g: [u8; 32] = de_hex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60").try_into().unwrap();
    let p = ed25519_publique(&g);
    assert_eq!(hex(&p), "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a");
    let s = ed25519_signer(&g, b"");
    assert_eq!(
        hex(&s),
        "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b"
    );
    assert!(ed25519_verifier(&p, b"", &s));
    for n in [1usize, 100, 1000] {
        let m: Vec<u8> = (0..n).map(|i| i as u8).collect();
        let mut s = ed25519_signer(&g, &m);
        assert!(ed25519_verifier(&p, &m, &s));
        s[n % 64] ^= 4;
        assert!(!ed25519_verifier(&p, &m, &s));
    }
}

#[test]
fn courbes_nist() {
    use crate::courbes::Courbe;
    for (c, h) in [(Courbe::p256(), crate::rsa::Hache::Sha256), (Courbe::p384(), crate::rsa::Hache::Sha384)] {
        assert!(c.controle(), "constantes de la courbe");
        let d = std::vec![0x42u8; c.octets];
        let q = c.publique(&d).unwrap();
        let e = h.empreinte(b"bonjour");
        let (r, s) = c.signer(&d, &e, &std::vec![0x17u8; c.octets]).unwrap();
        assert!(c.verifier(&q, &e, &r, &s));
        assert!(!c.verifier(&q, &h.empreinte(b"bonjouR"), &r, &s));
        // ECDH : les deux côtés trouvent le même secret.
        let d2 = std::vec![0x23u8; c.octets];
        assert_eq!(c.partager(&d, &c.publique(&d2).unwrap()), c.partager(&d2, &q));
    }
}

/// La PKI d'essai (chiffre/essais/pki.sh), faite une fois par série d'essais.
pub fn pki() -> std::path::PathBuf {
    static FAIT: std::sync::Once = std::sync::Once::new();
    let d = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../build/essais/chiffre/pki");
    FAIT.call_once(|| {
        let s = Command::new(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("essais/pki.sh")).arg(&d).status().unwrap();
        assert!(s.success());
    });
    d
}

#[test]
fn signatures_et_certificats() {
    use crate::rsa::Hache;
    use crate::x509::*;
    let d = pki();
    let lire = |n: &str| std::fs::read(d.join(n)).unwrap();
    let message = lire("message");
    // Signatures de messages faites par openssl.
    let rsa = lire_cle(Der(&lire("rsa.pub")).attendre(0x30).unwrap()).unwrap();
    for (h, nom) in [(Hache::Sha256, "sha256"), (Hache::Sha384, "sha384"), (Hache::Sha512, "sha512")] {
        let pk = lire(&std::format!("rsa-pkcs1-{}.sig", nom));
        let ps = lire(&std::format!("rsa-pss-{}.sig", nom));
        assert!(verifier_signature(&rsa, AlgoSignature::RsaPkcs1(h), &message, &pk), "pkcs1 {}", nom);
        assert!(verifier_signature(&rsa, AlgoSignature::RsaPss(h), &message, &ps), "pss {}", nom);
        assert!(!verifier_signature(&rsa, AlgoSignature::RsaPss(h), &message, &pk));
        assert!(!verifier_signature(&rsa, AlgoSignature::RsaPkcs1(h), b"Le monde tourne!", &pk));
    }
    let ec256 = lire_cle(Der(&lire("feuille.pub")).attendre(0x30).unwrap()).unwrap();
    let ec384 = lire_cle(Der(&lire("inter.pub")).attendre(0x30).unwrap()).unwrap();
    assert!(verifier_signature(&ec256, AlgoSignature::Ecdsa(Hache::Sha256), &message, &lire("ec256.sig")));
    assert!(verifier_signature(&ec384, AlgoSignature::Ecdsa(Hache::Sha384), &message, &lire("ec384.sig")));
    assert!(!verifier_signature(&ec256, AlgoSignature::Ecdsa(Hache::Sha256), b"autre", &lire("ec256.sig")));
    // Chaînes.
    let (racine, racine2) = (lire("racine.der"), lire("racine2.der"));
    let (inter, feuille, rsa_c, faux) = (lire("inter.der"), lire("feuille.der"), lire("rsa.der"), lire("faux.der"));
    let mut toutes = racine2.clone();
    toutes.extend_from_slice(&racine);
    let racines = Racines { der: &toutes };
    assert_eq!(racines.nombre(), 2);
    let f = Certificat::lire(&feuille).unwrap();
    let maintenant = f.debut + 3600;
    assert_eq!(verifier_chaine(&[&feuille, &inter], &racines, "monde.essai", maintenant).as_deref(), Ok("Racine d'essai"));
    assert!(verifier_chaine(&[&feuille, &inter], &racines, "x.ami.essai", maintenant).is_ok());
    assert!(verifier_chaine(&[&feuille, &inter], &racines, "10.0.2.2", maintenant).is_ok());
    assert!(verifier_chaine(&[&feuille, &inter], &racines, "MONDE.ESSAI.", 0).is_ok());
    assert_eq!(verifier_chaine(&[&feuille, &inter], &racines, "y.x.ami.essai", maintenant), Err(ErreurCertificat::MauvaisNom));
    assert_eq!(verifier_chaine(&[&feuille, &inter], &racines, "autre.essai", maintenant), Err(ErreurCertificat::MauvaisNom));
    assert_eq!(verifier_chaine(&[&feuille], &racines, "monde.essai", maintenant), Err(ErreurCertificat::Inconnu));
    assert_eq!(verifier_chaine(&[&feuille, &inter], &racines, "monde.essai", f.fin + 1), Err(ErreurCertificat::Expire));
    assert_eq!(verifier_chaine(&[&feuille, &inter], &racines, "monde.essai", f.debut - 86400), Err(ErreurCertificat::PasEncoreValide));
    assert_eq!(verifier_chaine(&[&rsa_c], &racines, "rsa.essai", maintenant).as_deref(), Ok("Racine d'essai"));
    assert_eq!(verifier_chaine(&[&faux, &rsa_c], &racines, "faux.essai", maintenant), Err(ErreurCertificat::PasAutorite));
    let seule = Racines { der: &racine2 };
    assert_eq!(verifier_chaine(&[&feuille, &inter], &seule, "monde.essai", maintenant), Err(ErreurCertificat::Inconnu));
    // Un octet changé dans la signature de la feuille.
    let mut abime = feuille.clone();
    let n = abime.len();
    abime[n - 5] ^= 1;
    assert!(verifier_chaine(&[&abime, &inter], &racines, "monde.essai", maintenant).is_err());
    // Des certificats abîmés au hasard : une erreur, jamais une panique.
    let mut x = 0x1234_5678u64;
    for _ in 0..3000 {
        let mut c = feuille.clone();
        for _ in 0..3 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let i = (x as usize) % c.len();
            c[i] = (x >> 32) as u8;
        }
        let _ = verifier_chaine(&[&c, &inter], &racines, "monde.essai", maintenant);
    }
}

/// Une connexion TLS complète vers 127.0.0.1:port : GET `chemin`, rend la réponse (ou l'erreur).
fn tls_get(port: u16, hote: &str, racines: &[u8], options: crate::tls::Options, chemin: &str) -> Result<(Vec<u8>, u16, bool), crate::tls::Erreur> {
    use std::io::{Read, Write};
    let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(std::time::Duration::from_secs(10))).unwrap();
    let mut hasard = [0u8; 32];
    hasard[..8].copy_from_slice(&(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos() as u64).to_le_bytes());
    let maintenant = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    let mut c = crate::tls::Client::new(hote, racines, maintenant, &hasard, options);
    let mut demande = false;
    let mut reponse = Vec::new();
    let mut t = std::vec![0u8; 65536];
    loop {
        let sortie = c.a_envoyer();
        if !sortie.is_empty() {
            let _ = s.write_all(&sortie);
        }
        if c.etabli() && !demande {
            c.ecrire(std::format!("GET {} HTTP/1.0\r\n\r\n", chemin).as_bytes())?;
            demande = true;
            continue;
        }
        if c.ferme() {
            break;
        }
        let n = s.read(&mut t).unwrap_or(0);
        if n == 0 {
            break;
        }
        c.recevoir(&t[..n])?;
        reponse.extend(c.lire());
    }
    reponse.extend(c.lire());
    Ok((reponse, c.suite(), c.retente()))
}

struct Serveur(std::process::Child);
impl Drop for Serveur {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn serveur(dossier: &std::path::Path, port: u16, cert: &str, chaine: Option<&str>, groupes: Option<&str>) -> Serveur {
    let mut c = Command::new("/usr/bin/openssl");
    c.current_dir(dossier).args(["s_server", "-quiet", "-tls1_3", "-WWW", "-accept", &std::format!("{}", port)]);
    c.args(["-cert", &std::format!("{}.pem", cert), "-key", &std::format!("{}.key", cert)]);
    if let Some(ch) = chaine {
        c.args(["-CAfile", ch]);
    }
    if let Some(g) = groupes {
        c.args(["-groups", g]);
    }
    c.stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    let s = Serveur(c.spawn().unwrap());
    for _ in 0..100 {
        if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    s
}

#[test]
fn tls13_contre_openssl() {
    use crate::tls::*;
    use crate::x509::ErreurCertificat;
    let d = pki();
    let gros: Vec<u8> = (0..1_500_000u32).map(|i| (i * 13 + 5) as u8).collect();
    std::fs::write(d.join("gros.bin"), &gros).unwrap();
    std::fs::write(d.join("index.txt"), b"Bonjour en TLS 1.3\n").unwrap();
    let racine = std::fs::read(d.join("racine.der")).unwrap();
    let racine2 = std::fs::read(d.join("racine2.der")).unwrap();
    let mut deux = racine2.clone();
    deux.extend_from_slice(&racine);
    let ok = |r: &[u8], corps: &[u8]| {
        let fin = r.windows(4).position(|w| w == b"\r\n\r\n").expect("réponse HTTP");
        assert!(r.starts_with(b"HTTP/1.0 200"), "{}", std::string::String::from_utf8_lossy(&r[..fin]));
        assert_eq!(&r[fin + 4..], corps);
    };
    {
        let _s = serveur(&d, 47501, "feuille", Some("inter.pem"), None);
        for suite in [AES_128_GCM_SHA256, AES_256_GCM_SHA384, CHACHA20_POLY1305_SHA256] {
            let o = Options { suites: std::vec![suite], ..Options::default() };
            let (r, s, _) = tls_get(47501, "monde.essai", &deux, o, "/index.txt").unwrap();
            assert_eq!(s, suite);
            ok(&r, b"Bonjour en TLS 1.3\n");
        }
        let t0 = std::time::Instant::now();
        let (r, s, _) = tls_get(47501, "monde.essai", &deux, Options::default(), "/gros.bin").unwrap();
        std::println!("1,5 Mo en TLS ({:04x}) : {:?}", s, t0.elapsed());
        ok(&r, &gros);
        assert_eq!(
            tls_get(47501, "autre.essai", &deux, Options::default(), "/index.txt").unwrap_err(),
            Erreur::Certificat(ErreurCertificat::MauvaisNom)
        );
        assert_eq!(
            tls_get(47501, "monde.essai", &racine2, Options::default(), "/index.txt").unwrap_err(),
            Erreur::Certificat(ErreurCertificat::Inconnu)
        );
        let o = Options { sans_verification: true, ..Options::default() };
        assert!(tls_get(47501, "autre.essai", &racine2, o, "/index.txt").is_ok());
    }
    {
        // Clé RSA (signature RSA-PSS), racine directe.
        let _s = serveur(&d, 47502, "rsa", None, None);
        let (r, _, _) = tls_get(47502, "rsa.essai", &racine, Options::default(), "/index.txt").unwrap();
        ok(&r, b"Bonjour en TLS 1.3\n");
    }
    {
        // Le serveur ne veut que P-256 : HelloRetryRequest.
        let _s = serveur(&d, 47503, "feuille", Some("inter.pem"), Some("P-256"));
        let (r, _, retente) = tls_get(47503, "monde.essai", &deux, Options::default(), "/index.txt").unwrap();
        assert!(retente, "HelloRetryRequest attendu");
        ok(&r, b"Bonjour en TLS 1.3\n");
    }
}

#[test]
fn racines_de_mozilla() {
    // Toutes les racines du paquet (VOXEL_RACINES, donné par make chiffre-test) se lisent.
    let Ok(f) = std::env::var("VOXEL_RACINES") else { return };
    let pem = std::fs::read_to_string(f).unwrap();
    let mut der = Vec::new();
    let mut n = 0;
    for bloc in pem.split("-----BEGIN CERTIFICATE-----").skip(1) {
        let b64: std::string::String = bloc.split("-----END CERTIFICATE-----").next().unwrap().split_whitespace().collect();
        der.extend(python(&std::format!("import base64,sys; sys.stdout.write(base64.b64decode('{}').hex())", b64)).as_bytes().chunks(2).map(|c| u8::from_str_radix(std::str::from_utf8(c).unwrap(), 16).unwrap()));
        n += 1;
    }
    let r = crate::x509::Racines { der: &der };
    let mut sans_cle = 0;
    for c in r.iter() {
        if c.cle.is_none() {
            sans_cle += 1;
        }
    }
    assert_eq!(r.nombre(), n, "racines illisibles");
    std::println!("{} racines lues, {} avec une clé non prise en charge", n, sans_cle);
}

#[test]
fn canal_des_antennes() {
    use crate::canal::*;
    let paire = |code_h: &[u8], code_v: &[u8]| {
        let mut h = Canal::new(code_h, &[1; 48], true);
        let mut v = Canal::new(code_v, &[2; 48], false);
        let (bh, bv) = (h.bonjour(), v.bonjour());
        assert!(v.recevoir(&bh).unwrap().is_empty());
        assert!(h.recevoir(&bv).unwrap().is_empty());
        (h, v)
    };
    let (mut h, mut v) = paire(b"PAIN-MIEL", b"PAIN-MIEL");
    // Des messages coupés n'importe où, dans les deux sens.
    let mut flot = Vec::new();
    for k in 0..50u32 {
        flot.extend(v.sceller(&std::vec![k as u8; (k * 37 % 3000) as usize]));
    }
    let mut recus = Vec::new();
    for morceau in flot.chunks(777) {
        recus.extend(h.recevoir(morceau).unwrap());
    }
    assert_eq!(recus.len(), 50);
    assert!(recus.iter().enumerate().all(|(k, m)| m.len() == k * 37 % 3000 && m.iter().all(|&x| x == k as u8)));
    let r = h.sceller(b"bienvenue");
    assert_eq!(v.recevoir(&r).unwrap(), std::vec![b"bienvenue".to_vec()]);
    assert!(h.confirme() && v.confirme());
    // Mauvais code : le premier message ne s'ouvre pas.
    let (mut h, mut v) = paire(b"PAIN-MIEL", b"PAIN-SEL");
    assert_eq!(h.recevoir(&v.sceller(b"bonjour")), Err(ErreurCanal::MauvaisCode));
    // Message abîmé, rejoué, ou bonjour étranger.
    let (mut h, mut v) = paire(b"X", b"X");
    let mut m = v.sceller(b"abc");
    m[6] ^= 1;
    assert_eq!(h.recevoir(&m), Err(ErreurCanal::MauvaisCode));
    let (mut h, mut v) = paire(b"X", b"X");
    let m = v.sceller(b"abc");
    assert!(h.recevoir(&m).is_ok());
    assert_eq!(h.recevoir(&m), Err(ErreurCanal::MauvaisCode));
    let mut h = Canal::new(b"X", &[1; 48], true);
    assert_eq!(h.recevoir(&[0u8; BONJOUR]), Err(ErreurCanal::Etranger));
}

#[test]
fn mises_a_jour_signees() {
    use crate::maj::{ErreurMaj, lire};
    // Signé par tools/maj.py (Ed25519 en Python), vérifié ici.
    let dossier = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../build/essais/chiffre/maj");
    let _ = std::fs::remove_dir_all(&dossier);
    std::fs::create_dir_all(dossier.join("source/PROGRAMMES")).unwrap();
    std::fs::write(dossier.join("source/PROGRAMMES/A.ELF"), std::vec![7u8; 5000]).unwrap();
    std::fs::write(dossier.join("source/NOTE.TXT"), b"Bonjour").unwrap();
    let outil = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../tools/maj.py");
    let f = |x: &str| std::string::String::from(dossier.join(x).to_str().unwrap());
    for a in [
        std::vec!["cle".into(), f("cle"), f("pub")],
        std::vec!["signer".into(), f("cle"), f("source"), f("sortie"), "2026.12 essai".into(), "PROGRAMMES/A.ELF".into(), "NOTE.TXT".into()],
    ] {
        let s = Command::new("/usr/bin/python3").arg("-I").arg(&outil).args(&a).output().unwrap();
        assert!(s.status.success(), "{}", std::string::String::from_utf8_lossy(&s.stderr));
    }
    let publique: [u8; 32] = std::fs::read(dossier.join("pub")).unwrap().try_into().unwrap();
    let texte = std::fs::read(dossier.join("sortie/MANIFESTE.TXT")).unwrap();
    let sig = std::fs::read(dossier.join("sortie/MANIFESTE.SIG")).unwrap();
    let m = lire(&texte, &sig, &publique).unwrap();
    assert_eq!(m.version, "2026.12 essai");
    assert_eq!(m.fichiers.len(), 2);
    assert_eq!(m.fichiers[0].chemin, "PROGRAMMES/A.ELF");
    assert_eq!(m.fichiers[0].verifier(&std::fs::read(dossier.join("sortie/PROGRAMMES/A.ELF")).unwrap()), Ok(()));
    assert_eq!(m.fichiers[1].verifier(b"Bonjour"), Ok(()));
    assert_eq!(m.fichiers[1].verifier(b"Bonsoir"), Err(ErreurMaj::Empreinte));
    // Un octet changé, une autre clé : refusé.
    let mut t2 = texte.clone();
    let k = t2.len() - 3;
    t2[k] ^= 1;
    assert_eq!(lire(&t2, &sig, &publique), Err(ErreurMaj::Signature));
    let mut p2 = publique;
    p2[0] ^= 1;
    assert_eq!(lire(&texte, &sig, &p2), Err(ErreurMaj::Signature));
    // Les chemins qui sortent du dossier : refusés, même bien signés.
    let graine = [9u8; 32];
    let pub9 = crate::c25519::ed25519_publique(&graine);
    for (c, ok) in [("../NOYAU.ELF", false), ("A/../../B", false), ("/ABS", false), ("A\\B", false), ("A//B", false), ("PROGRAMMES/X.ELF", true)] {
        let t = std::format!("VOXELASM MISE A JOUR\nfichier {} 1 {}\n", "00".repeat(32), c);
        let s = crate::c25519::ed25519_signer(&graine, t.as_bytes());
        assert_eq!(lire(t.as_bytes(), &s, &pub9).is_ok(), ok, "{}", c);
    }
}

#[test]
fn pbkdf2_et_aes_materiel() {
    // PBKDF2-HMAC-SHA-256 : valeurs de hashlib.pbkdf2_hmac (les deux dernières : RFC 7914, 11).
    for (mdp, sel, n, attendu) in [
        (&b"password"[..], &b"salt"[..], 1, "120fb6cffcf8b32c43e7225256c4f837a86548c92ccc35480805987cb70be17b"),
        (b"password", b"salt", 2, "ae4d0c95af6b46d32d0adff928f06dd02a303f8ef3c251dfd6e2d85a95474c43"),
        (b"password", b"salt", 4096, "c5e478d59288c841aa530db6845c4c8d962893a001ce4e11a4963873aa98134a"),
        (
            b"passwordPASSWORDpassword",
            b"saltSALTsaltSALTsaltSALTsaltSALTsalt",
            4096,
            "348c89dbcbd32b2f32d814b8116e84cf2b17347ebc1800181c4e2a1fb8dd53e1c635518c7dac47e9",
        ),
        (
            b"passwd",
            b"salt",
            1,
            "55ac046e56e3089fec1691c22544b605f94185216dde0465e68b9d57c20dacbc49ca9cccf179b645991664b39d77ef317c71b845b1e30bd509112041d3a19783",
        ),
    ] {
        let mut s = std::vec![0u8; attendu.len() / 2];
        pbkdf2_sha256(mdp, sel, n, &mut s);
        assert_eq!(hex(&s), attendu);
    }

    // AES-NI et PCLMULQDQ contre le code écrit à la main (le Mac d'essai les a).
    use crate::aead::*;
    assert!(materiel::present(), "le processeur du Mac devrait avoir AES-NI et PCLMULQDQ");
    let mut x = 0x9E37_79B9_7F4A_7C15_u64;
    let mut hasard = move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    for _ in 0..2000 {
        let a = (u128::from(hasard()) << 64) | u128::from(hasard());
        let b = (u128::from(hasard()) << 64) | u128::from(hasard());
        assert_eq!(materiel::produit(a, b), gf_mul_logiciel(a, b));
    }
    for taille in [16usize, 32] {
        for _ in 0..200 {
            let cle: Vec<u8> = (0..taille).map(|_| hasard() as u8).collect();
            let aes = Aes::new(&cle);
            let mut b: [u8; 16] = core::array::from_fn(|_| hasard() as u8);
            let mut c = b;
            aes.chiffrer(&mut b);
            aes.chiffrer_logiciel(&mut c);
            assert_eq!(b, c);
        }
    }
    for n in [0usize, 1, 15, 16, 17, 63, 64, 65, 127, 128, 129, 1000, 70_000] {
        let cle: Vec<u8> = (0..32).map(|_| hasard() as u8).collect();
        let nonce: [u8; 12] = core::array::from_fn(|_| hasard() as u8);
        let aad: Vec<u8> = (0..n % 37).map(|_| hasard() as u8).collect();
        let clair: Vec<u8> = (0..n).map(|_| hasard() as u8).collect();
        let g = AesGcm::new(&cle);
        let mut d1 = clair.clone();
        g.sceller(&nonce, &aad, &mut d1);
        materiel::forcer_logiciel(true);
        let g = AesGcm::new(&cle);
        let mut d2 = clair.clone();
        g.sceller(&nonce, &aad, &mut d2);
        materiel::forcer_logiciel(false);
        assert_eq!(hex(&d1), hex(&d2), "AES-GCM de {n} octets");
        let mut e = d1.clone();
        assert!(AesGcm::new(&cle).ouvrir(&nonce, &aad, &mut e) && e == clair);
    }
}
