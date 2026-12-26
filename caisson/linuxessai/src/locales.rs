//! Les prises locales (`AF_UNIX`) : un nom dans un dossier ou abstrait, les trois genres, des objets ouverts confiés
//! d'un processus à l'autre, qui parle, ce qui est refusé.

use std::fs::{self, File};
use std::io::{ErrorKind, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::fs::FileTypeExt;
use std::os::unix::net::{SocketAddr, UnixDatagram, UnixListener, UnixStream};
use std::time::Duration;

#[repr(C)]
struct Morceau {
    base: *mut u8,
    longueur: usize,
}

/// `struct msghdr`.
#[repr(C)]
struct Message {
    nom: *mut u8,
    taille_nom: u32,
    morceaux: *mut Morceau,
    combien: usize,
    controle: *mut u8,
    taille_controle: usize,
    drapeaux: i32,
}

unsafe extern "C" {
    fn socketpair(domaine: i32, genre: i32, protocole: i32, fds: *mut i32) -> i32;
    fn sendmsg(fd: i32, m: *const Message, drapeaux: i32) -> isize;
    fn recvmsg(fd: i32, m: *mut Message, drapeaux: i32) -> isize;
    fn getsockopt(fd: i32, niveau: i32, nom: i32, valeur: *mut u32, taille: *mut u32) -> i32;
    fn setsockopt(fd: i32, niveau: i32, nom: i32, valeur: *const u32, taille: u32) -> i32;
    fn fork() -> i32;
    fn waitpid(pid: i32, statut: *mut i32, options: i32) -> i32;
    fn _exit(code: i32) -> !;
}

/// Envoie des octets et confie des objets (`SCM_RIGHTS`).
fn confier(par: &impl AsRawFd, octets: &[u8], objets: &[RawFd]) -> std::io::Result<usize> {
    let mut c = [0u64; 8];
    c[0] = 16 + 4 * objets.len() as u64;
    c[1] = 1 | 1 << 32;
    for (i, fd) in objets.iter().enumerate() {
        c[2 + i / 2] |= (*fd as u32 as u64) << (32 * (i % 2));
    }
    let mut d = octets.to_vec();
    let mut x = Morceau { base: d.as_mut_ptr(), longueur: d.len() };
    let taille = (c[0] as usize).next_multiple_of(8);
    let m = Message { nom: std::ptr::null_mut(), taille_nom: 0, morceaux: &mut x, combien: 1, controle: c.as_mut_ptr().cast(), taille_controle: taille, drapeaux: 0 };
    match unsafe { sendmsg(par.as_raw_fd(), &m, 0) } {
        -1 => Err(std::io::Error::last_os_error()),
        n => Ok(n as usize),
    }
}

/// Reçoit des octets, les objets confiés, le processus qui parle (`SO_PASSCRED`) et les drapeaux.
fn recevoir(par: &impl AsRawFd, n: usize, place: usize) -> std::io::Result<(Vec<u8>, Vec<OwnedFd>, u32, i32)> {
    let (mut c, mut d) = ([0u64; 16], vec![0u8; n]);
    let mut x = Morceau { base: d.as_mut_ptr(), longueur: n };
    let mut m = Message { nom: std::ptr::null_mut(), taille_nom: 0, morceaux: &mut x, combien: 1, controle: c.as_mut_ptr().cast(), taille_controle: place, drapeaux: 0 };
    let k = unsafe { recvmsg(par.as_raw_fd(), &mut m, 0) };
    if k < 0 {
        return Err(std::io::Error::last_os_error());
    }
    d.truncate(k as usize);
    let (mut objets, mut pid, mut i) = (Vec::new(), 0, 0);
    while 8 * i < m.taille_controle {
        let l = c[i] as usize;
        let mot = |j: usize| (c[i + 2 + j / 2] >> (32 * (j % 2))) as u32;
        match c[i + 1] >> 32 {
            1 => objets.extend((0..(l - 16) / 4).map(|j| unsafe { OwnedFd::from_raw_fd(mot(j) as i32) })),
            _ => pid = mot(0),
        }
        i += l.div_ceil(8);
    }
    Ok((d, objets, pid, m.drapeaux))
}

fn deux(genre: i32) -> (OwnedFd, OwnedFd) {
    let mut f = [0; 2];
    assert_eq!(unsafe { socketpair(1, genre, 0, f.as_mut_ptr()) }, 0);
    unsafe { (OwnedFd::from_raw_fd(f[0]), OwnedFd::from_raw_fd(f[1])) }
}

/// Le serveur d'un autre programme : répond à deux clients par le nom `nom`, puis finit.
pub fn serveur(nom: &str) -> std::io::Result<()> {
    let s = UnixListener::bind(nom)?;
    for _ in 0..2 {
        let (mut c, _) = s.accept()?;
        let mut t = String::new();
        c.read_to_string(&mut t)?;
        c.write_all(t.to_uppercase().as_bytes())?;
    }
    Ok(())
}

pub fn client(nom: &str, texte: &str) -> std::io::Result<()> {
    let mut c = UnixStream::connect(nom)?;
    c.write_all(texte.as_bytes())?;
    c.shutdown(std::net::Shutdown::Write)?;
    let mut t = String::new();
    c.read_to_string(&mut t)?;
    println!("linuxessai : locales : reponse {t}");
    Ok(())
}

pub fn essai() -> std::io::Result<()> {
    let moi = std::process::id();
    let nom = "/tmp/prise";
    // Un nom dans un dossier : vu comme une prise, pris une seule fois, à effacer soi-même.
    let s = UnixListener::bind(nom)?;
    assert!(fs::symlink_metadata(nom)?.file_type().is_socket());
    assert_eq!(UnixListener::bind(nom).unwrap_err().kind(), ErrorKind::AddrInUse);
    assert_eq!(File::open(nom).unwrap_err().raw_os_error(), Some(6));
    assert_eq!(s.local_addr()?.as_pathname().and_then(|c| c.to_str()), Some(nom));
    // Huit clients à la fois, chacun 300 000 octets dans les deux sens.
    let clients: Vec<_> = (0..8u8)
        .map(|k| {
            std::thread::spawn(move || -> std::io::Result<bool> {
                let mut c = UnixStream::connect(nom)?;
                let envoi: Vec<u8> = (0..300_000u32).map(|i| (i % 253) as u8 ^ k).collect();
                let (mut autre, a_envoyer) = (c.try_clone()?, envoi.clone());
                let f = std::thread::spawn(move || autre.write_all(&a_envoyer).and_then(|_| autre.shutdown(std::net::Shutdown::Write)));
                let mut r = Vec::new();
                c.read_to_end(&mut r)?;
                f.join().unwrap()?;
                Ok(r == envoi)
            })
        })
        .collect();
    let mut servis = Vec::new();
    for _ in 0..8 {
        let (mut c, _) = s.accept()?;
        servis.push(std::thread::spawn(move || std::io::copy(&mut c.try_clone()?, &mut c)));
    }
    let octets: u64 = servis.into_iter().map(|f| f.join().unwrap().unwrap()).sum();
    assert!(clients.into_iter().all(|f| f.join().unwrap().unwrap()));
    s.set_nonblocking(true)?;
    assert_eq!(s.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
    // Déplacé, le nom mène toujours à la prise ; fermée, il reste, et ne mène plus à rien.
    fs::rename(nom, "/tmp/prise2")?;
    drop(UnixStream::connect("/tmp/prise2")?);
    drop(s);
    assert_eq!(UnixStream::connect("/tmp/prise2").unwrap_err().kind(), ErrorKind::ConnectionRefused);
    fs::remove_file("/tmp/prise2")?;
    assert_eq!(UnixStream::connect("/tmp/prise2").unwrap_err().kind(), ErrorKind::NotFound);
    fs::write("/tmp/texte", "pas une prise")?;
    assert_eq!(UnixStream::connect("/tmp/texte").unwrap_err().kind(), ErrorKind::ConnectionRefused);
    println!("linuxessai : locales : 8 clients par un nom, {octets} octets justes");

    // Un nom abstrait, entre deux processus ; qui parle.
    let abstrait = SocketAddr::from_abstract_name("voxel")?;
    let s = UnixListener::bind_addr(&abstrait)?;
    let enfant = unsafe { fork() };
    if enfant == 0 {
        let bon = (|| {
            let c = UnixStream::connect_addr(&SocketAddr::from_abstract_name("voxel")?)?;
            // Un fichier ouvert ici, lu là-bas ; et le bout d'un tube qu'il remplira.
            fs::write("/tmp/confie", "ouvert par l'enfant")?;
            let (mut lire, ecrire) = std::io::pipe()?;
            confier(&c, b"deux objets", &[File::open("/tmp/confie")?.as_raw_fd(), ecrire.as_raw_fd()])?;
            fs::remove_file("/tmp/confie").ok();
            drop(ecrire);
            let mut t = String::new();
            lire.read_to_string(&mut t)?;
            Ok::<bool, std::io::Error>(t == "par le tube confie")
        })();
        unsafe { _exit(if matches!(bon, Ok(true)) { 7 } else { 1 }) }
    }
    let (c, _) = s.accept()?;
    let (mut qui, mut taille) = ([0u32; 3], 12);
    assert_eq!(unsafe { getsockopt(c.as_raw_fd(), 1, 17, qui.as_mut_ptr(), &mut taille) }, 0);
    assert_eq!(qui[0], enfant as u32);
    assert_eq!(unsafe { setsockopt(c.as_raw_fd(), 1, 16, &1, 4) }, 0);
    let (d, objets, pid, _) = recevoir(&c, 100, 128)?;
    assert_eq!((&d[..], objets.len(), pid), (&b"deux objets"[..], 2, enfant as u32));
    let mut objets = objets.into_iter().map(File::from);
    let (mut f, mut tube) = (objets.next().unwrap(), objets.next().unwrap());
    let mut t = String::new();
    f.read_to_string(&mut t)?;
    assert_eq!(t, "ouvert par l'enfant");
    tube.write_all(b"par le tube confie")?;
    drop(tube);
    let mut statut = 0;
    assert_eq!(unsafe { waitpid(enfant, &mut statut, 0) }, enfant);
    assert_eq!(statut, 7 << 8);
    println!("linuxessai : locales : nom abstrait, deux objets confies par un autre processus");

    // Datagrammes : chacun entier, avec le nom de l'expéditeur ; un destinataire absent.
    let (a, b) = (UnixDatagram::bind("/tmp/a")?, UnixDatagram::bind("/tmp/b")?);
    a.send_to(b"un", "/tmp/b")?;
    a.send_to(b"", "/tmp/b")?;
    a.send_to(&[5; 100_000], "/tmp/b")?;
    let mut t = vec![0; 200_000];
    let (n, de) = b.recv_from(&mut t)?;
    assert_eq!((&t[..n], de.as_pathname().and_then(|c| c.to_str())), (&b"un"[..], Some("/tmp/a")));
    assert_eq!((b.recv(&mut t)?, b.recv(&mut t)?), (0, 100_000));
    b.connect("/tmp/a")?;
    b.send(b"retour")?;
    assert_eq!(a.recv(&mut t[..3])?, 3);
    assert_eq!(UnixDatagram::unbound()?.send_to(b"x", "/tmp/b").unwrap_err().raw_os_error(), Some(1));
    a.set_read_timeout(Some(Duration::from_millis(30)))?;
    assert_eq!(a.recv(&mut t).unwrap_err().kind(), ErrorKind::WouldBlock);
    // Trop d'envois que personne ne lit : l'expéditeur attendrait.
    let libre = UnixDatagram::unbound()?;
    libre.set_nonblocking(true)?;
    let n = (0..100_000).take_while(|_| libre.send_to(&[1; 1000], "/tmp/a").is_ok()).count();
    assert!((100..2000).contains(&n));
    drop(a);
    assert_eq!(b.send(b"parti").unwrap_err().kind(), ErrorKind::ConnectionRefused);
    fs::remove_file("/tmp/a")?;
    fs::remove_file("/tmp/b")?;
    println!("linuxessai : locales : datagrammes justes");

    // Paquets : un flot qui garde les limites ; la fin se voit.
    let (x, y) = deux(5);
    let (mut x, mut y) = (File::from(x), File::from(y));
    x.write_all(b"premier")?;
    x.write_all(b"second")?;
    assert_eq!((y.read(&mut t[..4])?, y.read(&mut t)?), (4, 6));
    drop(x);
    assert_eq!(y.read(&mut t)?, 0);
    assert_eq!(y.write(b"trop tard").unwrap_err().kind(), ErrorKind::BrokenPipe);

    // Des objets confiés arrêtent une lecture ; sans place pour eux, ils sont lâchés et c'est dit (MSG_CTRUNC).
    let (mut x, mut y) = UnixStream::pair()?;
    x.write_all(b"avant")?;
    confier(&x, b"avec", &[UnixDatagram::unbound()?.as_raw_fd()])?;
    x.write_all(b"apres")?;
    let l = [recevoir(&y, 100, 128)?, recevoir(&y, 100, 8)?, recevoir(&y, 100, 128)?];
    assert_eq!(l.each_ref().map(|r| (&r.0[..], r.1.len(), r.3)), [(&b"avant"[..], 0, 0), (b"avec", 0, 8), (b"apres", 0, 0)]);
    // Une prise ne peut pas finir par se tenir elle-même.
    assert_eq!(confier(&x, b"soi", &[y.as_raw_fd()]).map_err(|e| e.raw_os_error()), Err(Some(109)));
    Ok(println!("linuxessai : locales : fini ({moi} {})", y.read(&mut t[..0])?))
}
