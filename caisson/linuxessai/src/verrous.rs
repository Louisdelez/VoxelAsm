//! Les verrous de fichiers de `fcntl`, entre deux processus.

use std::fs::File;
use std::os::fd::AsRawFd;
use std::time::Duration;

/// `struct flock`.
#[repr(C)]
struct Partie {
    genre: i16,
    depuis: i16,
    debut: i64,
    longueur: i64,
    pid: i32,
}

/// Les verrous de `fcntl` : une partie d'un fichier, vue d'un autre processus (`fork`), lâchée à sa fin.
pub fn essai() -> std::io::Result<()> {
    unsafe extern "C" {
        fn fcntl(fd: i32, op: i32, ...) -> i32;
        fn fork() -> i32;
        fn waitpid(pid: i32, statut: *mut i32, options: i32) -> i32;
        fn getppid() -> i32;
        fn _exit(code: i32) -> !;
    }
    let f = File::create("/tmp/verrous")?;
    let fd = f.as_raw_fd();
    // F_GETLK 5, F_SETLK 6, F_SETLKW 7 ; F_RDLCK 0, F_WRLCK 1, F_UNLCK 2.
    let poser = |op: i32, genre: i16, debut: i64, longueur: i64| {
        let mut x = Partie { genre, depuis: 0, debut, longueur, pid: 0 };
        let r = unsafe { fcntl(fd, op, &mut x) };
        (r, x)
    };
    assert_eq!(poser(6, 1, 0, 100).0, 0);
    // Le milieu est lâché : restent 0..40 et 60..100.
    assert_eq!(poser(6, 2, 40, 20).0, 0);
    let enfant = unsafe { fork() };
    if enfant == 0 {
        let x = poser(5, 1, 50, 100).1;
        let gene = (x.genre, x.debut, x.longueur, x.pid) == (1, 60, 40, unsafe { getppid() });
        let juste = gene && poser(6, 1, 30, 5).0 == -1 && poser(6, 1, 40, 20).0 == 0 && poser(7, 1, 60, 10).0 == 0;
        unsafe { _exit(if juste { 7 } else { 1 }) }
    }
    std::thread::sleep(Duration::from_millis(80));
    assert_eq!(poser(6, 1, 45, 1).0, -1);
    assert_eq!(poser(6, 2, 60, 40).0, 0);
    let mut statut = 0;
    assert_eq!(unsafe { waitpid(enfant, &mut statut, 0) }, enfant);
    assert_eq!((statut, poser(6, 1, 0, 0).0), (7 << 8, 0));
    println!("linuxessai : verrous de fcntl justes");
    Ok(())
}
