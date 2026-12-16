// Donne le plan de l'image (link.ld) à l'éditeur de liens.
fn main() {
    let dossier = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo:rustc-link-arg-bins=-T{dossier}/link.ld");
    println!("cargo:rerun-if-changed=link.ld");
}
